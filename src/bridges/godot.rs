use super::{
    Bridge, LaunchOptions, Session,
    provision::{self, Asset},
    session,
};
use crate::{
    detector::{EngineKind, Game, Runtime},
    state::SharedState,
};
use std::{fs, io};

const SOURCE: &str = include_str!("../../bridges_src/godot/universal_cheats_bridge.gd");
pub(super) const SCRIPT: &str = "universal_cheats_bridge.gd";
/// Exported games read project settings from this file beside the executable.
pub(super) const OVERRIDE: &str = "override.cfg";
const AUTOLOAD: &str = "UniversalCheatsBridge";

pub(super) struct Godot;

impl Bridge for Godot {
    fn connect(
        &self,
        game: &Game,
        state: SharedState,
        options: &LaunchOptions,
    ) -> io::Result<Session> {
        #[cfg(not(target_os = "android"))]
        super::launcher::require_steam(game, options)?;
        session::launch_and_connect(game, state, options, session::Mode::Godot)
    }
}

/// The bridge for one major version of Godot. A patched Android game keeps
/// looking for the trainer, as nothing removes the script again.
pub(super) fn script(major: u32, token: &str, permanent: bool) -> String {
    let (keep, skip) = if major == 3 {
        (" #3", " #4")
    } else {
        (" #4", " #3")
    };
    let mut out = String::with_capacity(SOURCE.len());
    for line in SOURCE.lines().filter(|line| !line.ends_with(skip)) {
        out.push_str(line.strip_suffix(keep).unwrap_or(line));
        out.push('\n');
    }
    let (patience, rejoin) = if permanent {
        ("1000000000", "1000000000")
    } else {
        ("120", "10")
    };
    out.replace("@TOKEN@", token)
        .replace("@PATIENCE@", patience)
        .replace("@REJOIN@", rejoin)
}

/// Add our autoload after the game's own overrides, if it has any.
pub(super) fn autoload(original: &str, script: &str) -> String {
    let path = script.replace('\\', "/").replace('"', "\\\"");
    let mut out = original.to_owned();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out + &format!("[autoload]\n{AUTOLOAD}=\"{path}\"\n")
}

/// Some games save their settings to `override.cfg`, including our entry.
/// Returns the file without it, or `None` if nothing else is left.
pub(super) fn without_autoload(text: &str) -> Option<String> {
    let kept: Vec<_> = text
        .lines()
        .filter(|line| {
            line.split_once('=')
                .is_none_or(|(key, _)| key.trim() != AUTOLOAD)
        })
        .collect();
    kept.iter()
        .any(|line| !matches!(line.trim(), "" | "[autoload]"))
        .then(|| kept.join("\n") + "\n")
}

pub(super) fn install(game: &Game, token: &str) -> io::Result<provision::Installation> {
    provision::recover(game)?;
    let EngineKind::Godot { major, .. } = game.engine else {
        return Err(io::Error::other("Not a Godot game."));
    };
    // The detector uses the executable's own folder as the game root.
    let config = game.root.join(OVERRIDE);
    if config.is_symlink() {
        return Err(io::Error::other(
            "Expected a regular override.cfg inside the game.",
        ));
    }
    let original = if config.exists() {
        fs::read_to_string(&config)?
    } else {
        String::new()
    };
    let target = game.root.join(SCRIPT);
    let target = target
        .to_str()
        .ok_or_else(|| io::Error::other("Expected a UTF-8 game path."))?;
    // The Android container runs the Windows export. Download normally maps
    // to D:, while Wine exposes other shared paths through its Z: drive.
    let wine = cfg!(target_os = "linux") && game.runtime() != Some(Runtime::Native);
    // Windows canonical paths start with \\?\, which Godot does not accept.
    let target = target.strip_prefix(r"\\?\").unwrap_or(target);
    let target = if cfg!(target_os = "android") {
        android_script_path(target)
    } else {
        format!("{}{target}", if wine { "Z:" } else { "" })
    };
    provision::Installation::install(
        game,
        vec![
            Asset {
                path: SCRIPT.into(),
                bytes: script(major, token, false).into(),
            },
            Asset {
                path: OVERRIDE.into(),
                bytes: autoload(&original, &target).into(),
            },
        ],
        &[],
        false,
    )
}

fn android_script_path(target: &str) -> String {
    target
        .strip_prefix("/storage/emulated/0/Download/")
        .map_or_else(
            || format!("Z:{target}"),
            |relative| format!("D:/{relative}"),
        )
}

#[test]
fn android_autoload_uses_wine_paths() {
    assert_eq!(
        android_script_path("/storage/emulated/0/Download/My Game/bridge.gd"),
        "D:/My Game/bridge.gd"
    );
    assert_eq!(
        android_script_path("/storage/emulated/0/Games/bridge.gd"),
        "Z:/storage/emulated/0/Games/bridge.gd"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn game(root: &Path) -> Game {
        let mut pack = b"GDPC".to_vec();
        for number in [2u32, 4, 2, 1] {
            pack.extend(number.to_le_bytes());
        }
        fs::write(root.join("Title.pck"), pack).unwrap();
        fs::write(root.join("Title.exe"), "MZ").unwrap();
        crate::detector::detect(root).unwrap()
    }

    #[test]
    fn script_matches_one_version() {
        for (major, own, other) in [
            (3, "PoolByteArray", "PackedByteArray"),
            (4, "PackedByteArray", "PoolByteArray"),
        ] {
            let text = script(major, "/token", false);
            assert!(text.contains("PATIENCE = 120") && !text.contains("PATIENCE@"));
            assert!(text.contains("\"/token\"") && text.contains(own) && !text.contains(other));
            assert!(
                !text
                    .lines()
                    .any(|l| l.ends_with(" #3") || l.ends_with(" #4"))
            );
        }
    }

    #[test]
    fn override_is_added_and_removed() {
        let temp = tempfile::tempdir().unwrap();
        let game = game(temp.path());
        let config = game.root.join(OVERRIDE);
        let count = || fs::read_dir(&game.root).unwrap().count();
        let mut files = install(&game, "/token").unwrap();
        let text = fs::read_to_string(&config).unwrap();
        assert!(text.starts_with("[autoload]\nUniversalCheatsBridge=\""));
        #[cfg(target_os = "linux")]
        assert!(text.contains("\"Z:/"));
        files.restore().unwrap();
        assert_eq!(count(), 2);

        // The game saved its settings through the same file.
        let mut files = install(&game, "/token").unwrap();
        let saved = format!("[audio]\n\nvolume=3\n\n{text}");
        fs::write(&config, &saved).unwrap();
        files.restore().unwrap();
        let clean = fs::read_to_string(&config).unwrap();
        assert!(clean.contains("volume=3") && !clean.contains(AUTOLOAD));
        assert_eq!(count(), 3);

        // An existing file comes back byte for byte, also after a crash.
        let original = "[display]\r\nwindow/size/fullscreen=false";
        fs::write(&config, original).unwrap();
        let mut files = install(&game, "/token").unwrap();
        let text = fs::read_to_string(&config).unwrap();
        assert!(text.starts_with(original) && text.contains(AUTOLOAD));
        files.restore().unwrap();
        assert_eq!(fs::read_to_string(&config).unwrap(), original);
        std::mem::forget(install(&game, "/token").unwrap());
        assert!(super::super::has_backup(&game));
        provision::recover(&game).unwrap();
        assert_eq!(fs::read_to_string(&config).unwrap(), original);
        assert_eq!(count(), 3);

        // Changed by the game while a backup exists: its newer settings win.
        let mut files = install(&game, "/token").unwrap();
        fs::write(&config, &saved).unwrap();
        files.restore().unwrap();
        assert_eq!(fs::read_to_string(&config).unwrap(), clean);
        assert_eq!(count(), 3);
    }
}
