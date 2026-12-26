//! A small log on disk. The Windows version has no console, so launch and
//! overlay problems would otherwise leave no trace.

use std::{
    fmt,
    io::Write,
    time::{SystemTime, UNIX_EPOCH},
};

/// The log starts over beyond this.
const LIMIT: u64 = 512 * 1024;

/// Prints a line and, on a desktop, appends it to `universalcheats.log` beside
/// the settings. The time is UTC.
pub fn log(line: fmt::Arguments) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let day = now.as_secs() % 86_400;
    let text = format!(
        "{:02}:{:02}:{:02}.{:03}Z {line}",
        day / 3600,
        day / 60 % 60,
        day % 60,
        now.subsec_millis()
    );
    eprintln!("{text}");
    #[cfg(not(target_os = "android"))]
    if !cfg!(test)
        && let Some(folder) = dirs::config_dir().map(|dir| dir.join("UniversalCheats"))
        && std::fs::create_dir_all(&folder).is_ok()
    {
        let path = folder.join("universalcheats.log");
        let full = path.metadata().is_ok_and(|m| m.len() > LIMIT);
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(!full)
            .write(true)
            .truncate(full)
            .open(path);
        if let Ok(mut file) = file {
            let _ = writeln!(file, "{text}");
        }
    }
}
