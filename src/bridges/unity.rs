use super::{Bridge, LaunchOptions, Session, injector, session};
use crate::{
    detector::{EngineKind, Game, UnityBackend},
    state::SharedState,
};
use std::{fs, io, path::PathBuf};

const DLL: &str = "UniversalCheatsUnityBridge.dll";
const MONO: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/mono.dll"));
const IL2CPP: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/il2cpp.dll"));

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
        availability(game)?;
        session::launch_and_connect(game, state, options, session::Mode::Unity)
    }
}

fn destination(game: &Game) -> io::Result<PathBuf> {
    let core = match game.engine {
        EngineKind::Unity(UnityBackend::Mono) => "BepInEx.dll",
        EngineKind::Unity(UnityBackend::Il2Cpp) => "BepInEx.Unity.IL2CPP.dll",
        _ => return Err(io::Error::other("Unsupported Unity backend.")),
    };
    let loader = game.root.join("BepInEx");
    let plugins = loader.join("plugins");
    let library = loader.join("core").join(core);
    if !library.is_file() || !plugins.is_dir() {
        return Err(io::Error::other(format!(
            "Existing BepInEx required: expected BepInEx/core/{core} and BepInEx/plugins/."
        )));
    }
    if loader.is_symlink()
        || plugins.is_symlink()
        || !plugins.canonicalize()?.starts_with(&game.root)
        || !library.canonicalize()?.starts_with(&game.root)
    {
        return Err(io::Error::other(
            "Expected BepInEx directories inside the selected game.",
        ));
    }
    let file = plugins.join(DLL);
    if file.try_exists()? || file.is_symlink() {
        return Err(io::Error::other(format!(
            "Plugin already exists. Close the game and check {} before launch.",
            file.display()
        )));
    }
    Ok(file)
}

fn plugin(game: &Game) -> io::Result<&'static [u8]> {
    let bytes = match game.engine {
        EngineKind::Unity(UnityBackend::Mono) => MONO,
        EngineKind::Unity(UnityBackend::Il2Cpp) => IL2CPP,
        _ => &[],
    };
    if !bytes.starts_with(b"MZ") {
        return Err(io::Error::other(
            "Unity plugin missing from this build. Build bridges_src/unity with dotnet before building the trainer.",
        ));
    }
    Ok(bytes)
}

pub fn availability(game: &Game) -> io::Result<()> {
    if cfg!(target_os = "android") {
        return Err(io::Error::other(
            "Unity requires a desktop launch with a private session token.",
        ));
    }
    destination(game)?;
    plugin(game)?;
    Ok(())
}

pub(super) struct Installation {
    path: PathBuf,
    bytes: &'static [u8],
    active: bool,
}

impl Installation {
    pub(super) fn install(game: &Game) -> io::Result<Self> {
        Self::publish(game, plugin(game)?)
    }

    fn publish(game: &Game, bytes: &'static [u8]) -> io::Result<Self> {
        let path = destination(game)?;
        injector::publish_new(injector::stage(&path, bytes)?, &path)?;
        Ok(Self {
            path,
            bytes,
            active: true,
        })
    }

    pub(super) fn restore(&mut self) -> io::Result<()> {
        if !self.active {
            return Ok(());
        }
        if self.path.try_exists()? {
            injector::unchanged(&self.path, self.bytes)?;
            fs::remove_file(&self.path).map_err(|e| {
                io::Error::other(format!(
                    "Close the game and remove {}: {e}",
                    self.path.display()
                ))
            })?;
        }
        self.active = false;
        Ok(())
    }
}

impl Drop for Installation {
    fn drop(&mut self) {
        if let Err(e) = self.restore() {
            eprintln!("Unity cleanup incomplete: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detector::detect;

    #[test]
    fn plugin_only_lifecycle_for_both_backends() {
        for (marker, core) in [
            ("Test_Data/Managed/Assembly-CSharp.dll", "BepInEx.dll"),
            ("GameAssembly.dll", "BepInEx.Unity.IL2CPP.dll"),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path();
            fs::create_dir_all(root.join("Test_Data/Managed")).unwrap();
            fs::write(root.join(marker), "").unwrap();
            fs::write(root.join("UnityPlayer.dll"), "").unwrap();
            fs::write(root.join("Test.exe"), "").unwrap();
            fs::write(root.join("UnityCrashHandler64.exe"), "").unwrap();
            let game = detect(root).unwrap();
            assert_eq!(game.executable, Some(game.root.join("Test.exe")));
            assert!(Installation::publish(&game, b"plugin").is_err());
            assert!(!root.join("BepInEx").exists());
            fs::create_dir_all(root.join("BepInEx/core")).unwrap();
            fs::create_dir_all(root.join("BepInEx/plugins")).unwrap();
            let loader = root.join("BepInEx/core").join(core);
            fs::write(&loader, "loader").unwrap();
            let path = destination(&game).unwrap();
            let files = Installation::publish(&game, b"plugin").unwrap();
            assert!(Installation::publish(&game, b"collision").is_err());
            assert_eq!(fs::read(&path).unwrap(), b"plugin");
            drop(files);
            assert!(!path.exists());
            let mut files = Installation::publish(&game, b"plugin").unwrap();
            fs::write(&path, "external").unwrap();
            assert!(files.restore().is_err());
            drop(files);
            assert_eq!(fs::read(&path).unwrap(), b"external");
            assert_eq!(fs::read(&loader).unwrap(), b"loader");
        }
    }
}
