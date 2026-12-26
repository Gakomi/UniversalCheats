//! Hides the trainer on Windows without making its window invisible.
//!
//! Windows never paints an invisible window, so eframe would stop calling
//! `update`: the overlay shortcut and the end of the game would go unnoticed,
//! while eframe asks for the frame again and again. A window which DWM cloaks
//! is painted as usual, but neither shown nor hit by the mouse.

use std::path::{Path, PathBuf};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND, LPARAM},
    Graphics::Dwm::{DWMWA_CLOAK, DWMWA_CLOAKED, DwmGetWindowAttribute, DwmSetWindowAttribute},
    System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    },
    UI::WindowsAndMessaging::{
        EnumWindows, GWL_EXSTYLE, GetForegroundWindow, GetWindowLongW, GetWindowTextLengthW,
        GetWindowThreadProcessId, HWND_TOPMOST, IsIconic, IsWindow, IsWindowVisible,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetForegroundWindow, SetWindowPos,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    },
};

/// How the overlay takes our window out of the way, and brings it back.
pub(crate) trait Curtain {
    /// `game` gets the keyboard if we have it.
    fn hide(&mut self, game: Option<&Path>);
    fn show(&mut self);
    /// Makes the window topmost, if it is not.
    fn keep_on_top(&mut self);
}

pub(crate) struct Cloak {
    window: HWND,
    /// Who had the keyboard when we took it.
    previous: HWND,
}

impl Cloak {
    /// `window` has to be a window of this process.
    pub(crate) fn new(window: HWND) -> Self {
        Self {
            window,
            previous: std::ptr::null_mut(),
        }
    }

    fn set(&self, cloaked: bool) {
        let value = i32::from(cloaked);
        // SAFETY: the attribute is a BOOL of the given size.
        let result = unsafe {
            DwmSetWindowAttribute(
                self.window,
                DWMWA_CLOAK as u32,
                (&raw const value).cast(),
                size_of_val(&value) as u32,
            )
        };
        if result < 0 {
            crate::log(format_args!("Cannot cloak the window: {result:#x}"));
        }
    }
}

impl Curtain for Cloak {
    fn hide(&mut self, game: Option<&Path>) {
        // SAFETY: no arguments.
        let ours = unsafe { GetForegroundWindow() } == self.window;
        self.set(true);
        // Never take the keyboard from a window the user went to.
        if !ours {
            return;
        }
        let next = game
            .and_then(|exe| find(self.window, |w| belongs_to(w, exe)))
            // SAFETY: any value is allowed.
            .or_else(|| (unsafe { IsWindow(self.previous) } != 0).then_some(self.previous))
            .or_else(|| find(self.window, has_title));
        // SAFETY: a window handle, which may be gone by now.
        if next.is_none_or(|next| unsafe { SetForegroundWindow(next) } == 0) {
            crate::log(format_args!(
                "No window took the keyboard from the trainer."
            ));
        }
    }

    fn show(&mut self) {
        // SAFETY: no arguments.
        let front = unsafe { GetForegroundWindow() };
        if front != self.window {
            self.previous = front;
        }
        self.set(false);
    }

    /// winit's request is lost when it changes the decorations in the same
    /// frame, or while the game has the focus, and winit does not repeat it.
    fn keep_on_top(&mut self) {
        // SAFETY: our own window; only its place in the Z order changes.
        unsafe {
            if GetWindowLongW(self.window, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST == 0 {
                SetWindowPos(
                    self.window,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }
}

fn cloaked(window: HWND) -> bool {
    let mut value = 0u32;
    // SAFETY: the attribute is a DWORD of the given size.
    let result = unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED as u32,
            (&raw mut value).cast(),
            size_of_val(&value) as u32,
        )
    };
    result >= 0 && value != 0
}

/// The topmost window the user can switch to which `wanted` accepts.
fn find(not: HWND, wanted: impl Fn(HWND) -> bool) -> Option<HWND> {
    struct Search<'a> {
        not: HWND,
        wanted: &'a dyn Fn(HWND) -> bool,
        found: Option<HWND>,
    }
    unsafe extern "system" fn visit(window: HWND, data: LPARAM) -> i32 {
        // SAFETY: `data` is the search below, which outlives the enumeration.
        let search = unsafe { &mut *(data as *mut Search) };
        // SAFETY: a window from the enumeration.
        let usable = unsafe {
            window != search.not
                && IsWindowVisible(window) != 0
                && IsIconic(window) == 0
                && GetWindowLongW(window, GWL_EXSTYLE) as u32
                    & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE)
                    == 0
        };
        if usable && !cloaked(window) && (search.wanted)(window) {
            search.found = Some(window);
            return 0;
        }
        1
    }
    let mut search = Search {
        not,
        wanted: &wanted,
        found: None,
    };
    // SAFETY: `visit` only uses the search during this call.
    unsafe { EnumWindows(Some(visit), (&raw mut search) as LPARAM) };
    search.found
}

fn has_title(window: HWND) -> bool {
    // SAFETY: any window handle is allowed.
    unsafe { GetWindowTextLengthW(window) > 0 }
}

fn plain(path: &Path) -> String {
    let text = path.to_string_lossy();
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_lowercase()
}

/// The program of the process which owns the window.
fn program(window: HWND) -> Option<PathBuf> {
    let mut id = 0;
    // SAFETY: the pointer is valid, and the handle is closed below.
    unsafe {
        GetWindowThreadProcessId(window, &mut id);
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        if process.is_null() {
            return None;
        }
        let mut name = [0u16; 32768];
        let mut length = name.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, name.as_mut_ptr(), &mut length);
        CloseHandle(process);
        (ok != 0).then(|| String::from_utf16_lossy(&name[..length as usize]).into())
    }
}

fn belongs_to(window: HWND, exe: &Path) -> bool {
    program(window).is_some_and(|program| plain(&program) == plain(exe))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WS_POPUP, WS_VISIBLE,
    };

    #[test]
    fn a_cloaked_window_stays_visible_so_it_is_still_painted() {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        // SAFETY: a plain window of a system class, destroyed below.
        let window = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP | WS_VISIBLE,
                0,
                0,
                10,
                10,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!window.is_null());
        let mut cloak = Cloak::new(window);
        cloak.hide(None);
        assert!(cloaked(window));
        // SAFETY: the window above.
        assert_ne!(unsafe { IsWindowVisible(window) }, 0);
        cloak.show();
        assert!(!cloaked(window));
        // SAFETY: the window above.
        unsafe { DestroyWindow(window) };
    }

    #[test]
    fn program_paths_compare_like_windows_does() {
        assert_eq!(
            plain(Path::new(r"\\?\C:\Games\A.exe")),
            plain(Path::new(r"c:\games\a.EXE"))
        );
    }
}
