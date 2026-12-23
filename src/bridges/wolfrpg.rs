//! WOLF has no script loader and can refuse to start with an old copy running.
use super::{Bridge, LaunchOptions, Session, generic_memory};
use crate::{detector::Game, state::SharedState};
use std::io;

pub(super) struct WolfRpg;

impl Bridge for WolfRpg {
    fn connect(
        &self,
        game: &Game,
        state: SharedState,
        options: &LaunchOptions,
    ) -> io::Result<Session> {
        #[cfg(target_os = "linux")]
        if let Some((_, reason)) = generic_memory::strays(game).into_iter().next() {
            return Err(reason);
        }
        generic_memory::GenericMemory.connect(game, state, options)
    }
}
