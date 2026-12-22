use super::{
    Bridge, LaunchOptions, Session,
    provision::{self, Asset, Installation, Runtime},
    session,
};
use crate::{
    detector::{EngineKind, Game, UnityBackend},
    state::SharedState,
};
use std::io;

const PLUGIN: &str = "BepInEx/plugins/UniversalCheatsUnityBridge.dll";
/// Read by the plugin if the game restarts without our environment.
const SESSION: &str = "BepInEx/plugins/UniversalCheatsUnityBridge.session";
/// Removes a faulty BepInEx hook. It must run before BepInEx installs its hooks.
const PATCHER: &str = "BepInEx/patchers/UniversalCheatsUnityPatcher.dll";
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
    use std::{fs, io::Write};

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
            let files = deploy(&game, None, plugins(b"plugin"), "/a").unwrap();
            assert!(deploy(&game, None, plugins(b"collision"), "/a").is_err());
            assert_eq!(fs::read(root.join(PLUGIN)).unwrap(), b"plugin");
            assert_eq!(fs::read(root.join(PATCHER)).unwrap(), b"plugin");
            assert_eq!(fs::read(root.join(SESSION)).unwrap(), b"/a");
            drop(files);
            assert!(!root.join(PLUGIN).exists() && !root.join(PATCHER).exists());
            assert_eq!(fs::read(root.join(&core_path)).unwrap(), b"loader");
        }
    }
}
