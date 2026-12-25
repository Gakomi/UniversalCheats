//! Shows the trainer above a running game without taking the focus from it.
//!
//! Many games minimize themselves when another window gets the focus, Unity ones
//! even in borderless mode ("Visible In Background" is off). So above a game of
//! X11 or XWayland, the window opens with `override_redirect`: the window manager
//! shows it above everything and never activates it, like a menu. Such a window
//! gets clicks but no keys. A keyboard grab brings those while the trainer is
//! open, and ends with it. Programs see a grab as such (`NotifyGrab`) and not as
//! a loss of the focus. Wine also stops holding the pointer until it ends.
//!
//! A second, passive state is a small window with an empty input shape, for
//! values and messages the player looks at while the game gets every key and
//! click. Notification windows cannot do this: KWin shows them below a game in
//! full screen, and gives the focus to most other types.
//!
//! Games that draw through Wayland are not known to X11, and Gamescope arranges
//! windows itself. Both get the normal window.
use std::time::{Duration, Instant};
use winit::raw_window_handle::{
    HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle,
};
use x11_dl::xlib;
use x11rb::{
    connection::Connection,
    errors::ReplyError,
    protocol::{
        randr::ConnectionExt as _,
        shape::{ConnectionExt as _, SK, SO},
        xproto::{
            Atom, AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ClipOrdering,
            ConfigureWindowAux, ConnectionExt as _, EventMask, MapState, StackMode,
        },
    },
    rust_connection::RustConnection,
};

/// `WM_STATE` of a minimized window.
const ICONIC: u32 = 3;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Area {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

impl Area {
    fn holds(&self, x: i32, y: i32) -> bool {
        (self.x..self.x + self.width).contains(&x) && (self.y..self.y + self.height).contains(&y)
    }

    fn covers(&self, other: &Self) -> bool {
        self.overlap(other) == Some(*other)
    }

    fn overlap(&self, other: &Self) -> Option<Self> {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        let width = (self.x + self.width).min(other.x + other.width) - x;
        let height = (self.y + self.height).min(other.y + other.height) - y;
        (width > 0 && height > 0).then_some(Self {
            x,
            y,
            width,
            height,
        })
    }
}

/// Where the trainer opens: the screen of the game, without panels unless the
/// game covers them.
fn place(game: Area, screens: &[Area], work: Option<Area>) -> Option<Area> {
    let (x, y) = (game.x + game.width / 2, game.y + game.height / 2);
    let screen = screens.iter().find(|s| s.holds(x, y)).or(screens.first())?;
    let free = work.filter(|_| !game.covers(screen));
    Some(free.and_then(|w| w.overlap(screen)).unwrap_or(*screen))
}

/// The distance of the small window from the edges of the screen.
const MARGIN: i32 = 28;

/// The upper right corner of `area`.
fn corner(area: Area, width: i32, height: i32) -> Area {
    let width = width.clamp(1, (area.width - 2 * MARGIN).max(1));
    let height = height.clamp(1, (area.height - 2 * MARGIN).max(1));
    Area {
        x: area.x + area.width - width - MARGIN,
        y: area.y + MARGIN,
        width,
        height,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    /// Hidden, or a normal window.
    Closed,
    /// Takes clicks, and keys once `grabbed`.
    Used,
    /// A small window for the player to look at. The game gets all input.
    Watched { width: i32, height: i32 },
}

pub struct Above {
    x: RustConnection,
    root: u32,
    window: u32,
    active: Atom,
    work: Atom,
    state: Atom,
    xlib: xlib::Xlib,
    /// The connection of winit. Keys only arrive there if it owns the grab.
    display: *mut xlib::Display,
    mode: Mode,
    /// The window of the game, or what was active in its place.
    game: Option<u32>,
    grabbed: bool,
}

impl Above {
    pub fn new(handles: &(impl HasWindowHandle + HasDisplayHandle)) -> Option<Self> {
        let RawWindowHandle::Xlib(window) = handles.window_handle().ok()?.as_raw() else {
            return None;
        };
        let RawDisplayHandle::Xlib(display) = handles.display_handle().ok()?.as_raw() else {
            return None;
        };
        let (x, screen) = x11rb::connect(None).ok()?;
        let root = x.setup().roots.get(screen)?.root;
        let atom = |name: &str| {
            Some(
                x.intern_atom(false, name.as_bytes())
                    .ok()?
                    .reply()
                    .ok()?
                    .atom,
            )
        };
        Some(Self {
            root,
            window: window.window as u32,
            active: atom("_NET_ACTIVE_WINDOW")?,
            work: atom("_NET_WORKAREA")?,
            state: atom("WM_STATE")?,
            xlib: xlib::Xlib::open().ok()?,
            display: display.display?.as_ptr().cast(),
            x,
            mode: Mode::Closed,
            game: None,
            grabbed: false,
        })
    }

    fn numbers(&self, window: u32, name: Atom) -> Vec<u32> {
        let property = self
            .x
            .get_property(false, window, name, AtomEnum::ANY, 0, 64);
        let reply = property.ok().and_then(|p| p.reply().ok());
        reply
            .and_then(|r| r.value32().map(Iterator::collect))
            .unwrap_or_default()
    }

    /// The window of another program that is active, if it belongs to X11.
    pub fn active(&self) -> Option<u32> {
        let active = self.numbers(self.root, self.active).first().copied();
        active.filter(|window| *window != 0 && *window != self.window)
    }

    pub fn is_minimized(&self, window: u32) -> bool {
        self.numbers(window, self.state).first() == Some(&ICONIC)
    }

    /// Asks the window manager to bring a minimized game back.
    pub fn restore(&self, window: u32) {
        if !self.is_minimized(window) {
            return;
        }
        // 2 is for tools which act for the user, so it is not refused.
        let message = ClientMessageEvent::new(32, window, self.active, [2, 0, 0, 0, 0]);
        let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
        let _ = self.x.send_event(false, self.root, mask, message);
        let _ = self.x.flush();
    }

    fn area(&self, window: u32) -> Option<Area> {
        let size = self.x.get_geometry(window).ok()?.reply().ok()?;
        let at = self.x.translate_coordinates(window, self.root, 0, 0).ok()?;
        let at = at.reply().ok()?;
        Some(Area {
            x: at.dst_x.into(),
            y: at.dst_y.into(),
            width: size.width.into(),
            height: size.height.into(),
        })
    }

    fn screens(&self) -> Vec<Area> {
        let monitors = self.x.randr_get_monitors(self.root, true).ok();
        let monitors = monitors.and_then(|m| m.reply().ok());
        let mut screens: Vec<_> = monitors
            .into_iter()
            .flat_map(|m| m.monitors)
            .map(|m| Area {
                x: m.x.into(),
                y: m.y.into(),
                width: m.width.into(),
                height: m.height.into(),
            })
            .collect();
        screens.extend(self.area(self.root).filter(|_| screens.is_empty()));
        screens
    }

    /// The window manager has let go of our window, so it may change its kind.
    fn is_free(&self) -> bool {
        let free = || {
            let tree = self.x.query_tree(self.window).ok()?.reply().ok()?;
            let window = self.x.get_window_attributes(self.window).ok()?;
            let window = window.reply().ok()?;
            Some(tree.parent == self.root && window.map_state == MapState::UNMAPPED)
        };
        free() == Some(true)
    }

    fn exists(&self, window: u32) -> bool {
        let window = self.x.get_window_attributes(window).ok();
        window.is_some_and(|w| w.reply().is_ok())
    }

    /// Where to open for the current game.
    fn place(&self) -> Option<Area> {
        let work = self.numbers(self.root, self.work);
        let work = work.first_chunk::<4>().map(|w| Area {
            x: w[0] as i32,
            y: w[1] as i32,
            width: w[2] as i32,
            height: w[3] as i32,
        });
        let screens = self.screens();
        let game = self.game.and_then(|game| self.area(game));
        place(game.or(screens.first().copied())?, &screens, work)
    }

    /// Prepares the hidden window for a place above the game. If this is not
    /// possible, it stays a normal window.
    pub fn open(&mut self) -> bool {
        if self.mode == Mode::Used {
            return true;
        }
        let Some(game) = self.active() else {
            return false;
        };
        let start = Instant::now();
        while self.mode == Mode::Closed && !self.is_free() {
            if start.elapsed() > Duration::from_millis(250) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        self.game = Some(game);
        self.place().is_some_and(|area| self.show(area, Mode::Used))
    }

    /// Leaves only a small window of this size in pixels. Returns false if it
    /// has no place, as while the player uses another window than the game.
    pub fn watch(&mut self, width: i32, height: i32) -> bool {
        let active = self.active();
        if !self.game.is_some_and(|game| self.exists(game)) {
            self.game = active;
        }
        if active != self.game || self.mode == Mode::Closed && !self.is_free() {
            return false;
        }
        let mode = Mode::Watched { width, height };
        self.mode == mode
            || self
                .place()
                .is_some_and(|area| self.show(corner(area, width, height), mode))
    }

    fn show(&mut self, area: Area, mode: Mode) -> bool {
        let done = self
            .managed(false)
            .and_then(|()| self.clickable(mode == Mode::Used))
            .and_then(|()| self.arrange(area));
        // Also makes `close` clean up after an error.
        self.mode = mode;
        done.inspect_err(|e| eprintln!("The overlay cannot open above the game: {e}"))
            .is_ok()
    }

    /// Gives the keyboard back. The window is a normal one when it is shown
    /// again. Returns whether it was above the game.
    pub fn close(&mut self) -> bool {
        if std::mem::replace(&mut self.mode, Mode::Closed) == Mode::Closed {
            return false;
        }
        if std::mem::take(&mut self.grabbed) {
            // SAFETY: as in `keep`.
            unsafe {
                (self.xlib.XUngrabKeyboard)(self.display, xlib::CurrentTime);
                (self.xlib.XFlush)(self.display);
            }
        }
        if let Err(e) = self.managed(true).and_then(|()| self.clickable(true)) {
            eprintln!("The overlay stays above other windows: {e}");
        }
        true
    }

    pub fn is_open(&self) -> bool {
        self.mode != Mode::Closed
    }

    /// To be called in every frame. Returns false if another window than the
    /// game is active by now, for example after Alt+Tab.
    pub fn keep(&mut self) -> bool {
        if self.mode != Mode::Used {
            return true;
        }
        if self.active() != self.game {
            return false;
        }
        // The key that opened the trainer may still be held down, and the window
        // may not be there yet. Both refuse the grab, so try again.
        if !self.grabbed {
            // SAFETY: winit keeps the connection open while its event loop runs,
            // and this is called from inside of it.
            self.grabbed = unsafe {
                (self.xlib.XGrabKeyboard)(
                    self.display,
                    self.window.into(),
                    xlib::False,
                    xlib::GrabModeAsync,
                    xlib::GrabModeAsync,
                    xlib::CurrentTime,
                ) == xlib::GrabSuccess
            };
        }
        true
    }

    /// Above the game, but without the keyboard so far.
    pub fn is_waiting(&self) -> bool {
        self.mode == Mode::Used && !self.grabbed
    }

    // All of these wait for the answer. The next request comes from winit, whose
    // connection the server could otherwise serve first.

    fn managed(&self, managed: bool) -> Result<(), ReplyError> {
        let change = ChangeWindowAttributesAux::new().override_redirect(u32::from(!managed));
        self.x
            .change_window_attributes(self.window, &change)?
            .check()
    }

    fn clickable(&self, clickable: bool) -> Result<(), ReplyError> {
        let (set, input) = (SO::SET, SK::INPUT);
        if clickable {
            self.x
                .shape_mask(set, input, self.window, 0, 0, x11rb::NONE)?
                .check()
        } else {
            let order = ClipOrdering::UNSORTED;
            self.x
                .shape_rectangles(set, input, order, self.window, 0, 0, &[])?
                .check()
        }
    }

    fn arrange(&self, area: Area) -> Result<(), ReplyError> {
        let place = ConfigureWindowAux::new()
            .x(area.x)
            .y(area.y)
            .width(area.width as u32)
            .height(area.height as u32)
            .stack_mode(StackMode::ABOVE);
        self.x.configure_window(self.window, &place)?.check()
    }
}

#[test]
fn the_trainer_opens_on_the_screen_of_the_game() {
    let area = |x, y, width, height| Area {
        x,
        y,
        width,
        height,
    };
    let screens = [area(0, 0, 1920, 1080), area(1920, 0, 2560, 1440)];
    let work = Some(area(0, 0, 4480, 1400));
    let at = |game| place(game, &screens, work).unwrap();
    // Full screen: also above the panels.
    assert_eq!(at(screens[1]), screens[1]);
    assert_eq!(at(screens[0]), screens[0]);
    // In a window: next to them.
    assert_eq!(at(area(2000, 100, 1280, 720)), area(1920, 0, 2560, 1400));
    // Partly outside, and without a known screen.
    assert_eq!(at(area(-900, 0, 1000, 700)), screens[0]);
    assert_eq!(place(screens[0], &[], None), None);
    assert_eq!(
        place(area(10, 10, 100, 100), &screens[..1], None),
        Some(screens[0])
    );

    assert_eq!(
        corner(screens[1], 400, 300),
        area(1920 + 2560 - 428, 28, 400, 300)
    );
    assert!(screens[1].covers(&corner(screens[1], 9000, 9000)));
}
