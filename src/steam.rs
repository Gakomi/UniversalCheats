use crate::{
    detector,
    launchers::{App, Source},
};
use keyvalues_parser::{Obj, Value};
use std::{
    collections::BTreeSet,
    env, fs, io,
    path::{Component, Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use tokio::sync::oneshot;

fn field<'a>(obj: &'a Obj<'_>, name: &str) -> Option<&'a str> {
    obj.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))?
        .1
        .first()?
        .get_str()
}

fn manifest(path: &Path) -> Option<App> {
    let id = path
        .file_stem()?
        .to_str()?
        .strip_prefix("appmanifest_")?
        .parse::<u32>()
        .ok()?;
    let text = fs::read_to_string(path).ok()?;
    let vdf = keyvalues_parser::parse(text.trim_start_matches('\u{feff}')).ok()?;
    let obj = vdf.value.get_obj()?;
    if id == 0 || field(obj, "appid")?.parse::<u32>().ok()? != id {
        return None;
    }
    let dir = Path::new(field(obj, "installdir")?);
    if !matches!(
        dir.components().collect::<Vec<_>>().as_slice(),
        [Component::Normal(_)]
    ) {
        return None;
    }
    let root = path
        .parent()?
        .join("common")
        .join(dir)
        .canonicalize()
        .ok()?;
    let title = field(obj, "name")?.to_owned();
    // Proton, the runtimes and shared installers are no games.
    if id == 228_980 || root.join("toolmanifest.vdf").is_file() {
        return None;
    }
    let game = match detector::detect(&root) {
        Ok(game) => game,
        Err(reason) => {
            crate::log(format_args!(
                "Steam app {id} ({title}) is not listed: {reason}"
            ));
            return None;
        }
    };
    Some(App {
        engine: game.engine,
        has_anticheat: game.has_anticheat,
        title,
        path: root.clone(),
        root,
        source: Source::Steam(id),
    })
}

/// The Steam app a game folder belongs to, and its `steamapps` directory.
pub(crate) fn installed(root: &Path) -> Option<(u32, PathBuf)> {
    let install = root.ancestors().find(|p| {
        // Windows spells it "SteamApps" in older installations.
        let mut above = p.components().rev().skip(1).map(Component::as_os_str);
        ["common", "steamapps"]
            .iter()
            .all(|name| above.next().is_some_and(|n| n.eq_ignore_ascii_case(name)))
    })?;
    let apps = install.parent()?.parent()?;
    fs::read_dir(apps).ok()?.flatten().find_map(|entry| {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "acf") {
            return None;
        }
        let text = fs::read_to_string(&path).ok()?;
        let vdf = keyvalues_parser::parse(text.trim_start_matches('\u{feff}')).ok()?;
        let obj = vdf.value.get_obj()?;
        let id = field(obj, "appid")?.parse::<u32>().ok()?;
        let dir = field(obj, "installdir")?;
        (id != 0
            && install
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case(dir)))
        .then(|| (id, apps.to_owned()))
    })
}

/// Whether the Steam client runs. Steam games may abort without it.
pub(crate) fn client_running() -> bool {
    let mut sys = System::new();
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
    let name = if cfg!(windows) { "steam.exe" } else { "steam" };
    sys.processes()
        .values()
        .any(|p| p.name().eq_ignore_ascii_case(name))
}

/// One value from the main section of a VDF file.
#[cfg(target_os = "linux")]
pub(crate) fn value(path: &Path, name: &str) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let vdf = keyvalues_parser::parse(text.trim_start_matches('\u{feff}')).ok()?;
    Some(field(vdf.value.get_obj()?, name)?.to_owned())
}

/// The `steamapps` directories of all libraries.
pub(crate) fn libraries(roots: Vec<PathBuf>) -> BTreeSet<PathBuf> {
    let mut libraries = BTreeSet::new();
    for root in roots {
        let Ok(apps) = root.join("steamapps").canonicalize() else {
            continue;
        };
        libraries.insert(apps.clone());
        let Ok(text) = fs::read_to_string(apps.join("libraryfolders.vdf")) else {
            continue;
        };
        let Ok(vdf) = keyvalues_parser::parse(text.trim_start_matches('\u{feff}')) else {
            continue;
        };
        let Some(folders) = vdf.value.get_obj() else {
            continue;
        };
        for (index, entries) in folders.iter() {
            if index.parse::<u32>().is_err() {
                continue;
            }
            for entry in entries {
                let path = match entry {
                    Value::Str(p) => Some(p.as_ref()),
                    Value::Obj(o) => field(o, "path"),
                };
                if let Some(p) = path.filter(|s| Path::new(s).is_absolute())
                    && let Ok(dir) = Path::new(p).join("steamapps").canonicalize()
                {
                    libraries.insert(dir);
                }
            }
        }
    }
    libraries
}

fn scan_roots(roots: Vec<PathBuf>) -> Vec<App> {
    let mut games = Vec::new();
    for dir in libraries(roots) {
        for file in fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = file.path();
            if path.extension().is_some_and(|s| s == "acf")
                && let Some(game) = manifest(&path)
            {
                games.push(game);
            }
        }
    }
    games
}

pub fn scan() -> Vec<App> {
    let mut roots: Vec<_> = env::var_os("STEAM_COMPAT_CLIENT_INSTALL_PATH")
        .map(PathBuf::from)
        .into_iter()
        .collect();
    // From the registry, which also knows an installation in another folder.
    #[cfg(windows)]
    roots.extend(find_steam_exe().and_then(|exe| exe.parent().map(Path::to_owned)));
    #[cfg(windows)]
    for key in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Some(path) = env::var_os(key) {
            roots.push(PathBuf::from(path).join("Steam"));
        }
    }
    #[cfg(target_os = "linux")]
    if let Some(home) = dirs::home_dir() {
        roots.extend(
            [
                ".local/share/Steam",
                ".steam/steam",
                ".var/app/com.valvesoftware.Steam/data/Steam",
            ]
            .map(|p| home.join(p)),
        );
    }
    scan_roots(roots)
}

pub(crate) fn is_executable(p: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        p.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        p.is_file()
    }
}

fn find_steam_exe() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        if let Some(path) = env::var_os("PATH") {
            for dir in env::split_paths(&path) {
                let candidate = dir.join("steam");
                if is_executable(&candidate) {
                    return Some(candidate);
                }
            }
        }
        let usr_bin = PathBuf::from("/usr/bin/steam");
        if is_executable(&usr_bin) {
            return Some(usr_bin);
        }
        if let Some(home) = dirs::home_dir() {
            let steam_sh = home.join(".local/share/Steam/steam.sh");
            if is_executable(&steam_sh) {
                return Some(steam_sh);
            }
        }
        None
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        if let Ok(output) = Command::new("reg")
            .creation_flags(0x08000000)
            .args(["query", r"HKCU\Software\Valve\Steam", "/v", "SteamExe"])
            .output()
            && output.status.success()
        {
            let text = String::from_utf8_lossy(&output.stdout);
            for line in text.lines() {
                if let Some((_, rest)) = line.split_once("REG_SZ") {
                    let path = PathBuf::from(rest.trim());
                    if is_executable(&path) {
                        return Some(path);
                    }
                }
            }
        }
        for key in ["ProgramFiles(x86)", "ProgramFiles"] {
            if let Some(base) = env::var_os(key) {
                let candidate = PathBuf::from(base).join("Steam").join("steam.exe");
                if is_executable(&candidate) {
                    return Some(candidate);
                }
            }
        }
        None
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        None
    }
}

fn command_with_steam(id: u32, steam_exe: Option<PathBuf>) -> Command {
    if let Some(steam) = steam_exe {
        let mut cmd = Command::new(steam);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        cmd.arg("-applaunch").arg(id.to_string());
        return cmd;
    }
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let mut cmd = Command::new("cmd.exe");
        cmd.creation_flags(0x08000000)
            .args(["/D", "/C", "start", ""]);
        cmd
    };
    #[cfg(not(windows))]
    let mut cmd = Command::new("xdg-open");
    cmd.arg(format!("steam://rungameid/{id}"));
    cmd
}

pub fn command(id: u32) -> Command {
    command_with_steam(id, find_steam_exe())
}

// Steam's launcher process is short-lived and Steam DRM may relaunch the game.
// Match the game itself by executable path, filename in the game directory,
// or Wine's Windows argv[0], without confusing another install named Game.exe.
pub(crate) fn running(sys: &mut System, exe: &Path) -> bool {
    !processes(sys, exe).is_empty()
}

/// Process IDs of the game.
pub(crate) fn processes(sys: &mut System, exe: &Path) -> Vec<u32> {
    // Wine becomes the game: the process keeps its ID, but gets another program
    // and command line shortly after it has started.
    let update = if cfg!(target_os = "linux") {
        UpdateKind::Always
    } else {
        UpdateKind::OnlyIfNotSet
    };
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .without_tasks()
            .with_exe(update)
            .with_cwd(update)
            .with_cmd(update),
    );
    let Some(name) = exe.file_name() else {
        return Vec::new();
    };
    let game_dir = exe.parent();
    let game = |p: &sysinfo::Process| {
        // A process that ended keeps its entry until its parent collects it.
        if p.status() == sysinfo::ProcessStatus::Zombie {
            return false;
        }
        if let Some(actual) = p
            .exe()
            .filter(|x| x.file_name().is_some_and(|n| n.eq_ignore_ascii_case(name)))
            && actual.canonicalize().is_ok_and(|x| x == exe)
        {
            return true;
        }
        if let Some(dir) = game_dir
            && p.cwd().is_some_and(|cwd| cwd.starts_with(dir))
            && p.name().eq_ignore_ascii_case(name)
        {
            return true;
        }
        #[cfg(target_os = "linux")]
        if let Some(arg) = p.cmd().first() {
            let path = arg.to_string_lossy().replace('\\', "/");
            // Steam maps the library to another drive, such as S:.
            let windows = path.as_bytes().get(1) == Some(&b':');
            let path = Path::new(if windows { &path[2..] } else { &path });
            let tail = path.strip_prefix("/").unwrap_or(path);
            if path == exe || windows && tail.components().count() > 2 && exe.ends_with(tail) {
                return true;
            }
            if let Some(dir) = game_dir
                && (p.cwd().is_some_and(|cwd| cwd.starts_with(dir)) || path.starts_with(dir))
                && (p.name().eq_ignore_ascii_case(name)
                    || path
                        .file_name()
                        .is_some_and(|n| n.eq_ignore_ascii_case(name)))
            {
                return true;
            }
        }
        false
    };
    sys.processes()
        .values()
        .filter(|p| game(p))
        .map(|p| p.pid().as_u32())
        .collect()
}

pub async fn monitor(
    exe: PathBuf,
    opened: oneshot::Receiver<io::Result<std::process::ExitStatus>>,
    mut connected: impl FnMut() -> bool,
) -> io::Result<String> {
    let mut opened = Some(opened);
    let start = Instant::now();
    let mut seen: Option<Instant> = None;
    let mut had_connection = false;
    let mut failure = None;
    let mut sys = System::new();
    loop {
        // Reap the launcher handle without cleaning up the bridge when Steam
        // exits early or relaunches the game under its own process tree.
        if let Some(rx) = &mut opened {
            match rx.try_recv() {
                Ok(result) => {
                    failure = match result {
                        Ok(status) if status.success() => None,
                        Ok(status) => Some((Instant::now(), status.to_string())),
                        Err(err) => Some((Instant::now(), err.to_string())),
                    };
                    opened = None;
                }
                Err(oneshot::error::TryRecvError::Closed) => {
                    opened = None;
                }
                Err(_) => {}
            }
        }
        let is_connected = connected();
        if is_connected {
            had_connection = true;
            seen = Some(Instant::now());
        } else if running(&mut sys, &exe) {
            seen = Some(Instant::now());
        } else if let Some(last_seen) = seen {
            // Allow a longer window before the first WebSocket connection so a
            // Steam DRM stub relaunch has time to spawn the real game process.
            let grace = if had_connection {
                Duration::from_secs(5)
            } else {
                Duration::from_secs(45)
            };
            if last_seen.elapsed() >= grace {
                return Ok("Game exited.".into());
            }
        } else if let Some((when, error)) = &failure
            && when.elapsed() >= Duration::from_secs(20)
        {
            return Err(io::Error::other(format!(
                "Launcher failed ({error}). Check the terminal for runner errors."
            )));
        } else if start.elapsed() >= Duration::from_secs(180) {
            return Err(io::Error::other(
                "Game did not start or connect within three minutes.",
            ));
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn secondary_library_and_invalid_manifests() {
        let dir = tempfile::tempdir().unwrap();
        let apps = dir.path().join("steamapps");
        let extra = dir.path().join("Extra Library");
        let lib = extra.join("steamapps");
        let root = lib.join("common/夏");
        fs::create_dir_all(&apps).unwrap();
        fs::create_dir_all(root.join("www/js")).unwrap();
        fs::write(root.join("www/js/rpg_core.js"), "").unwrap();
        fs::write(
            apps.join("libraryfolders.vdf"),
            format!(
                r#""libraryfolders" {{ "1" {{ "path" "{}" }} }}"#,
                extra.display().to_string().replace('\\', "\\\\")
            ),
        )
        .unwrap();
        let acf = r#""AppState" { "appid" "42" "name" "Summer" "installdir" "夏" }"#;
        fs::write(lib.join("appmanifest_42.acf"), acf).unwrap();
        fs::write(lib.join("appmanifest_77.acf"), acf).unwrap();
        fs::write(lib.join("appmanifest_88.acf"), "invalid").unwrap();
        let games = scan_roots(vec![dir.path().to_owned(), extra]);
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].root, root.canonicalize().unwrap());
        assert_eq!(games[0].label(), "Summer  ·  42");
        let id = games[0].steam_id().unwrap();
        let found = Some((42, lib.canonicalize().unwrap()));
        assert_eq!(installed(&games[0].root), found);
        assert_eq!(installed(&games[0].root.join("www")), found);
        assert_eq!(installed(dir.path()), None);
        assert_eq!(
            games[0].engine,
            detector::EngineKind::RpgMaker(detector::Engine::MV)
        );
        fs::remove_dir_all(root.join("www")).unwrap();
        fs::create_dir_all(root.join("renpy")).unwrap();
        fs::create_dir_all(root.join("game")).unwrap();
        fs::write(root.join("game/script.rpyc"), "").unwrap();
        fs::create_dir(root.join("EasyAntiCheat")).unwrap();
        let refreshed = scan_roots(vec![dir.path().to_owned()]);
        assert_eq!(refreshed[0].engine, detector::EngineKind::RenPy);
        assert!(refreshed[0].has_anticheat);
        assert_eq!(
            command_with_steam(id, Some(PathBuf::from("/usr/bin/steam")))
                .get_args()
                .collect::<Vec<_>>(),
            vec!["-applaunch", "42"]
        );
        assert_eq!(
            command_with_steam(id, None).get_args().last().unwrap(),
            "steam://rungameid/42"
        );
    }
    #[test]
    fn games_without_an_adapter_are_listed_until_they_are_gone() {
        let dir = tempfile::tempdir().unwrap();
        // As older Windows installations spell it.
        let apps = dir.path().join(if cfg!(windows) {
            "SteamApps"
        } else {
            "steamapps"
        });
        let root = apps.join("common/Alice - Madness, Returns");
        for file in [
            "Engine/Config/a.ini",
            "Binaries/Win32/Alice.exe",
            "AliceGame/CookedPC/Core.u",
        ] {
            let path = root.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "MZ").unwrap();
        }
        let acf = r#""AppState" { "appid" "19680" "name" "Alice" "installdir" "Alice - Madness, Returns" }"#;
        fs::write(apps.join("appmanifest_19680.acf"), acf).unwrap();
        // Scanning asks for "steamapps", which the file system finds in any case.
        let games = scan_roots(vec![dir.path().to_owned()]);
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].engine, detector::EngineKind::Unreal3);
        assert_eq!(games[0].path, root.canonicalize().unwrap());
        assert_eq!(installed(&games[0].root).map(|(id, _)| id), Some(19680));
        // Moved or removed, with the manifest left behind.
        fs::rename(&root, dir.path().join("moved")).unwrap();
        assert!(scan_roots(vec![dir.path().to_owned()]).is_empty());
    }

    /// Stays for a moment, as the stand-in of a game.
    #[test]
    #[ignore = "only run as a child of the test below"]
    fn stand_in_game() {
        std::thread::sleep(Duration::from_secs(120));
    }

    #[cfg(windows)]
    #[test]
    fn process_started_by_another_program_is_followed() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir
            .path()
            .canonicalize()
            .unwrap()
            .join("Binaries")
            .join("Win32");
        fs::create_dir_all(&folder).unwrap();
        let exe = folder.join("StandInGame.exe");
        fs::copy(env::current_exe().unwrap(), &exe).unwrap();
        let mut sys = System::new();
        assert!(!running(&mut sys, &exe));
        // Like a launcher: the game is its child, with another working folder.
        let system = PathBuf::from(env::var_os("SystemRoot").unwrap());
        let plain = exe.to_str().unwrap().trim_start_matches(r"\\?\");
        use std::os::windows::process::CommandExt;
        // cmd.exe has quoting rules of its own.
        let mut launcher = Command::new(system.join("System32").join("cmd.exe"))
            .raw_arg(format!(
                "/D /S /C \"\"{plain}\" --exact steam::tests::stand_in_game --ignored\""
            ))
            .current_dir(env::temp_dir())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        // A new program can be held back while it is checked for malware.
        let deadline = Instant::now() + Duration::from_secs(90);
        while !running(&mut sys, &exe) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
        let found = processes(&mut sys, &exe);
        for pid in &found {
            if let Some(process) = sys.process(sysinfo::Pid::from_u32(*pid)) {
                process.kill();
            }
        }
        launcher.wait().unwrap();
        assert_eq!(found.len(), 1);
        assert_ne!(found[0], launcher.id());
        assert!(!running(&mut sys, &exe));
    }

    #[test]
    fn process_matches_full_path() {
        let mut sys = System::new();
        let exe = env::current_exe().unwrap().canonicalize().unwrap();
        assert!(running(&mut sys, &exe));
        assert!(!running(&mut sys, &exe.with_extension("other")));
    }
}
