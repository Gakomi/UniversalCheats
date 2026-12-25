//! Bridges built into patched copies of native Android games.
//!
//! An installed app cannot be changed, so its session token is fixed when the
//! copy is made, and the bridge keeps looking for the trainer.
use super::{godot, mv_mz, renpy, rgss, session};
use crate::{
    android_native::{axml, inspector},
    config::SharedSettings,
    detector::EngineKind,
    state::SharedState,
};
use std::{io, path::PathBuf};

type Files = Vec<(String, Vec<u8>)>;
type Result<T> = std::result::Result<T, String>;

const MANIFEST: &str = "AndroidManifest.xml";
const RENPY: &str = "x-00_universal_cheats_bridge.rpyc";
const LIMIT: u64 = 16 * 1024 * 1024;
/// The game's own starter library, after ours has taken its place.
const STARTER: &str = "libuniversalcheats_main.so";
/// The session token is written over this text in the library.
const PLACEHOLDER: &[u8] = b"/@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@";
/// ABI, bridge and starter. Unity games with Mono are always 32-bit.
const UNITY: [Native; 2] = [
    (
        "arm64-v8a",
        include_bytes!(concat!(env!("OUT_DIR"), "/unity-arm64-v8a.so")),
        include_bytes!(concat!(env!("OUT_DIR"), "/unity-main-arm64-v8a.so")),
    ),
    (
        "armeabi-v7a",
        include_bytes!(concat!(env!("OUT_DIR"), "/unity-armeabi-v7a.so")),
        include_bytes!(concat!(env!("OUT_DIR"), "/unity-main-armeabi-v7a.so")),
    ),
];
const COCOS: [Native; 2] = [
    (
        "arm64-v8a",
        include_bytes!(concat!(env!("OUT_DIR"), "/cocos-arm64-v8a.so")),
        include_bytes!(concat!(env!("OUT_DIR"), "/cocos-main-arm64-v8a.so")),
    ),
    (
        "armeabi-v7a",
        include_bytes!(concat!(env!("OUT_DIR"), "/cocos-armeabi-v7a.so")),
        include_bytes!(concat!(env!("OUT_DIR"), "/cocos-main-armeabi-v7a.so")),
    ),
];
const UNREAL: [Native; 2] = [
    (
        "arm64-v8a",
        include_bytes!(concat!(env!("OUT_DIR"), "/unreal-arm64-v8a.so")),
        include_bytes!(concat!(env!("OUT_DIR"), "/unreal-main-arm64-v8a.so")),
    ),
    (
        "armeabi-v7a",
        include_bytes!(concat!(env!("OUT_DIR"), "/unreal-armeabi-v7a.so")),
        include_bytes!(concat!(env!("OUT_DIR"), "/unreal-main-armeabi-v7a.so")),
    ),
];
/// Cocos2d-x games are one library, which contains V8 if they use JavaScript.
/// Those of Unreal games are larger, above all in test versions.
const LARGEST_LIBRARY: u64 = 768 * 1024 * 1024;
type Native = (&'static str, &'static [u8], &'static [u8]);
/// Android 17 asks apps that target it for the second one.
const PERMISSIONS: [&str; 2] = [
    "android.permission.INTERNET",
    "android.permission.USE_LOOPBACK_INTERFACE",
];

pub struct Changes {
    pub package: String,
    /// New and replaced files for each APK, in the order given.
    pub files: Vec<Files>,
}

/// Everything a patched copy needs. Refuses blocked and unsupported games.
pub fn changes(paths: &[PathBuf], token: &str) -> Result<Changes> {
    let report = inspector::inspect(paths)?;
    let inspector::Kind::Supported(engine) = report.kind else {
        return Err(format!(
            "{} games cannot be patched on Android.",
            report.kind.label()
        ));
    };
    // Left by another device or an earlier installation of the trainer.
    for path in paths {
        let zip = inspector::open(path)?;
        if zip.file_names().any(|name| {
            [mv_mz::PLUGIN_FILE, RENPY, godot::SCRIPT, STARTER]
                .iter()
                .any(|own| name.ends_with(own))
        }) {
            return Err(
                "This copy was already patched elsewhere. Install the original game first.".into(),
            );
        }
    }
    let mut files: Vec<Files> = paths.iter().map(|_| Vec::new()).collect();
    let mut base = None;
    for (i, path) in paths.iter().enumerate() {
        let manifest = inspector::read(&mut inspector::open(path)?, MANIFEST, LIMIT)?;
        let (package, split) = axml::package(&manifest)?;
        if !split {
            if base.is_some() {
                return Err("Expected one base APK.".into());
            }
            let cleartext = matches!(engine, EngineKind::RpgMaker(_));
            files[i].push((
                MANIFEST.into(),
                axml::edit(&manifest, &PERMISSIONS, cleartext)?,
            ));
            base = Some((i, package));
        }
    }
    let (base, package) =
        base.ok_or("This is only one part of a split app. Choose the installed app instead.")?;
    let mut zip = inspector::open(&paths[base])?;
    match engine {
        EngineKind::RpgMaker(_) => {
            let (i, registry) = report.registry.ok_or("Missing plugins.js.")?;
            let mut zip = inspector::open(&paths[i])?;
            files[i].extend(maker(&registry, token, |name| {
                inspector::read(&mut zip, name, LIMIT)
            })?);
        }
        EngineKind::RenPy => {
            let compiled = zip.file_names().find(|name| {
                name.starts_with("assets/x-")
                    && (name.ends_with(".rpyc") || name.ends_with(".rpymc"))
            });
            if let Some(name) = compiled.map(str::to_owned) {
                let script = inspector::read(&mut zip, &name, LIMIT)?;
                if !unlocked(&script) {
                    return Err("The scripts of this Ren'Py game are locked.".into());
                }
            }
            files[base].push((
                format!("assets/x-game/{RENPY}"),
                compile(&renpy::script(token, true)),
            ));
        }
        EngineKind::Godot { major, .. } => {
            let config = format!("assets/{}", godot::OVERRIDE);
            let exists = zip.index_for_name(&config).is_some();
            let original = if exists {
                String::from_utf8(inspector::read(&mut zip, &config, LIMIT)?)
                    .map_err(|_| "Unsupported override.cfg in the APK.")?
            } else {
                String::new()
            };
            files[base].extend([
                (
                    format!("assets/{}", godot::SCRIPT),
                    godot::script(major, token, true).into(),
                ),
                (
                    config,
                    godot::autoload(&original, &format!("res://{}", godot::SCRIPT)).into(),
                ),
            ]);
        }
        EngineKind::Unity(_)
        | EngineKind::Cocos
        | EngineKind::ChronoTrigger
        | EngineKind::Unreal => {
            let (library, builds, limit) = match engine {
                EngineKind::Unity(_) => ("libuniversalcheats_unity.so", UNITY, LIMIT),
                EngineKind::Unreal => ("libuniversalcheats_unreal.so", UNREAL, LARGEST_LIBRARY),
                _ => ("libuniversalcheats_cocos.so", COCOS, LARGEST_LIBRARY),
            };
            for (i, abi, starts) in &report.starters {
                // The name of the oldest type. Every device can do more by now.
                let build = if abi == "armeabi" { "armeabi-v7a" } else { abi };
                let Some((_, bridge, starter)) = builds.iter().find(|(name, ..)| *name == build)
                else {
                    // For devices that the trainer does not run on.
                    continue;
                };
                let mut zip = inspector::open(&paths[*i])?;
                let original = inspector::read(&mut zip, &format!("lib/{abi}/{starts}"), limit)?;
                let bridge = (library, *bridge);
                files[*i].extend(insert(abi, bridge, (starts, starter), original, token)?);
            }
            if files.iter().flatten().all(|(name, _)| name == MANIFEST) {
                return Err("This game has no version for ARM devices.".into());
            }
        }
        _ => return Err("This engine cannot be patched on Android.".into()),
    }
    Ok(Changes { package, files })
}

/// Puts the bridge beside the game's libraries. A small library takes the name
/// of the one that starts the game, and loads the original one and the bridge.
fn insert(
    abi: &str,
    (library, bridge): (&str, &[u8]),
    (starts, starter): (&str, &[u8]),
    original: Vec<u8>,
    token: &str,
) -> Result<Files> {
    let at = bridge
        .windows(PLACEHOLDER.len())
        .position(|window| window == PLACEHOLDER)
        .filter(|_| !starter.is_empty())
        .ok_or("This build does not contain the bridge for this engine.")?;
    if token.len() != PLACEHOLDER.len() {
        return Err("Unexpected session token.".into());
    }
    let mut bridge = bridge.to_vec();
    bridge[at..at + token.len()].copy_from_slice(token.as_bytes());
    let name = |library: &str| format!("lib/{abi}/{library}");
    Ok(vec![
        (name(library), bridge),
        (name(STARTER), original),
        (name(starts), starter.to_vec()),
    ])
}

fn maker(
    registry: &str,
    token: &str,
    mut read: impl FnMut(&str) -> Result<Vec<u8>>,
) -> Result<Files> {
    let folder = registry
        .strip_suffix("js/plugins.js")
        .ok_or("Unexpected plugins.js path.")?;
    let patched = mv_mz::patch(&read(registry)?, false)
        .map_err(|e| format!("This game's plugins.js cannot be patched: {e}"))?;
    let url = format!("ws://127.0.0.1:{}{token}", rgss::PORT);
    let mut files = vec![
        (registry.to_owned(), patched),
        (
            format!("{folder}js/plugins/{}", mv_mz::PLUGIN_FILE),
            mv_mz::permanent(&url).into(),
        ),
    ];
    let page = format!("{folder}index.html");
    if let Ok(html) = read(&page)
        && let Ok(html) = String::from_utf8(html)
        && let Some(html) = allow_socket(&html)
    {
        files.push((page, html.into()));
    }
    Ok(files)
}

/// Let a page with a content security policy reach the trainer.
fn allow_socket(html: &str) -> Option<String> {
    let source = format!("ws://127.0.0.1:{}", rgss::PORT);
    let lower = html.to_ascii_lowercase();
    let policy = lower.find("content-security-policy")?;
    let start = lower[..policy].rfind('<')?;
    let end = policy + lower[policy..].find('>')?;
    let mut out = html.to_owned();
    if let Some(at) = lower[start..end].find("connect-src") {
        out.insert_str(start + at + "connect-src".len(), &format!(" {source}"));
        return Some(out);
    }
    // Without its own rule, connections follow the default one.
    let at = start + lower[start..end].find("default-src")?;
    let rule = &html[at + "default-src".len()..end];
    let quote = if html[start..at].rfind('"') > html[start..at].rfind('\'') {
        '"'
    } else {
        '\''
    };
    let rule = &rule[..rule.find([';', quote]).unwrap_or(rule.len())];
    out.insert_str(at, &format!("connect-src{} {source}; ", rule.trim_end()));
    Some(out)
}

/// The first script slot, which names the key all scripts must share.
fn unlocked(script: &[u8]) -> bool {
    let data = match script.strip_prefix(b"RENPY RPC2") {
        Some(rest) => {
            let int = |at: usize| {
                rest.get(at..at + 4)
                    .map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize)
            };
            let (Some(start), Some(len)) = (int(4), int(8)) else {
                return false;
            };
            script.get(start..start.saturating_add(len))
        }
        None => Some(script),
    };
    let mut head = Vec::new();
    let Some(data) = data else { return false };
    let decoder = flate2::read::ZlibDecoder::new(data);
    let _ = io::Read::read_to_end(&mut io::Read::take(decoder, 64 << 20), &mut head);
    head.windows(8).any(|w| w == b"unlocked")
}

/// Ren'Py ignores source files inside an APK, and only the game's own version
/// could compile one. This writes the few objects an `init python` block needs
/// as a pickle, with the state format every version since 6.99 accepts.
fn compile(source: &str) -> Vec<u8> {
    const FILE: &str = "game/00_universal_cheats_bridge.rpy";
    const VERSION: i32 = 5_003_000;
    let code = source
        .strip_prefix("init 999 python:\n")
        .expect("bridge template");
    let code: String = code
        .lines()
        .map(|line| line.strip_prefix("    ").unwrap_or(line).to_owned() + "\n")
        .collect();
    let text = |value: &str| {
        let mut out = b"X".to_vec();
        out.extend((value.len() as u32).to_le_bytes());
        out.extend(value.as_bytes());
        out
    };
    let int = |value: i32| [&b"J"[..], &value.to_le_bytes()].concat();
    let class = |name: &str| [b"crenpy.ast\n", name.as_bytes(), b"\n)\x81"].concat();
    let node = |name: &str, serial: i32, fields: &[(&str, Vec<u8>)]| {
        let id = [text(FILE), int(1_000_000_000), int(serial), vec![0x87]].concat();
        let common = [
            ("filename", text(FILE)),
            ("linenumber", int(1)),
            ("name", id),
            ("next", b"N".to_vec()),
        ];
        let mut out = class(name);
        out.extend(b"N}(");
        for (key, value) in common.iter().chain(fields) {
            out.extend(text(key));
            out.extend(value);
        }
        out.extend(b"u\x86b");
        out
    };
    let code = [
        class("PyCode"),
        b"(".to_vec(),
        int(1),
        text(&code),
        text(FILE),
        int(1),
        vec![0x86],
        text("exec"),
        b"tb".to_vec(),
    ]
    .concat();
    let python = node(
        "Python",
        1,
        &[
            ("hide", vec![0x89]),
            ("code", code),
            ("store", text("store")),
        ],
    );
    let init = node(
        "Init",
        2,
        &[
            ("block", [b"]", &python[..], b"a"].concat()),
            ("priority", int(999)),
        ],
    );
    let pickle = [
        &[0x80, 2][..],
        b"}(",
        &text("version"),
        &int(VERSION),
        &text("key"),
        &text("unlocked"),
        b"u]",
        &init,
        b"a\x86.",
    ]
    .concat();
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    io::Write::write_all(&mut encoder, &pickle).expect("in memory");
    let data = encoder.finish().expect("in memory");
    let mut out = b"RENPY RPC2".to_vec();
    let start = out.len() as u32 + 24;
    for value in [1, start, data.len() as u32, 0, 0, 0] {
        out.extend(value.to_le_bytes());
    }
    out.extend(data);
    // The checksum of the source, which nothing compares here.
    out.extend([0; 16]);
    out
}

/// Wait for a patched game. It connects by itself once it runs.
#[cfg(any(target_os = "android", all(test, target_os = "linux")))]
pub fn connect(
    engine: EngineKind,
    token: &str,
    state: SharedState,
    settings: SharedSettings,
) -> io::Result<session::Session> {
    let mode = match engine {
        EngineKind::RpgMaker(_) => session::Mode::Plugins,
        // The same line protocol, without ending at the first disconnect.
        EngineKind::RenPy
        | EngineKind::Godot { .. }
        | EngineKind::Unity(_)
        | EngineKind::ChronoTrigger => session::Mode::Godot,
        EngineKind::Cocos => session::Mode::App,
        EngineKind::Unreal => session::Mode::UnrealApp,
        _ => return Err(io::Error::other("No Android bridge for this engine.")),
    };
    session::listen(mode, token, state, settings)
}

#[cfg(not(target_os = "android"))]
pub const PORT: u16 = rgss::PORT;

/// The same for an Unreal game on another device. What brings it here can tell
/// the user how far it is.
#[cfg(not(target_os = "android"))]
pub fn connect_from_afar(
    token: &str,
    state: SharedState,
    settings: SharedSettings,
) -> io::Result<(session::Session, session::Reporter)> {
    session::listen_with_reporter(session::Mode::UnrealApp, token, state, settings)
}

pub fn token() -> Result<String> {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("/{hex}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        android_native::patch::tests::apk,
        detector::{Engine, EngineKind},
    };

    fn run(files: &[(&str, &[u8])]) -> Result<(EngineKind, Files)> {
        run_with("/token", files)
    }

    fn run_with(token: &str, files: &[(&str, &[u8])]) -> Result<(EngineKind, Files)> {
        let dir = tempfile::tempdir().unwrap();
        let (base, split) = (dir.path().join("base.apk"), dir.path().join("split.apk"));
        let manifest = axml::sample(true, "com.example.game", false);
        let mut files = files.to_vec();
        files.push((MANIFEST, &manifest));
        apk(&base, &files);
        let manifest = axml::sample(false, "com.example.game", true);
        apk(&split, &[(MANIFEST, &manifest)]);
        assert!(changes(std::slice::from_ref(&split), "/t").is_err());
        let paths = [split, base];
        let mut out = changes(&paths, token)?;
        assert_eq!(out.package, "com.example.game");
        assert!(out.files[0].is_empty());
        let inspector::Kind::Supported(engine) = inspector::inspect(&paths)?.kind else {
            panic!("engine");
        };
        Ok((engine, out.files.pop().unwrap()))
    }

    fn text<'a>(files: &'a Files, name: &str) -> &'a str {
        let file = files.iter().find(|(n, _)| n == name);
        std::str::from_utf8(&file.unwrap_or_else(|| panic!("{name}")).1).unwrap()
    }

    #[test]
    fn rpg_maker_plugin_and_policy() {
        let page = br#"<meta http-equiv="Content-Security-Policy" content="default-src 'self' data:; style-src 'self'">"#;
        let (engine, files) = run(&[
            ("assets/www/js/plugins.js", b"var $plugins = [];"),
            ("assets/www/js/rmmz_core.js", b"core"),
            ("assets/www/index.html", page),
        ])
        .unwrap();
        assert_eq!(engine, EngineKind::RpgMaker(Engine::MZ));
        assert!(text(&files, "assets/www/js/plugins.js").contains("\"RpgmCheatsBridge\""));
        let plugin = text(&files, "assets/www/js/plugins/RpgmCheatsBridge.js");
        assert!(plugin.contains("\"ws://127.0.0.1:18492/token\""));
        assert!(text(&files, "assets/www/index.html").contains(
            "content=\"connect-src 'self' data: ws://127.0.0.1:18492; default-src 'self' data:;"
        ));
        let own = "<META HTTP-EQUIV='Content-Security-Policy' CONTENT='connect-src none'>";
        assert!(
            allow_socket(own)
                .unwrap()
                .contains("connect-src ws://127.0.0.1:18492 none")
        );
        assert!(allow_socket("<html>").is_none());
        // Encrypted or bundled lists are left alone.
        assert!(run(&[("assets/www/js/plugins.js", b"\x01\x02")]).is_err());
    }

    #[test]
    fn godot_autoload_keeps_existing_overrides() {
        for (folder, major) in [("assets/.import/a", 3), ("assets/.godot/a", 4)] {
            let (engine, files) = run(&[
                ("assets/project.binary", b"ECFG"),
                (folder, b"x"),
                ("assets/override.cfg", b"[display]\nwidth=1"),
            ])
            .unwrap();
            assert_eq!(
                engine,
                EngineKind::Godot {
                    major,
                    csharp: false
                }
            );
            let config = text(&files, "assets/override.cfg");
            assert!(config.starts_with("[display]\nwidth=1\n[autoload]\n"));
            assert!(config.contains("=\"res://universal_cheats_bridge.gd\""));
            let script = text(&files, "assets/universal_cheats_bridge.gd");
            assert!(script.contains("\"/token\"") && !script.contains('@'));
        }
    }

    #[test]
    fn renpy_script_is_compiled_and_locked_games_refused() {
        let script = compile(&renpy::script("/token", true));
        assert!(unlocked(&script));
        let name = "assets/x-game/x-script.rpyc";
        let (_, files) = run(&[(name, &script)]).unwrap();
        assert_eq!(files.len(), 2);
        assert!(run(&[(name, b"RENPY RPC2 something else")]).is_err());
    }

    #[test]
    fn unity_starts_through_the_bridge() {
        let token = token().unwrap();
        let bridge = [b"code\0", PLACEHOLDER, b"\0more"].concat();
        let original = b"original".to_vec();
        let files = insert(
            "arm64-v8a",
            ("libbridge.so", &bridge),
            ("libmain.so", b"starter"),
            original,
            &token,
        )
        .unwrap();
        let bridge = format!("code\0{token}\0more");
        for (name, data) in [
            ("libbridge.so", bridge.as_str()),
            ("libuniversalcheats_main.so", "original"),
            ("libmain.so", "starter"),
        ] {
            assert_eq!(text(&files, &format!("lib/arm64-v8a/{name}")), data);
        }
        let empty = insert(
            "arm64-v8a",
            ("libbridge.so", b""),
            ("libmain.so", b""),
            Vec::new(),
            &token,
        );
        assert!(empty.unwrap_err().contains("does not contain"));
        let game = |abi: &str| {
            let library = |name: &str| format!("lib/{abi}/{name}");
            let names = ["libunity.so", "libil2cpp.so", "libmain.so"].map(library);
            let mut files = vec![("assets/bin/Data/a", &b"x"[..])];
            files.extend(names.iter().map(|name| (name.as_str(), &b"x"[..])));
            run_with(&token, &files)
        };
        assert!(game("x86").unwrap_err().contains("ARM"));
        // The libraries are only there after android/build.sh.
        if !UNITY[0].1.is_empty() {
            let (_, files) = game("arm64-v8a").unwrap();
            assert_eq!(files.len(), 4);
        }
    }

    /// The game itself, as APKs of the supported version.
    #[test]
    #[ignore = "requires CHRONO_APKS pointing to a folder with the APKs of Chrono Trigger"]
    fn chrono_trigger_starts_through_the_bridge() {
        let folder = std::env::var_os("CHRONO_APKS").unwrap();
        let files = std::fs::read_dir(folder).unwrap();
        let mut paths: Vec<_> = files.map(|f| f.unwrap().path()).collect();
        paths.retain(|path| path.extension().is_some_and(|e| e == "apk"));
        let token = token().unwrap();
        let changes = changes(&paths, &token).unwrap();
        assert_eq!(changes.package, "com.square_enix.android_googleplay.chrono");
        let mut names: Vec<_> = changes.files.iter().flatten().collect();
        names.retain(|(name, _)| name != MANIFEST);
        names.sort();
        let sizes: Vec<_> = names.iter().map(|(n, d)| (n.as_str(), d.len())).collect();
        assert_eq!(
            sizes,
            [
                ("lib/arm64-v8a/libchrono.so", COCOS[0].2.len()),
                (
                    "lib/arm64-v8a/libuniversalcheats_cocos.so",
                    COCOS[0].1.len()
                ),
                ("lib/arm64-v8a/libuniversalcheats_main.so", 12_480_824),
            ]
        );
    }

    /// Leaves an app from tests/cocos_native ready to be installed.
    #[test]
    #[ignore = "started by tests/cocos_native/run.sh"]
    fn an_app_is_patched() {
        use crate::{
            android_native::patch::tests::sign_with_openssl, bridges::generic_memory::remote,
        };
        let folder = PathBuf::from(std::env::var_os("APP_APKS").unwrap());
        for apks in [
            &["parts/split.apk", "parts/base.apk"][..],
            &["single/cocos-test.apk"],
        ] {
            let paths: Vec<_> = apks.iter().map(|name| folder.join(name)).collect();
            let changes = changes(&paths, remote::tests::TOKEN).unwrap();
            let kind = inspector::inspect(&paths).unwrap().kind;
            assert_eq!(kind, inspector::Kind::Supported(EngineKind::Cocos));
            let keys = tempfile::tempdir().unwrap();
            for ((name, path), files) in apks.iter().zip(&paths).zip(&changes.files) {
                let target = folder.join("patched").join(name);
                sign_with_openssl(keys.path(), path, &target, files);
            }
        }
    }

    #[test]
    fn detected_engines_without_a_bridge_are_refused() {
        let twice = [
            ("assets/project.binary", &b"x"[..]),
            ("assets/universal_cheats_bridge.gd", b"x"),
        ];
        assert!(run(&twice).unwrap_err().contains("already patched"));
        let error = run(&[
            ("lib/arm64-v8a/libunity.so", b"x"),
            ("assets/bin/Data/a", b"x"),
        ])
        .unwrap_err();
        assert!(error.contains("Unity"), "{error}");
        let error = run(&[
            ("assets/project.binary", b"x"),
            ("lib/arm64-v8a/libanogs.so", b"x"),
        ]);
        assert_eq!(error.unwrap_err(), inspector::BLOCKED);
    }

    /// Both Python generations read the handmade script.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires RENPY_SDK pointing to a Linux Ren'Py SDK, and a display for Ren'Py 7"]
    fn renpy_loads_the_compiled_script() {
        use std::time::{Duration, Instant};
        let _lock = crate::bridges::tests::PORT_LOCK.lock().unwrap();
        let temp = tempfile::tempdir().unwrap();
        let game = temp.path().join("game");
        std::fs::create_dir(&game).unwrap();
        let token = token().unwrap();
        std::fs::write(
            game.join("00_universal_cheats_bridge.rpyc"),
            compile(&renpy::script(&token, true)),
        )
        .unwrap();
        std::fs::write(
            game.join("script.rpy"),
            "define config.has_sound = False\ndefault money = 42\nlabel main_menu:\n    while True:\n        $ renpy.pause(0.1, hard=True)\n",
        )
        .unwrap();
        let state = SharedState::default();
        let start = || connect(EngineKind::RenPy, &token, state.clone(), Default::default());
        let mut session = start().unwrap();
        let sdk = PathBuf::from(std::env::var_os("RENPY_SDK").unwrap());
        let mut command = std::process::Command::new(sdk.join("renpy.sh"));
        command.arg(temp.path()).env("HOME", temp.path());
        // Ren'Py 7 needs a display. Newer versions also run without one.
        if std::env::var_os("DISPLAY").is_none() {
            command.envs([("SDL_VIDEODRIVER", "dummy"), ("RENPY_RENDERER", "sw")]);
        }
        /// Also ends the game when the test fails.
        struct Running(std::process::Child, String);
        impl Drop for Running {
            fn drop(&mut self) {
                let _ = std::process::Command::new("pkill")
                    .args(["-f", &self.1])
                    .status();
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let folder = temp.path().display().to_string();
        let _game = Running(command.spawn().unwrap(), folder);
        let round = |session: &session::Session, from: i64, to: i64| {
            let start = Instant::now();
            let mut sent = false;
            loop {
                let money = state.lock().unwrap().store.get("money").cloned();
                if session.live() && money == Some(from.into()) && !sent {
                    sent = true;
                    let edit = session::Edit::Store {
                        key: "money".into(),
                        value: to.into(),
                    };
                    session.send(edit).unwrap();
                }
                if sent && money == Some(to.into()) {
                    return;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(40),
                    "{} {money:?}",
                    session.status()
                );
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        round(&session, 42, 43);
        // The game keeps running and accepts the next session.
        session.disconnect().unwrap();
        *state.lock().unwrap() = Default::default();
        let mut session = start().unwrap();
        round(&session, 43, 44);
        session.disconnect().unwrap();
    }
}
