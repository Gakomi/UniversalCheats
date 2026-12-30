use super::{
    injector::{publish_new, stage, unchanged},
    mv_mz, rgss,
};
use crate::detector::{Game, Scripts};
use std::{
    fs, io,
    net::TcpListener,
    path::{Path, PathBuf},
};

pub(super) fn backup_path(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(".rpgmcheats.bak");
    name.into()
}

fn entry(game: &Game) -> Option<&Path> {
    match &game.scripts {
        Scripts::Plugins { registry, .. } => Some(registry),
        Scripts::Html(file) | Scripts::Rgss(file) | Scripts::Packed(file) => Some(file),
        Scripts::Unavailable
        | Scripts::RenPy(_)
        | Scripts::Unity
        | Scripts::Godot
        | Scripts::Genome
        | Scripts::Sims4
        | Scripts::Memory
        | Scripts::Unreal => None,
    }
}

pub fn has_backup(game: &Game) -> bool {
    #[cfg(not(target_os = "android"))]
    let game = &*super::sims4::located(game);
    super::provision::pending(game) || entry(game).is_some_and(|p| backup_path(p).is_file())
}

pub fn restore_backup(game: &Game) -> io::Result<()> {
    let _guard = TcpListener::bind(("127.0.0.1", rgss::PORT)).map_err(|e| {
        io::Error::other(format!(
            "Cannot reserve bridge port {}. Close other sessions first: {e}",
            rgss::PORT
        ))
    })?;
    #[cfg(not(target_os = "android"))]
    let game = &*super::sims4::located(game);
    if super::provision::pending(game) {
        return super::provision::recover(game);
    }
    recover_if_needed(game, true)
}

fn read_game_file(game: &Game, path: &Path) -> io::Result<Vec<u8>> {
    let meta = path.symlink_metadata()?;
    if !meta.is_file()
        || meta.len() > rgss::limit(game)
        || !path.canonicalize()?.starts_with(&game.root)
    {
        return Err(io::Error::other(format!(
            "Unsafe recovery path or file too large: {}",
            path.display()
        )));
    }
    fs::read(path)
}

// Keep unexpected edits beside the original on explicit user recovery.
fn preserve(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut name = path.as_os_str().to_owned();
    name.push(".before-recovery");
    let copy = PathBuf::from(name);
    if copy.try_exists()? {
        return unchanged(&copy, bytes);
    }
    publish_new(stage(path, bytes)?, &copy)?;
    Ok(())
}

// Caller holds the shared MV/MZ and RGSS listener for the entire operation.
pub(super) fn recover_if_needed(game: &Game, manual: bool) -> io::Result<()> {
    let Some(file) = entry(game) else {
        return Ok(());
    };
    let backup = backup_path(file);
    if !backup.try_exists()? {
        return if manual {
            Err(io::Error::other("Backup no longer exists."))
        } else {
            Ok(())
        };
    }
    // Android cannot enumerate processes in GameNative's private sandbox.
    #[cfg(target_os = "android")]
    if !manual {
        return Err(io::Error::other(
            "Close the game in its container, then restore the backup.",
        ));
    }
    #[cfg(not(target_os = "android"))]
    let exe = game.executable.as_deref().ok_or_else(|| {
        io::Error::other("Select the game executable to check whether it is running.")
    })?;
    #[cfg(not(target_os = "android"))]
    if crate::steam::running(&mut sysinfo::System::new(), exe) {
        return Err(io::Error::other(
            "Backup found. Close the running game before recovery.",
        ));
    }
    let original = read_game_file(game, &backup)?;
    let current = read_game_file(game, file)?;
    let plugin_dir = match &game.scripts {
        Scripts::Plugins { directory, .. } => Some(directory.as_path()),
        Scripts::Html(_) => file.parent(),
        _ => None,
    };
    let expected = if let Some(dir) = plugin_dir {
        if dir.is_symlink() {
            return Err(io::Error::other(
                "Refusing to clean a symlinked bridge directory.",
            ));
        }
        let patched = mv_mz::patch(&original, matches!(game.scripts, Scripts::Html(_)))?;
        current == original || current == patched
    } else {
        rgss::matches_backup(game, &original, &current)?
    };
    let plugin = plugin_dir.map(|dir| dir.join("RpgmCheatsBridge.js"));
    let source = match &plugin {
        Some(path) if path.try_exists()? || path.is_symlink() => Some(read_game_file(game, path)?),
        _ => None,
    };
    let foreign = source.as_deref().is_some_and(|s| !mv_mz::is_bridge(s));
    if !manual && (!expected || foreign) {
        return Err(io::Error::other(format!(
            "Backup conflict: files changed since injection. Manual recovery saves changed files as .before-recovery before restoring {}.",
            backup.display()
        )));
    }
    if !expected {
        preserve(file, &current)?;
    }
    if let (Some(path), Some(bytes)) = (&plugin, &source) {
        if foreign {
            preserve(path, bytes)?;
        }
        unchanged(path, bytes)?;
    }
    unchanged(file, &current)?;
    unchanged(&backup, &original)?;
    // Keep the backup until the last operation so an interrupted recovery can retry.
    if let (Some(path), Some(_)) = (plugin, source) {
        fs::remove_file(path)?;
    }
    fs::rename(&backup, file)?;
    eprintln!("Restored stale bridge backup: {}", file.display());
    Ok(())
}
