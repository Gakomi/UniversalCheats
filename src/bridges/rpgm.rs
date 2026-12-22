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
            | Scripts::WolfRpg
            | Scripts::RenPy(_)
            | Scripts::Unity
            | Scripts::Unreal => {
                return Err(io::Error::other("Missing RPG Maker scripts."));
            }
            Scripts::Packed(_) => {
                return Err(io::Error::other(
                    "Packed games require an unpacked project.",
                ));
            }
            Scripts::Rgss(_) => session::Mode::Rgss,
            Scripts::Plugins { .. } | Scripts::Html(_) => session::Mode::Plugins,
        };
        session::launch_and_connect(game, state, options, mode)
    }
}
