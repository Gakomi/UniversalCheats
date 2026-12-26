use crate::detector::{Engine, Game};
use std::{
    env, fs, io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Default, Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Runner {
    #[default]
    Auto,
    Wine,
    Proton(PathBuf),
    /// Another Wine, such as one that Heroic has downloaded.
    Custom(PathBuf),
}

impl Runner {
    pub fn label(&self) -> String {
        match self {
            Self::Auto => "Automatic".into(),
            Self::Wine => "Wine".into(),
            Self::Proton(p) => p
                .parent()
                .and_then(Path::file_name)
                .unwrap_or(p.as_os_str())
                .to_string_lossy()
                .into_owned(),
            // The usual place is <name>/bin/wine.
            Self::Custom(p) => p
                .ancestors()
                .nth(2)
                .and_then(Path::file_name)
                .filter(|_| !p.starts_with("/usr"))
                .map_or("Wine".into(), |name| name.to_string_lossy().into_owned()),
        }
    }

    /// Whether its program is still there.
    pub fn exists(&self) -> bool {
        match self {
            Self::Auto | Self::Wine => true,
            Self::Proton(p) | Self::Custom(p) => executable(p),
        }
    }
}

fn executable(p: &Path) -> bool {
    p.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

fn steam_roots() -> Vec<PathBuf> {
    let mut roots: Vec<_> = env::var_os("STEAM_COMPAT_CLIENT_INSTALL_PATH")
        .map(PathBuf::from)
        .into_iter()
        .collect();
    if let Some(home) = env::var_os("HOME").map(PathBuf::from) {
        roots.extend(
            [
                ".local/share/Steam",
                ".steam/steam",
                ".var/app/com.valvesoftware.Steam/data/Steam",
            ]
            .map(|p| home.join(p)),
        );
    }
    roots
}

/// A copy made on Windows, or installed for Proton, lacks the permission to run
/// its Linux files. Ren'Py's script starts a program in `lib`.
pub(super) fn allow_renpy(script: &Path, root: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if script.extension().is_none_or(|e| e != "sh") {
        return Ok(());
    }
    let mut files = vec![script.to_owned()];
    for folder in fs::read_dir(root.join("lib"))
        .into_iter()
        .flatten()
        .flatten()
    {
        if folder.file_name().to_string_lossy().contains("linux-") {
            files.extend(fs::read_dir(folder.path())?.flatten().map(|e| e.path()));
        }
    }
    for file in files {
        let meta = fs::symlink_metadata(&file)?;
        let mode = meta.permissions().mode();
        if meta.is_file() && mode & 0o111 != 0o111 {
            fs::set_permissions(&file, fs::Permissions::from_mode(mode | 0o111))?;
        }
    }
    Ok(())
}

pub fn proton_scripts(game: &Game) -> Vec<PathBuf> {
    let mut locations = Vec::new();
    for steam in steam_roots() {
        locations.push(steam.join("steamapps/common"));
        locations.push(steam.join("compatibilitytools.d"));
    }
    if let Some(apps) = game.root.ancestors().find(|p| p.ends_with("steamapps")) {
        locations.push(apps.join("common"));
    }
    let mut scripts: Vec<_> = locations
        .iter()
        .flat_map(|p| fs::read_dir(p).into_iter().flatten().flatten())
        .filter(|entry| {
            entry
                .path()
                .parent()
                .is_some_and(|p| p.ends_with("compatibilitytools.d"))
                || entry.file_name().to_string_lossy().starts_with("Proton ")
        })
        .map(|entry| entry.path().join("proton"))
        .chain(env::var_os("UNIVERSALCHEATS_PROTON").map(PathBuf::from))
        .filter(|p| executable(p))
        .filter_map(|p| p.canonicalize().ok())
        .collect();
    scripts.sort();
    scripts.dedup();
    scripts
}

// Fullscreen NW.js can stop delivering mouse buttons on KWin/XWayland.
// Keep both display sockets available; let Proton select its Wayland driver.
fn prefer_wayland(engine: Engine, text: &str, get: impl Fn(&str) -> Option<String>) -> bool {
    if !matches!(engine, Engine::MV | Engine::MZ)
        || get("WAYLAND_DISPLAY").is_none_or(|s| s.is_empty())
        || !get("XDG_CURRENT_DESKTOP")
            .is_some_and(|s| s.split(':').any(|d| d.eq_ignore_ascii_case("KDE")))
    {
        return false;
    }
    let keys = [
        "PROTON_ENABLE_WAYLAND",
        "PROTON_USE_WAYLAND",
        "WINE_GRAPHICS_DRIVER",
    ];
    !keys.iter().any(|key| get(key).is_some())
        && !shlex::split(text)
            .unwrap_or_default()
            .iter()
            .take_while(|word| *word != "%command%")
            .any(|word| {
                word.split_once('=').is_some_and(|(key, _)| {
                    keys.contains(&key) || matches!(key, "DISPLAY" | "WAYLAND_DISPLAY")
                })
            })
}

/// The Proton version Steam last used for a prefix, as recorded by Proton.
fn last_proton(prefix: &Path) -> Option<PathBuf> {
    fs::read_to_string(prefix.join("config_info"))
        .ok()?
        .lines()
        .filter_map(|line| line.split_once("/files/").or(line.split_once("/dist/")))
        .map(|(dir, _)| Path::new(dir).join("proton"))
        .find(|script| executable(script))
}

fn supports_wayland(script: &Path) -> bool {
    fs::read_to_string(script).is_ok_and(|s| s.contains("PROTON_ENABLE_WAYLAND"))
}

fn proton(script: &Path, wayland: bool) -> io::Result<Command> {
    if !executable(script) {
        return Err(io::Error::other(format!(
            "Missing or non-executable Proton script: {}",
            script.display()
        )));
    }
    let mut cmd = Command::new(script.canonicalize()?);
    let source = fs::read_to_string(script).unwrap_or_default();
    if wayland && source.contains("PROTON_ENABLE_WAYLAND") {
        cmd.env("PROTON_ENABLE_WAYLAND", "1");
    }
    cmd.arg(if source.contains("waitforexitandrun") {
        "waitforexitandrun"
    } else {
        "run"
    });
    Ok(cmd)
}

// Resolve after applying launch options, before switching to the game's cwd.
pub(super) fn configure_proton(cmd: &mut Command, root: &Path) -> io::Result<()> {
    const CLIENT: &str = "STEAM_COMPAT_CLIENT_INSTALL_PATH";
    const DATA: &str = "STEAM_COMPAT_DATA_PATH";
    let configured = |key: &str| {
        cmd.get_envs()
            .find(|(k, _)| *k == key)
            .and_then(|(_, v)| v.map(PathBuf::from))
            .or_else(|| {
                env::var_os(key)
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from)
            })
    };
    // The trainer may itself run as a Steam shortcut. Its inherited ID and
    // prefix belong to the trainer, so prefer those of the game.
    let app = crate::steam::installed(root);
    let explicit = |key: &str| cmd.get_envs().any(|(k, _)| k == key);
    let own = app
        .as_ref()
        .filter(|_| !explicit(DATA))
        .map(|(id, apps)| apps.join("compatdata").join(id.to_string()));
    let steam = configured(CLIENT)
        .or_else(|| steam_roots().into_iter().find(|p| p.is_dir()))
        .ok_or_else(|| {
            io::Error::other(format!(
                "Steam not found. Set {CLIENT} to the Steam installation directory."
            ))
        })?;
    if !steam.is_dir() {
        return Err(io::Error::other(format!(
            "{CLIENT} is not a directory: {}",
            steam.display()
        )));
    }
    let prefix = own
        .or_else(|| configured(DATA))
        .or_else(|| dirs::home_dir().map(|p| p.join(".local/share/UniversalCheats/compatdata")))
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| io::Error::other(format!("Set {DATA} to a writable directory.")))?;
    let prefix = std::path::absolute(&prefix)?;
    // GE's protonfixes otherwise guesses an AppID from digits in the prefix
    // path, crashing on paths like ~/.local/share/UniversalCheats/compatdata.
    if app.is_none() && configured("SteamAppId").is_none() && configured("SteamGameId").is_none() {
        let id = fs::read_to_string(root.join("steam_appid.txt"))
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .unwrap_or_default();
        cmd.env("SteamAppId", id.to_string());
    }
    fs::create_dir_all(&prefix)
        .and_then(|_| tempfile::NamedTempFile::new_in(&prefix))
        .map_err(|e| {
            io::Error::other(format!("{DATA} {} is not writable: {e}", prefix.display()))
        })?;
    cmd.env(CLIENT, std::path::absolute(steam)?)
        .env(DATA, prefix);
    Ok(())
}

/// The command of the Steam Linux Runtime that a Proton version asks for.
fn steam_runtime(proton: &Path) -> Option<Vec<PathBuf>> {
    let folder = proton.parent()?;
    let id = crate::steam::value(&folder.join("toolmanifest.vdf"), "require_tool_appid")?;
    let mut libraries = crate::steam::libraries(steam_roots());
    libraries.extend(
        proton
            .ancestors()
            .find(|p| p.ends_with("steamapps"))
            .map(Path::to_owned),
    );
    libraries.iter().find_map(|apps| {
        let name = crate::steam::value(&apps.join(format!("appmanifest_{id}.acf")), "installdir")?;
        let runtime = apps.join("common").join(name);
        let line = crate::steam::value(&runtime.join("toolmanifest.vdf"), "commandline")?;
        let line = line.replace("%verb%", "waitforexitandrun");
        let mut words = shlex::split(&line)?.into_iter();
        let program = runtime.join(words.next()?.trim_start_matches('/'));
        executable(&program).then(|| {
            std::iter::once(program)
                .chain(words.map(PathBuf::from))
                .collect()
        })
    })
}

/// Start Proton as Steam does, with the libraries it was built for. Without
/// them a 32-bit game may lose Proton's normal sound output and stutter.
pub(super) fn in_steam_runtime(cmd: Command, root: &Path) -> Command {
    let proton = Path::new(cmd.get_program()).to_owned();
    let Some(runtime) = steam_runtime(&proton) else {
        eprintln!("Steam Linux Runtime not found. Starting Proton without it.");
        return cmd;
    };
    let mut next = Command::new(&runtime[0]);
    next.args(&runtime[1..]).arg(&proton).args(cmd.get_args());
    // The runtime shows a game only these folders and the home folder.
    next.env("STEAM_COMPAT_INSTALL_PATH", root);
    next.env("STEAM_COMPAT_TOOL_PATHS", proton.parent().unwrap_or(root));
    copy_settings(&cmd, &mut next);
    next
}

fn copy_settings(from: &Command, to: &mut Command) {
    for (key, value) in from.get_envs() {
        match value {
            Some(value) => to.env(key, value),
            None => to.env_remove(key),
        };
    }
    if let Some(dir) = from.get_current_dir() {
        to.current_dir(dir);
    }
}

/// Wine programs that outlive the game would keep Steam's log pipes open.
/// Output to a terminal or file stays useful, so leave that alone.
pub(crate) fn release_pipes(cmd: &mut Command) {
    use std::{os::unix::fs::FileTypeExt, process::Stdio};
    let pipe = |fd: u32| {
        fs::metadata(format!("/proc/self/fd/{fd}"))
            .is_ok_and(|m| m.file_type().is_fifo() || m.file_type().is_socket())
    };
    if pipe(1) {
        cmd.stdout(Stdio::null());
    }
    if pipe(2) {
        cmd.stderr(Stdio::null());
    }
}

pub(super) fn windows_command(
    game: &Game,
    options: &super::LaunchOptions,
    steam_library: bool,
) -> io::Result<Command> {
    let wayland = game
        .engine
        .rpg_version()
        .is_some_and(|version| prefer_wayland(version, &options.text, |key| env::var(key).ok()));
    if let Runner::Proton(script) = &options.runner {
        return proton(script, wayland);
    }
    if let Runner::Custom(wine) = &options.runner {
        return if executable(wine) {
            Ok(Command::new(wine))
        } else {
            Err(io::Error::other(format!(
                "Missing Wine: {}",
                wine.display()
            )))
        };
    }
    let wine = env::var_os("PATH").and_then(|path| {
        env::split_paths(&path)
            .flat_map(|dir| [dir.join("wine"), dir.join("wine64")])
            .find(|p| executable(p))
    });
    if matches!(options.runner, Runner::Auto) {
        if let Some(script) = env::var_os("UNIVERSALCHEATS_PROTON") {
            return proton(Path::new(&script), wayland);
        }
        // Another Proton version can break graphics and convert the prefix.
        if let Some(script) = crate::steam::installed(&game.root)
            .and_then(|(id, apps)| last_proton(&apps.join("compatdata").join(id.to_string())))
        {
            return proton(&script, wayland);
        }
        if steam_library || wine.is_none() {
            let scripts = proton_scripts(game);
            if let Some(script) = scripts.iter().max_by_key(|p| {
                let native = wayland && supports_wayland(p);
                let ge = p
                    .parent()
                    .and_then(Path::file_name)
                    .is_some_and(|s| s.to_string_lossy().starts_with("GE-Proton"));
                (
                    native,
                    native && ge,
                    p.ancestors().any(|a| a.ends_with("steamapps/common")),
                )
            }) {
                return proton(script, wayland);
            }
        }
    }
    wine.map(Command::new).ok_or_else(|| {
        io::Error::other("Wine was not found. Install Wine or select a Proton script.")
    })
}

// Keep the runner and game path as native arguments, including spaces and Unicode.
// %command% separates environment assignments from arguments. No shell is run.
pub(super) fn apply_options(cmd: &mut Command, text: &str) -> io::Result<()> {
    let words = shlex::split(text).ok_or_else(|| {
        io::Error::other("Launch options contain unmatched quotes or a trailing escape.")
    })?;
    let mut after = false;
    for word in &words {
        if word == "%command%" {
            if after {
                return Err(io::Error::other("Use %command% only once."));
            }
            after = true;
        } else if after {
            cmd.arg(word);
        } else {
            let (key, value) = word.split_once('=').ok_or_else(|| {
                io::Error::other("Use NAME=value before %command% and game arguments after it.")
            })?;
            if key.is_empty()
                || !key.bytes().enumerate().all(|(i, b)| {
                    b == b'_' || b.is_ascii_alphabetic() || (i > 0 && b.is_ascii_digit())
                })
            {
                return Err(io::Error::other(format!(
                    "Invalid environment variable name: {key}"
                )));
            }
            cmd.env(key, value);
        }
    }
    Ok(())
}

fn merge_override(current: &str, dll: &str) -> String {
    let mut rules: Vec<String> = Vec::new();
    for rule in current.split(';').filter(|s| !s.trim().is_empty()) {
        let (names, mode) = rule.split_once('=').unwrap_or((rule, ""));
        let names: Vec<_> = names
            .split(',')
            .map(str::trim)
            .filter(|n| !n.trim_end_matches(".dll").eq_ignore_ascii_case(dll))
            .collect();
        if !names.is_empty() {
            rules.push(format!("{}={mode}", names.join(",")));
        }
    }
    rules.push(format!("{dll}=n,b"));
    rules.join(";")
}

/// Prefer the game's copy of a DLL, keeping the user's other overrides.
pub(crate) fn override_dll(cmd: &mut Command, dll: &str) {
    const KEY: &str = "WINEDLLOVERRIDES";
    let current = match cmd.get_envs().find(|(k, _)| *k == KEY) {
        Some((_, value)) => value.map(|v| v.to_owned()),
        None => env::var_os(KEY),
    };
    let current = current.unwrap_or_default();
    cmd.env(KEY, merge_override(&current.to_string_lossy(), dll));
}

/// Start a native game through a script which takes the game as its first
/// argument. Steam's own wrappers stay in front of the script.
pub(crate) fn through_script(cmd: Command, script: &Path, exe: &Path) -> io::Result<Command> {
    let is_game = |word: &std::ffi::OsStr| {
        Path::new(word) == exe || Path::new(word).canonicalize().is_ok_and(|p| p == exe)
    };
    let mut words: Vec<_> = std::iter::once(cmd.get_program())
        .chain(cmd.get_args())
        .map(|w| w.to_owned())
        .collect();
    let at = words
        .iter()
        .position(|w| is_game(w))
        .ok_or_else(|| io::Error::other("The launch command does not contain the game."))?;
    words.insert(at, script.into());
    let mut next = Command::new(&words[0]);
    next.args(&words[1..]);
    copy_settings(&cmd, &mut next);
    Ok(next)
}

#[test]
fn steam_games_use_their_own_prefix_and_proton() {
    let temp = tempfile::tempdir().unwrap();
    let apps = temp.path().join("steamapps");
    let root = apps.join("common/Game");
    let prefix = apps.join("compatdata/42");
    let tool = temp.path().join("GE Proton");
    for dir in [&root, &prefix, &tool] {
        fs::create_dir_all(dir).unwrap();
    }
    let acf = r#""AppState" { "appid" "42" "name" "Game" "installdir" "Game" }"#;
    fs::write(apps.join("appmanifest_42.acf"), acf).unwrap();
    let script = tool.join("proton");
    fs::write(&script, "").unwrap();
    let info = format!("11.0-100\n{0}/files/share/fonts/\n", tool.display());
    fs::write(prefix.join("config_info"), info).unwrap();
    assert_eq!(last_proton(&prefix), None);
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(last_proton(&prefix), Some(script));

    let data = |options: &str| {
        let mut cmd = Command::new("proton");
        cmd.env("STEAM_COMPAT_CLIENT_INSTALL_PATH", temp.path());
        apply_options(&mut cmd, options).unwrap();
        configure_proton(&mut cmd, &root).unwrap();
        cmd.get_envs()
            .find(|(k, _)| *k == "STEAM_COMPAT_DATA_PATH")
            .and_then(|(_, v)| v.map(PathBuf::from))
    };
    assert_eq!(data(""), Some(prefix));
    let other = temp.path().join("other");
    let text = format!("STEAM_COMPAT_DATA_PATH='{}'", other.display());
    assert_eq!(data(&text), Some(other));
}

#[test]
fn proton_starts_in_the_runtime_it_requires() {
    let temp = tempfile::tempdir().unwrap();
    let common = temp.path().join("steamapps/common");
    let (tool, runtime) = (common.join("Proton 11"), common.join("Runtime"));
    fs::create_dir_all(&tool).unwrap();
    fs::create_dir_all(&runtime).unwrap();
    let proton = tool.join("proton");
    let game = Path::new("/games/夏 1");
    let start = || {
        let mut cmd = Command::new(&proton);
        cmd.args(["waitforexitandrun", "/games/夏 1/Game.exe"])
            .env("SteamAppId", "42");
        in_steam_runtime(cmd, game)
    };
    // Unknown or missing runtimes leave the command alone.
    assert_eq!(start().get_program(), proton);
    fs::write(
        tool.join("toolmanifest.vdf"),
        r#""manifest" { "commandline" "/proton %verb%" "require_tool_appid" "99999999" }"#,
    )
    .unwrap();
    assert_eq!(start().get_program(), proton);
    fs::write(
        temp.path().join("steamapps/appmanifest_99999999.acf"),
        r#""AppState" { "appid" "99999999" "installdir" "Runtime" }"#,
    )
    .unwrap();
    fs::write(
        runtime.join("toolmanifest.vdf"),
        "// Generated file, do not edit\n\"manifest\"\n{\n\t\"commandline\" \"/entry --verb=%verb% --\"\n}\n",
    )
    .unwrap();
    let entry = runtime.join("entry");
    fs::write(&entry, "").unwrap();
    fs::set_permissions(&entry, fs::Permissions::from_mode(0o755)).unwrap();
    let cmd = start();
    assert_eq!(cmd.get_program(), entry);
    assert_eq!(
        cmd.get_args().collect::<Vec<_>>(),
        [
            "--verb=waitforexitandrun".as_ref(),
            "--".as_ref(),
            proton.as_os_str(),
            "waitforexitandrun".as_ref(),
            "/games/夏 1/Game.exe".as_ref(),
        ]
    );
    let env: std::collections::BTreeMap<_, _> = cmd.get_envs().collect();
    assert_eq!(env[std::ffi::OsStr::new("SteamAppId")].unwrap(), "42");
    let install = env[std::ffi::OsStr::new("STEAM_COMPAT_INSTALL_PATH")];
    assert_eq!(install.unwrap(), game);
}

#[test]
fn dll_overrides_keep_user_rules() {
    assert_eq!(merge_override("", "winhttp"), "winhttp=n,b");
    assert_eq!(
        merge_override("dinput8=n,b;winhttp,version.dll=b;", "winhttp"),
        "dinput8=n,b;version.dll=b;winhttp=n,b"
    );
    let mut cmd = Command::new("wine");
    apply_options(&mut cmd, "WINEDLLOVERRIDES=d3d9=n,b").unwrap();
    override_dll(&mut cmd, "dwmapi");
    let (_, value) = cmd.get_envs().next().unwrap();
    assert_eq!(value.unwrap(), "d3d9=n,b;dwmapi=n,b");
}

#[test]
fn native_script_goes_directly_before_the_game() {
    let exe = Path::new("/games/Test/Test.x86_64");
    let script = Path::new("/games/Test/run_bepinex.sh");
    let mut cmd = Command::new("/steam/reaper");
    cmd.args(["SteamLaunch", "--", "/games/Test/Test.x86_64", "-flag"])
        .env("TOKEN", "x");
    let next = through_script(cmd, script, exe).unwrap();
    assert_eq!(next.get_program(), "/steam/reaper");
    assert_eq!(
        next.get_args().collect::<Vec<_>>(),
        [
            "SteamLaunch",
            "--",
            "/games/Test/run_bepinex.sh",
            "/games/Test/Test.x86_64",
            "-flag"
        ]
    );
    assert_eq!(next.get_envs().count(), 1);
    let direct = through_script(Command::new(exe), script, exe).unwrap();
    assert_eq!(direct.get_program(), script);
    assert!(through_script(Command::new("other"), script, exe).is_err());
}

#[test]
fn wayland_focus_defaults_respect_display_overrides() {
    let kde = |key: &str| match key {
        "WAYLAND_DISPLAY" => Some("wayland-1".into()),
        "XDG_CURRENT_DESKTOP" => Some("KDE".into()),
        _ => None,
    };
    assert!(prefer_wayland(
        Engine::MV,
        "SPEEDHACK_SPEED=4 %command%",
        kde
    ));
    assert!(prefer_wayland(Engine::MZ, "", kde));
    assert!(!prefer_wayland(Engine::VXAce, "", kde));
    assert!(!prefer_wayland(Engine::MV, "", |_| None));
    assert!(!prefer_wayland(Engine::MV, "", |k| kde(k)
        .or_else(|| (k == "PROTON_USE_WAYLAND").then(|| "0".into()))));
    for opt in [
        "PROTON_ENABLE_WAYLAND=0",
        "WINE_GRAPHICS_DRIVER=x11",
        "WAYLAND_DISPLAY=''",
        "DISPLAY=:1",
    ] {
        assert!(!prefer_wayland(Engine::MV, opt, kde));
    }
}

#[test]
fn launch_options_preserve_command_and_quotes() {
    let mut cmd = Command::new("/test/GE Proton/proton");
    cmd.args(["run", "/test/ゲーム (V1.01)/ゲーム.exe"]);
    apply_options(&mut cmd, r#"SPEEDHACK_SPEED=4 SPEEDHACK_TOGGLE=1 SPEEDHACK_KEYS=page_down FLAG="a b" %command% --title "A B""#).unwrap();
    assert_eq!(
        cmd.get_args().collect::<Vec<_>>(),
        ["run", "/test/ゲーム (V1.01)/ゲーム.exe", "--title", "A B"]
    );
    let vars: std::collections::BTreeMap<_, _> = cmd
        .get_envs()
        .map(|(k, v)| (k.to_str().unwrap(), v.unwrap().to_str().unwrap()))
        .collect();
    assert_eq!(vars["SPEEDHACK_SPEED"], "4");
    assert_eq!(vars["SPEEDHACK_TOGGLE"], "1");
    assert_eq!(vars["SPEEDHACK_KEYS"], "page_down");
    assert_eq!(vars["FLAG"], "a b");
    for bad in ["bad option", "A='", "1a=1", "%command% %command%"] {
        assert!(apply_options(&mut cmd, bad).is_err());
    }
}
