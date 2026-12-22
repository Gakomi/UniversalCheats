mod injector;
mod launcher;
mod mv_mz;
mod recovery;
mod renpy;
mod rgss;
mod rpgm;
mod session;
mod unity;
mod unreal;
pub use unity::availability as unity_availability;
pub use unreal::availability as unreal_availability;

use crate::{
    detector::{self, EngineKind, Game},
    state::SharedState,
};
pub use launcher::LaunchOptions;
#[cfg(target_os = "linux")]
pub use launcher::{Runner, proton_scripts};
pub use recovery::{has_backup, restore_backup};
pub use session::{Edit, Session};
use std::io;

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
        EngineKind::Unity(_) => Some(&unity::Unity),
    }
}

// Both the interactive launcher and Steam --wrap enter here. Selection may be stale.
pub fn launch_and_connect(
    game: &Game,
    state: SharedState,
    options: &LaunchOptions,
) -> io::Result<Session> {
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
    let bridge = bridge_for(game.engine).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::Unsupported,
            "Detection only: no bridge available for this engine.",
        )
    })?;
    bridge.connect(game, state, options)
}

#[cfg(test)]
mod tests;
