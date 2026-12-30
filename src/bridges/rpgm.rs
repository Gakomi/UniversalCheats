use super::{Bridge, LaunchOptions, Session, session};
use crate::{
    detector::{Game, Scripts},
    state::SharedState,
};
use std::io;

pub(super) struct RpgMaker;

impl Bridge for RpgMaker {
    fn connect(
        &self,
        game: &Game,
        state: SharedState,
        options: &LaunchOptions,
    ) -> io::Result<Session> {
        let mode = match game.scripts {
            Scripts::Unavailable
            | Scripts::Godot
            | Scripts::Genome
            | Scripts::Sims4
            | Scripts::Memory
            | Scripts::RenPy(_)
            | Scripts::Unity
            | Scripts::Unreal => {
                return Err(io::Error::other("Missing RPG Maker scripts."));
            }
            Scripts::Rgss(_) | Scripts::Packed(_) => session::Mode::Rgss,
            Scripts::Plugins { .. } | Scripts::Html(_) => session::Mode::Plugins,
        };
        session::launch_and_connect(game, state, options, mode)
    }
}
