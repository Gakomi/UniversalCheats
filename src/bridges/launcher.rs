#[cfg(not(target_os = "android"))]
use crate::detector::Game;
#[cfg(not(target_os = "android"))]
use std::{io, process::Command};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{Runner, proton_scripts};
#[cfg(target_os = "linux")]
pub(super) use linux::{override_dll, release_pipes, through_script};

#[derive(Default, Clone)]
pub struct LaunchOptions {
    /// Live overlay shortcuts, mirrored to bridges that listen for keys.
    pub settings: crate::config::SharedSettings,
    #[cfg(not(target_os = "android"))]
    pub wrapped: Vec<std::ffi::OsString>,
    #[cfg(not(target_os = "android"))]
    pub steam_id: Option<u32>,
    /// The address that starts the game through the Epic Games Launcher.
    #[cfg(not(target_os = "android"))]
    pub epic: Option<String>,
    #[cfg(target_os = "android")]
    pub handoff: String,
    #[cfg(target_os = "linux")]
    pub runner: Runner,
    #[cfg(target_os = "linux")]
    pub text: String,
}

#[cfg(not(target_os = "android"))]
pub(super) fn details(cmd: &Command) -> String {
    // User-supplied arguments and unrelated environment variables may contain secrets.
    let mut text = format!("Launch: {}", cmd.get_program().to_string_lossy());
    if let Some(verb) = cmd.get_args().next()
        && (verb == "run" || verb == "waitforexitandrun")
    {
        text.push_str(&format!(" {}", verb.to_string_lossy()));
    }
    if let Some(dir) = cmd.get_current_dir() {
        text.push_str(&format!("\nWorking directory: {}", dir.display()));
    }
    for (key, value) in cmd.get_envs() {
        if (key == "STEAM_COMPAT_CLIENT_INSTALL_PATH"
            || key == "STEAM_COMPAT_DATA_PATH"
            || key == "WINEPREFIX"
            || key == "SteamAppId"
            || key == "WINEDLLOVERRIDES")
            && let Some(value) = value
        {
            text.push_str(&format!(
                "\n{}={}",
                key.to_string_lossy(),
                value.to_string_lossy()
            ));
        }
    }
    text
}

#[cfg(not(target_os = "android"))]
pub(super) fn command(game: &Game, _options: &LaunchOptions) -> io::Result<Command> {
    if let Some((program, args)) = _options.wrapped.split_first() {
        let mut command = Command::new(program);
        command.args(args);
        return Ok(command);
    }
    if let Some(id) = _options.steam_id {
        return Ok(crate::steam::command(id));
    }
    if let Some(url) = &_options.epic {
        return crate::launchers::open_epic(url);
    }
    let exe = game
        .executable
        .as_ref()
        .ok_or_else(|| io::Error::other("Choose the game executable."))?;
    if !exe.is_file() {
        return Err(io::Error::other(format!(
            "Missing game executable: {}",
            exe.display()
        )));
    }
    let mut cmd = Command::new(exe);
    #[cfg(target_os = "linux")]
    {
        if let Some(crate::detector::Runtime::WineOrProton { steam_library }) = game.runtime() {
            cmd = linux::windows_command(game, _options, steam_library)?;
            // Only Proton has a verb before the executable; Wine has no arguments yet.
            let proton = cmd.get_args().next().is_some();
            cmd.arg(exe);
            linux::apply_options(&mut cmd, &_options.text)?;
            if proton {
                linux::configure_proton(&mut cmd, &game.root)?;
                if game.scripts == crate::detector::Scripts::Memory {
                    cmd = linux::in_steam_runtime(cmd, &game.root);
                }
            }
        } else {
            if game.engine == crate::detector::EngineKind::RenPy {
                linux::allow_renpy(exe, &game.root)?;
            }
            linux::apply_options(&mut cmd, &_options.text)?;
        }
    }
    // Without its app ID a Steam game exits and asks Steam to start it again,
    // which loses the session. Launch options still have the last word.
    if let Some((id, _)) = crate::steam::installed(&game.root) {
        for key in ["SteamAppId", "SteamGameId"] {
            if !cmd.get_envs().any(|(k, _)| k == key) {
                cmd.env(key, id.to_string());
            }
        }
    }
    // A program found deeper in the game may expect to start in its own folder.
    let folder = exe
        .parent()
        .filter(|_| game.engine.memory_only() || game.scripts == crate::detector::Scripts::Genome);
    cmd.current_dir(folder.unwrap_or(&game.root));
    Ok(cmd)
}

/// Injected Steam games fail without the client, and restart if it is missing.
#[cfg(not(target_os = "android"))]
pub(super) fn require_steam(game: &Game, options: &LaunchOptions) -> io::Result<()> {
    if options.wrapped.is_empty()
        && crate::steam::installed(&game.root).is_some()
        && !crate::steam::client_running()
    {
        return Err(io::Error::other(
            "Start Steam first. This is a Steam game; offline mode is fine.",
        ));
    }
    Ok(())
}
