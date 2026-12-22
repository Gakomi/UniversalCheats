use super::{
    Bridge, LaunchOptions, Session,
    provision::{self, Asset, Installation, Runtime},
    session,
};
use crate::{
    detector::{EngineKind, Game, UnityBackend},
    state::SharedState,
};
use std::{fs, io};

const PLUGIN: &str = "BepInEx/plugins/UniversalCheatsUnityBridge.dll";
/// Read by the plugin if the game restarts without our environment.
const SESSION: &str = "BepInEx/plugins/UniversalCheatsUnityBridge.session";
/// Removes a faulty BepInEx hook. It must run before BepInEx installs its hooks.
const PATCHER: &str = "BepInEx/patchers/UniversalCheatsUnityPatcher.dll";
/// Settings of BepInEx itself.
pub(super) const CONFIG: &str = "BepInEx/config/BepInEx.cfg";
const MONO: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/mono.dll"));
const IL2CPP: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/il2cpp.dll"));
const IL2CPP_PATCHER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/patcher.dll"));

pub(super) struct Unity;

impl Bridge for Unity {
    fn connect(
        &self,
        game: &Game,
        state: SharedState,
        options: &LaunchOptions,
    ) -> io::Result<Session> {
        #[cfg(not(target_os = "android"))]
        if options.steam_id.is_some() {
            return Err(io::Error::other(
                "Unity needs direct launch or Steam --wrap to receive its session token.",
            ));
        }
        plan(game)?;
        #[cfg(not(target_os = "android"))]
        super::launcher::require_steam(game, options)?;
        session::launch_and_connect(game, state, options, session::Mode::Unity)
    }
}

fn core(game: &Game) -> io::Result<&'static str> {
    match game.engine {
        EngineKind::Unity(UnityBackend::Mono) => Ok("BepInEx/core/BepInEx.dll"),
        EngineKind::Unity(UnityBackend::Il2Cpp) => Ok("BepInEx/core/BepInEx.Unity.IL2CPP.dll"),
        _ => Err(io::Error::other("Unsupported Unity backend.")),
    }
}

fn plugins(game: &Game) -> io::Result<Vec<Asset>> {
    let files: &[(&str, &[u8])] = match game.engine {
        EngineKind::Unity(UnityBackend::Mono) => &[(PLUGIN, MONO)],
        EngineKind::Unity(UnityBackend::Il2Cpp) => &[(PLUGIN, IL2CPP), (PATCHER, IL2CPP_PATCHER)],
        _ => &[],
    };
    if files.is_empty() || !files.iter().all(|(_, bytes)| bytes.starts_with(b"MZ")) {
        return Err(io::Error::other(
            "Unity plugin missing from this build. Build bridges_src/unity with dotnet before building the trainer.",
        ));
    }
    Ok(files
        .iter()
        .map(|&(path, bytes)| Asset {
            path: path.into(),
            bytes: bytes.to_vec(),
        })
        .collect())
}

/// The runtime to install for this game, or `None` to use its own BepInEx.
pub fn plan(game: &Game) -> io::Result<Option<&'static Runtime>> {
    if cfg!(target_os = "android") {
        return Err(io::Error::other(
            "Unity requires a desktop launch with a private session token.",
        ));
    }
    plugins(game)?;
    loader(game)
}

fn loader(game: &Game) -> io::Result<Option<&'static Runtime>> {
    let core = core(game)?;
    let folder = game.root.join("BepInEx");
    let library = game.root.join(core);
    if provision::owns(game, core) || folder.symlink_metadata().is_err() {
        return Runtime::for_game(game).map(Some);
    }
    if !library.is_file() {
        return Err(io::Error::other(format!(
            "This game has a BepInEx folder without {core}. Complete or remove that installation first."
        )));
    }
    if folder.is_symlink() || !library.canonicalize()?.starts_with(&game.root) {
        return Err(io::Error::other(
            "Expected BepInEx directories inside the selected game.",
        ));
    }
    Ok(None)
}

pub(super) fn install(game: &Game, token: &str) -> io::Result<Installation> {
    provision::recover(game)?;
    let runtime = plan(game)?;
    let archive = runtime.map(Runtime::archive).transpose()?;
    let files = deploy(game, archive.as_deref(), plugins(game)?, token)?;
    if runtime.is_some_and(Runtime::generates_wrappers)
        && let Err(e) = provision::restore_interop(game)
    {
        eprintln!("Cached IL2CPP wrappers were not used: {e}");
    }
    Ok(files)
}

fn deploy(
    game: &Game,
    archive: Option<&[u8]>,
    plugins: Vec<Asset>,
    token: &str,
) -> io::Result<Installation> {
    let mut assets = match archive {
        Some(bytes) => provision::unpack(bytes, "", |name| name != "changelog.txt")?,
        None => Vec::new(),
    };
    assets.extend(plugins);
    // Its console is a window of its own, which can come up instead of the
    // game when the overlay opens or closes.
    let config = game.root.join(CONFIG);
    let current = if config.is_file() {
        String::from_utf8_lossy(&fs::read(&config)?).into_owned()
    } else {
        String::new()
    };
    assets.push(Asset {
        path: CONFIG.into(),
        bytes: without_console(&current).into(),
    });
    assets.push(Asset {
        path: SESSION.into(),
        bytes: token.into(),
    });
    Installation::install(
        game,
        assets,
        &["BepInEx/patchers".into()],
        archive.is_some(),
    )
}

/// BepInEx settings with the console window turned off.
fn without_console(text: &str) -> String {
    const SECTION: &str = "[Logging.Console]";
    const OFF: &str = "Enabled = false";
    let mut out = Vec::new();
    let mut inside = false;
    let mut done = false;
    for line in text.trim_start_matches('\u{feff}').lines() {
        let entry = line.trim();
        if entry.starts_with('[') {
            inside = entry.eq_ignore_ascii_case(SECTION);
            out.push(line);
            if inside && !done {
                out.push(OFF);
                done = true;
            }
        } else if !inside
            || !entry
                .split_once('=')
                .is_some_and(|(key, _)| key.trim().eq_ignore_ascii_case("Enabled"))
        {
            out.push(line);
        }
    }
    if !done {
        out.extend([SECTION, OFF]);
    }
    out.join("\n") + "\n"
}

/// Exclusive full screen minimizes the game when the overlay gets the focus.
/// A borderless window of the same size stays visible behind it.
#[cfg(not(target_os = "android"))]
pub(super) fn borderless(game: &Game, command: &mut std::process::Command) {
    let windows = cfg!(windows)
        || game
            .runtime()
            .is_some_and(|r| r != crate::detector::Runtime::Native);
    let options: &[&str] = if windows {
        &["-popupwindow", "-window-mode", "borderless"]
    } else {
        &["-popupwindow"]
    };
    // A choice made in the launch options has the last word.
    if !command
        .get_args()
        .any(|arg| options.iter().any(|o| arg.eq_ignore_ascii_case(o)))
    {
        command.args(options);
    }
}

/// Make Wine or the native loader script pick up BepInEx.
#[cfg(target_os = "linux")]
pub(super) fn prepare(
    game: &Game,
    command: std::process::Command,
) -> io::Result<std::process::Command> {
    use super::launcher;
    let mut command = command;
    let Some(exe) = &game.executable else {
        return Ok(command);
    };
    if game.runtime() != Some(crate::detector::Runtime::Native) {
        if game.root.join("winhttp.dll").is_file() {
            launcher::override_dll(&mut command, "winhttp");
        }
    } else if provision::owns(game, provision::DOORSTOP_SCRIPT) {
        command =
            launcher::through_script(command, &game.root.join(provision::DOORSTOP_SCRIPT), exe)?;
    }
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detector::detect;
    use std::io::Write;

    fn archive(files: &[&str]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
        for file in files {
            zip.start_file(*file, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"runtime").unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn plugins(bytes: &[u8]) -> Vec<Asset> {
        [PLUGIN, PATCHER]
            .map(|path| Asset {
                path: path.into(),
                bytes: bytes.to_vec(),
            })
            .into()
    }

    #[test]
    fn the_console_window_stays_off() {
        assert_eq!(without_console(""), "[Logging.Console]\nEnabled = false\n");
        let text = "[Logging.Console]\r\n\r\n## Shows a console.\r\nEnabled = true\r\n\r\nPreventClose = false\r\n\r\n[Logging.Disk]\r\nEnabled = true\r\n";
        let new = without_console(text);
        assert_eq!(
            new,
            "[Logging.Console]\nEnabled = false\n\n## Shows a console.\n\nPreventClose = false\n\n[Logging.Disk]\nEnabled = true\n"
        );
        assert_eq!(without_console(&new), new);
        let other = without_console("[Logging.Disk]\nEnabled = true");
        assert!(other.starts_with("[Logging.Disk]\nEnabled = true\n[Logging.Console]"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn games_open_without_exclusive_full_screen() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir_all(temp.path().join("Test_Data/Managed")).unwrap();
        fs::write(
            temp.path().join("Test_Data/Managed/Assembly-CSharp.dll"),
            "",
        )
        .unwrap();
        fs::write(temp.path().join("UnityPlayer.dll"), "").unwrap();
        let args = |name: &str, given: &[&str]| {
            fs::write(temp.path().join(name), "MZ").unwrap();
            let mut game = detect(temp.path()).unwrap();
            game.executable = Some(temp.path().join(name));
            let mut command = std::process::Command::new("x");
            command.args(given);
            borderless(&game, &mut command);
            let args: Vec<_> = command.get_args().map(|a| a.to_str().unwrap()).collect();
            args.join(" ")
        };
        assert_eq!(
            args("Test.exe", &["-a"]),
            "-a -popupwindow -window-mode borderless"
        );
        assert_eq!(args("Test.x86_64", &[]), "-popupwindow");
        // A choice made in the launch options wins.
        assert_eq!(
            args("Test.exe", &["-window-mode", "exclusive"]),
            "-window-mode exclusive"
        );
    }

    #[test]
    fn existing_and_temporary_loaders_for_both_backends() {
        for (marker, core) in [
            ("Test_Data/Managed/Assembly-CSharp.dll", "BepInEx.dll"),
            ("GameAssembly.dll", "BepInEx.Unity.IL2CPP.dll"),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path();
            fs::create_dir_all(root.join("Test_Data/Managed")).unwrap();
            fs::write(root.join(marker), "").unwrap();
            fs::write(root.join("UnityPlayer.dll"), "").unwrap();
            let mut exe = vec![0; 0x100];
            exe[..2].copy_from_slice(b"MZ");
            exe[0x3c] = 0x80;
            exe[0x80..0x86].copy_from_slice(b"PE\0\0\x64\x86");
            fs::write(root.join("Test.exe"), exe).unwrap();
            fs::write(root.join("UnityCrashHandler64.exe"), "").unwrap();
            let game = detect(root).unwrap();
            assert_eq!(game.executable, Some(game.root.join("Test.exe")));

            // Missing: the runtime and plugin are temporary.
            assert!(loader(&game).unwrap().is_some());
            let core_path = format!("BepInEx/core/{core}");
            let zip = archive(&["winhttp.dll", "changelog.txt", &core_path]);
            let files = deploy(&game, Some(&zip), plugins(b"plugin"), "/a").unwrap();
            assert!(root.join("winhttp.dll").is_file() && !root.join("changelog.txt").exists());
            // Our own leftovers must not look like the user's installation.
            assert!(loader(&game).unwrap().is_some());
            drop(files);
            assert!(!root.join("BepInEx").exists() && !root.join("winhttp.dll").exists());

            // Incomplete: never guess.
            fs::create_dir_all(root.join("BepInEx/core")).unwrap();
            assert!(loader(&game).is_err());

            // Existing: only the plugin comes and goes.
            fs::write(root.join(&core_path), "loader").unwrap();
            assert!(loader(&game).unwrap().is_none());
            // The user's settings are changed for the session only.
            let own = "[Logging.Console]\r\nEnabled = true\r\n";
            fs::create_dir_all(root.join("BepInEx/config")).unwrap();
            fs::write(root.join(CONFIG), own).unwrap();
            let files = deploy(&game, None, plugins(b"plugin"), "/a").unwrap();
            assert!(
                !fs::read_to_string(root.join(CONFIG))
                    .unwrap()
                    .contains("true")
            );
            assert!(deploy(&game, None, plugins(b"collision"), "/a").is_err());
            assert_eq!(fs::read(root.join(PLUGIN)).unwrap(), b"plugin");
            assert_eq!(fs::read(root.join(PATCHER)).unwrap(), b"plugin");
            assert_eq!(fs::read(root.join(SESSION)).unwrap(), b"/a");
            drop(files);
            assert!(!root.join(PLUGIN).exists() && !root.join(PATCHER).exists());
            assert_eq!(fs::read_to_string(root.join(CONFIG)).unwrap(), own);
            assert_eq!(fs::read(root.join(&core_path)).unwrap(), b"loader");
        }
    }
}
