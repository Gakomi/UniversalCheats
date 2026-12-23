use super::{
    Bridge, LaunchOptions, Session,
    provision::{self, Asset, Installation, Runtime},
    session,
};
use crate::{
    detector::{EngineKind, Game, UnityBackend},
    state::SharedState,
};
use std::{
    fs,
    io::{self, Read, Seek, SeekFrom},
    path::PathBuf,
    time::SystemTime,
};

/// Ignore an unchanged log left behind by a previous session.
pub(super) struct StartupLog {
    path: PathBuf,
    previous: Option<(SystemTime, u64)>,
}

impl StartupLog {
    pub(super) fn new(game: &Game) -> Self {
        let mut log = Self {
            path: game.root.join("BepInEx/LogOutput.log"),
            previous: None,
        };
        log.previous = log.stamp();
        log
    }

    fn stamp(&self) -> Option<(SystemTime, u64)> {
        let meta = self.path.symlink_metadata().ok()?;
        if !meta.is_file() || self.path.parent()?.is_symlink() {
            return None;
        }
        Some((meta.modified().ok()?, meta.len()))
    }

    pub(super) fn status(&self) -> String {
        let Some((_, len)) = self.stamp().filter(|s| Some(*s) != self.previous) else {
            return "Waiting for Unity · No new BepInEx log. Check loader startup and runner settings.".into();
        };
        let mut tail = Vec::new();
        const LIMIT: u64 = 64 * 1024;
        if fs::File::open(&self.path)
            .and_then(|mut file| {
                file.seek(SeekFrom::Start(len.saturating_sub(LIMIT)))?;
                file.take(LIMIT).read_to_end(&mut tail)
            })
            .is_err()
        {
            return "Waiting for Unity · Cannot read BepInEx/LogOutput.log".into();
        }
        let text = String::from_utf8_lossy(&tail);
        let error = text
            .lines()
            .find(|line| line.contains("Unsupported metadata version"))
            .or_else(|| {
                text.lines()
                    .rev()
                    .find(|line| line.contains("UniversalCheats:") && line.contains("Retrying."))
            })
            .or_else(|| {
                text.lines()
                    .find(|line| line.starts_with("[Error") || line.starts_with("[Fatal"))
            });
        match error {
            Some(line) => format!("BepInEx: {}", line.trim().chars().take(240).collect::<String>()),
            None => "Waiting for Unity · BepInEx started. First-time IL2CPP preparation may take several minutes.".into(),
        }
    }
}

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

// BepInEx be.794 ships Cpp2IL 1772, whose metadata reader ends at v108.
// Keep this matching pair together and only change our in-memory archive.
fn update_reader(game: &Game, assets: &mut Vec<Asset>) -> io::Result<()> {
    let Some(version) = game.il2cpp_metadata_version() else {
        return Ok(());
    };
    if version <= 108 {
        return Ok(());
    }
    if version > 112 {
        return Err(io::Error::other(format!(
            "IL2CPP metadata v{version} requires a newer loader. The bundled reader supports up to v112."
        )));
    }
    for (name, bytes) in [
        (
            "LibCpp2IL.dll",
            include_bytes!(concat!(env!("OUT_DIR"), "/libcpp2il.dll")).as_slice(),
        ),
        (
            "Cpp2IL.Core.dll",
            include_bytes!(concat!(env!("OUT_DIR"), "/cpp2il.dll")).as_slice(),
        ),
    ] {
        let path = format!("BepInEx/core/{name}");
        let asset = assets
            .iter_mut()
            .find(|a| a.path == path && bytes.starts_with(b"MZ"))
            .ok_or_else(|| {
                io::Error::other(format!(
                    "Missing {name} for IL2CPP v{version}. Rebuild the Unity plugins and trainer."
                ))
            })?;
        asset.bytes = bytes.to_vec();
    }
    assets.push(Asset {
        path: "BepInEx/core/Cpp2IL-LICENSE.txt".into(),
        bytes: include_bytes!("../../bridges_src/unity/Cpp2IL-LICENSE.txt").to_vec(),
    });
    Ok(())
}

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
        Some(bytes) => {
            let mut assets = provision::unpack(bytes, "", |name| name != "changelog.txt")?;
            update_reader(game, &mut assets)?;
            assets
        }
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

    #[test]
    fn startup_reports_current_loader_errors_and_inner_cause() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("BepInEx")).unwrap();
        fs::write(root.join("Game.exe"), "MZ").unwrap();
        let path = root.join("BepInEx/LogOutput.log");
        fs::write(&path, "[Fatal : BepInEx] stale").unwrap();
        let log = StartupLog::new(&detect(root).unwrap());
        assert!(log.status().contains("No new"));
        fs::write(&path, "[Info : BepInEx] Preparing assemblies").unwrap();
        assert!(log.status().contains("started"));
        fs::write(&path,"[Error  :InteropManager] Failed to generate assemblies\r\n ---> System.FormatException: Unsupported metadata version found! We support 23-108, got 112\r\n[Fatal : BepInEx] Could not load plugins").unwrap();
        assert!(log.status().contains("got 112"));
        fs::write(&path, "[Fatal : BepInEx] loader failed").unwrap();
        assert!(log.status().contains("loader failed"));
        fs::write(
            &path,
            "[Info : Console] UniversalCheats: Unable to connect. Retrying.",
        )
        .unwrap();
        assert!(log.status().contains("Unable to connect"));
    }

    #[test]
    fn reader_selection_uses_the_players_metadata_header() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for file in ["Game.exe", "UnityPlayer.dll", "GameAssembly.dll"] {
            fs::write(root.join(file), "").unwrap();
        }
        let folder = root.join("Game_Data/il2cpp_data/Metadata");
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("global-metadata.dat");
        let game = detect(root).unwrap();
        fs::write(&file, b"invalid!").unwrap();
        assert_eq!(game.il2cpp_metadata_version(), None);
        for v in [108u32, 112, 113] {
            fs::write(
                &file,
                [0xfab11bafu32.to_le_bytes(), v.to_le_bytes()].concat(),
            )
            .unwrap();
            assert_eq!(game.il2cpp_metadata_version(), Some(v));
            let mut assets: Vec<_> = ["LibCpp2IL.dll", "Cpp2IL.Core.dll"]
                .map(|name| Asset {
                    path: format!("BepInEx/core/{name}"),
                    bytes: vec![0],
                })
                .into();
            let result = update_reader(&game, &mut assets);
            match v {
                108 => {
                    result.unwrap();
                    assert_eq!(assets[0].bytes, [0]);
                }
                112 if IL2CPP.is_empty() => assert!(result.is_err()),
                112 => {
                    result.unwrap();
                    assert!(
                        assets[..2]
                            .iter()
                            .all(|asset| asset.bytes.starts_with(b"MZ"))
                    );
                }
                _ => assert!(result.unwrap_err().to_string().contains("v113")),
            }
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires Wine and UNIVERSALCHEATS_UNITY_COPY pointing to a copied Windows Unity game"]
    fn wine_unity_startup() {
        use std::time::{Duration, Instant};
        let _guard = crate::bridges::tests::PORT_LOCK.lock().unwrap();
        let exe = PathBuf::from(std::env::var_os("UNIVERSALCHEATS_UNITY_COPY").unwrap());
        let game = detect(&exe).unwrap();
        assert!(matches!(game.engine, EngineKind::Unity(_)));
        // Proton can outlive its launcher. Use a disposable prefix so we can
        // close the test game without touching any of the user's processes.
        let prefix = tempfile::tempdir().unwrap();
        let mut wrapped = vec!["env".into()];
        let server;
        let pfx;
        if let Some(proton) = std::env::var_os("UNIVERSALCHEATS_PROTON") {
            server = std::path::Path::new(&proton)
                .parent()
                .unwrap()
                .join("files/bin/wineserver");
            pfx = prefix.path().join("pfx");
            wrapped.push(format!("STEAM_COMPAT_DATA_PATH={}", prefix.path().display()).into());
            wrapped.extend([proton, "run".into()]);
        } else {
            server = PathBuf::from("wineserver");
            pfx = prefix.path().to_owned();
            wrapped.push(format!("WINEPREFIX={}", pfx.display()).into());
            wrapped.push("wine".into());
        }
        wrapped.extend([
            exe.into_os_string(),
            "-batchmode".into(),
            "-nographics".into(),
        ]);
        let options = LaunchOptions {
            wrapped,
            ..Default::default()
        };
        let mut session =
            crate::bridges::launch_and_connect(&game, SharedState::default(), &options).unwrap();
        let start = Instant::now();
        while !session.live() && !session.finished() && start.elapsed() < Duration::from_secs(180) {
            std::thread::sleep(Duration::from_millis(100));
        }
        let live = session.live();
        let status = session.status();
        eprintln!("Unity after {:?}: {status}", start.elapsed());
        assert!(
            std::process::Command::new(server)
                .env("WINEPREFIX", pfx)
                .arg("-k")
                .status()
                .unwrap()
                .success()
        );
        let closing = Instant::now();
        while !session.finished() && closing.elapsed() < Duration::from_secs(25) {
            std::thread::sleep(Duration::from_millis(200));
        }
        session.disconnect().unwrap();
        assert!(live, "{status}");
        assert!(!game.root.join(PLUGIN).exists());
    }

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
