use super::{Bridge, LaunchOptions, Session, session};
use crate::{
    detector::{Game, Scripts},
    state::SharedState,
};
use std::{
    fs,
    io::{self, Write},
    path::PathBuf,
};

pub(super) struct RenPy;

impl Bridge for RenPy {
    fn connect(
        &self,
        game: &Game,
        state: SharedState,
        options: &LaunchOptions,
    ) -> io::Result<Session> {
        session::launch_and_connect(game, state, options, session::Mode::RenPy)
    }
}

const SOURCE: &str = "00_universal_cheats_bridge.rpy";
const COMPILED: &str = "00_universal_cheats_bridge.rpyc";
const TEMPLATE: &str = include_str!("renpy.rpy");

pub(super) fn script(token: &str, permanent: bool) -> String {
    TEMPLATE
        .replace("__SESSION__", token)
        .replace("__PERMANENT__", if permanent { "True" } else { "False" })
}

// Keep originals outside game/ so the Ren'Py loader cannot execute the backups.
pub(super) struct Installation {
    directory: PathBuf,
    backup: PathBuf,
    original: Vec<&'static str>,
    source: String,
    installed: bool,
    active: bool,
}

impl Installation {
    pub(super) fn install(game: &Game, token: &str) -> io::Result<Self> {
        let Scripts::RenPy(dir) = &game.scripts else {
            return Err(io::Error::other("Missing Ren'Py game directory."));
        };
        if !dir.symlink_metadata()?.is_dir() || dir.canonicalize()?.parent() != Some(&game.root) {
            return Err(io::Error::other("Expected a local Ren'Py game directory."));
        }
        let backup = game.root.join(".universalcheats-renpy-backup");
        fs::create_dir(&backup).map_err(|e| {
            io::Error::other(format!(
                "Cannot reserve {}. Check for an interrupted session before continuing: {e}",
                backup.display()
            ))
        })?;
        let mut files = Self {
            directory: dir.clone(),
            backup,
            original: Vec::new(),
            source: script(token, false),
            installed: false,
            active: true,
        };
        for name in [SOURCE, COMPILED] {
            let path = dir.join(name);
            match path.symlink_metadata() {
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
                Ok(meta) if !meta.is_file() => {
                    return Err(io::Error::other("Unexpected Ren'Py bridge file type."));
                }
                Ok(_) => {}
            }
            fs::rename(path, files.backup.join(name))?;
            files.original.push(name);
        }
        let mut out = fs::File::create_new(dir.join(SOURCE))?;
        if let Err(e) = out.write_all(files.source.as_bytes()) {
            drop(out);
            fs::remove_file(dir.join(SOURCE))?;
            return Err(e);
        }
        files.installed = true;
        Ok(files)
    }

    pub(super) fn restore(&mut self) -> io::Result<()> {
        if !std::mem::take(&mut self.active) {
            return Ok(());
        }
        if self.installed {
            let source = self.directory.join(SOURCE);
            if source.try_exists()? && fs::read(&source)? != self.source.as_bytes() {
                return Err(io::Error::other(format!(
                    "Ren'Py bridge changed externally. Originals retained in {}",
                    self.backup.display()
                )));
            }
            for name in [COMPILED, SOURCE] {
                match fs::remove_file(self.directory.join(name)) {
                    Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                    _ => {}
                }
            }
        }
        for name in &self.original {
            let target = self.directory.join(name);
            if target.try_exists()? {
                return Err(io::Error::other(format!(
                    "Restore conflict at {}",
                    target.display()
                )));
            }
            fs::rename(self.backup.join(name), target)?;
        }
        fs::remove_dir(&self.backup)
    }
}

impl Drop for Installation {
    fn drop(&mut self) {
        if let Err(e) = self.restore() {
            eprintln!("Ren'Py cleanup incomplete: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detector::detect;

    #[test]
    fn restores_original_source_and_bytecode_on_drop() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("game");
        fs::create_dir(&dir).unwrap();
        fs::create_dir(temp.path().join("renpy")).unwrap();
        fs::write(dir.join(SOURCE), "original").unwrap();
        fs::write(dir.join(COMPILED), [0, 1, 255]).unwrap();
        let game = detect(temp.path()).unwrap();
        let installation = Installation::install(&game, "/test").unwrap();
        assert!(
            fs::read_to_string(dir.join(SOURCE))
                .unwrap()
                .contains("/test")
        );
        assert!(!dir.join(COMPILED).exists());
        assert!(Installation::install(&game, "/other").is_err());
        fs::write(dir.join(COMPILED), "fresh").unwrap();
        drop(installation);
        assert_eq!(fs::read_to_string(dir.join(SOURCE)).unwrap(), "original");
        assert_eq!(fs::read(dir.join(COMPILED)).unwrap(), [0, 1, 255]);
        fs::remove_file(dir.join(COMPILED)).unwrap();
        fs::create_dir(dir.join(COMPILED)).unwrap();
        assert!(Installation::install(&game, "/test").is_err());
        assert_eq!(fs::read_to_string(dir.join(SOURCE)).unwrap(), "original");
    }

    #[test]
    fn disconnect_removes_temporary_files() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("game");
        fs::create_dir(&dir).unwrap();
        fs::create_dir(temp.path().join("renpy")).unwrap();
        fs::write(dir.join("story.rpy"), "").unwrap();
        let game = detect(temp.path()).unwrap();
        let mut files = Installation::install(&game, "/test").unwrap();
        fs::write(dir.join(COMPILED), "generated").unwrap();
        files.restore().unwrap();
        files.restore().unwrap();
        assert!(!dir.join(COMPILED).exists() && !dir.join(SOURCE).exists());
        assert!(!files.backup.exists());
    }
}
