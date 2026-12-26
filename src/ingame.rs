//! The app's side of the overlay inside the game. A game in exclusive full
//! screen hides every other window, so our library draws our picture inside the
//! game. The trainer window stays hidden and is only painted, and the library
//! passes on keyboard and mouse. Windows and Direct3D 9 so far.

#[path = "../bridges_src/ingame/src/protocol.rs"]
mod protocol;

use eframe::egui::{self, Event, Key, Modifiers, PointerButton, RawInput, ViewportCommand};
use std::{
    io,
    path::{Path, PathBuf},
    sync::atomic::Ordering::{Acquire, Relaxed, Release},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE},
    System::{
        Memory::{
            CreateFileMappingW, FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
            PAGE_READWRITE, UnmapViewOfFile,
        },
        Threading::{IsWow64Process, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    },
    UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
};

/// Empty if the app was built without them.
const LIBRARY_32: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ingame32.dll"));
const LIBRARY_64: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ingame64.dll"));

/// The memory shared with the library in one game.
struct Link {
    pid: u32,
    mapping: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
}

impl Link {
    fn new(pid: u32) -> io::Result<Self> {
        // SAFETY: a mapping of our own, or the one which a library in this game
        // still holds from an earlier run of the app.
        unsafe {
            let mapping = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                std::ptr::null(),
                PAGE_READWRITE,
                0,
                protocol::SIZE as u32,
                protocol::name(pid).as_ptr(),
            );
            if mapping.is_null() {
                return Err(io::Error::last_os_error());
            }
            let view = MapViewOfFile(mapping, FILE_MAP_ALL_ACCESS, 0, 0, protocol::SIZE);
            if view.Value.is_null() {
                CloseHandle(mapping);
                return Err(io::Error::last_os_error());
            }
            let link = Self { pid, mapping, view };
            let header = link.header();
            header.open.store(0, Relaxed);
            header.tail.store(header.head.load(Relaxed), Relaxed);
            header.version.store(protocol::VERSION, Release);
            Ok(link)
        }
    }

    fn header(&self) -> &protocol::Header {
        // SAFETY: mapped for as long as `self`, and all fields are atomic.
        unsafe { &*(self.view.Value as *const protocol::Header) }
    }

    fn size(&self) -> [u32; 2] {
        let header = self.header();
        [
            header.game_width.load(Relaxed),
            header.game_height.load(Relaxed),
        ]
    }

    /// Hands over a picture, if the library is done with the one before.
    fn show(&self, image: &egui::ColorImage) {
        let header = self.header();
        let frame = header.frame.load(Relaxed);
        let [width, height] = image.size.map(|side| side as u32);
        if header.taken.load(Relaxed) != frame
            || !(1..=protocol::MAX_WIDTH).contains(&width)
            || !(1..=protocol::MAX_HEIGHT).contains(&height)
        {
            return;
        }
        // SAFETY: the mapping has room for the largest picture, and the library
        // does not read while `taken` equals `frame`.
        let pixels = unsafe {
            std::slice::from_raw_parts_mut(
                self.view.Value.cast::<u8>().add(protocol::PIXELS),
                image.pixels.len() * 4,
            )
        };
        for (to, from) in pixels.as_chunks_mut::<4>().0.iter_mut().zip(&image.pixels) {
            *to = [from.b(), from.g(), from.r(), from.a()];
        }
        header.width.store(width, Relaxed);
        header.height.store(height, Relaxed);
        header.frame.store(frame.wrapping_add(1).max(1), Release);
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.header().open.store(0, Relaxed);
        // SAFETY: made by `new`.
        unsafe {
            UnmapViewOfFile(self.view);
            CloseHandle(self.mapping);
        }
    }
}

fn is_32_bit(pid: u32) -> io::Result<bool> {
    // SAFETY: the handle is closed, and the flag is valid for the call.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut wow = 0;
        let ok = IsWow64Process(process, &mut wow);
        CloseHandle(process);
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(wow != 0)
    }
}

/// Writes the library where the game can load it from.
fn library(narrow: bool) -> io::Result<PathBuf> {
    let (bytes, name) = if narrow {
        (LIBRARY_32, "universalcheats_ingame32.dll")
    } else {
        (LIBRARY_64, "universalcheats_ingame64.dll")
    };
    if bytes.is_empty() {
        return Err(io::Error::other(
            "This build has no overlay for full screen games.",
        ));
    }
    let folder = dirs::data_local_dir()
        .ok_or_else(|| io::Error::other("No folder for application data."))?
        .join("UniversalCheats/ingame");
    std::fs::create_dir_all(&folder)?;
    let path = folder.join(name);
    if std::fs::read(&path).ok().as_deref() != Some(bytes) {
        std::fs::write(&path, bytes)?;
    }
    Ok(path)
}

/// Loads the library into the game, if it draws with Direct3D 9.
fn attach(pid: u32) -> io::Result<Option<Link>> {
    let modules = crate::inject::modules(pid)?;
    if !modules.iter().any(|(name, _)| name == "d3d9.dll") {
        return Ok(None);
    }
    let path = library(is_32_bit(pid)?)?;
    let link = Link::new(pid)?;
    crate::inject::inject(pid, &path)?;
    Ok(Some(link))
}

fn key(code: i32) -> Option<Key> {
    Some(match code {
        0x08 => Key::Backspace,
        0x09 => Key::Tab,
        0x0D => Key::Enter,
        0x1B => Key::Escape,
        0x20 => Key::Space,
        0x21 => Key::PageUp,
        0x22 => Key::PageDown,
        0x23 => Key::End,
        0x24 => Key::Home,
        0x25 => Key::ArrowLeft,
        0x26 => Key::ArrowUp,
        0x27 => Key::ArrowRight,
        0x28 => Key::ArrowDown,
        0x2D => Key::Insert,
        0x2E => Key::Delete,
        0x30..=0x39 | 0x41..=0x5A => {
            return Key::from_name(&char::from(code as u8).to_string());
        }
        0x60..=0x69 => return Key::from_name(&(code - 0x60).to_string()),
        0x70..=0x87 => return Key::from_name(&format!("F{}", code - 0x6F)),
        // The same places that global-hotkey reserves for them.
        0x6B => Key::Plus,
        0x6D | 0xBD => Key::Minus,
        0x6E | 0xBE => Key::Period,
        0x6F | 0xBF => Key::Slash,
        0xBA => Key::Semicolon,
        0xBB => Key::Equals,
        0xBC => Key::Comma,
        0xC0 => Key::Backtick,
        0xDB => Key::OpenBracket,
        0xDC => Key::Backslash,
        0xDD => Key::CloseBracket,
        _ => return None,
    })
}

/// Turns what the library saw into input of egui. `scale` turns pixels of the
/// game into points of our window.
fn translate(
    (kind, a, b): (i32, i32, i32),
    scale: egui::Vec2,
    pointer: &mut egui::Pos2,
    modifiers: &mut Modifiers,
) -> Option<Event> {
    Some(match kind {
        protocol::MOVE => {
            *pointer = egui::pos2(a as f32 * scale.x, b as f32 * scale.y);
            Event::PointerMoved(*pointer)
        }
        protocol::BUTTON => Event::PointerButton {
            pos: *pointer,
            button: match a {
                0 => PointerButton::Primary,
                1 => PointerButton::Secondary,
                _ => PointerButton::Middle,
            },
            pressed: b == 1,
            modifiers: *modifiers,
        },
        protocol::WHEEL => Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0., a as f32 / 120.),
            modifiers: *modifiers,
        },
        protocol::KEY => {
            let down = b == 1;
            match a {
                0x10 => modifiers.shift = down,
                0x11 => (modifiers.ctrl, modifiers.command) = (down, down),
                0x12 => modifiers.alt = down,
                _ => {}
            }
            Event::Key {
                key: key(a)?,
                physical_key: None,
                pressed: down,
                repeat: false,
                modifiers: *modifiers,
            }
        }
        protocol::TEXT => {
            let typed = char::from_u32(a as u32).filter(|c| !c.is_control())?;
            Event::Text(typed.to_string())
        }
        _ => return None,
    })
}

#[derive(Default)]
pub(crate) struct Host {
    exe: Option<PathBuf>,
    link: Option<Link>,
    looked: Option<Instant>,
    /// Games for which it failed, to not try them for ever.
    failed: Vec<u32>,
    system: sysinfo::System,
    open: bool,
    pointer: egui::Pos2,
    modifiers: Modifiers,
    resized: Option<Instant>,
}

impl Host {
    /// Keeps the library in the running game. Cheap to call every frame.
    pub fn follow(&mut self, exe: Option<&Path>) {
        if self.exe.as_deref() != exe {
            self.exe = exe.map(Into::into);
            (self.link, self.looked, self.open) = (None, None, false);
            self.failed.clear();
        }
        let Some(exe) = &self.exe else { return };
        if self
            .looked
            .is_some_and(|at| at.elapsed() < Duration::from_secs(2))
        {
            return;
        }
        self.looked = Some(Instant::now());
        let Ok(exe) = exe.canonicalize() else { return };
        let pids = crate::steam::processes(&mut self.system, &exe);
        if self.link.as_ref().is_some_and(|l| pids.contains(&l.pid)) {
            return;
        }
        self.link = None;
        for pid in pids {
            if self.failed.contains(&pid) {
                continue;
            }
            match attach(pid) {
                Ok(Some(link)) => {
                    crate::log(format_args!("Full screen overlay loaded into game {pid}."));
                    self.link = Some(link);
                    break;
                }
                Ok(None) => {}
                Err(error) => {
                    crate::log(format_args!("No full screen overlay: {error}"));
                    self.failed.push(pid);
                }
            }
        }
    }

    /// Whether the game is in front in exclusive full screen, so that only a
    /// picture drawn by itself can be seen.
    pub fn covers_screen(&self) -> bool {
        let Some(link) = &self.link else { return false };
        if link.header().fullscreen.load(Relaxed) == 0 || link.size().contains(&0) {
            return false;
        }
        let mut pid = 0;
        // SAFETY: any window handle is allowed, and the pointer is valid.
        unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut pid) };
        pid == link.pid
    }

    /// Feeds egui with the input from the game, and takes its picture.
    pub fn input(&mut self, ctx: &egui::Context, raw: &mut RawInput) {
        let Some(link) = &self.link else { return };
        let header = link.header();
        raw.events.retain(|event| match event {
            Event::Screenshot { image, .. } => {
                link.show(image);
                false
            }
            _ => true,
        });
        let head = header.head.load(Acquire);
        let mut tail = header.tail.load(Relaxed);
        if self.open {
            let points = ctx.screen_rect().size();
            let [width, height] = link.size().map(|side| side.max(1) as f32);
            let scale = egui::vec2(points.x / width, points.y / height);
            // Our window has no focus, but the overlay has the keyboard.
            raw.focused = true;
            while tail != head {
                let input = &header.events[tail as usize % protocol::EVENTS];
                let next = (
                    input.kind.load(Relaxed),
                    input.a.load(Relaxed),
                    input.b.load(Relaxed),
                );
                raw.events.extend(translate(
                    next,
                    scale,
                    &mut self.pointer,
                    &mut self.modifiers,
                ));
                tail = tail.wrapping_add(1);
            }
        }
        header.tail.store(head, Release);
    }

    /// Shows or hides the overlay inside the game. Called every frame.
    pub fn frame(&mut self, ctx: &egui::Context, open: bool) {
        let Some(link) = &self.link else { return };
        let header = link.header();
        header.beat.fetch_add(1, Relaxed);
        header.open.store(u32::from(open), Relaxed);
        if !open {
            self.modifiers = Modifiers::NONE;
        }
        self.open = open;
        if !open {
            return;
        }
        let ppp = ctx.pixels_per_point();
        let wanted = link.size().map(|side| side as f32 / ppp);
        let now = ctx.screen_rect().size();
        // The hidden window takes the size of the game's picture.
        if ((now.x - wanted[0]).abs() > 1. || (now.y - wanted[1]).abs() > 1.)
            && self
                .resized
                .is_none_or(|at| at.elapsed() > Duration::from_millis(500))
        {
            self.resized = Some(Instant::now());
            ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
            ctx.send_viewport_cmd(ViewportCommand::Decorations(false));
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(wanted.into()));
        }
        ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
        ctx.request_repaint_after(Duration::from_millis(16));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::KeyCombo;

    #[test]
    fn input_from_the_game_becomes_input_of_egui() {
        let mut pointer = egui::Pos2::ZERO;
        let mut modifiers = Modifiers::NONE;
        let mut next = |input| translate(input, egui::vec2(0.5, 0.5), &mut pointer, &mut modifiers);
        assert_eq!(
            next((protocol::MOVE, 200, 100)),
            Some(Event::PointerMoved(egui::pos2(100., 50.)))
        );
        assert!(matches!(
            next((protocol::BUTTON, 0, 1)),
            Some(Event::PointerButton { pos, pressed: true, button: PointerButton::Primary, .. })
                if pos == egui::pos2(100., 50.)
        ));
        assert_eq!(next((protocol::KEY, 0x11, 1)), None);
        assert!(matches!(
            next((protocol::KEY, 0x41, 1)),
            Some(Event::Key { key: Key::A, modifiers, .. }) if modifiers.command
        ));
        assert_eq!(next((protocol::TEXT, 8, 0)), None);
        assert_eq!(next((protocol::TEXT, 55, 0)), Some(Event::Text("7".into())));
        assert_eq!(key(0x71), Some(Key::F2));
        assert_eq!(key(0x65), Some(Key::Num5));
        // Every key that can open the overlay has to close it in here. Those
        // which are not for text fields stay reserved and need no input.
        for key in Key::ALL {
            for hold in ["", "Ctrl+", "Shift+", "Ctrl+Shift+"] {
                let Ok(combo) = KeyCombo::try_from(format!("{hold}{}", key.name())) else {
                    continue;
                };
                let held = [("Shift", 0x10), ("Ctrl", 0x11)];
                let held = held.map(|(name, code)| (code, hold.contains(name)));
                held.map(|(code, down)| next((protocol::KEY, code, down.into())));
                let found = (0..256).any(|code| {
                    // These change what is held.
                    !(0x10..=0x12).contains(&code)
                        && next((protocol::KEY, code, 1))
                            .and_then(|event| KeyCombo::pressed(&event))
                            .is_some_and(|pressed| pressed == combo)
                });
                assert!(found, "{hold}{key:?}");
            }
        }
    }

    #[test]
    fn a_picture_is_only_replaced_once_it_was_taken() {
        let link = Link::new(std::process::id()).unwrap();
        let header = link.header();
        let image = egui::ColorImage::new(
            [2, 1],
            vec![egui::Color32::from_rgba_premultiplied(1, 2, 3, 4); 2],
        );
        link.show(&image);
        link.show(&image);
        assert_eq!(header.frame.load(Relaxed), 1);
        // SAFETY: the two pixels written above.
        let written = unsafe {
            std::slice::from_raw_parts(link.view.Value.cast::<u8>().add(protocol::PIXELS), 4)
        };
        assert_eq!(written, [3, 2, 1, 4]);
        header.taken.store(1, Relaxed);
        link.show(&image);
        assert_eq!(header.frame.load(Relaxed), 2);
    }
}
