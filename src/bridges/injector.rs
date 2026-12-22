use crate::detector::{Game, Scripts};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

use super::{mv_mz, recovery::backup_path};

pub(super) fn stage(path: &Path, bytes: &[u8]) -> io::Result<NamedTempFile> {
    let mut tmp = NamedTempFile::new_in(path.parent().unwrap())?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    Ok(tmp)
}

pub(super) fn publish_new(tmp: NamedTempFile, path: &Path) -> io::Result<()> {
    #[cfg(not(target_os = "android"))]
    tmp.persist_noclobber(path)?;
    // Emulated shared storage doesn't support hard links or Unix chmod.
    // Finish the exclusive copy before replacing any game files.
    #[cfg(target_os = "android")]
    {
        let mut src = tmp.reopen()?;
        let mut dest = fs::File::create_new(path)?;
        if let Err(e) = io::copy(&mut src, &mut dest).and_then(|_| dest.sync_all()) {
            let _ = fs::remove_file(path);
            return Err(e);
        }
    }
    Ok(())
}

pub(super) fn unchanged(path: &Path, contents: &[u8]) -> io::Result<()> {
    if path.is_symlink() || fs::read(path)? != contents {
        return Err(io::Error::other(format!(
            "File changed externally: {}. Inspect the file and backup before relaunching.",
            path.display()
        )));
    }
    Ok(())
}

pub(super) struct Installation {
    registry: PathBuf,
    backup: PathBuf,
    plugin: PathBuf,
    source: String,
    original: Vec<u8>,
    patched: Vec<u8>,
    created_dir: bool,
    installed: bool,
    owns_plugin: bool,
}

impl Installation {
    pub fn install(game: &Game, url: &str) -> io::Result<Self> {
        let (registry, directory, html) = match &game.scripts {
            Scripts::Plugins {
                registry,
                directory,
            } => (registry, directory.as_path(), false),
            Scripts::Html(index) => (
                index,
                index
                    .parent()
                    .ok_or_else(|| io::Error::other("Missing HTML directory"))?,
                true,
            ),
            _ => return Err(io::Error::other("Live editing requires MV or MZ.")),
        };
        if !registry.is_file() {
            return Err(io::Error::other(format!(
                "Missing game entry file: {}. Select the game folder again.",
                registry.display()
            )));
        }
        if registry.is_symlink()
            || !registry.canonicalize()?.starts_with(&game.root)
            || directory.is_symlink()
        {
            return Err(io::Error::other(
                "Expected a regular entry file and bridge directory inside the game.",
            ));
        }
        let backup = backup_path(registry);
        let plugin = directory.join("RpgmCheatsBridge.js");
        if backup.try_exists()? || plugin.try_exists()? {
            return Err(io::Error::other(format!(
                "Existing bridge or backup found. Check for an active session and inspect {} before retrying.",
                backup.display()
            )));
        }
        let original = fs::read(registry)?;
        let patched = mv_mz::patch(&original, html)?;
        let mut files = Self {
            registry: registry.clone(),
            backup,
            plugin,
            original,
            patched,
            source: mv_mz::PLUGIN.replace("__BRIDGE_URL__", url),
            created_dir: false,
            installed: false,
            owns_plugin: false,
        };
        let staged = stage(registry, &files.patched)?;
        #[cfg(not(target_os = "android"))]
        staged
            .as_file()
            .set_permissions(fs::metadata(registry)?.permissions())?;
        let backup = stage(registry, &files.original)?;
        #[cfg(not(target_os = "android"))]
        backup
            .as_file()
            .set_permissions(fs::metadata(registry)?.permissions())?;
        publish_new(backup, &files.backup)?;
        files.installed = true;
        if !directory.exists() {
            fs::create_dir(directory)?;
            files.created_dir = true;
        }
        publish_new(
            stage(&files.plugin, files.source.as_bytes())?,
            &files.plugin,
        )?;
        files.owns_plugin = true;
        unchanged(registry, &files.original)?;
        staged.persist(registry)?;
        Ok(files)
    }

    pub fn restore(&mut self) -> io::Result<()> {
        if !std::mem::take(&mut self.installed) {
            return Ok(());
        }
        unchanged(&self.backup, &self.original)?;
        if fs::read(&self.registry)? == self.original {
            fs::remove_file(&self.backup)?;
        } else {
            unchanged(&self.registry, &self.patched)?;
            fs::rename(&self.backup, &self.registry)?;
        }
        if self.owns_plugin && self.plugin.try_exists()? {
            unchanged(&self.plugin, self.source.as_bytes())?;
            fs::remove_file(&self.plugin)?;
        }
        if self.created_dir {
            let _ = fs::remove_dir(self.plugin.parent().unwrap());
        }
        Ok(())
    }
}

impl Drop for Installation {
    fn drop(&mut self) {
        if let Err(e) = self.restore() {
            eprintln!("Bridge cleanup: {e}");
        }
    }
}
