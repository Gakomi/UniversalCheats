use super::{Bridge, LaunchOptions, Session, injector, session};
use crate::{detector::Game, state::SharedState};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

const SCRIPT: &[u8] = include_bytes!("../../bridges_src/unreal/Scripts/main.lua");
const ENABLED: &[u8] = include_bytes!("../../bridges_src/unreal/enabled.txt");
const NAME: &str = "UniversalCheatsUEBridge";

pub(super) struct Unreal;

impl Bridge for Unreal {
    fn connect(
        &self,
        game: &Game,
        state: SharedState,
        options: &LaunchOptions,
    ) -> io::Result<Session> {
        #[cfg(not(target_os = "android"))]
        if options.steam_id.is_some() {
            return Err(io::Error::other(
                "Use direct launch or Steam --wrap for Unreal.",
            ));
        }
        availability(game)?;
        session::launch_and_connect(game, state, options, session::Mode::Unreal)
    }
}

fn destination(game: &Game) -> io::Result<PathBuf> {
    let exe = game
        .executable
        .as_ref()
        .filter(|p| {
            p.is_file()
                && p.to_string_lossy()
                    .to_ascii_lowercase()
                    .ends_with("-win64-shipping.exe")
        })
        .ok_or_else(|| io::Error::other("Select the game's *-Win64-Shipping.exe."))?;
    if exe.canonicalize()? != *exe || !exe.starts_with(&game.root) {
        return Err(io::Error::other(
            "Expected a shipping executable inside the game.",
        ));
    }
    let bin = exe.parent().unwrap();
    for base in [bin.join("ue4ss"), bin.join("UE4SS"), bin.to_owned()] {
        let mods = base.join("Mods");
        if base.join("UE4SS.dll").is_file()
            && mods.is_dir()
            && !base.is_symlink()
            && !mods.is_symlink()
            && mods.canonicalize()?.starts_with(&game.root)
        {
            return Ok(mods.join(NAME));
        }
    }
    Err(io::Error::other(
        "Requires existing UE4SS.dll, Mods/ and LuaSocket (socket.core) in the game's UE4SS environment.",
    ))
}

pub fn availability(game: &Game) -> io::Result<()> {
    if cfg!(target_os = "android") {
        return Err(io::Error::other("Unreal requires desktop UE4SS."));
    }
    destination(game).map(drop)
}

// Only recover a complete, byte-identical installation from this build.
fn remove_owned(dir: &Path) -> io::Result<()> {
    let scripts = dir.join("Scripts");
    if dir.is_symlink()
        || scripts.is_symlink()
        || dir.canonicalize()? != dir
        || scripts.canonicalize()? != scripts
        || fs::read_dir(dir)?.count() != 2
        || fs::read_dir(&scripts)?.count() != 1
    {
        return Err(io::Error::other(format!(
            "Unexpected mod contents; inspect {}",
            dir.display()
        )));
    }
    let script = scripts.join("main.lua");
    let enabled = dir.join("enabled.txt");
    injector::unchanged(&script, SCRIPT)?;
    injector::unchanged(&enabled, ENABLED)?;
    fs::remove_file(enabled)?;
    fs::remove_file(script)?;
    fs::remove_dir(scripts)?;
    fs::remove_dir(dir)
}

pub(super) struct Installation(Option<PathBuf>);

impl Installation {
    pub(super) fn install(game: &Game) -> io::Result<Self> {
        let dir = destination(game)?;
        #[cfg(not(target_os = "android"))]
        if crate::steam::running(
            &mut sysinfo::System::new(),
            game.executable.as_ref().unwrap(),
        ) {
            return Err(io::Error::other(
                "Close the running game before installing or recovering the mod.",
            ));
        }
        if dir.try_exists()? {
            remove_owned(&dir)?;
        }
        let tmp = tempfile::tempdir_in(dir.parent().unwrap())?;
        fs::create_dir(tmp.path().join("Scripts"))?;
        fs::write(tmp.path().join("Scripts/main.lua"), SCRIPT)?;
        fs::write(tmp.path().join("enabled.txt"), ENABLED)?;
        fs::rename(tmp.path(), &dir)?;
        Ok(Self(Some(dir)))
    }
    pub(super) fn restore(&mut self) -> io::Result<()> {
        if let Some(dir) = self.0.take() {
            remove_owned(&dir)?;
        }
        Ok(())
    }
}

impl Drop for Installation {
    fn drop(&mut self) {
        if let Err(e) = self.restore() {
            eprintln!("Unreal cleanup: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recovers_only_unchanged_mod() {
        let temp = tempfile::tempdir().unwrap();
        let bin = temp.path().join("Example/Binaries/Win64");
        fs::create_dir_all(temp.path().join("Engine/Binaries")).unwrap();
        fs::create_dir_all(bin.join("ue4ss/Mods")).unwrap();
        fs::write(bin.join("Example-Win64-Shipping.exe"), "").unwrap();
        let game = crate::detector::detect(temp.path()).unwrap();
        assert!(Installation::install(&game).is_err());
        fs::write(bin.join("ue4ss/UE4SS.dll"), "original").unwrap();
        let dir = destination(&game).unwrap();
        let mut stale = Installation::install(&game).unwrap();
        stale.0.take();
        drop(Installation::install(&game).unwrap());
        assert!(!dir.exists());
        let mut files = Installation::install(&game).unwrap();
        fs::write(dir.join("Scripts/main.lua"), "changed").unwrap();
        assert!(files.restore().is_err());
        assert!(Installation::install(&game).is_err());
        assert_eq!(fs::read(dir.join("Scripts/main.lua")).unwrap(), b"changed");
        assert_eq!(fs::read(bin.join("ue4ss/UE4SS.dll")).unwrap(), b"original");
    }
}
