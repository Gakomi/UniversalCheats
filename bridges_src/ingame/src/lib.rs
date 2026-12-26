//! Draws the trainer inside a running game, also in exclusive full screen,
//! where no other window can be shown above it. The app loads this library into
//! the game, makes the pictures and takes the input. Direct3D 9 so far.
#![cfg(windows)]

mod draw;
mod input;
mod protocol;

use minhook::MinHook;
use std::{
    ffi::c_void,
    io::Write,
    ptr::null_mut,
    sync::{
        OnceLock,
        atomic::{AtomicU32, Ordering::Relaxed},
    },
};
use winapi::{
    shared::minwindef::{BOOL, DWORD, HINSTANCE, LPVOID, TRUE},
    um::{
        handleapi::CloseHandle,
        libloaderapi::{DisableThreadLibraryCalls, GetModuleHandleA},
        memoryapi::{FILE_MAP_ALL_ACCESS, MapViewOfFile, OpenFileMappingW},
        processthreadsapi::{CreateThread, GetCurrentProcessId},
        synchapi::Sleep,
        sysinfoapi::GetTickCount,
    },
};

pub(crate) fn log(text: std::fmt::Arguments) {
    let Some(folder) = std::env::var_os("APPDATA") else {
        return;
    };
    let path = std::path::Path::new(&folder).join("UniversalCheats/ingame.log");
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "{} {text}", std::process::id());
    }
}

/// The start of the memory shared with the app.
static SHARED: OnceLock<usize> = OnceLock::new();

pub(crate) fn shared() -> Option<&'static protocol::Header> {
    // SAFETY: the view stays mapped, and all its fields are atomic.
    SHARED
        .get()
        .map(|&at| unsafe { &*(at as *const protocol::Header) })
}

/// Whether the overlay is to be seen. An app which stopped answering does not
/// keep the input from the game.
pub(crate) fn open() -> bool {
    static BEAT: AtomicU32 = AtomicU32::new(0);
    static AT: AtomicU32 = AtomicU32::new(0);
    let Some(header) = shared() else {
        return false;
    };
    if header.open.load(Relaxed) == 0 {
        return false;
    }
    let beat = header.beat.load(Relaxed);
    // SAFETY: no arguments.
    let now = unsafe { GetTickCount() };
    if BEAT.swap(beat, Relaxed) != beat {
        AT.store(now, Relaxed);
    }
    now.wrapping_sub(AT.load(Relaxed)) < 2000
}

/// Replaces `target` with `detour` and returns the original.
pub(crate) unsafe fn hook(target: *mut c_void, detour: *mut c_void, what: &str) -> Option<usize> {
    // SAFETY: the detour has the signature of the function at `target`.
    match unsafe { MinHook::create_hook(target, detour) } {
        Ok(original) => Some(original as usize),
        Err(error) => {
            log(format_args!("{what} not hooked: {error:?}"));
            None
        }
    }
}

/// Maps the memory the app has made for this game.
fn connect() -> bool {
    // SAFETY: the name ends with a zero, and the view is never unmapped.
    unsafe {
        let name = protocol::name(GetCurrentProcessId());
        let mapping = OpenFileMappingW(FILE_MAP_ALL_ACCESS, 0, name.as_ptr());
        if mapping.is_null() {
            return false;
        }
        let view = MapViewOfFile(mapping, FILE_MAP_ALL_ACCESS, 0, 0, protocol::PIXELS);
        if view.is_null() {
            CloseHandle(mapping);
            return false;
        }
        let version = (*(view as *const protocol::Header)).version.load(Relaxed);
        if version != protocol::VERSION {
            log(format_args!("The app speaks version {version}."));
            return false;
        }
        let _ = SHARED.set(view as usize);
        draw::remember(mapping as usize);
        true
    }
}

unsafe extern "system" fn start(_: LPVOID) -> DWORD {
    if !(0..100).any(|_| {
        connect() || {
            // SAFETY: waiting on our own thread.
            unsafe { Sleep(100) };
            false
        }
    }) {
        log(format_args!("No app to talk to."));
        return 0;
    }
    // SAFETY: the name ends with a zero.
    if unsafe { GetModuleHandleA(c"d3d9.dll".as_ptr()) }.is_null() {
        log(format_args!("This game does not use Direct3D 9."));
        return 0;
    }
    // SAFETY: called outside of the loader lock.
    unsafe {
        draw::hook_direct3d();
        input::hook_direct_input();
        input::hook_cursor();
        input::hook_xinput();
        match MinHook::enable_all_hooks() {
            Ok(()) => log(format_args!("Hooks enabled.")),
            Err(error) => log(format_args!("Hooks not enabled: {error:?}")),
        }
    }
    0
}

#[unsafe(no_mangle)]
pub extern "system" fn DllMain(library: HINSTANCE, reason: DWORD, _: LPVOID) -> BOOL {
    if reason == 1 {
        // DLL_PROCESS_ATTACH. Direct3D must not be used under the loader lock.
        // SAFETY: the thread runs a function of this library, which stays.
        unsafe {
            DisableThreadLibraryCalls(library);
            log(format_args!("Loaded into the game."));
            CreateThread(null_mut(), 0, Some(start), null_mut(), 0, null_mut());
        }
    }
    TRUE
}
