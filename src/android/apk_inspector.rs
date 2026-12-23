//! Read-only engine detection for APK files, including split installs.
use crate::detector::{Engine, EngineKind, UnityBackend};
use std::{
    fs::File,
    io::{Read, Seek},
    path::PathBuf,
};

pub type Zip = zip::ZipArchive<File>;

pub const BLOCKED: &str = "Blocked: anti-cheat or multiplayer marker found.";
pub const PROTECTED: &str =
    "Protected by Google Play. A copy with another signature would not start.";

fn restricted(text: &str) -> bool {
    [
        "libanogs.so",
        "libtersafe.so",
        "com.epicgames.ue4",
        "com/epicgames/ue4",
        "photonunitynetworking",
        "photonrealtime",
        "photon.pun",
        "libphoton",
        "multiplayer",
        "unity.netcode",
        "playfabmultiplayer",
        "libagora-rtc",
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

#[derive(Debug)]
pub struct Report {
    pub kind: Kind,
    /// Which APK holds the RPG Maker plugin list, and its name inside.
    pub registry: Option<(usize, String)>,
    /// The library that starts a Unity game: its APK, ABI and file name.
    pub starters: Vec<(usize, String, &'static str)>,
}

/// Unity loads the first one before anything else. Games with the newer
/// `GameActivity` can come without it and start with the second one.
const STARTERS: [&str; 2] = ["libmain.so", "libgame.so"];

pub fn open(path: &std::path::Path) -> Result<Zip, String> {
    let file = File::open(path).map_err(|e| format!("Cannot open APK: {e}"))?;
    zip::ZipArchive::new(file).map_err(|e| format!("Cannot read APK: {e}"))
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
    let (mut registry, mut mz, mut renpy) = (None, false, false);
    let (mut godot, mut major, mut project) = (false, None, None);
    let (mut unity, mut data, mut il2cpp, mut mono) = (false, false, false, false);
    let mut starters = Vec::new();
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
            }
            if let Some((abi, library)) = name.strip_prefix("lib/").and_then(|p| p.split_once('/'))
            {
                if let Some(starter) = STARTERS.into_iter().find(|name| *name == library) {
                    starters.push((index, abi.to_owned(), starter));
                }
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
        bytes.retain(|b| *b != 0);
        bytes.make_ascii_lowercase();
        if restricted(&String::from_utf8_lossy(&bytes)) {
            return Err(BLOCKED.into());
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
    let kind = match (registry.is_some(), renpy, godot, unity && data) {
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
    fn markers_override_engine_hints() {
        for marker in [
            "libanogs.so",
            "libtersafe.so",
            "libEasyAntiCheat.so",
            "PhotonRealtime.dll",
            "BattlEye",
        ] {
            let library = format!("lib/arm64-v8a/{marker}");
            for entries in [
                ["assets/project.binary", &library],
                [&library, "assets/project.binary"],
            ] {
                assert_eq!(check(&entries, b"fixture").unwrap_err(), BLOCKED);
            }
        }
        let manifest: Vec<_> = "com.epicgames.ue4"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(check(&["assets/a"], &manifest).unwrap_err(), BLOCKED);
        assert!(check(&["assets/a"], b"").is_err());
    }
}
