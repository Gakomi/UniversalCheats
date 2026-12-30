//! The two generations of the engine. Which one a game uses is seen from its
//! code, not from its name.
#[cfg(target_pointer_width = "64")]
use crate::classic::{Classic, Exports};
use crate::{
    bridge::World,
    memory::Image,
    runtime::{Hunt, Runtime},
};
use std::sync::Arc;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

pub const UNKNOWN: &str = "This version of the game is not known yet. Please report it.";

#[derive(Clone)]
pub enum Engine {
    /// Risen 2, Risen 3, ELEX and ELEX II.
    Runtime(Arc<Hunt>),
    /// Risen.
    #[cfg(target_pointer_width = "64")]
    Classic(Arc<Exports>),
}

impl Engine {
    /// Some games decrypt their code first, so only once they have a window.
    pub fn find() -> Option<Self> {
        // SAFETY: null stands for the program itself.
        let program = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let found = Image::at(program)
            .and_then(Hunt::new)
            .map(|hunt| Self::Runtime(Arc::new(hunt)));
        #[cfg(target_pointer_width = "64")]
        let found = found.or_else(|| Some(Self::Classic(Arc::new(Exports::find()?))));
        found
    }

    pub fn world(&self) -> Box<dyn World + Send> {
        match self {
            Self::Runtime(hunt) => Box::new(Runtime::new(hunt.clone())),
            #[cfg(target_pointer_width = "64")]
            Self::Classic(exports) => Box::new(Classic::new(exports.clone())),
        }
    }

    /// Whether the player has to be found in the memory, which takes a while.
    pub fn searching(&self) -> bool {
        match self {
            Self::Runtime(hunt) => hunt.wanted(),
            #[cfg(target_pointer_width = "64")]
            Self::Classic(_) => false,
        }
    }

    pub fn search(&self) {
        match self {
            Self::Runtime(hunt) => hunt.search(),
            #[cfg(target_pointer_width = "64")]
            Self::Classic(_) => (),
        }
    }
}
