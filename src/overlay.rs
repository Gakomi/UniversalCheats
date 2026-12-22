use eframe::egui::{self, Event, Key, Modifiers, RawInput, ViewportCommand as Cmd, WindowLevel};
use gilrs::{Button, EventType, Gilrs};
use global_hotkey::{
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    hotkey::{Code, HotKey},
};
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
                                    text =
                                        text.background_color(egui::Color32::DARK_GREEN).strong();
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

fn chord(pressed: impl Fn(Button) -> bool) -> bool {
    use Button::*;
    pressed(Select) && (pressed(South) || (pressed(LeftTrigger) && pressed(RightTrigger)))
}

pub struct Overlay {
    pad: Option<Gilrs>,
    #[cfg(target_os = "linux")]
    pad_init: std::sync::mpsc::Receiver<Gilrs>,
    hotkey: Option<GlobalHotKeyManager>,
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
    pub fn new(start_hidden: bool) -> Self {
        #[cfg(target_os = "linux")]
        let (tx, pad_init) = std::sync::mpsc::channel();
        #[cfg(target_os = "linux")]
        std::thread::spawn(move || match Gilrs::new() {
            Ok(pad) => {
                let _ = tx.send(pad);
            }
            Err(e) => eprintln!("Controller support unavailable: {e}"),
        });
        Self {
            #[cfg(target_os = "linux")]
            pad_init,
            #[cfg(target_os = "linux")]
            pad: None,
            #[cfg(not(target_os = "linux"))]
            pad: Gilrs::new().ok(),
            hotkey: start_hidden.then(Self::register_hotkey).flatten(),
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
        }
    }

    pub fn input(&mut self, ctx: &egui::Context, raw: &mut RawInput) {
        let local = raw.events.iter().any(|e| {
            matches!(
                e,
                Event::Key {
                    key: Key::PageUp,
                    pressed: true,
                    repeat: false,
                    ..
                }
            )
        });
        self.toggle |= local;
        self.poll(Some((ctx, raw)));
    }

    #[cfg(target_os = "linux")]
    pub fn waiting_for_toggle(&mut self, bridge_toggle: bool) -> bool {
        if !self.initial_hide {
            return false;
        }
        self.poll(None);
        if !self.toggle && !bridge_toggle {
            return true;
        }
        self.toggle = true;
        self.initial_hide = false;
        false
    }

    fn poll(&mut self, mut input: Option<(&egui::Context, &mut RawInput)>) {
        use Button::*;
        self.toggle |= GlobalHotKeyEvent::receiver()
            .try_iter()
            .any(|e| e.state == HotKeyState::Pressed);
        #[cfg(target_os = "linux")]
        if self.pad.is_none() {
            self.pad = self.pad_init.try_recv().ok();
        }
        let Some(pad) = &mut self.pad else { return };
        while let Some(event) = pad.next_event() {
            let EventType::ButtonPressed(button, _) = event.event else {
                continue;
            };
            let gamepad = pad.gamepad(event.id);
            if matches!(button, Select | South | LeftTrigger | RightTrigger)
                && chord(|b| gamepad.is_pressed(b))
            {
                self.toggle = true;
                continue;
            }
            let Some((ctx, raw)) = input.as_mut() else {
                continue;
            };
            if self.hidden || !raw.focused || gamepad.is_pressed(Select) {
                continue;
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

    fn visible(&mut self, ctx: &egui::Context, visible: bool) {
        self.hidden = !visible;
        self.keyboard = None;
        self.focus_next = visible;
        ctx.send_viewport_cmd(Cmd::WindowLevel(if visible && self.active {
            WindowLevel::AlwaysOnTop
        } else {
            WindowLevel::Normal
        }));
        if !visible {
            ctx.send_viewport_cmd(Cmd::Visible(false));
            return;
        }
        ctx.send_viewport_cmd(Cmd::Decorations(!self.active));
        restore_window(ctx);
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
            self.hotkey = if self.manual {
                Self::register_hotkey()
            } else {
                None
            };
            self.visible(ctx, true);
        }
    }

    pub fn update(&mut self, ctx: &egui::Context, connected: bool, bridge_toggle: bool) {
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
        if self.focus_next {
            self.focus_next = false;
            if self.active {
                ctx.send_viewport_cmd(Cmd::WindowLevel(WindowLevel::AlwaysOnTop));
            }
            ctx.send_viewport_cmd(Cmd::Maximized(true));
            ctx.send_viewport_cmd(Cmd::Focus);
        }
        let toggle = std::mem::take(&mut self.toggle) || bridge_toggle != self.bridge_toggle;
        self.bridge_toggle = bridge_toggle;
        if connected != self.active && !self.manual {
            self.active = connected;
            self.last = None;
            if connected {
                self.hotkey = Self::register_hotkey();
                if self.can_hide() {
                    self.visible(ctx, false);
                }
            } else {
                self.hotkey = None;
                self.visible(ctx, true);
            }
        } else if connected && self.manual {
            self.manual = false;
        }
        if self.active
            && toggle
            && self
                .last
                .is_none_or(|t| t.elapsed() > Duration::from_millis(300))
        {
            self.last = Some(Instant::now());
            if self.hidden || self.can_hide() {
                self.visible(ctx, self.hidden);
            }
        }
        if self.hidden && !self.manual && !self.can_hide() {
            self.visible(ctx, true);
        }
        if let Some(kb) = &self.keyboard {
            kb.draw(ctx);
        }
    }

    fn register_hotkey() -> Option<GlobalHotKeyManager> {
        #[cfg(target_os = "linux")]
        if !*crate::USE_X11 {
            return None;
        }
        GlobalHotKeyManager::new()
            .ok()
            .filter(|m| m.register(HotKey::new(None, Code::PageUp)).is_ok())
    }

    fn can_hide(&self) -> bool {
        #[cfg(target_os = "linux")]
        if !*crate::USE_X11 {
            return false;
        }
        self.hotkey.is_some()
            || self
                .pad
                .as_ref()
                .is_some_and(|p| p.gamepads().next().is_some())
    }

    pub fn controls(&mut self, ui: &mut egui::Ui) {
        if !self.active {
            return;
        }
        if self.can_hide() {
            if ui.button("Resume Game / Hide Overlay").clicked() {
                self.visible(ui.ctx(), false);
            }
        } else {
            ui.weak("Overlay unavailable · switch windows manually");
        }
        if self.hotkey.is_some() {
            ui.weak("PageUp");
        }
        ui.weak("View + A");
    }
}

fn restore_window(ctx: &egui::Context) {
    // Let the compositor choose the usable area, including titlebar and panels.
    ctx.send_viewport_cmd(Cmd::Visible(true));
    ctx.send_viewport_cmd(Cmd::Minimized(false));
    ctx.send_viewport_cmd(Cmd::Maximized(true));
    ctx.send_viewport_cmd(Cmd::Focus);
    ctx.request_repaint();
}

#[test]
fn restore_maximizes_without_forcing_geometry() {
    let ctx = egui::Context::default();
    let output = ctx.run(Default::default(), restore_window);
    let commands = &output.viewport_output[&egui::ViewportId::ROOT].commands;
    assert!(matches!(
        commands.as_slice(),
        [
            Cmd::Visible(true),
            Cmd::Minimized(false),
            Cmd::Maximized(true),
            Cmd::Focus
        ]
    ));
}

#[test]
fn pad_controls() {
    use Button::*;
    for buttons in [vec![Select, South], vec![Select, LeftTrigger, RightTrigger]] {
        assert!(chord(|b| buttons.contains(&b)));
    }
    assert!(!chord(|b| b == South));
    let mut kb = Keyboard::default();
    let mut raw = RawInput::default();
    kb.input(DPadLeft, &mut raw);
    kb.input(DPadUp, &mut raw);
    kb.input(South, &mut raw);
    assert_eq!(raw.events, vec![Event::Text("*".into())]);
}
