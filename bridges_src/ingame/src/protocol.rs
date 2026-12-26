//! What the app and the library in the game share. The memory is made by the
//! app, one for each game process, and holds a `Header` and then one picture.

use std::sync::atomic::{AtomicI32, AtomicU32};

pub const VERSION: u32 = 1;
pub const EVENTS: usize = 512;
pub const MAX_WIDTH: u32 = 3840;
pub const MAX_HEIGHT: u32 = 2160;
/// Where the picture starts: rows of BGRA pixels, alpha premultiplied.
pub const PIXELS: usize = 16 * 1024;
#[allow(dead_code)] // For the app, which includes this file.
pub const SIZE: usize = PIXELS + MAX_WIDTH as usize * MAX_HEIGHT as usize * 4;

/// The mouse is at `a`, `b`, in pixels of the game's picture.
pub const MOVE: i32 = 1;
/// Button `a` (0 left, 1 right, 2 middle) is now down if `b` is 1.
pub const BUTTON: i32 = 2;
/// The wheel turned by `a`, 120 for one step.
pub const WHEEL: i32 = 3;
/// The key with the virtual key code `a` is now down if `b` is 1.
pub const KEY: i32 = 4;
/// The character `a` was typed.
pub const TEXT: i32 = 5;

#[repr(C)]
pub struct Input {
    pub kind: AtomicI32,
    pub a: AtomicI32,
    pub b: AtomicI32,
}

#[repr(C)]
pub struct Header {
    pub version: AtomicU32,
    // Written by the app.
    /// 1 while the overlay is to be seen.
    pub open: AtomicU32,
    /// Goes on while the app is alive.
    pub beat: AtomicU32,
    /// Counts the pictures.
    pub frame: AtomicU32,
    pub width: AtomicU32,
    pub height: AtomicU32,
    /// Events read so far.
    pub tail: AtomicU32,
    // Written by the library.
    /// The last picture it took over, so the next can be written.
    pub taken: AtomicU32,
    pub game_width: AtomicU32,
    pub game_height: AtomicU32,
    /// 1 if the game is in exclusive full screen.
    pub fullscreen: AtomicU32,
    /// Counts the frames of the game.
    pub presents: AtomicU32,
    /// Events written so far.
    pub head: AtomicU32,
    pub events: [Input; EVENTS],
}

const _: () = assert!(size_of::<Header>() <= PIXELS);

/// The name of the memory for the game with this process ID.
pub fn name(pid: u32) -> Vec<u16> {
    format!("Local\\UniversalCheatsOverlay{pid}\0")
        .encode_utf16()
        .collect()
}
