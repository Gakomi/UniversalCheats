use crate::config::{AppSettings, Binding, KeyCombo, PadCombo, Press, SharedSettings, ToggleKey};
use crate::gamepad::{Capture, Control, Pads, custom_matches};
use eframe::egui::{self, Event, Key, Modifiers, RawInput, ViewportCommand as Cmd, WindowLevel};
use gilrs::{Button, Gilrs};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use std::time::{Duration, Instant};

const KEYS: [&str; 5] = [
    "1234567890-=",
    "qwertyuiop[]",
    "asdfghjkl;'\\",
    "zxcvbnm,./ #",
    "!@$_+{}:\"?&*",
];

#[derive(Default)]
struct Keyboard {
    x: usize,
    y: usize,
    upper: bool,
}

fn key(raw: &mut RawInput, key: Key, shift: bool) {
    for pressed in [true, false] {
        raw.events.push(Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers {
                shift,
                ..Default::default()
            },
        });
    }
}

impl Keyboard {
    fn input(&mut self, button: Button, raw: &mut RawInput) {
        use Button::*;
        match button {
            DPadUp => self.y = (self.y + KEYS.len() - 1) % KEYS.len(),
            DPadDown => self.y = (self.y + 1) % KEYS.len(),
            DPadLeft => self.x = (self.x + 11) % 12,
            DPadRight => self.x = (self.x + 1) % 12,
            North => key(raw, Key::Backspace, false),
            LeftTrigger | RightTrigger => self.upper = !self.upper,
            South => raw.events.push(Event::Text(self.letter(self.x, self.y))),
            _ => {}
        }
    }

    fn letter(&self, x: usize, y: usize) -> String {
        let c = KEYS[y].as_bytes()[x] as char;
        if self.upper {
            c.to_ascii_uppercase()
        } else {
            c
        }
        .to_string()
    }
    fn draw(&self, ctx: &egui::Context) {
        egui::Area::new("pad keyboard".into())
            .anchor(egui::Align2::CENTER_BOTTOM, [0., -8.])
            .order(egui::Order::Foreground)
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.label("A type · Y erase · L1/R1 shift · B close");
                    egui::Grid::new("keys").show(ui, |ui| {
                        for y in 0..KEYS.len() {
                            for x in 0..12 {
                                let mut c = self.letter(x, y);
                                if c == " " {
                                    c = "␣".into()
                                }
                                let mut text = egui::RichText::new(c).monospace().size(19.);
                                if (x, y) == (self.x, self.y) {
                                    text = text.background_color(crate::ui::theme::VIOLET).strong();
                                }
                                ui.add_sized([22., 22.], egui::Label::new(text));
                            }
                            ui.end_row();
                        }
                    });
                });
            });
    }
}

fn combos(combo: PadCombo) -> &'static [&'static [Button]] {
    use Button::*;
    match combo {
        PadCombo::ViewAOrBumpersView => &[&[Select, South], &[LeftTrigger, RightTrigger, Select]],
        PadCombo::ViewA => &[&[Select, South]],
        PadCombo::BumpersView => &[&[LeftTrigger, RightTrigger, Select]],
        PadCombo::Sticks => &[&[LeftThumb, RightThumb]],
        PadCombo::ViewStart => &[&[Select, Start]],
        PadCombo::Disabled | PadCombo::Custom(_) => &[],
    }
}

/// True when `button` completes one of the preset's combinations.
fn chord(combo: PadCombo, button: Button, pressed: impl Fn(Button) -> bool) -> bool {
    combos(combo)
        .iter()
        .any(|set| set.contains(&button) && set.iter().all(|b| pressed(*b)))
}

/// Whether `key`, which was just pressed, completes a shortcut.
fn completes(combo: PadCombo, key: Control, held: &[Control]) -> bool {
    match combo {
        PadCombo::Custom(keys) => custom_matches(keys, held),
        _ => matches!(key, Control::Button(b)
            if chord(combo, b, |k| held.contains(&Control::Button(k)))),
    }
}

/// Whether holding `keys` triggers a shortcut from the settings.
fn collides(combo: PadCombo, keys: &[Control]) -> bool {
    match combo {
        PadCombo::Custom(own) => custom_matches(own, keys),
        _ => combos(combo)
            .iter()
            .any(|set| set.iter().all(|b| keys.contains(&Control::Button(*b)))),
    }
}

/// The keys of pinned values. The system hands them to us instead of the game.
#[derive(Default)]
struct ValueKeys {
    keys: Vec<KeyCombo>,
    pads: Vec<PadCombo>,
    manager: Option<GlobalHotKeyManager>,
    reserved: Vec<HotKey>,
    /// Those the system refused, until the shortcuts change.
    refused: Vec<HotKey>,
}

impl ValueKeys {
    /// On X11 every call waits for up to 50 ms, so ask for all keys at once.
    fn reserve(&mut self, wanted: bool) {
        let keys = self.keys.iter().filter(|_| wanted);
        let mut next: Vec<_> = keys.flat_map(|key| key.hotkeys()).collect();
        next.retain(|key| !self.refused.contains(key));
        if next == self.reserved || cfg!(test) {
            return;
        }
        #[cfg(target_os = "linux")]
        if !*crate::USE_X11 {
            return;
        }
        if self.manager.is_none() {
            self.manager = GlobalHotKeyManager::new().ok();
        }
        let Some(manager) = &self.manager else { return };
        if !self.reserved.is_empty() {
            give_back(manager, &self.reserved);
        }
        if !next.is_empty() && manager.register_all(&next).is_err() {
            // The answer names one of them at most.
            let _ = manager.unregister_all(&next);
            next.retain(|key| match manager.register(*key) {
                Ok(()) => true,
                Err(e) => {
                    eprintln!("Shortcut unavailable: {e}");
                    self.refused.push(*key);
                    false
                }
            });
        }
        self.reserved = next;
    }

    fn of(&self, id: u32) -> Option<KeyCombo> {
        let mut keys = self.keys.iter();
        keys.find(|key| key.hotkeys().iter().any(|key| key.id() == id))
            .copied()
    }

    /// The shortcut that `key` has just completed. `ours` is while the
    /// controller moves around in our window, which needs the single buttons.
    fn pad(&self, key: Control, held: &[Control], ours: bool) -> Option<PadCombo> {
        let mut pads = self.pads.iter().filter(|_| !ours || held.len() > 1);
        pads.find(|pad| completes(**pad, key, held)).copied()
    }
}

/// How long to wait for a game that minimizes itself, or comes back.
#[cfg(target_os = "linux")]
const SETTLED: Duration = Duration::from_secs(2);

const TAKEN: &str = "This shortcut is already used in Settings.";

/// Lets other programs, and our own text fields, have the keys again.
fn give_back(manager: &GlobalHotKeyManager, keys: &[HotKey]) {
    let _ = manager.unregister_all(keys);
    // On X11 the request waits in a buffer, which only the next one sends.
    #[cfg(target_os = "linux")]
    let _ = manager.unregister_all(keys);
}

/// Asks the X server whether the shortcut key is really held down.
#[cfg(target_os = "linux")]
struct KeyState {
    connection: x11rb::rust_connection::RustConnection,
    /// A digit is on the number pad as well.
    codes: Vec<u8>,
}

#[cfg(target_os = "linux")]
impl KeyState {
    fn new(key: ToggleKey) -> Option<Self> {
        use x11rb::{connection::Connection, protocol::xproto::ConnectionExt};
        let (connection, _) = x11rb::connect(None).ok()?;
        let first = connection.setup().min_keycode;
        let count = connection.setup().max_keycode - first + 1;
        let map = connection.get_keyboard_mapping(first, count).ok()?;
        let map = map.reply().ok()?;
        let wanted = key.keysyms();
        let keys = map
            .keysyms
            .chunks(usize::from(map.keysyms_per_keycode).max(1));
        let codes = (first..=u8::MAX).zip(keys);
        let codes = codes.filter(|(_, names)| names.iter().any(|name| wanted.contains(name)));
        let codes: Vec<_> = codes.map(|(code, _)| code).collect();
        (!codes.is_empty()).then_some(Self { connection, codes })
    }

    /// None if the server does not answer.
    fn down(&self) -> Option<bool> {
        use x11rb::protocol::xproto::ConnectionExt;
        let keys = self.connection.query_keymap().ok()?.reply().ok()?.keys;
        let down = |code: &u8| keys[usize::from(code / 8)] >> (code % 8) & 1 == 1;
        Some(self.codes.iter().any(down))
    }

    fn released(&self) -> bool {
        self.down() == Some(false)
    }
}

pub struct Overlay {
    gamescope: bool,
    #[cfg(target_os = "linux")]
    windows: Option<crate::gamescope::Windows>,
    #[cfg(target_os = "linux")]
    aligned: Option<Instant>,
    /// Opens the window above the game without taking the focus.
    #[cfg(target_os = "linux")]
    above: Option<crate::above::Above>,
    /// A controller opened the trainer last.
    by_pad: bool,
    #[cfg(target_os = "linux")]
    engine: Option<crate::detector::EngineKind>,
    /// The game minimizes itself when it loses the focus.
    #[cfg(target_os = "linux")]
    minimizes: bool,
    /// The game that lost the focus to the trainer, and when.
    #[cfg(target_os = "linux")]
    behind: Option<(u32, Instant)>,
    /// Open again above this game once it is back.
    #[cfg(target_os = "linux")]
    reopen: Option<(u32, Instant)>,
    /// Hide as soon as the game has a window to show instead.
    hide_next: bool,
    /// Hides the window while it goes on being painted.
    #[cfg(target_os = "windows")]
    curtain: Option<Box<dyn crate::cloak::Curtain>>,
    /// The program of the running game.
    #[cfg(target_os = "windows")]
    game: Option<std::path::PathBuf>,
    /// The overlay is open above a game.
    #[cfg(target_os = "windows")]
    on_top: bool,
    /// The game fills the screen exclusively, so the overlay is drawn inside it
    /// and our window stays hidden.
    #[cfg(target_os = "windows")]
    ingame: bool,
    /// The user had minimized the window before the game hid it.
    left_minimized: bool,
    pads: Pads,
    pad_error: Option<String>,
    pad: Option<Gilrs>,
    #[cfg(target_os = "linux")]
    pad_init: std::sync::mpsc::Receiver<Result<Gilrs, String>>,
    settings: SharedSettings,
    saved: AppSettings,
    save_error: Option<String>,
    /// The shortcut is reserved, or could be again at once.
    hotkey: Option<(GlobalHotKeyManager, Vec<HotKey>)>,
    /// It is a letter or the like, which our window needs for itself.
    resting: bool,
    speed_key: Option<HotKey>,
    requested_speed: Option<ToggleKey>,
    pub speed_toggle: bool,
    /// When the shortcut was pressed, until its release is reported.
    #[cfg(target_os = "linux")]
    held: Option<Instant>,
    #[cfg(target_os = "linux")]
    key_state: Option<KeyState>,
    /// egui does not know the key, so the X server is asked for it.
    #[cfg(target_os = "linux")]
    key_down: bool,
    /// Key last passed to the system, even if registration failed.
    requested: Option<ToggleKey>,
    values: ValueKeys,
    /// Shortcuts of pinned values that were pressed.
    pub pressed: Vec<Press>,
    capturing: bool,
    /// A key that was pressed for it, but cannot be a shortcut.
    unusable: Option<Key>,
    /// The key or buttons being recorded are for a pinned value.
    for_value: bool,
    /// Those, or why they cannot be used.
    pub recorded: Option<Result<Press, &'static str>>,
    /// Whether keys go to our window.
    focused: bool,
    /// Escape is held, and whether letting go of it closes the overlay.
    escape: Option<bool>,
    /// Hide as soon as the toggle key is let go.
    close: bool,
    keyboard: Option<Keyboard>,
    active: bool,
    manual: bool,
    hidden: bool,
    toggle: bool,
    bridge_toggle: bool,
    last: Option<Instant>,
    focus_next: bool,
    initial_hide: bool,
}

impl Overlay {
    pub fn new(start_hidden: bool, settings: SharedSettings) -> Self {
        let saved = *settings.lock().unwrap();
        #[cfg(target_os = "linux")]
        let (tx, pad_init) = std::sync::mpsc::channel();
        #[cfg(target_os = "linux")]
        std::thread::spawn(move || {
            // It never ends the thread that waits for controllers, and tests
            // make a trainer for each screen.
            if !cfg!(test) {
                let _ = tx.send(Gilrs::new().map_err(|e| e.to_string()));
            }
        });
        let mut overlay = Self {
            gamescope: *crate::GAMESCOPE,
            #[cfg(target_os = "linux")]
            windows: (*crate::GAMESCOPE && *crate::USE_X11)
                .then(crate::gamescope::Windows::connect)
                .flatten(),
            #[cfg(target_os = "linux")]
            aligned: None,
            #[cfg(target_os = "linux")]
            above: None,
            by_pad: false,
            #[cfg(target_os = "linux")]
            engine: None,
            #[cfg(target_os = "linux")]
            minimizes: false,
            #[cfg(target_os = "linux")]
            behind: None,
            #[cfg(target_os = "linux")]
            reopen: None,
            hide_next: false,
            #[cfg(target_os = "windows")]
            curtain: None,
            #[cfg(target_os = "windows")]
            game: None,
            #[cfg(target_os = "windows")]
            on_top: false,
            #[cfg(target_os = "windows")]
            ingame: false,
            left_minimized: false,
            pads: Pads::default(),
            pad_error: None,
            #[cfg(target_os = "linux")]
            pad_init,
            #[cfg(target_os = "linux")]
            pad: None,
            #[cfg(not(target_os = "linux"))]
            pad: Gilrs::new().ok(),
            settings,
            saved,
            save_error: None,
            hotkey: None,
            resting: false,
            speed_key: None,
            requested_speed: None,
            speed_toggle: false,
            #[cfg(target_os = "linux")]
            held: None,
            #[cfg(target_os = "linux")]
            key_state: None,
            #[cfg(target_os = "linux")]
            key_down: false,
            requested: None,
            values: Default::default(),
            pressed: Vec::new(),
            capturing: false,
            unusable: None,
            for_value: false,
            recorded: None,
            focused: false,
            escape: None,
            close: false,
            keyboard: None,
            active: start_hidden,
            manual: start_hidden,
            hidden: start_hidden,
            toggle: false,
            bridge_toggle: false,
            last: None,
            // Some X11 window managers ignore maximization before the first map.
            focus_next: !start_hidden,
            initial_hide: start_hidden,
        };
        overlay.sync_hotkey();
        overlay
    }

    fn settings(&self) -> AppSettings {
        *self.settings.lock().unwrap()
    }

    #[cfg(target_os = "linux")]
    pub fn attach(&mut self, cc: &eframe::CreationContext<'_>) {
        if *crate::USE_X11 && !self.gamescope {
            self.above = crate::above::Above::new(cc);
        }
    }

    #[cfg(target_os = "windows")]
    pub fn attach(&mut self, cc: &eframe::CreationContext<'_>) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let Ok(RawWindowHandle::Win32(handle)) = cc.window_handle().map(|h| h.as_raw()) else {
            crate::log(format_args!("The window has no handle to hide it with."));
            return;
        };
        let mut curtain = crate::cloak::Cloak::new(handle.hwnd.get() as _);
        // A wrapped game starts with the trainer out of the way.
        if self.hidden {
            use crate::cloak::Curtain;
            curtain.hide(None);
        }
        self.curtain = Some(Box::new(curtain));
    }

    /// Which program gets the keyboard when the overlay closes.
    #[cfg(target_os = "windows")]
    pub fn set_game(&mut self, exe: Option<&std::path::Path>) {
        if self.game.as_deref() != exe {
            self.game = exe.map(Into::into);
        }
    }

    /// Follows a game which goes to exclusive full screen or leaves it.
    #[cfg(target_os = "windows")]
    pub fn set_ingame(&mut self, ctx: &egui::Context, ingame: bool) {
        if self.ingame == ingame {
            return;
        }
        if ingame && !self.hidden && self.active && self.can_hide() {
            self.visible(ctx, false);
        }
        // Inside the game it was open, but our window is hidden.
        if !ingame {
            self.hidden |= self.active;
        }
        self.ingame = ingame;
    }

    /// Whether the overlay is to be drawn inside the game.
    #[cfg(target_os = "windows")]
    pub fn draws_ingame(&self) -> bool {
        self.ingame && self.active && !self.hidden
    }

    /// Reserve the configured key while the overlay is active. Cheap when
    /// nothing changed, so it can follow the settings every frame.
    fn sync_hotkey(&mut self) {
        let settings = self.settings();
        let wanted = self.active.then_some(settings.toggle_key);
        let speed = settings
            .speed_key
            .filter(|key| self.active && Some(*key) != wanted);
        if wanted == self.requested && speed == self.requested_speed {
            return;
        }
        self.requested = wanted;
        self.requested_speed = speed;
        if let Some((manager, keys)) = self.hotkey.take() {
            if let Some(speed) = self.speed_key.take() {
                let _ = manager.unregister(speed);
            }
            if !self.resting {
                let _ = manager.unregister_all(&keys);
            }
        }
        self.resting = false;
        self.hotkey = wanted.and_then(Self::register_hotkey);
        if let Some(key) = wanted
            && !cfg!(test)
        {
            let result = if self.hotkey.is_some() {
                "is ready"
            } else {
                "could not be reserved; another program may use it"
            };
            crate::log(format_args!("Overlay shortcut {} {result}.", key.label()));
        }
        self.speed_key = speed.and_then(|key| {
            let key = key.hotkeys().pop()?;
            self.hotkey.as_ref()?.0.register(key).ok()?;
            Some(key)
        });
        #[cfg(target_os = "linux")]
        {
            self.held = None;
            self.key_state = self.hotkey.as_ref().and(wanted).and_then(KeyState::new);
        }
    }

    /// A reserved letter would be missing in the text fields of our window. Above
    /// a game the window holds the whole keyboard, so there it gets them anyway.
    fn rest_hotkey(&mut self) {
        #[cfg(target_os = "linux")]
        let above = self.above.as_ref().is_some_and(|above| above.is_open());
        #[cfg(not(target_os = "linux"))]
        let above = false;
        let types = self.requested.is_some_and(ToggleKey::types);
        let rest = types && self.focused && !self.hidden && !above;
        if rest == self.resting {
            return;
        }
        let Some((manager, keys)) = &self.hotkey else {
            return;
        };
        self.resting = rest;
        if rest {
            give_back(manager, keys);
            #[cfg(target_os = "linux")]
            {
                self.held = None;
            }
        } else if let Err(e) = manager.register_all(keys) {
            crate::log(format_args!("Overlay shortcut is no longer available: {e}"));
            self.hotkey = None;
        }
    }

    /// The release is lost when a window takes the focus while the key is
    /// down, which our own window does. The shortcut would then ignore the
    /// next press, so start over.
    #[cfg(target_os = "linux")]
    fn recover_hotkey(&mut self) {
        if self
            .held
            .is_some_and(|at| at.elapsed() > Duration::from_millis(250))
            && self.key_state.as_ref().is_some_and(KeyState::released)
        {
            self.held = None;
            // A new connection could not reserve the key before this one ends.
            if let Some((manager, keys)) = &self.hotkey {
                let _ = manager.unregister_all(keys);
                if let Err(e) = manager.register_all(keys) {
                    eprintln!("Global shortcut unavailable: {e}");
                    self.hotkey = None;
                }
            }
        }
    }

    /// Follows the shortcuts of the pinned values. Cheap when nothing changed.
    pub fn bind<'a>(&mut self, bindings: impl Iterator<Item = &'a Binding>) {
        let (mut keys, mut pads) = (Vec::new(), Vec::new());
        for binding in bindings {
            let key = binding.key.filter(|key| !self.taken(Press::Key(*key)));
            keys.extend(key.filter(|key| !keys.contains(key)));
            pads.extend(binding.pad.filter(|pad| !pads.contains(pad)));
        }
        if keys != self.values.keys {
            self.values.keys = keys;
            self.values.refused.clear();
        }
        self.values.pads = pads;
        // Our own window gets every key by itself. Reserved ones would be
        // missing in its text fields.
        let away = self.hidden || !self.focused;
        self.values.reserve(self.active && away && !self.capturing);
    }

    /// Whether the overlay or the speed already uses a shortcut.
    fn taken(&self, press: Press) -> bool {
        let settings = self.settings();
        match press {
            Press::Key(key) => {
                key.is(settings.toggle_key) || settings.speed_key.is_some_and(|speed| key.is(speed))
            }
            Press::Pad(PadCombo::Custom(keys)) => {
                let keys: Vec<_> = keys.into_iter().flatten().collect();
                [settings.toggle_pad, settings.speed_pad]
                    .iter()
                    .any(|combo| collides(*combo, &keys))
            }
            Press::Pad(_) => false,
        }
    }

    /// Why a shortcut does not work.
    pub fn trouble(&self, binding: &Binding) -> Option<&'static str> {
        let presses = [binding.key.map(Press::Key), binding.pad.map(Press::Pad)];
        if presses.into_iter().flatten().any(|press| self.taken(press)) {
            return Some(TAKEN);
        }
        let keys = binding.key?.hotkeys();
        #[cfg(target_os = "linux")]
        if !*crate::USE_X11 {
            return Some("Under Wayland, keys only work in this window. Use a controller.");
        }
        keys.iter()
            .all(|key| self.values.refused.contains(key))
            .then_some("Another program uses this key.")
    }

    /// Records a key, or buttons of a controller, for a pinned value.
    pub fn record(&mut self, pad: bool) {
        self.cancel_capture();
        self.for_value = true;
        self.capturing = !pad;
        self.pads.capture = pad.then(Capture::new);
    }

    /// What to show while that goes on.
    pub fn recording(&self) -> Option<String> {
        if !self.for_value {
            return None;
        }
        if self.capturing {
            return Some(self.waiting_for_key());
        }
        let pads = self.pads.capture.as_ref()?;
        Some(format!("{} · Cancel", pads.progress()))
    }

    fn waiting_for_key(&self) -> String {
        self.unusable.map_or_else(
            || "Press a key… (Esc cancels)".into(),
            |key| format!("{} cannot be used. Press another key…", key.name()),
        )
    }

    fn finish(&mut self, press: Press) {
        self.recorded = Some(if self.taken(press) {
            Err(TAKEN)
        } else {
            Ok(press)
        });
        self.for_value = false;
    }

    /// Shortcuts of pinned values while our window has the keyboard.
    fn own_keys(&mut self, ctx: &egui::Context, raw: &mut RawInput) {
        if !self.active || !self.focused || self.hidden || self.pads.capture.is_some() {
            return;
        }
        let typing = ctx.wants_keyboard_input();
        raw.events.retain(|event| {
            let key = KeyCombo::pressed(event)
                .filter(|key| self.values.keys.contains(key) && !(typing && key.types()));
            self.pressed.extend(key.map(Press::Key));
            key.is_none()
        });
    }

    /// Consume keyboard input until a supported key or Escape is pressed.
    fn capture(&mut self, raw: &mut RawInput) {
        let mut chosen = None;
        let mut done = false;
        raw.events.retain(|event| match event {
            Event::Key {
                key,
                pressed: true,
                repeat: false,
                ..
            } => {
                if !done {
                    chosen = KeyCombo::pressed(event);
                    done = chosen.is_some() || *key == Key::Escape;
                    self.unusable = (!done).then_some(*key);
                }
                false
            }
            Event::Key { .. } | Event::Text(_) => false,
            _ => true,
        });
        self.capturing = !done;
        let Some(key) = chosen else { return };
        if self.for_value {
            self.finish(Press::Key(key));
        } else {
            self.settings.lock().unwrap().toggle_key = key.into();
            // Ignore the tail of this key press once it becomes the shortcut.
            self.last = Some(Instant::now());
        }
    }

    /// Escape closes the overlay, whichever shortcut toggles it. What can be
    /// cancelled comes first. The game would get the rest of a key press, so this
    /// waits for its end. The B button of a controller only sends Escape to egui.
    fn escape(&mut self, ctx: &egui::Context, raw: &RawInput) {
        if self.focused && !raw.focused {
            // Another window gets the end.
            self.escape = None;
        }
        let busy = self.capturing
            || self.pads.capture.is_some()
            || egui::Popup::is_any_open(ctx)
            || egui::DragAndDrop::has_any_payload(ctx);
        for event in &raw.events {
            let Event::Key {
                key: Key::Escape,
                pressed,
                modifiers,
                ..
            } = event
            else {
                continue;
            };
            if *pressed {
                // The system repeats a key that is held.
                let closes = self.is_overlay() && !busy && modifiers.is_none();
                self.escape.get_or_insert(closes);
            } else {
                self.close |= self.escape.take() == Some(true);
            }
        }
    }

    pub fn input(&mut self, ctx: &egui::Context, raw: &mut RawInput) {
        self.escape(ctx, raw);
        // Someone switched to the hidden window in the taskbar or with Alt+Tab.
        if cfg!(windows) && self.hidden && self.active && raw.focused && !self.focused {
            self.toggle = true;
        }
        self.focused = raw.focused;
        if self.pads.capture.is_some()
            && raw.events.iter().any(|e| {
                matches!(
                    e,
                    Event::Key {
                        key: Key::Escape,
                        pressed: true,
                        ..
                    }
                )
            })
        {
            self.pads.capture = None;
        }
        if self.capturing {
            self.capture(raw);
        } else {
            self.own_keys(ctx, raw);
        }
        let settings = self.settings();
        let typing = ctx.wants_keyboard_input();
        let pressed = |wanted: Option<ToggleKey>| {
            let wanted = wanted.filter(|key| !(typing && key.types()));
            let mut keys = raw.events.iter().filter_map(KeyCombo::pressed);
            keys.any(|key| Some(key.into()) == wanted)
        };
        if self.pads.capture.is_none() {
            if pressed(Some(settings.toggle_key)) {
                (self.toggle, self.by_pad) = (true, false);
            }
            self.speed_toggle |= self.active && pressed(settings.speed_key);
        }
        self.poll(Some((ctx, raw)));
    }

    #[cfg(target_os = "linux")]
    pub fn waiting_for_toggle(&mut self, bridge_toggle: bool) -> bool {
        if !self.initial_hide {
            return false;
        }
        self.align_windows(true);
        self.poll(None);
        if self.hotkey.is_none() && self.settings().toggle_pad == PadCombo::Disabled {
            // Nothing could ever open the window. Show it instead of hanging.
            self.toggle = true;
        }
        if !self.toggle && !bridge_toggle {
            return true;
        }
        self.toggle = true;
        self.initial_hide = false;
        false
    }

    fn poll(&mut self, mut input: Option<(&egui::Context, &mut RawInput)>) {
        use Button::*;
        let keys = self.hotkey.as_ref().map(|(_, keys)| keys.clone());
        let keys = keys.unwrap_or_default();
        // Drain every event; one may belong to a shortcut that was just replaced.
        let mut pressed = false;
        for event in GlobalHotKeyEvent::receiver().try_iter() {
            let idle = !self.capturing && self.pads.capture.is_none();
            if event.state == HotKeyState::Pressed {
                if self.speed_key.is_some_and(|key| key.id() == event.id) {
                    self.speed_toggle |= idle;
                    self.refuse();
                } else if let Some(key) = self.values.of(event.id).filter(|_| idle && self.active) {
                    self.pressed.push(Press::Key(key));
                }
            }
            if !keys.iter().any(|key| key.id() == event.id) {
                continue;
            }
            let down = event.state == HotKeyState::Pressed;
            pressed |= down;
            #[cfg(target_os = "linux")]
            {
                self.held = down.then(Instant::now);
            }
        }
        #[cfg(target_os = "linux")]
        self.recover_hotkey();
        if pressed && self.capturing {
            // The system swallowed the key that is already bound. Keep it.
            self.refuse();
            self.capturing = false;
        } else if self.pads.capture.is_none() && (pressed || self.unknown_key()) {
            (self.toggle, self.by_pad) = (true, false);
        }
        #[cfg(target_os = "linux")]
        if self.pad.is_none()
            && let Ok(result) = self.pad_init.try_recv()
        {
            match result {
                Ok(pad) => self.pad = Some(pad),
                Err(e) => self.pad_error = Some(e),
            }
        }
        if self
            .pads
            .capture
            .as_ref()
            .is_some_and(|c| c.remaining().is_zero())
            && let Some(binding) = self.pads.capture.take().and_then(|c| c.binding())
        {
            if self.for_value {
                self.finish(Press::Pad(binding));
            } else {
                self.settings.lock().unwrap().toggle_pad = binding;
                self.last = Some(Instant::now());
            }
        }
        let combo = self.settings().toggle_pad;
        let speed = self.settings().speed_pad;
        // Whether the controller moves around in our window right now.
        let ours = !self.hidden && (self.focused || self.gamescope);
        let Some(pad) = &mut self.pad else { return };
        while let Some(event) = pad.next_event() {
            #[cfg(target_os = "linux")]
            let change = crate::gamepad::switch2(pad.gamepad(event.id), event.event);
            #[cfg(not(target_os = "linux"))]
            let change = event.event;
            let Some((key_down, held)) = self.pads.event(event.id.into(), change) else {
                continue;
            };
            if self.active && completes(combo, key_down, held) {
                (self.toggle, self.by_pad) = (true, true);
                continue;
            }
            if self.active && completes(speed, key_down, held) {
                self.speed_toggle = true;
                continue;
            }
            if self.active
                && let Some(pad) = self.values.pad(key_down, held, ours)
            {
                self.pressed.push(Press::Pad(pad));
                continue;
            }
            let Control::Button(button) = key_down else {
                continue;
            };
            let Some((ctx, raw)) = input.as_mut() else {
                continue;
            };
            if self.hidden
                || (!raw.focused && !self.gamescope)
                || held.contains(&Control::Button(Select))
            {
                continue;
            }
            // egui checks RawInput::focused for focus rings and text editing.
            // Gamescope may leave keyboard focus with the game during pad input.
            if self.gamescope {
                raw.focused = true;
            }
            if self.keyboard.is_some() && matches!(button, East | West | Start) {
                self.keyboard = None;
            } else if let Some(kb) = &mut self.keyboard {
                kb.input(button, raw);
            } else {
                match button {
                    DPadUp | DPadDown => key(raw, Key::Tab, button == DPadUp),
                    DPadLeft => key(raw, Key::ArrowLeft, false),
                    DPadRight => key(raw, Key::ArrowRight, false),
                    South | Start => key(raw, Key::Enter, false),
                    East => key(raw, Key::Escape, false),
                    North => key(raw, Key::Backspace, false),
                    West => self.keyboard = Some(Keyboard::default()),
                    LeftTrigger2 => key(raw, Key::ArrowDown, false),
                    RightTrigger2 => key(raw, Key::ArrowUp, false),
                    LeftTrigger | RightTrigger => {
                        let rect = ctx.screen_rect();
                        raw.events.push(Event::PointerMoved(
                            rect.center_bottom() - egui::vec2(0., 35.),
                        ));
                        raw.events.push(Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Point,
                            delta: egui::vec2(0., if button == LeftTrigger { 180. } else { -180. }),
                            modifiers: Modifiers::NONE,
                        });
                    }
                    _ => {}
                }
            }
        }
    }

    /// A recorded key which the system keeps for the settings.
    fn refuse(&mut self) {
        if self.capturing && self.for_value {
            self.cancel_capture();
            self.recorded = Some(Err(TAKEN));
        }
    }

    /// The toggle key was pressed while the keyboard belongs to our window, and
    /// egui has no name for it.
    #[cfg(target_os = "linux")]
    fn unknown_key(&mut self) -> bool {
        let grabbed = self.above.as_ref().is_some_and(|a| a.is_open()) && self.focused;
        let down = grabbed
            && self.settings().toggle_key.egui().is_none()
            && self.key_state.as_ref().is_some_and(|k| !k.released());
        down && !std::mem::replace(&mut self.key_down, down)
    }

    #[cfg(not(target_os = "linux"))]
    fn unknown_key(&mut self) -> bool {
        false
    }

    #[cfg(target_os = "linux")]
    pub fn set_engine(&mut self, engine: Option<crate::detector::EngineKind>) {
        self.engine = engine;
    }

    #[cfg(target_os = "linux")]
    fn needs_focus(&self) -> bool {
        use crate::detector::{Engine, EngineKind};
        // An X11 grab cannot redirect keys delivered directly to a Wayland
        // game. MV/MZ under Proton can keep acting on keys typed in the trainer.
        let rpg = matches!(
            self.engine,
            Some(EngineKind::RpgMaker(Engine::MV | Engine::MZ))
        );
        (self.by_pad || rpg) && !self.minimizes
    }

    /// Opens the window above the game, which keeps the focus.
    #[cfg(target_os = "linux")]
    fn open_above(&mut self, ctx: &egui::Context) -> bool {
        // Without a game there is nothing to keep the focus in, and the window
        // would be missing in Alt+Tab.
        if !self.active || self.manual || self.needs_focus() {
            return false;
        }
        if !self.above.as_mut().is_some_and(|above| above.open()) {
            return false;
        }
        (self.focus_next, self.hide_next) = (false, false);
        ctx.send_viewport_cmd(Cmd::Visible(true));
        show_cursor(ctx);
        ctx.request_repaint();
        true
    }

    /// Looks after the window above the game, and after a game that lost the
    /// focus to a normal window.
    #[cfg(target_os = "linux")]
    fn follow_game(&mut self, ctx: &egui::Context) {
        let Some(above) = &mut self.above else { return };
        if !above.keep() {
            // The user went to another window, which would be covered.
            return self.visible(ctx, false);
        }
        if above.is_waiting() {
            ctx.request_repaint_after(Duration::from_millis(15));
        }
        if let Some((game, since)) = self.behind {
            if since.elapsed() < SETTLED && !self.minimizes && above.is_minimized(game) {
                self.minimizes = true;
                self.visible(ctx, false);
                self.reopen = Some((game, Instant::now()));
            }
        } else if let Some((game, since)) = self.reopen
            && (above.active() == Some(game) || since.elapsed() > SETTLED)
        {
            self.visible(ctx, true);
        }
    }

    /// Whether `watch` can work here at all.
    pub fn can_watch(&self) -> bool {
        #[cfg(target_os = "linux")]
        return self.above.is_some();
        #[cfg(not(target_os = "linux"))]
        true
    }

    /// Whether the pinned values stay above the game.
    pub fn shows_values(&self) -> bool {
        self.hidden && self.active && self.settings().watch
    }

    /// Shows something of this size above the game while the trainer is hidden.
    /// The game keeps all input. Returns whether there is a place for it.
    /// Gamescope would show it instead of the game.
    #[cfg(target_os = "linux")]
    pub fn watch(&mut self, ctx: &egui::Context, size: Option<egui::Vec2>) -> bool {
        if self.hidden
            && let Some(above) = &mut self.above
        {
            let size = size.map(|size| size * ctx.pixels_per_point());
            let was_open = above.is_open();
            if size.is_some_and(|s| above.watch(s.x.ceil() as i32, s.y.ceil() as i32)) {
                if !was_open {
                    ctx.send_viewport_cmd(Cmd::Visible(true));
                }
                return true;
            }
            if above.close() {
                ctx.send_viewport_cmd(Cmd::Visible(false));
            }
        }
        false
    }

    fn visible(&mut self, ctx: &egui::Context, visible: bool) {
        self.hidden = !visible;
        self.cancel_capture();
        self.keyboard = None;
        (self.escape, self.close) = (None, false);
        #[cfg(target_os = "linux")]
        {
            self.reopen = None;
            if visible && self.open_above(ctx) {
                return;
            }
            let behind = self.behind.take();
            if let Some(above) = &mut self.above {
                if above.close() && visible {
                    // The window manager only takes over a window that appears.
                    ctx.send_viewport_cmd(Cmd::Visible(false));
                }
                if visible {
                    // Once the game has ended, its window is not to come back.
                    let game = above.active().filter(|_| self.active && !self.manual);
                    self.behind = game.map(|game| (game, Instant::now()));
                } else {
                    above.withdraw();
                    if let Some((game, _)) = behind {
                        above.restore(game);
                    }
                }
            }
        }
        #[cfg(target_os = "windows")]
        if self.ingame && self.active {
            // Focusing or raising a window would minimize the game.
            (self.on_top, self.focus_next, self.hide_next) = (false, false, false);
            return;
        }
        #[cfg(target_os = "windows")]
        {
            self.on_top = visible && self.active;
        }
        #[cfg(target_os = "windows")]
        if let Some(curtain) = &mut self.curtain {
            crate::log(format_args!(
                "Overlay {}.",
                if visible { "shown" } else { "hidden" }
            ));
            if visible {
                curtain.show();
            } else {
                self.focus_next = false;
                self.hide_next = false;
                self.left_minimized = ctx.input(|i| i.viewport().minimized == Some(true));
                ctx.send_viewport_cmd(Cmd::WindowLevel(WindowLevel::Normal));
                curtain.hide(self.game.as_deref());
                return;
            }
        }
        self.focus_next = visible;
        ctx.send_viewport_cmd(Cmd::WindowLevel(if visible && self.active {
            WindowLevel::AlwaysOnTop
        } else {
            WindowLevel::Normal
        }));
        self.hide_next = false;
        if !visible {
            // Lowering or, in most releases, minimizing a window changes nothing
            // in Gamescope. It shows the game once this window is unmapped.
            ctx.send_viewport_cmd(Cmd::Visible(false));
            return;
        }
        ctx.send_viewport_cmd(Cmd::Decorations(!self.active));
        self.left_minimized = false;
        restore_window(ctx, self.gamescope);
    }

    /// Brings the window back after a game. One that the user had minimized
    /// stays in the taskbar.
    fn leave_game(&mut self, ctx: &egui::Context) {
        let minimized = ctx.input(|i| i.viewport().minimized == Some(true));
        let keep = cfg!(windows)
            && if self.hidden {
                self.left_minimized
            } else {
                minimized
            };
        if !keep {
            self.visible(ctx, true);
            // Windows may refuse the focus. The taskbar button then flashes.
            if cfg!(windows) {
                ctx.send_viewport_cmd(Cmd::RequestUserAttention(
                    egui::UserAttentionType::Informational,
                ));
            }
            return;
        }
        self.cancel_capture();
        self.keyboard = None;
        (self.hidden, self.focus_next, self.hide_next) = (false, false, false);
        #[cfg(target_os = "windows")]
        {
            self.on_top = false;
        }
        #[cfg(target_os = "windows")]
        if let Some(curtain) = &mut self.curtain {
            curtain.show();
        }
        ctx.send_viewport_cmd(Cmd::WindowLevel(WindowLevel::Normal));
        ctx.send_viewport_cmd(Cmd::Decorations(true));
    }

    pub fn is_overlay(&self) -> bool {
        (self.active || self.manual) && !self.hidden
    }

    pub fn toggle_overlay_mode(&mut self, ctx: &egui::Context) {
        if self.active && !self.manual {
            if self.hidden || self.can_hide() {
                self.visible(ctx, self.hidden);
            }
        } else {
            self.manual = !self.manual;
            self.active = self.manual;
            self.sync_hotkey();
            self.visible(ctx, true);
        }
    }

    pub fn update(&mut self, ctx: &egui::Context, connected: bool, bridge_toggle: bool) {
        let settings = self.settings();
        if settings != self.saved {
            self.saved = settings;
            self.save_error = settings.save().err().map(|e| e.to_string());
        }
        self.sync_hotkey();
        self.rest_hotkey();
        ctx.request_repaint_after(Duration::from_millis(if self.pad.is_some() {
            33
        } else {
            80
        }));
        // eframe shows the root window after painting its first frame, before
        // applying our viewport commands. Reapply the wrapper's hidden state.
        if std::mem::take(&mut self.initial_hide) {
            self.visible(ctx, false);
        }
        if self.focus_next && (!connected || self.active) {
            self.focus_next = false;
            show_cursor(ctx);
            if self.active {
                ctx.send_viewport_cmd(Cmd::WindowLevel(WindowLevel::AlwaysOnTop));
            }
            ctx.send_viewport_cmd(fill_command(self.gamescope));
            ctx.send_viewport_cmd(Cmd::Focus);
        }
        let toggle = (std::mem::take(&mut self.toggle) || bridge_toggle != self.bridge_toggle)
            && self.pads.capture.is_none();
        self.bridge_toggle = bridge_toggle;
        if connected != self.active && !self.manual {
            self.active = connected;
            self.last = None;
            #[cfg(target_os = "linux")]
            {
                self.minimizes = false;
            }
            self.sync_hotkey();
            if connected {
                self.hide_next = self.can_hide();
                if !self.hide_next {
                    crate::log(format_args!(
                        "Connected, but the window stays: no shortcut could open it again."
                    ));
                }
            } else {
                self.leave_game(ctx);
            }
        } else if connected && self.manual {
            self.manual = false;
        }
        #[cfg(target_os = "linux")]
        self.follow_game(ctx);
        // Hiding before the game has a window would leave the screen black.
        let game_ready = self.align_windows(connected);
        if self.hide_next && game_ready {
            self.visible(ctx, false);
        }
        if self.active
            && toggle
            && self
                .last
                .is_none_or(|t| t.elapsed() > Duration::from_millis(300))
        {
            self.last = Some(Instant::now());
            if self.hidden {
                self.visible(ctx, true);
            } else {
                self.close = true;
            }
        }
        if self.close {
            // The game would get a key that is still held. PageUp takes a Ren'Py
            // story back, together with what was just edited.
            if self.toggle_key_down() {
                ctx.request_repaint_after(Duration::from_millis(15));
            } else {
                self.close = false;
                if self.active && !self.hidden && self.can_hide() {
                    self.visible(ctx, false);
                }
            }
        }
        // A controller could still open it, but nobody expects a hidden window
        // without a game.
        if self.hidden && !self.manual && !(self.active && self.can_hide()) {
            self.visible(ctx, true);
        }
        #[cfg(target_os = "windows")]
        if self.on_top
            && let Some(curtain) = &mut self.curtain
        {
            curtain.keep_on_top();
        }
        if let Some(kb) = &self.keyboard {
            kb.draw(ctx);
        }
    }

    #[cfg(target_os = "linux")]
    fn toggle_key_down(&self) -> bool {
        self.key_state.as_ref().and_then(KeyState::down) == Some(true)
    }

    /// Windows only passes on a key that is held long enough to repeat.
    #[cfg(not(target_os = "linux"))]
    fn toggle_key_down(&self) -> bool {
        false
    }

    /// Returns whether another window can take the trainer's place.
    #[cfg(target_os = "linux")]
    fn align_windows(&mut self, connected: bool) -> bool {
        let Some(windows) = &self.windows else {
            return true;
        };
        if self
            .aligned
            .is_some_and(|at| at.elapsed() < Duration::from_millis(150))
        {
            return false;
        }
        self.aligned = Some(Instant::now());
        windows.align(connected)
    }

    #[cfg(not(target_os = "linux"))]
    fn align_windows(&mut self, _: bool) -> bool {
        true
    }

    fn register_hotkey(key: ToggleKey) -> Option<(GlobalHotKeyManager, Vec<HotKey>)> {
        if cfg!(test) {
            return None;
        }
        #[cfg(target_os = "linux")]
        if !*crate::USE_X11 {
            return None;
        }
        let keys = key.hotkeys();
        let manager = GlobalHotKeyManager::new().ok()?;
        manager
            .register_all(&keys)
            .inspect_err(|e| eprintln!("Global shortcut unavailable: {e}"))
            .ok()?;
        Some((manager, keys))
    }

    fn can_hide(&self) -> bool {
        #[cfg(target_os = "linux")]
        if !*crate::USE_X11 {
            return false;
        }
        self.hotkey.is_some()
            || (self.settings().toggle_pad != PadCombo::Disabled
                && self
                    .pad
                    .as_ref()
                    .is_some_and(|p| p.gamepads().next().is_some()))
    }

    pub fn controls(&mut self, ui: &mut egui::Ui) {
        if !self.active {
            return;
        }
        if self.can_hide() {
            if ui
                .button("Resume Game / Hide Overlay")
                .on_hover_text("Esc does the same")
                .clicked()
            {
                self.visible(ui.ctx(), false);
            }
            if self.can_watch() {
                let watch = &mut self.settings.lock().unwrap().watch;
                ui.checkbox(watch, "Keep Pinned Values Visible")
                    .on_hover_text("Shows the values of the Quick tab above the game while the trainer is hidden. The game keeps the keyboard and the mouse.");
            }
        } else {
            ui.weak("Overlay unavailable · switch windows manually");
        }
    }

    pub fn is_hidden(&self) -> bool {
        self.hidden
    }

    pub fn cancel_capture(&mut self) {
        self.for_value = false;
        self.capturing = false;
        self.unusable = None;
        self.pads.capture = None;
    }

    pub fn settings_ui(&mut self, ui: &mut egui::Ui) {
        let mut next = self.settings();
        ui.horizontal_wrapped(|ui| {
            ui.label("Keyboard toggle");
            egui::ComboBox::from_id_salt("toggle-key")
                .selected_text(next.toggle_key.label())
                .show_ui(ui, |ui| {
                    for key in ToggleKey::ALL {
                        ui.selectable_value(&mut next.toggle_key, key, key.label());
                    }
                });
            let capturing = self.capturing && !self.for_value;
            let label = if capturing {
                self.waiting_for_key()
            } else {
                "Press Key to Bind…".into()
            };
            if ui
                .add(egui::Button::new(label).selected(capturing))
                .on_hover_text(
                    "Almost any key, also with Ctrl, Alt or Shift. Keys of the number pad count as digits, so press them here instead of choosing Home or PageUp from the list.",
                )
                .clicked()
            {
                self.cancel_capture();
                self.capturing = !capturing;
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Controller toggle");
            egui::ComboBox::from_id_salt("toggle-pad")
                .width(230.)
                .selected_text(next.toggle_pad.label())
                .show_ui(ui, |ui| {
                    for combo in PadCombo::ALL {
                        if ui
                            .selectable_value(&mut next.toggle_pad, combo, combo.label())
                            .clicked()
                        {
                            self.pads.capture = None;
                        }
                    }
                });
            let record = self.pads.capture.as_ref().filter(|_| !self.for_value);
            let label = record.map_or_else(
                || "Press Controller Button(s) to Bind…".to_owned(),
                |record| format!("{} · Cancel", record.progress()),
            );
            let recording = record.is_some();
            if ui
                .add(egui::Button::new(label).selected(recording))
                .clicked()
            {
                self.cancel_capture();
                self.pads.capture = (!recording).then(Capture::new);
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Speed Toggle (1× ↔ Fast Speed)");
            egui::ComboBox::from_id_salt("speed-key")
                .selected_text(
                    next.speed_key
                        .map_or_else(|| "Disabled".into(), ToggleKey::label),
                )
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut next.speed_key, None, "Disabled");
                    for key in ToggleKey::ALL {
                        if key != next.toggle_key {
                            ui.selectable_value(&mut next.speed_key, Some(key), key.label());
                        }
                    }
                });
            egui::ComboBox::from_id_salt("speed-pad")
                .selected_text(next.speed_pad.label())
                .show_ui(ui, |ui| {
                    for pad in PadCombo::ALL {
                        ui.selectable_value(&mut next.speed_pad, pad, pad.label());
                    }
                });
            let mut fast = next.fast_speed();
            if ui
                .add(
                    egui::Slider::new(&mut fast, 1.05..=10.)
                        .step_by(0.05)
                        .suffix("×"),
                )
                .changed()
            {
                next.fast_percent = (fast * 100.).round() as u16;
            }
        });
        if next.speed_key == Some(next.toggle_key)
            || combos(next.speed_pad)
                .iter()
                .any(|keys| combos(next.toggle_pad).contains(keys))
        {
            ui.weak("Choose separate overlay and speed shortcuts. The overlay has priority.");
        } else if self.active && next.speed_key.is_some() && self.speed_key.is_none() {
            ui.weak("Speed key unavailable. Try another key or a controller.");
        }
        if let Some(e) = &self.pad_error {
            ui.weak(format!("Controller input unavailable: {e}"));
        } else if let Some(pad) = &self.pad {
            let names = pad
                .gamepads()
                .map(|(id, p)| format!("#{id} {}", p.os_name()))
                .collect::<Vec<_>>();
            if names.is_empty() {
                #[cfg(target_os = "linux")]
                let taken = crate::gamepad::taken();
                #[cfg(not(target_os = "linux"))]
                let taken: Option<String> = None;
                if let Some(name) = taken {
                    ui.colored_label(
                        crate::ui::theme::AMBER,
                        format!("{name}: Steam or another program holds it, so the trainer cannot read it. In Steam, choose Properties > Controller > Enable Steam Input for this game. Or close Steam and reconnect the controller."),
                    );
                } else {
                    ui.weak("No controllers detected · Check Steam Input layout");
                }
            } else {
                ui.weak(format!("Controllers: {}", names.join(" · ")));
            }
        } else {
            ui.weak("Checking controllers…");
        }
        ui.weak("While the overlay is active, this key is reserved and may not reach the game.");
        if self.active && self.hotkey.is_none() {
            ui.colored_label(
                crate::ui::theme::AMBER,
                "This key could not be reserved system-wide. Try another key or use a controller.",
            );
        }
        if let Some(error) = &self.save_error {
            ui.colored_label(
                crate::ui::theme::AMBER,
                format!("Settings not saved: {error}"),
            );
        }
        *self.settings.lock().unwrap() = next;
    }
}

pub fn show_cursor(ctx: &egui::Context) {
    ctx.set_cursor_icon(egui::CursorIcon::Default);
    ctx.send_viewport_cmd(Cmd::CursorVisible(true));
}

/// Gamescope ignores maximizing and stretches a smaller window.
fn fill_command(gamescope: bool) -> Cmd {
    if gamescope {
        Cmd::Fullscreen(true)
    } else {
        Cmd::Maximized(true)
    }
}

fn restore_window(ctx: &egui::Context, gamescope: bool) {
    // Let the compositor choose the usable area, including titlebar and panels.
    ctx.send_viewport_cmd(Cmd::Visible(true));
    ctx.send_viewport_cmd(Cmd::Minimized(false));
    ctx.send_viewport_cmd(fill_command(gamescope));
    ctx.send_viewport_cmd(Cmd::Focus);
    show_cursor(ctx);
    ctx.request_repaint();
}

#[test]
fn restore_fills_the_screen_without_forcing_geometry() {
    for (gamescope, size) in [(false, Cmd::Maximized(true)), (true, Cmd::Fullscreen(true))] {
        let ctx = egui::Context::default();
        let output = ctx.run(Default::default(), |ctx| restore_window(ctx, gamescope));
        assert_eq!(
            output.viewport_output[&egui::ViewportId::ROOT].commands,
            [
                Cmd::Visible(true),
                Cmd::Minimized(false),
                size,
                Cmd::Focus,
                Cmd::CursorVisible(true),
            ]
        );
    }
}

#[test]
fn window_handoff_and_restore() {
    let ctx = egui::Context::default();
    let mut overlay = Overlay::new(false, SharedSettings::default());
    let update = |overlay: &mut Overlay| {
        let mut output = ctx.run(Default::default(), |ctx| overlay.update(ctx, false, false));
        let root = output.viewport_output.remove(&egui::ViewportId::ROOT);
        root.unwrap().commands
    };
    update(&mut overlay);
    // Tests have no shortcut. Only the manual overlay may hide without one.
    (overlay.active, overlay.manual) = (true, true);
    overlay.hide_next = true;
    let commands = update(&mut overlay);
    assert!(commands.contains(&Cmd::WindowLevel(WindowLevel::Normal)));
    assert!(commands.contains(&Cmd::Visible(false)));
    assert!(!commands.contains(&Cmd::Focus) && !overlay.hide_next);
    overlay.toggle = true;
    let commands = update(&mut overlay);
    assert!(commands.contains(&Cmd::WindowLevel(WindowLevel::AlwaysOnTop)));
    assert!(commands.contains(&Cmd::Visible(true)));
    assert!(commands.contains(&Cmd::Focus));
    assert!(commands.contains(&Cmd::CursorVisible(true)));
}

/// Everything but the overlay's own steps: what the window is asked to do in
/// one frame.
#[cfg(test)]
fn frame(overlay: &mut Overlay, connected: bool, toggled: bool) -> Vec<Cmd> {
    let ctx = egui::Context::default();
    let mut output = ctx.run(Default::default(), |ctx| {
        overlay.update(ctx, connected, toggled);
    });
    let root = output.viewport_output.remove(&egui::ViewportId::ROOT);
    root.unwrap().commands
}

/// The last wish about the window, if there is one.
#[cfg(test)]
fn shown(commands: &[Cmd]) -> Option<bool> {
    commands.iter().rev().find_map(|command| match command {
        Cmd::Visible(visible) => Some(*visible),
        _ => None,
    })
}

#[cfg(target_os = "linux")]
#[test]
fn keyboard_overlay_takes_focus_for_mv_and_mz() {
    use crate::detector::{Engine, EngineKind};
    let mut overlay = Overlay::new(false, SharedSettings::default());
    for engine in [Engine::MV, Engine::MZ] {
        overlay.set_engine(Some(EngineKind::RpgMaker(engine)));
        assert!(overlay.needs_focus());
        overlay.minimizes = true;
        assert!(!overlay.needs_focus());
        overlay.minimizes = false;
    }
    overlay.set_engine(Some(EngineKind::RenPy));
    assert!(!overlay.needs_focus());
    overlay.by_pad = true;
    assert!(overlay.needs_focus());
}

#[test]
fn the_window_survives_every_end_of_a_game() {
    let mut overlay = Overlay::new(false, SharedSettings::default());
    frame(&mut overlay, false, false);
    // Hidden or open, once and again.
    for hidden in [true, false, true, true, false] {
        frame(&mut overlay, true, false);
        assert!(overlay.active);
        overlay.hidden = hidden;
        let commands = frame(&mut overlay, false, false);
        assert_eq!(shown(&commands), Some(true));
        assert!(commands.contains(&Cmd::Minimized(false)));
        assert!(commands.contains(&Cmd::Decorations(true)));
        assert!(commands.contains(&Cmd::WindowLevel(WindowLevel::Normal)));
        // The end of a game is no reason to quit.
        assert!(!commands.contains(&Cmd::Close));
        assert!(!overlay.active && !overlay.hidden && !overlay.is_overlay());
        // Reported late or twice, it changes nothing any more.
        for toggled in [false, true, true, false] {
            let commands = frame(&mut overlay, false, toggled);
            assert_eq!(shown(&commands), None);
            assert!(!commands.contains(&Cmd::Close) && !overlay.hidden);
        }
    }
}

#[test]
fn nothing_hides_the_window_without_a_game() {
    let mut overlay = Overlay::new(false, SharedSettings::default());
    frame(&mut overlay, false, false);
    // The shortcut is one for the overlay only.
    overlay.toggle = true;
    assert_eq!(shown(&frame(&mut overlay, false, false)), None);
    assert!(!overlay.hidden);
    // Left over from a game that has just ended.
    overlay.hide_next = true;
    assert_eq!(shown(&frame(&mut overlay, false, false)), Some(true));
    overlay.hidden = true;
    assert_eq!(shown(&frame(&mut overlay, false, false)), Some(true));
    assert!(!overlay.hidden);
    // The overlay the user opened without a game stays theirs, and a game that
    // comes and goes ends it.
    let ctx = egui::Context::default();
    let _ = ctx.run(Default::default(), |ctx| overlay.toggle_overlay_mode(ctx));
    assert!(overlay.manual && overlay.is_overlay());
    assert_eq!(shown(&frame(&mut overlay, false, false)), None);
    frame(&mut overlay, true, false);
    assert!(overlay.active && !overlay.manual);
    assert_eq!(shown(&frame(&mut overlay, false, false)), Some(true));
    assert!(!overlay.is_overlay() && !overlay.hidden);
}

#[test]
fn pad_controls() {
    use Button::*;
    let hit = |combo, button, held: &[Button]| chord(combo, button, |b| held.contains(&b));
    let bumpers = [LeftTrigger, RightTrigger, Select];
    let both = PadCombo::default();
    assert!(hit(both, South, &[Select, South]) && hit(both, Select, &bumpers));
    assert!(!hit(both, South, &[South]));
    assert!(!hit(PadCombo::ViewA, Select, &bumpers));
    assert!(!hit(PadCombo::BumpersView, South, &[Select, South]));
    assert!(hit(PadCombo::Sticks, LeftThumb, &[LeftThumb, RightThumb]));
    assert!(hit(PadCombo::ViewStart, Start, &[Select, Start]));
    // Holding the combination while pressing something else must not toggle.
    assert!(!hit(PadCombo::ViewA, North, &[Select, South, North]));
    assert!(!hit(PadCombo::Disabled, South, &[Select, South]));
    let mut kb = Keyboard::default();
    let mut raw = RawInput::default();
    kb.input(DPadLeft, &mut raw);
    kb.input(DPadUp, &mut raw);
    kb.input(South, &mut raw);
    assert_eq!(raw.events, vec![Event::Text("*".into())]);
}

#[test]
#[ignore = "requires a desktop: X11 or Windows"]
fn a_key_is_given_back_at_once() {
    let combo = KeyCombo::try_from("Ctrl+Alt+Shift+F11".to_owned()).unwrap();
    let keys = combo.hotkeys();
    let ours = GlobalHotKeyManager::new().unwrap();
    let other = GlobalHotKeyManager::new().unwrap();
    ours.register_all(&keys).unwrap();
    assert!(other.register_all(&keys).is_err());
    give_back(&ours, &keys);
    other.register_all(&keys).unwrap();
}

#[test]
fn capture_rebinds_live_and_swallows_the_key() {
    let settings = SharedSettings::default();
    let mut overlay = Overlay::new(false, settings.clone());
    let ctx = egui::Context::default();
    let press = |overlay: &mut Overlay, pressed: Key| {
        let mut raw = RawInput::default();
        key(&mut raw, pressed, false);
        overlay.input(&ctx, &mut raw);
        (std::mem::take(&mut overlay.toggle), raw.events.len())
    };
    assert_eq!(press(&mut overlay, Key::PageUp), (true, 2));
    overlay.capturing = true;
    assert_eq!(press(&mut overlay, Key::Enter), (false, 0));
    assert!(overlay.capturing && overlay.waiting_for_key().starts_with("Enter cannot"));
    assert_eq!(press(&mut overlay, Key::F8), (false, 0));
    assert!(!overlay.capturing && overlay.unusable.is_none());
    assert_eq!(settings.lock().unwrap().toggle_key, ToggleKey::F8);
    assert!(!press(&mut overlay, Key::PageUp).0);
    assert!(press(&mut overlay, Key::F8).0);
    overlay.capturing = true;
    press(&mut overlay, Key::Escape);
    assert!(!overlay.capturing);
    assert_eq!(settings.lock().unwrap().toggle_key, ToggleKey::F8);

    // A letter is one for the overlay, except in a text field.
    overlay.capturing = true;
    assert_eq!(press(&mut overlay, Key::G), (false, 0));
    assert_eq!(settings.lock().unwrap().toggle_key.label(), "G");
    assert!(press(&mut overlay, Key::G).0 && !press(&mut overlay, Key::F8).0);
    let mut text = String::new();
    let _ = ctx.run(Default::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.text_edit_singleline(&mut text).request_focus();
        });
    });
    assert!(!press(&mut overlay, Key::G).0);
}

#[test]
fn escape_closes_the_overlay_once_it_is_let_go() {
    let settings = SharedSettings::default();
    let before = *settings.lock().unwrap();
    let mut overlay = Overlay::new(false, settings.clone());
    let ctx = egui::Context::default();
    let send = |overlay: &mut Overlay, pressed: bool, modifiers, focused| {
        let event = Event::Key {
            key: Key::Escape,
            physical_key: Some(Key::Escape),
            pressed,
            repeat: false,
            modifiers,
        };
        let mut raw = RawInput {
            focused,
            events: vec![event],
            ..Default::default()
        };
        overlay.input(&ctx, &mut raw);
        assert!(!overlay.toggle);
        std::mem::take(&mut overlay.close)
    };
    let press = |overlay: &mut Overlay| {
        // Held for a while.
        for _ in 0..3 {
            assert!(!send(overlay, true, Modifiers::NONE, true));
        }
        send(overlay, false, Modifiers::NONE, true)
    };
    // Nothing is above a game.
    assert!(!press(&mut overlay));
    overlay.active = true;
    assert!(press(&mut overlay) && press(&mut overlay));
    // It opened with the key held down, or another window got one half.
    assert!(!send(&mut overlay, false, Modifiers::NONE, true));
    send(&mut overlay, true, Modifiers::NONE, true);
    overlay.input(&ctx, &mut RawInput::default());
    let away = RawInput {
        focused: false,
        ..Default::default()
    };
    overlay.input(&ctx, &mut away.clone());
    assert!(!send(&mut overlay, false, Modifiers::NONE, true));
    // Shortcuts of the desktop.
    send(&mut overlay, true, Modifiers::CTRL, true);
    assert!(!send(&mut overlay, false, Modifiers::CTRL, true));
    overlay.hidden = true;
    assert!(!press(&mut overlay));
    overlay.hidden = false;

    // The first one only cancels.
    overlay.capturing = true;
    assert!(!press(&mut overlay) && !overlay.capturing);
    overlay.record(true);
    assert!(!press(&mut overlay) && overlay.recording().is_none());
    egui::DragAndDrop::set_payload(&ctx, 1);
    assert!(!press(&mut overlay));
    egui::DragAndDrop::clear_payload(&ctx);
    egui::Popup::open_id(&ctx, egui::Id::new("menu"));
    assert!(!press(&mut overlay));
    egui::Popup::close_all(&ctx);
    assert!(press(&mut overlay));
    // The toggle key is still the same.
    assert_eq!(*settings.lock().unwrap(), before);
}

#[test]
fn shortcuts_of_values_are_recorded_and_followed() {
    let settings = SharedSettings::default();
    let mut overlay = Overlay::new(false, settings);
    overlay.active = true;
    let ctx = egui::Context::default();
    let press = |overlay: &mut Overlay, pressed: Key, focused: bool| {
        let mut raw = RawInput {
            focused,
            ..Default::default()
        };
        key(&mut raw, pressed, false);
        overlay.input(&ctx, &mut raw);
        (std::mem::take(&mut overlay.pressed), raw.events.len())
    };
    // The key of the overlay stays its own.
    overlay.record(false);
    assert!(overlay.recording().unwrap().contains("Esc"));
    press(&mut overlay, Key::PageUp, true);
    assert_eq!(overlay.recorded.take(), Some(Err(TAKEN)));
    assert!(overlay.recording().is_none() && !overlay.toggle);
    overlay.record(false);
    press(&mut overlay, Key::Enter, true);
    assert!(overlay.recording().is_some());
    press(&mut overlay, Key::Escape, true);
    assert!(overlay.recording().is_none() && overlay.recorded.is_none());
    overlay.record(false);
    press(&mut overlay, Key::G, true);
    let Some(Ok(combo)) = overlay.recorded.take() else {
        panic!();
    };
    assert_eq!(overlay.settings().toggle_key, ToggleKey::default());

    let mut binding = Binding::default();
    assert!(press(&mut overlay, Key::G, true).0.is_empty());
    binding.set(combo);
    overlay.bind([&binding, &binding].into_iter());
    assert_eq!(overlay.values.keys.len(), 1);
    assert_eq!(press(&mut overlay, Key::G, true), (vec![combo], 1));
    assert_eq!(press(&mut overlay, Key::H, true), (vec![], 2));
    // Another window has the keyboard, so the system reports the key.
    assert_eq!(press(&mut overlay, Key::G, false), (vec![], 2));
    let Press::Key(key) = combo else { panic!() };
    let id = key.hotkeys()[0].id();
    assert_eq!(overlay.values.of(id), Some(key));
    overlay.bind(std::iter::empty());
    assert_eq!(press(&mut overlay, Key::G, true), (vec![], 2));

    // While a name is typed, a letter is only a letter.
    overlay.bind([&binding].into_iter());
    let mut text = String::new();
    let _ = ctx.run(Default::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.text_edit_singleline(&mut text).request_focus();
        });
    });
    assert_eq!(press(&mut overlay, Key::G, true), (vec![], 2));

    // The overlay got the same key afterwards. It has priority.
    assert_eq!(overlay.trouble(&binding).filter(|t| *t == TAKEN), None);
    let page = KeyCombo::try_from("PageUp".to_owned()).unwrap();
    binding.set(Press::Key(page));
    assert_eq!(overlay.trouble(&binding), Some(TAKEN));
    overlay.bind([&binding].into_iter());
    assert!(overlay.values.keys.is_empty());
}

#[test]
fn controllers_trigger_values() {
    use Button::*;
    let pad = |buttons: &[Button]| {
        PadCombo::Custom(std::array::from_fn(|i| {
            buttons.get(i).map(|b| Control::Button(*b))
        }))
    };
    let mut overlay = Overlay::new(false, SharedSettings::default());
    let mut binding = Binding::default();
    binding.set(Press::Pad(pad(&[Select, DPadUp])));
    let mut single = Binding::default();
    single.set(Press::Pad(pad(&[RightThumb])));
    overlay.bind([&binding, &single, &Binding::default()].into_iter());
    let hit = |button, held: &[Button], ours| {
        let held: Vec<_> = held.iter().map(|b| Control::Button(*b)).collect();
        overlay.values.pad(Control::Button(button), &held, ours)
    };
    for ours in [false, true] {
        assert_eq!(hit(DPadUp, &[Select, DPadUp], ours), binding.pad);
        assert_eq!(hit(DPadUp, &[Select, DPadUp, South], ours), None);
        assert_eq!(hit(DPadUp, &[DPadUp], ours), None);
    }
    // In our window, a single button moves around.
    assert_eq!(hit(RightThumb, &[RightThumb], false), single.pad);
    assert_eq!(hit(RightThumb, &[RightThumb], true), None);
    // The default for the overlay is View + A or L1 + R1 + View.
    for (buttons, taken) in [
        (&[Select, South][..], true),
        (&[South, Select], true),
        (&[Select, South, North], true),
        (&[LeftTrigger, RightTrigger], false),
        (&[Select, DPadUp], false),
    ] {
        let press = Press::Pad(pad(buttons));
        assert_eq!(overlay.taken(press), taken, "{buttons:?}");
    }
}

#[cfg(all(test, target_os = "windows"))]
mod window_tests {
    use super::*;
    use std::{cell::RefCell, path::Path, rc::Rc};

    #[derive(Clone, Default)]
    struct Fake(Rc<RefCell<Vec<&'static str>>>);

    impl crate::cloak::Curtain for Fake {
        fn hide(&mut self, _: Option<&Path>) {
            self.0.borrow_mut().push("hide");
        }
        fn show(&mut self) {
            self.0.borrow_mut().push("show");
        }
        fn keep_on_top(&mut self) {
            self.0.borrow_mut().push("top");
        }
    }

    fn overlay() -> (Overlay, Fake) {
        let mut overlay = Overlay::new(false, SharedSettings::default());
        let fake = Fake::default();
        overlay.curtain = Some(Box::new(fake.clone()));
        (overlay, fake)
    }

    /// One frame, and the commands it sends to the window.
    fn frame(minimized: bool, mut update: impl FnMut(&egui::Context)) -> Vec<Cmd> {
        let mut input = RawInput::default();
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .minimized = Some(minimized);
        let output = egui::Context::default().run(input, |ctx| update(ctx));
        output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .clone()
    }

    fn focus(overlay: &mut Overlay, focused: bool) {
        let mut raw = RawInput {
            focused,
            ..Default::default()
        };
        overlay.input(&egui::Context::default(), &mut raw);
    }

    #[test]
    fn hiding_never_makes_the_window_invisible() {
        // Windows would stop painting it, and `update` would never run again.
        let (mut overlay, fake) = overlay();
        overlay.active = true;
        let commands = frame(false, |ctx| overlay.visible(ctx, false));
        assert!(!commands.contains(&Cmd::Visible(false)));
        assert!(overlay.is_hidden());
        assert_eq!(*fake.0.borrow(), ["hide"]);
    }

    #[test]
    fn the_window_returns_after_every_game() {
        let (mut overlay, fake) = overlay();
        for _ in 0..3 {
            frame(false, |ctx| overlay.update(ctx, true, false));
            assert_eq!(overlay.requested, Some(ToggleKey::default()));
            frame(false, |ctx| overlay.visible(ctx, false));
            let commands = frame(false, |ctx| overlay.update(ctx, false, false));
            assert!(!overlay.is_hidden());
            assert!(commands.contains(&Cmd::Minimized(false)));
            assert!(commands.contains(&Cmd::Decorations(true)));
            // The shortcut is only reserved while a game is connected.
            assert_eq!(overlay.requested, None);
        }
        assert_eq!(fake.0.borrow().iter().filter(|s| **s == "show").count(), 3);
    }

    #[test]
    fn only_an_open_overlay_is_kept_on_top() {
        let (mut overlay, fake) = overlay();
        let top = || fake.0.borrow().iter().filter(|s| **s == "top").count();
        frame(false, |ctx| overlay.update(ctx, false, false));
        // Connected, but the window stays as it is.
        frame(false, |ctx| overlay.update(ctx, true, false));
        assert_eq!(top(), 0);
        frame(false, |ctx| overlay.visible(ctx, false));
        frame(false, |ctx| overlay.visible(ctx, true));
        overlay.hidden = false;
        frame(false, |ctx| overlay.update(ctx, true, false));
        assert_eq!(top(), 1);
        frame(false, |ctx| overlay.update(ctx, false, false));
        assert_eq!(top(), 1);
    }

    #[test]
    fn a_window_the_user_minimized_stays_minimized() {
        // Before the game hid it, and while the game ran without hiding it.
        for hide in [true, false] {
            let (mut overlay, _) = overlay();
            // The window takes the focus once, when the program starts.
            frame(false, |ctx| overlay.update(ctx, false, false));
            frame(false, |ctx| overlay.update(ctx, true, false));
            if hide {
                frame(true, |ctx| overlay.visible(ctx, false));
            }
            let commands = frame(true, |ctx| overlay.update(ctx, false, false));
            assert!(!overlay.is_hidden());
            assert!(!commands.contains(&Cmd::Minimized(false)));
            assert!(!commands.contains(&Cmd::Focus));
        }
    }

    #[test]
    fn switching_to_the_hidden_window_opens_it() {
        let (mut overlay, _) = overlay();
        overlay.active = true;
        focus(&mut overlay, true);
        frame(false, |ctx| overlay.visible(ctx, false));
        // It still has the focus: that is no switch to it.
        focus(&mut overlay, true);
        assert!(!overlay.toggle);
        focus(&mut overlay, false);
        focus(&mut overlay, true);
        assert!(overlay.toggle);
    }
}
