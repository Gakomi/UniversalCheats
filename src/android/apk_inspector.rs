//! Read-only engine detection for APK files, including split installs.
use super::axml;
use crate::detector::{Engine, EngineKind, UnityBackend};
use std::{
    fs::File,
    io::{Read, Seek},
    path::{Path, PathBuf},
};

/// An APK here, or one on a phone.
pub trait Source: Read + Seek + Send {}
impl<T: Read + Seek + Send> Source for T {}

pub type Zip = zip::ZipArchive<Box<dyn Source>>;
type Open<'a> = &'a dyn Fn(&Path) -> Result<Zip, String>;

pub const BLOCKED: &str = "Blocked: anti-cheat or multiplayer marker found.";
pub const PROTECTED: &str =
    "Protected by Google Play. A copy with another signature would not start.";

fn restricted(text: &str) -> bool {
    [
        "libanogs.so",
        "libtersafe.so",
        "photonunitynetworking",
        "photonrealtime",
        "photon.pun",
        "libphoton",
        "multiplayer",
        "unity.netcode",
        "playfabmultiplayer",
        "libagora-rtc",
        "libgmesdk",
        "libeossdk",
        "libvivox",
        "libxigncode",
        "libappguard",
        "libgameguard",
        "libnethtprotect",
        "libtprt.so",
        "libtp2.so",
    ]
    .iter()
    .any(|key| text.contains(key))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A bridge for this engine can be added to the APK.
    Supported(EngineKind),
    /// Recognized, but there is no Android bridge.
    Detected(EngineKind),
    Mixed,
    Unknown,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Supported(engine) | Self::Detected(engine) => engine.label(),
            Self::Mixed => "Several engines",
            Self::Unknown => "Unknown engine",
        }
    }
}

/// What an APK tells about an Unreal game.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Unreal {
    /// Such as 5.4.4. Empty if the game does not say it.
    pub version: String,
    pub major: Option<u32>,
    /// `Shipping` for released games, `Development` for test versions.
    pub configuration: String,
    pub debuggable: bool,
    /// It already contains our bridge.
    pub patched: bool,
    /// Where its files are, such as `pak`.
    pub containers: Vec<&'static str>,
    pub abis: Vec<String>,
    /// What it was recognized by.
    pub signs: Vec<&'static str>,
}

impl Unreal {
    pub fn label(&self) -> String {
        let version = match (&*self.version, self.major) {
            ("", Some(major)) => format!(" {major}"),
            ("", None) => String::new(),
            (version, _) => format!(" {version}"),
        };
        let configuration = match &*self.configuration {
            "" => String::new(),
            configuration => format!(" · {configuration}"),
        };
        format!(
            "Unreal Engine{version}{configuration} · {}",
            self.abis.join(", ")
        )
    }

    fn sign(&mut self, sign: &'static str) {
        if !self.signs.contains(&sign) {
            self.signs.push(sign);
        }
    }
}

#[derive(Debug)]
pub struct Report {
    pub kind: Kind,
    pub unreal: Option<Unreal>,
    /// Which APK holds the RPG Maker plugin list, and its name inside.
    pub registry: Option<(usize, String)>,
    /// The library that starts a Unity or Cocos2d-x game: its APK, ABI and
    /// file name.
    pub starters: Vec<(usize, String, String)>,
}

/// Unity loads the first one before anything else. Games with the newer
/// `GameActivity` can come without it and start with the second one.
const STARTERS: [&str; 2] = ["libmain.so", "libgame.so"];

/// The libraries with Unreal Engine 5 and 4.
const UNREAL: [&str; 2] = ["libUnreal.so", "libUE4.so"];

/// The build ID of Chrono Trigger 2.1.5. chrono_trigger.cpp checks it again.
const CHRONO_BUILD: [u8; 20] = [
    0x22, 0x7b, 0xf5, 0xc8, 0x08, 0xd1, 0x6e, 0xe3, 0xaa, 0x58, 0x4e, 0xc0, 0xe6, 0xfa, 0xd1, 0xa6,
    0x9b, 0xb4, 0x4b, 0xcf,
];

/// A library in an APK: which one, its ABI, file name and size.
type Library = (usize, String, String, u64);

/// How a library shows that it contains Cocos2d-x, the clearest sign first. The
/// engine can be any library of the game, under any name. Java finds the
/// functions of the first two by their names, so no game can leave them out.
const COCOS: [&[u8]; 4] = [
    b"Java_org_cocos2dx_lib_Cocos2dxRenderer_nativeRender",
    b"Java_com_cocos_lib_",
    b"Java_org_cocos2dx_lib_",
    b"7cocos2d",
];
/// The names of a library's functions are near its start.
const HEAD: u64 = 8 * 1024 * 1024;
const MOST_HEADS: u64 = 12;
/// The engine alone is larger than this.
const SMALLEST_ENGINE: u64 = 1024 * 1024;

fn head(open: Open, paths: &[PathBuf], (index, abi, name, _): &Library) -> Option<Vec<u8>> {
    let mut zip = open(&paths[*index]).ok()?;
    let entry = zip.by_name(&format!("lib/{abi}/{name}")).ok()?;
    let mut head = Vec::new();
    entry.take(HEAD).read_to_end(&mut head).ok()?;
    Some(head)
}

fn contains(bytes: &[u8], part: &[u8]) -> bool {
    bytes.windows(part.len()).any(|window| window == part)
}

/// The library with the engine in each ABI, and whether it is the known build
/// of Chrono Trigger.
fn cocos(
    open: Open,
    paths: &[PathBuf],
    mut libraries: Vec<Library>,
) -> Option<(Vec<Library>, bool)> {
    libraries.retain(|(_, abi, _, size)| abi.starts_with("arm") && *size >= SMALLEST_ENGINE);
    // The same names are in every ABI, so one of them tells enough.
    let abi = libraries.iter().map(|(_, abi, ..)| abi).min()?.clone();
    let mut own: Vec<_> = libraries.iter().filter(|l| l.1 == abi).collect();
    own.sort_by_key(|(.., name, size)| (!name.contains("cocos"), std::cmp::Reverse(*size)));
    let mut best: Option<(usize, &Library, Vec<u8>)> = None;
    for library in own.into_iter().take(MOST_HEADS as usize) {
        let Some(head) = head(open, paths, library) else {
            continue;
        };
        let sign = COCOS.iter().position(|sign| contains(&head, sign));
        if let Some(sign) = sign.filter(|sign| best.as_ref().is_none_or(|(old, ..)| sign < old)) {
            best = Some((sign, library, head));
            if sign == 0 {
                break;
            }
        }
    }
    let (_, (.., name, _), head) = best?;
    // The end of an ELF note of type 3, with its name.
    let note = [b"\x03\0\0\0GNU\0", &CHRONO_BUILD[..]].concat();
    let known = contains(&head[..head.len().min(64 * 1024)], &note);
    let name = name.clone();
    libraries.retain(|library| library.2 == name);
    Some((libraries, known))
}

/// The branch that the engine was built from, which it carries as a text. Only
/// needed for games whose manifest was cleaned.
fn unreal_version(
    open: Open,
    paths: &[PathBuf],
    (index, abi, name): &(usize, String, String),
    major: u32,
) -> Option<String> {
    let mut zip = open(&paths[*index]).ok()?;
    let mut entry = zip.by_name(&format!("lib/{abi}/{name}")).ok()?;
    let plain = format!("++UE{major}+Release-{major}.");
    let wide: Vec<u8> = plain.encode_utf16().flat_map(u16::to_le_bytes).collect();
    const OVERLAP: usize = 128;
    let mut part = vec![0; 1 << 20];
    let mut kept = 0;
    loop {
        let mut size = kept;
        while size < part.len() {
            match entry.read(&mut part[size..]).ok()? {
                0 => break,
                read => size += read,
            }
        }
        for (text, step) in [(plain.as_bytes(), 1), (&wide[..], 2)] {
            if let Some(at) = part[..size].windows(text.len()).position(|w| w == text) {
                let rest = part[at + text.len()..size].iter().step_by(step);
                let digits: String = rest
                    .take(3)
                    .map(|b| char::from(*b))
                    .take_while(char::is_ascii_digit)
                    .collect();
                if !digits.is_empty() {
                    return Some(format!("{major}.{digits}"));
                }
            }
        }
        if size < part.len() {
            return None;
        }
        kept = OVERLAP;
        part.copy_within(size - OVERLAP.., 0);
    }
}

pub fn open(path: &Path) -> Result<Zip, String> {
    archive(File::open(path).map_err(|e| format!("Cannot open APK: {e}"))?)
}

pub fn archive(source: impl Source + 'static) -> Result<Zip, String> {
    zip::ZipArchive::new(Box::new(source) as _).map_err(|e| format!("Cannot read APK: {e}"))
}

pub fn read<R: Read + Seek>(
    zip: &mut zip::ZipArchive<R>,
    name: &str,
    limit: u64,
) -> Result<Vec<u8>, String> {
    let entry = zip
        .by_name(name)
        .map_err(|e| format!("Cannot read {name}: {e}"))?;
    let mut bytes = Vec::new();
    entry
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Cannot read {name}: {e}"))?;
    if bytes.is_empty() || bytes.len() as u64 > limit {
        return Err(format!("{name} is empty or too large."));
    }
    Ok(bytes)
}

/// The engine's major version from a Godot pack header.
fn pack_major(zip: &mut Zip, name: &str) -> Option<u32> {
    let mut header = [0; 12];
    zip.by_name(name).ok()?.read_exact(&mut header).ok()?;
    (header[..4] == *b"GDPC").then(|| u32::from_le_bytes(header[8..].try_into().unwrap()))
}

/// Inspect every APK of one app. Any marker blocks the whole app.
pub fn inspect(paths: &[PathBuf]) -> Result<Report, String> {
    inspect_with(paths, &open)
}

/// The same for APKs that are somewhere else.
pub fn inspect_with(paths: &[PathBuf], open: Open) -> Result<Report, String> {
    let (mut registry, mut mz, mut renpy) = (None, false, false);
    let (mut godot, mut major, mut project) = (false, None, None);
    let (mut unity, mut data, mut il2cpp, mut mono) = (false, false, false, false);
    let mut starters = Vec::new();
    let mut unreal = Unreal::default();
    // Reading all libraries takes a while, so only with a reason to.
    let (mut libraries, mut maybe_cocos): (Vec<Library>, _) = (Vec::new(), false);
    for (index, path) in paths.iter().enumerate() {
        let mut zip = open(path)?;
        let mut packs = Vec::new();
        for entry in zip.file_names() {
            let name = entry.to_ascii_lowercase().replace('\\', "/");
            if name.split('/').any(crate::detector::marker) || restricted(&name) {
                return Err(BLOCKED.into());
            }
            if name.ends_with("/libpairipcore.so") {
                return Err(PROTECTED.into());
            }
            if let Some(asset) = name.strip_prefix("assets/") {
                if asset == "js/plugins.js" || asset.ends_with("/js/plugins.js") {
                    // The shortest path is the game, others can be examples.
                    if registry
                        .as_ref()
                        .is_none_or(|(_, old): &(usize, String)| old.len() > entry.len())
                    {
                        registry = Some((index, entry.to_owned()));
                    }
                }
                mz |= asset.ends_with("js/rmmz_core.js");
                renpy |= asset.starts_with("x-renpy/x-common/")
                    || asset.starts_with("renpy/common/")
                    || ["game/", "x-game/"].iter().any(|prefix| {
                        asset.strip_prefix(prefix).is_some_and(|p| {
                            [".rpy", ".rpyc", ".rpa"].iter().any(|end| p.ends_with(end))
                        })
                    });
                if asset == "project.binary" {
                    godot = true;
                    project = Some((index, entry.to_owned()));
                } else if !asset.contains('/')
                    && (asset.ends_with(".pck") || asset.ends_with(".sparsepck"))
                {
                    packs.push(entry.to_owned());
                } else if asset.starts_with(".godot/") {
                    major = Some(4);
                } else if asset.starts_with(".import/") {
                    major = Some(3);
                }
                data |= asset.starts_with("bin/data/");
                // Without them it can still be another engine with such files.
                match asset {
                    "uecommandline.txt" | "ue4commandline.txt" => unreal.sign("command line"),
                    "main.obb.png" => unreal.sign("packed data"),
                    _ => (),
                }
                for end in ["pak", "utoc", "ucas"] {
                    if asset.strip_suffix(end).is_some_and(|p| p.ends_with('.'))
                        && !unreal.containers.contains(&end)
                    {
                        unreal.containers.push(end);
                    }
                }
                maybe_cocos |= [".plist", ".ccz", ".csb", ".fnt", ".jsc", ".luac"]
                    .iter()
                    .any(|end| asset.ends_with(end));
            }
            if let Some((abi, library)) = name.strip_prefix("lib/").and_then(|p| p.split_once('/'))
            {
                if let Some(starter) = STARTERS.into_iter().find(|name| *name == library) {
                    starters.push((index, abi.to_owned(), starter.to_owned()));
                }
                if let Some(engine) = UNREAL.iter().find(|n| n.eq_ignore_ascii_case(library)) {
                    unreal.major = Some(if *engine == UNREAL[0] { 5 } else { 4 });
                    unreal.sign("engine library");
                    if !unreal.abis.iter().any(|known| known == abi) {
                        unreal.abis.push(abi.to_owned());
                    }
                    if abi.starts_with("arm") {
                        starters.push((index, abi.to_owned(), (*engine).to_owned()));
                    }
                }
                unreal.patched |= library == "libuniversalcheats_unreal.so";
                maybe_cocos |= library.contains("cocos") || library.contains("game");
                unity |= library == "libunity.so";
                il2cpp |= library == "libil2cpp.so";
                mono |= library.starts_with("libmono") && library.ends_with(".so");
            }
        }
        for pack in packs {
            if let Some(version) = pack_major(&mut zip, &pack) {
                godot = true;
                major = Some(version);
            }
        }
        // Binary XML string pools may use UTF-8 or UTF-16LE.
        let mut bytes = read(&mut zip, "AndroidManifest.xml", 4 * 1024 * 1024)?;
        if let Ok(facts) = axml::facts(&bytes) {
            unreal.debuggable |= facts.debuggable;
            for (name, value) in facts.notes {
                if let Some(name) = name
                    .strip_prefix("com.epicgames.")
                    .and_then(|name| name.split_once(".GameActivity."))
                    .map(|(_, name)| name)
                {
                    match name {
                        "EngineVersion" => unreal.version = value,
                        "BuildConfiguration" => unreal.configuration = value,
                        _ => (),
                    }
                    unreal.sign("manifest");
                }
            }
        }
        bytes.retain(|b| *b != 0);
        bytes.make_ascii_lowercase();
        let manifest = String::from_utf8_lossy(&bytes);
        if restricted(&manifest) {
            return Err(BLOCKED.into());
        }
        maybe_cocos |= manifest.contains("cocos") || manifest.contains("android.app.lib_name");
        for i in 0..zip.len() {
            let Ok(entry) = zip.by_index_raw(i) else {
                continue;
            };
            let path = entry.name().strip_prefix("lib/");
            if let Some((abi, library)) = path.and_then(|p| p.split_once('/')) {
                libraries.push((index, abi.to_owned(), library.to_owned(), entry.size()));
            }
        }
    }
    if godot
        && major.is_none()
        && let Some((index, name)) = &project
    {
        // Only Godot 4 projects list the features they use.
        let settings = read(&mut open(&paths[*index])?, name, 16 * 1024 * 1024)?;
        let features = b"config/features";
        let four = settings.windows(features.len()).any(|w| w == features);
        major = Some(if four { 4 } else { 3 });
    }
    let none = registry.is_none() && !renpy && !godot && !(unity && data);
    // Its library is the one sign that no game can do without.
    if none && let Some(major) = unreal.major {
        unreal.abis.sort();
        starters.retain(|(.., name)| UNREAL.contains(&&**name));
        if unreal.version.is_empty() {
            unreal.version = starters
                .first()
                .and_then(|library| unreal_version(open, paths, library, major))
                .unwrap_or_default();
        } else {
            let first = unreal.version.split('.').next();
            unreal.major = first.and_then(|n| n.parse().ok()).or(unreal.major);
        }
        return Ok(Report {
            kind: if starters.is_empty() {
                Kind::Detected(EngineKind::Unreal)
            } else {
                Kind::Supported(EngineKind::Unreal)
            },
            unreal: Some(unreal),
            registry,
            starters,
        });
    }
    if none
        && maybe_cocos
        && let Some((found, known)) = cocos(open, paths, libraries)
    {
        let starters = found.into_iter().map(|(i, abi, name, _)| (i, abi, name));
        return Ok(Report {
            kind: Kind::Supported(if known {
                EngineKind::ChronoTrigger
            } else {
                EngineKind::Cocos
            }),
            unreal: None,
            registry,
            starters: starters.collect(),
        });
    }
    let kind = match (registry.is_some(), renpy, godot, unity && data) {
        _ if unreal.major.is_some() => Kind::Mixed,
        (true, false, false, false) => Kind::Supported(EngineKind::RpgMaker(if mz {
            Engine::MZ
        } else {
            Engine::MV
        })),
        (false, true, false, false) => Kind::Supported(EngineKind::RenPy),
        (false, false, true, false) => {
            let engine = EngineKind::Godot {
                major: major.unwrap_or(0),
                csharp: false,
            };
            match major {
                Some(3 | 4) => Kind::Supported(engine),
                _ => Kind::Detected(engine),
            }
        }
        (false, false, false, true) => {
            // Only the first one of each version of the game.
            let main: Vec<_> = starters
                .iter()
                .filter(|(.., name)| *name == STARTERS[0])
                .map(|(_, abi, _)| abi.clone())
                .collect();
            starters.retain(|(_, abi, name)| *name == STARTERS[0] || !main.contains(abi));
            let backend = match (il2cpp, mono) {
                (true, false) => UnityBackend::Il2Cpp,
                (false, true) => UnityBackend::Mono,
                _ => UnityBackend::Unknown,
            };
            let engine = EngineKind::Unity(backend);
            if starters.is_empty() || backend == UnityBackend::Unknown {
                Kind::Detected(engine)
            } else {
                Kind::Supported(engine)
            }
        }
        (false, false, false, false) => Kind::Unknown,
        _ => Kind::Mixed,
    };
    Ok(Report {
        kind,
        unreal: None,
        registry,
        starters,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::android_native::patch::tests::apk;

    fn check(entries: &[&str], manifest: &[u8]) -> Result<Kind, String> {
        let dir = tempfile::tempdir().unwrap();
        // Libraries and assets of Play Store games can be in separate APKs.
        let paths: Vec<_> = entries
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let path = dir.path().join(format!("{i}.apk"));
                let data: &[u8] = if name.ends_with("pck") {
                    b"GDPC\x03\0\0\0\x04\0\0\0"
                } else {
                    b"config/features"
                };
                apk(&path, &[(name, data), ("AndroidManifest.xml", manifest)]);
                path
            })
            .collect();
        let before: Vec<_> = paths.iter().map(|p| std::fs::read(p).unwrap()).collect();
        let result = inspect(&paths).map(|r| r.kind);
        let after: Vec<_> = paths.iter().map(|p| std::fs::read(p).unwrap()).collect();
        assert_eq!(before, after);
        result
    }

    #[test]
    fn engines_are_found_across_split_apks() {
        let godot = |major| {
            Kind::Supported(EngineKind::Godot {
                major,
                csharp: false,
            })
        };
        let maker = |engine| Kind::Supported(EngineKind::RpgMaker(engine));
        let renpy = Kind::Supported(EngineKind::RenPy);
        for (entries, kind) in [
            (&["assets/www/js/plugins.js"][..], maker(Engine::MV)),
            (&["assets/public/js/plugins.js"], maker(Engine::MV)),
            (
                &["assets/js/plugins.js", "assets/js/rmmz_core.js"],
                maker(Engine::MZ),
            ),
            (&["assets/x-game/x-script.rpyc"], renpy),
            (&["assets/x-game/x-archive.rpa"], renpy),
            (&["assets/x-renpy/x-common/x-00start.rpyc"], renpy),
            (
                &["assets/project.binary", "assets/.import/a.stex"],
                godot(3),
            ),
            (&["assets/project.binary", "assets/.godot/a.cfg"], godot(4)),
            (&["assets/project.binary"], godot(4)),
            (&["assets/assets.sparsepck"], godot(4)),
            (
                &["assets/project.binary", "assets/js/plugins.js"],
                Kind::Mixed,
            ),
            (&["lib/arm64-v8a/libunity.so"], Kind::Unknown),
        ] {
            assert_eq!(check(entries, b"fixture").unwrap(), kind, "{entries:?}");
        }
        for (library, backend) in [
            ("lib/arm64-v8a/libil2cpp.so", UnityBackend::Il2Cpp),
            ("lib/arm64-v8a/libmonobdwgc-2.0.so", UnityBackend::Mono),
        ] {
            let entries = [
                "lib/arm64-v8a/libunity.so",
                "assets/bin/Data/globalgamemanagers",
                library,
            ];
            let engine = EngineKind::Unity(backend);
            assert_eq!(check(&entries, b"fixture").unwrap(), Kind::Detected(engine));
            // The bridge starts through this library.
            let entries = [&entries[..], &["lib/arm64-v8a/libmain.so"]].concat();
            assert_eq!(
                check(&entries, b"fixture").unwrap(),
                Kind::Supported(engine)
            );
            let entries = [&entries[..3], &["lib/arm64-v8a/libgame.so"]].concat();
            assert_eq!(
                check(&entries, b"fixture").unwrap(),
                Kind::Supported(engine)
            );
        }
    }

    #[test]
    fn unreal_games_tell_their_version() {
        let dir = tempfile::tempdir().unwrap();
        let (base, split) = (dir.path().join("base.apk"), dir.path().join("split.apk"));
        let inspect = |notes: &[(&str, &str)], debuggable, files: &[(&str, &[u8])]| {
            let manifest = axml::unreal_sample(debuggable, notes);
            apk(
                &base,
                &[
                    ("AndroidManifest.xml", &manifest),
                    ("assets/UECommandLine.txt", b"x"),
                ],
            );
            let mut files = files.to_vec();
            files.push(("AndroidManifest.xml", b"x"));
            apk(&split, &files);
            inspect(&[base.clone(), split.clone()]).unwrap()
        };
        let notes = [
            ("com.epicgames.unreal.GameActivity.EngineVersion", "5.4.4"),
            (
                "com.epicgames.unreal.GameActivity.BuildConfiguration",
                "Shipping",
            ),
        ];
        let library = ("lib/arm64-v8a/libUnreal.so", &b"\x7fELF"[..]);
        let report = inspect(&notes, true, &[library, ("assets/a/pakchunk0.utoc", b"x")]);
        assert_eq!(report.kind, Kind::Supported(EngineKind::Unreal));
        assert_eq!(
            report.starters,
            [(1, "arm64-v8a".into(), "libUnreal.so".into())]
        );
        let unreal = report.unreal.unwrap();
        assert_eq!(unreal.label(), "Unreal Engine 5.4.4 · Shipping · arm64-v8a");
        assert!(unreal.debuggable && unreal.major == Some(5));
        assert_eq!(unreal.containers, ["utoc"]);
        assert_eq!(unreal.signs, ["command line", "manifest", "engine library"]);
        // A manifest without notes leaves the text in the library, even where it
        // crosses the parts in which it is read.
        for (text, step) in [("++UE4+Release-4.27", 1), ("++UE4+Release-4.27", 2)] {
            let mut bytes = vec![0; (1 << 20) - 7];
            bytes.extend(text.bytes().flat_map(|b| [b, 0].into_iter().take(step)));
            bytes.resize(3 << 20, 0);
            let report = inspect(&[], false, &[("lib/armeabi-v7a/libUE4.so", &bytes)]);
            let unreal = report.unreal.unwrap();
            assert_eq!((&*unreal.version, unreal.major), ("4.27", Some(4)));
            assert!(!unreal.debuggable && unreal.configuration.is_empty());
        }
        // Its files alone are no reason to call a game Unreal.
        let report = inspect(&notes, true, &[("assets/a.pak", b"x")]);
        assert_eq!(report.kind, Kind::Unknown);
        let report = inspect(&notes, true, &[("lib/x86_64/libUnreal.so", b"x")]);
        assert_eq!(report.kind, Kind::Detected(EngineKind::Unreal));
        let report = inspect(&notes, true, &[library, ("assets/js/plugins.js", b"x")]);
        assert_eq!(report.kind, Kind::Mixed);
    }

    #[test]
    fn cocos_games_are_found_by_their_library() {
        let dir = tempfile::tempdir().unwrap();
        let check = |files: &[(&str, &[u8])]| {
            let (base, split) = (dir.path().join("base.apk"), dir.path().join("split.apk"));
            let hint = "android.app.lib_name".encode_utf16();
            let manifest: Vec<_> = hint.flat_map(u16::to_le_bytes).collect();
            apk(&base, &[("AndroidManifest.xml", &manifest)]);
            let mut files = files.to_vec();
            files.push(("AndroidManifest.xml", b"x"));
            apk(&split, &files);
            inspect(&[base, split]).unwrap()
        };
        let library = |parts: &[&[u8]]| {
            let mut bytes = [b"\x7fELF....", &parts.concat()[..]].concat();
            bytes.resize(SMALLEST_ENGINE as usize, 0);
            bytes
        };
        let other = library(&[b"sqlite"]);
        let engine = library(&[COCOS[0]]);
        let (old, new) = ("lib/armeabi-v7a/libGame.so", "lib/arm64-v8a/libGame.so");
        // Another library uses the engine, but the first one starts it.
        let plugin = library(&[COCOS[3], b"_libcocosplugin"]);
        let report = check(&[
            ("lib/arm64-v8a/libsqlite.so", &other),
            ("lib/arm64-v8a/libcocosplugin.so", &plugin),
            (new, &engine),
            (old, &engine),
            ("lib/x86/libGame.so", &engine),
        ]);
        assert_eq!(report.kind, Kind::Supported(EngineKind::Cocos));
        let mut found: Vec<_> = report.starters.iter().map(|s| (&*s.1, &*s.2)).collect();
        found.sort();
        assert_eq!(
            found,
            [("arm64-v8a", "libGame.so"), ("armeabi-v7a", "libGame.so")]
        );
        for sign in &COCOS[1..] {
            let engine = library(&[sign]);
            let kind = check(&[(new, &engine)]).kind;
            assert_eq!(kind, Kind::Supported(EngineKind::Cocos));
        }
        assert_eq!(check(&[(new, &other)]).kind, Kind::Unknown);
        // The names of known values belong to one build only.
        let note = |build: &[u8]| library(&[b"\x03\0\0\0GNU\0", build, COCOS[0]]);
        for (build, engine) in [
            (CHRONO_BUILD, EngineKind::ChronoTrigger),
            ([7; 20], EngineKind::Cocos),
        ] {
            let report = check(&[("lib/arm64-v8a/libchrono.so", &note(&build))]);
            assert_eq!(report.kind, Kind::Supported(engine));
        }
        let id: String = CHRONO_BUILD.iter().map(|b| format!("{b:02x}")).collect();
        let bridge = include_str!("../../android/cocos_bridge_native/chrono_trigger.cpp");
        assert!(bridge.contains(&id));
    }

    #[test]
    fn markers_override_engine_hints() {
        for marker in [
            "libanogs.so",
            "libtersafe.so",
            "libEasyAntiCheat.so",
            "PhotonRealtime.dll",
            "BattlEye",
            "libgmesdk.so",
            "libEOSSDK.so",
        ] {
            let library = format!("lib/arm64-v8a/{marker}");
            for entries in [
                ["assets/project.binary", &library],
                [&library, "assets/project.binary"],
                ["lib/arm64-v8a/libUnreal.so", &library],
            ] {
                assert_eq!(check(&entries, b"fixture").unwrap_err(), BLOCKED);
            }
        }
        let manifest: Vec<_> = "com.epicgames.ue4 PhotonRealtime"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(check(&["assets/a"], &manifest).unwrap_err(), BLOCKED);
        assert!(check(&["assets/a"], b"").is_err());
    }
}
