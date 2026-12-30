mod generic_memory;
#[cfg(not(target_os = "android"))]
mod genome;
mod godot;
mod injector;
mod launcher;
mod mailbox;
mod mv_mz;
pub mod native;
mod provision;
mod recovery;
mod renpy;
mod rgss;
mod rpgm;
mod session;
#[cfg(not(target_os = "android"))]
mod sims4;
mod unity;
mod unreal;
mod unreal_android;
mod wolf_labels;
#[cfg(not(target_os = "android"))]
mod wolfrpg;
#[cfg(not(target_os = "android"))]
pub use provision::Download;
pub use provision::Runtime;

use crate::{
    detector::{self, EngineKind, Game},
    state::SharedState,
};
#[cfg(target_os = "linux")]
pub use generic_memory::{end_strays, strays};
pub use generic_memory::{
    handle::{Handle, Request},
    pointer,
};
pub use launcher::LaunchOptions;
#[cfg(target_os = "linux")]
pub use launcher::{Runner, proton_scripts};
pub use recovery::{has_backup, restore_backup};
#[cfg(not(target_os = "android"))]
pub use session::Reporter;
pub use session::{Edit, Health, Session};
use std::io;
pub use wolf_labels::{DatabaseLabel, database_labels};

/// The loader a Unity or Unreal launch will install, if any is missing.
pub fn runtime_plan(game: &Game) -> io::Result<Option<&'static Runtime>> {
    match game.engine {
        EngineKind::Unity(_) => unity::plan(game),
        EngineKind::Unreal => unreal::plan(game),
        _ => Ok(None),
    }
}

trait Bridge {
    fn connect(
        &self,
        game: &Game,
        state: SharedState,
        options: &LaunchOptions,
    ) -> io::Result<Session>;
}

fn bridge_for(engine: EngineKind) -> Option<&'static dyn Bridge> {
    match engine {
        EngineKind::RpgMaker(_) => Some(&rpgm::RpgMaker),
        EngineKind::RenPy => Some(&renpy::RenPy),
        EngineKind::Unity(detector::UnityBackend::Unknown) => None,
        EngineKind::Unreal => Some(&unreal::Unreal),
        EngineKind::Godot { major: 3 | 4, .. } => Some(&godot::Godot),
        EngineKind::Godot { .. } => None,
        EngineKind::Unity(_) => Some(&unity::Unity),
        #[cfg(not(target_os = "android"))]
        EngineKind::WolfRpg => Some(&wolfrpg::WolfRpg),
        #[cfg(not(target_os = "android"))]
        EngineKind::Genome { bridge: true } => Some(&genome::Genome),
        #[cfg(not(target_os = "android"))]
        EngineKind::Sims4 => Some(&sims4::Sims4),
        #[cfg(not(target_os = "android"))]
        EngineKind::GenericMemory | EngineKind::Unreal3 | EngineKind::Genome { .. } => {
            Some(&generic_memory::GenericMemory)
        }
        #[cfg(target_os = "android")]
        EngineKind::WolfRpg
        | EngineKind::Sims4
        | EngineKind::GenericMemory
        | EngineKind::Unreal3
        | EngineKind::Genome { .. } => None,
        // Only found inside APKs, see `native`.
        EngineKind::Cocos | EngineKind::ChronoTrigger => None,
    }
}

// Both the interactive launcher and Steam --wrap enter here. Selection may be stale.
pub fn launch_and_connect(
    game: &Game,
    state: SharedState,
    options: &LaunchOptions,
) -> io::Result<Session> {
    check_game(game)?;
    let bridge = bridge_for(game.engine).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::Unsupported,
            "Detection only: no bridge available for this engine.",
        )
    })?;
    bridge.connect(game, state, options)
}

fn check_game(game: &Game) -> io::Result<()> {
    if game.has_anticheat
        || detector::scan_anticheat(&game.root).map_err(|e| {
            io::Error::other(format!("Launch blocked: incomplete anti-cheat scan: {e}"))
        })?
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            detector::BLOCKED,
        ));
    }
    Ok(())
}

#[cfg(not(target_os = "android"))]
pub fn attach(game: &Game, state: SharedState) -> io::Result<Session> {
    check_game(game)?;
    if !game.engine.memory_only() {
        return Err(io::Error::other(
            "Attach requires a game whose memory is searched.",
        ));
    }
    let exe = game
        .executable
        .as_deref()
        .ok_or_else(|| io::Error::other("Choose a game executable."))?;
    let process = generic_memory::find(
        &mut sysinfo::System::new(),
        exe,
        generic_memory::Scope::Attach,
    )?
    .ok_or_else(|| {
        io::Error::other("No running copy of the selected game. Use Launch & Connect.")
    })?;
    session::attach(process, exe, state)
}

/// Searches the memory of a game started with `launch_and_connect`, beside its
/// bridge and with a state of its own.
#[cfg(not(target_os = "android"))]
pub fn process_memory(game: &Game, state: SharedState) -> io::Result<Session> {
    check_game(game)?;
    let exe = game
        .executable
        .clone()
        .ok_or_else(|| io::Error::other("Choose the game executable."))?;
    session::beside(exe, state)
}

#[cfg(target_os = "android")]
pub fn process_memory(_: &Game, _: SharedState) -> io::Result<Session> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(all(test, target_os = "linux"))]
mod scan_tests;
#[cfg(test)]
mod tests;
