//! Shows the trainer above a running game without taking the focus from it.
//!
//! Many games minimize themselves when another window gets the focus, Unity ones
//! even in borderless mode ("Visible In Background" is off). So above a game of
//! X11 or XWayland, the window opens inside of a frame with `override_redirect`:
//! the window manager shows it above everything and never activates it, like a
//! menu. Such a window gets clicks but no keys. A keyboard grab brings those while
//! the trainer is open, and ends with it. Programs see a grab as such
//! (`NotifyGrab`) and not as a loss of the focus. Wine also stops holding the
//! pointer until it ends.
//!
//! The window of the trainer must never have `override_redirect` itself. KWin
//! listens to such a window directly, and does so for as long as it exists. Once
//! it is a normal one again, KWin hears twice that it hid the window, takes the
//! second time for a wish of the program and lets go of it: minimized after a
//! game, the trainer was gone from the taskbar and Alt+Tab, but still running.
//!
//! A second, passive state is a small window with an empty input shape, for
//! values and messages the player looks at while the game gets every key and
//! click. Notification windows cannot do this: KWin shows them below a game in
//! full screen, and gives the focus to most other types.
//!
//! X11 does not know games that draw through Wayland. This works above them as
//! long as the window manager names something in their place, as KWin does.
//! Gamescope arranges windows itself and gets the normal window.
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
            Atom, AtomEnum, ClientMessageEvent, ClipOrdering, ConfigureWindowAux,
            ConnectionExt as _, CreateWindowAux, EventMask, MapState, StackMode,
            UNMAP_NOTIFY_EVENT, UnmapNotifyEvent, WindowClass,
        },
    },
    rust_connection::RustConnection,
};

/// `WM_STATE` of a window that the window manager has let go of, and of a
/// minimized one.
const WITHDRAWN: u32 = 0;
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
    /// Holds the window above a game. The window manager never takes it over.
    frame: u32,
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
        Self::of(window.window as u32, display.display?.as_ptr().cast())
    }

    fn of(window: u32, display: *mut xlib::Display) -> Option<Self> {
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
        // Of the same kind, or the window could not be translucent in there.
        let kind = x.get_window_attributes(window).ok()?.reply().ok()?;
        let depth = x.get_geometry(window).ok()?.reply().ok()?.depth;
        let frame = x.generate_id().ok()?;
        let looks = CreateWindowAux::new()
            .background_pixel(0)
            .border_pixel(0)
            .colormap(kind.colormap)
            .override_redirect(1);
        let class = WindowClass::INPUT_OUTPUT;
        x.create_window(
            depth,
            frame,
            root,
            0,
            0,
            1,
            1,
            0,
            class,
            kind.visual,
            &looks,
        )
        .ok()?
        .check()
        .ok()?;
        Some(Self {
            root,
            window,
            frame,
            active: atom("_NET_ACTIVE_WINDOW")?,
            work: atom("_NET_WORKAREA")?,
            state: atom("WM_STATE")?,
            xlib: xlib::Xlib::open().ok()?,
            display,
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

    /// The window of another program that is active, if it belongs to X11. For
    /// all others, KWin names one window of its own. It will do as well, and is
    /// how the trainer opens above a game that draws through Wayland.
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
        self.tell(message);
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

    /// To be called when the window is hidden. The window manager has already
    /// done so to a minimized one and does not notice that we do it as well, so
    /// it would stay in the taskbar. ICCCM 4.1.4 has this message for it.
    pub fn withdraw(&self) {
        if self.is_minimized(self.window) {
            self.tell(UnmapNotifyEvent {
                response_type: UNMAP_NOTIFY_EVENT,
                sequence: 0,
                event: self.root,
                window: self.window,
                from_configure: false,
            });
        }
    }

    /// The window manager has let go of our hidden window, so it may move.
    fn is_free(&self) -> bool {
        let free = || {
            let tree = self.x.query_tree(self.window).ok()?.reply().ok()?;
            let window = self.x.get_window_attributes(self.window).ok()?;
            let window = window.reply().ok()?;
            Some(tree.parent == self.root && window.map_state == MapState::UNMAPPED)
        };
        let state = self.numbers(self.window, self.state).first().copied();
        free() == Some(true) && state.is_none_or(|state| state == WITHDRAWN)
    }

    /// Sends a message to the window manager.
    fn tell(&self, message: impl Into<[u8; 32]>) {
        let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
        let _ = self.x.send_event(false, self.root, mask, message);
        let _ = self.x.flush();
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
            .clickable(mode == Mode::Used)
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
        if let Err(e) = self.release() {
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

    fn clickable(&self, clickable: bool) -> Result<(), ReplyError> {
        let (set, input) = (SO::SET, SK::INPUT);
        if clickable {
            self.x
                .shape_mask(set, input, self.frame, 0, 0, x11rb::NONE)?
                .check()
        } else {
            let order = ClipOrdering::UNSORTED;
            self.x
                .shape_rectangles(set, input, order, self.frame, 0, 0, &[])?
                .check()
        }
    }

    /// Shows the frame at this place, and in it our window once winit shows it.
    fn arrange(&self, area: Area) -> Result<(), ReplyError> {
        let size = ConfigureWindowAux::new()
            .width(area.width as u32)
            .height(area.height as u32);
        let place = size.x(area.x).y(area.y).stack_mode(StackMode::ABOVE);
        self.x.configure_window(self.frame, &place)?.check()?;
        if self.mode == Mode::Closed {
            self.x
                .reparent_window(self.window, self.frame, 0, 0)?
                .check()?;
        }
        // Only in there, as the window manager would answer it otherwise.
        self.x.configure_window(self.window, &size)?.check()?;
        self.x.map_window(self.frame)?.check()
    }

    /// Takes our window out of the frame, hidden. The window manager would take
    /// over a visible one before winit hides it.
    fn release(&self) -> Result<(), ReplyError> {
        let at = self.area(self.frame);
        let (x, y) = at.map_or((0, 0), |at| (at.x as i16, at.y as i16));
        self.x.unmap_window(self.frame)?.check()?;
        self.x.unmap_window(self.window)?.check()?;
        self.x
            .reparent_window(self.window, self.root, x, y)?
            .check()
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

/// Plays the parts of winit, a game and the user in front of a real window
/// manager. Only KWin is known to lose windows that had `override_redirect`.
#[test]
#[ignore = "requires X11 or XWayland with a window manager"]
fn the_window_stays_managed_after_a_game() {
    let (x, screen) = x11rb::connect(None).unwrap();
    let root = x.setup().roots[screen].root;
    let atom = |name: &str| {
        let atom = x.intern_atom(false, name.as_bytes()).unwrap();
        atom.reply().unwrap().atom
    };
    let (clients, change) = (atom("_NET_CLIENT_LIST"), atom("WM_CHANGE_STATE"));
    let create = || {
        let window = x.generate_id().unwrap();
        let (class, looks) = (WindowClass::INPUT_OUTPUT, CreateWindowAux::new());
        x.create_window(0, window, root, 0, 0, 400, 300, 0, class, 0, &looks)
            .unwrap()
            .check()
            .unwrap();
        window
    };
    let map = |window| x.map_window(window).unwrap().check().unwrap();
    let unmap = |window| x.unmap_window(window).unwrap().check().unwrap();
    let wait = |what: &str, done: &dyn Fn() -> bool| {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(5), "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let window = create();
    let library = xlib::Xlib::open().unwrap();
    // SAFETY: stays open until the end of the process.
    let display = unsafe { (library.XOpenDisplay)(std::ptr::null()) };
    let mut above = Above::of(window, display).unwrap();
    const NORMAL: u32 = 1;
    fn has(above: &Above, window: u32, state: u32) -> bool {
        above.numbers(window, above.state).first() == Some(&state)
    }
    let managed = |above: &Above| above.numbers(root, clients).contains(&window);
    let minimize = |above: &Above| {
        above.tell(ClientMessageEvent::new(32, window, change, [3, 0, 0, 0, 0]));
        wait("minimized", &|| has(above, window, ICONIC));
    };

    map(window);
    wait("shown", &|| has(&above, window, NORMAL));
    // The user may have minimized the trainer before the game hides it.
    for minimized in [false, true, false] {
        let game = create();
        map(game);
        wait("game", &|| has(&above, game, NORMAL));
        above.tell(ClientMessageEvent::new(
            32,
            game,
            above.active,
            [2, 0, 0, 0, 0],
        ));
        wait("game is active", &|| above.active() == Some(game));
        if minimized {
            minimize(&above);
        }
        above.withdraw();
        unmap(window);
        // The overlay, a message, and the overlay again.
        for round in 0..3 {
            if round == 1 {
                let start = Instant::now();
                while !above.watch(200, 50) {
                    assert!(start.elapsed() < Duration::from_secs(5));
                    std::thread::sleep(Duration::from_millis(20));
                }
            } else {
                assert!(above.open());
            }
            map(window);
            let kind = x.get_window_attributes(window).unwrap().reply().unwrap();
            assert!(kind.map_state == MapState::VIEWABLE && !kind.override_redirect);
            assert!(above.keep() && above.active() == Some(game));
            assert!(!managed(&above));
            assert!(above.close() && !above.close());
            unmap(window);
        }
        x.destroy_window(game).unwrap().check().unwrap();
        map(window);
        wait("back after the game", &|| has(&above, window, NORMAL));
        for _ in 0..2 {
            minimize(&above);
            // Time for a second notice.
            std::thread::sleep(Duration::from_millis(300));
            assert!(managed(&above), "the window manager let go of the window");
            assert!(has(&above, window, ICONIC));
            above.restore(window);
            wait("restored", &|| has(&above, window, NORMAL));
            assert!(managed(&above));
        }
    }
}
