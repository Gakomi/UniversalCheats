//! The trainer in a window above the running game, opened with the bubble of
//! `OverlayBubbleService.java`. winit draws only while the Activity is visible,
//! so a thread of our own draws the same page on the surface of that window.
use crate::{
    android_ui::dispatch,
    config::SharedSettings,
    ui::{Trainer, theme, widgets},
};
use android_activity::ndk::native_window::NativeWindow;
use eframe::{
    egui::{self, Event, Key, Modifiers, PointerButton, TouchPhase, Ui},
    egui_glow::Painter,
    glow,
};
use glutin::{
    config::{Api, Config, ConfigTemplateBuilder},
    context::{ContextApi, ContextAttributesBuilder, PossiblyCurrentContext},
    display::{Display, DisplayApiPreference},
    prelude::*,
    surface::{Surface, SurfaceAttributesBuilder, WindowSurface},
};
use jni::{
    EnvUnowned,
    errors::LogErrorAndDefault,
    jni_mangle,
    objects::{JClass, JObject, JString},
};
use raw_window_handle::{AndroidDisplayHandle, HasWindowHandle, RawDisplayHandle};
use std::{
    error::Error,
    num::NonZeroU32,
    sync::{Arc, Mutex, TryLockError, mpsc},
    time::{Duration, Instant},
};

type Shared = Arc<Mutex<Trainer>>;

/// The trainer of the running Activity.
static TRAINER: Mutex<Option<Shared>> = Mutex::new(None);
/// The thread that draws the panel, from its first opening to the end of the service.
static PANEL: Mutex<Option<mpsc::Sender<Input>>> = Mutex::new(None);

enum Input {
    /// The surface is new, or has another size.
    Open(NativeWindow, [u32; 2], f32),
    /// Answers once the surface is no longer used.
    Close(mpsc::SyncSender<()>),
    Touch(i32, i32, egui::Pos2),
    Type(String, i32),
    Key(i32),
    Keyboard(i32),
    Blur,
}

/// Lets the bubble open this trainer. The Activity draws it as usual.
pub struct App(Shared);

impl App {
    pub fn new(trainer: Trainer) -> Self {
        let trainer = Arc::new(Mutex::new(trainer));
        *TRAINER.lock().unwrap() = Some(trainer.clone());
        Self(trainer)
    }
}

impl Drop for App {
    fn drop(&mut self) {
        // Ends the session, which can take a moment. Keep that out of the lock.
        let trainer = TRAINER.lock().unwrap().take();
        drop(trainer);
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.0.lock().unwrap().update(ctx, frame);
    }
}

fn allowed() -> bool {
    dispatch("overlayAllowed", "", "") == 1
}

pub fn enable(settings: &SharedSettings, on: bool) {
    let mut settings = settings.lock().unwrap();
    if settings.bubble == on {
        return;
    }
    settings.bubble = on;
    if let Err(e) = settings.save() {
        eprintln!("Settings not saved: {e}");
    }
}

/// Android 15 and later block this permission for apps from outside a store.
fn restricted(ui: &mut Ui) {
    if android_activity::AndroidApp::sdk_version() < 35 {
        return;
    }
    ui.weak("Is the switch gray? Tap it once and close the message. Then open App info, tap ⋮ at the top and Allow restricted settings. Now the switch works.");
    if ui.button("App info").clicked() {
        dispatch("appSettings", "", "");
    }
}

/// Whether a game can start. Asks first if Android would not show the bubble.
pub fn ready(ctx: &egui::Context, settings: &SharedSettings) -> bool {
    if !settings.lock().unwrap().bubble || allowed() {
        return true;
    }
    let frame = egui::Frame::popup(&ctx.style())
        .fill(theme::CARD)
        .inner_margin(14);
    let modal = egui::Modal::new("floating bubble".into()).frame(frame);
    let modal = modal.show(ctx, |ui| {
        ui.set_max_width(320.);
        ui.spacing_mut().item_spacing.y = 10.;
        ui.spacing_mut().button_padding = egui::vec2(12., 9.);
        ui.heading("Open the trainer above your game");
        ui.label("A small bubble stays on top of the game. Tap it to change values without leaving the game. Android asks you to allow “Display over other apps” for this.");
        if ui.add(widgets::primary("Enable Floating Bubble")).clicked() {
            dispatch("overlaySettings", "", "");
        }
        restricted(ui);
        let later = ui.button("Not now").clicked();
        if later {
            enable(settings, false);
        }
        later
    });
    ctx.request_repaint_after(Duration::from_millis(300));
    modal.inner
}

pub fn settings_ui(ui: &mut Ui, settings: &SharedSettings) {
    if allowed() {
        let mut on = settings.lock().unwrap().bubble;
        if ui.checkbox(&mut on, "Floating Bubble").changed() {
            enable(settings, on);
        }
        ui.weak("Opens the trainer above the running game.");
        return;
    }
    if ui.button("Enable Floating Bubble").clicked() {
        enable(settings, true);
        dispatch("overlaySettings", "", "");
    }
    ui.weak("Opens the trainer above the running game. Android asks you to allow “Display over other apps”.");
    restricted(ui);
}

/// The panel's place on the screen. Without a surface, nothing is drawn.
struct Window {
    surface: Surface<WindowSurface>,
    size: [u32; 2],
    density: f32,
    _window: NativeWindow,
}

struct Canvas {
    display: Display,
    config: Config,
    context: PossiblyCurrentContext,
    painter: Painter,
}

fn attach(
    display: &Display,
    config: &Config,
    window: &NativeWindow,
    size: [u32; 2],
) -> Result<Surface<WindowSurface>, Box<dyn Error>> {
    let [width, height] = size.map(|side| NonZeroU32::new(side).unwrap_or(NonZeroU32::MIN));
    let attributes = SurfaceAttributesBuilder::<WindowSurface>::new().build(
        window.window_handle()?.as_raw(),
        width,
        height,
    );
    // The window is kept for as long as the surface.
    Ok(unsafe { display.create_window_surface(config, &attributes)? })
}

impl Canvas {
    fn new(
        window: &NativeWindow,
        size: [u32; 2],
    ) -> Result<(Self, Surface<WindowSurface>), Box<dyn Error>> {
        let handle = RawDisplayHandle::Android(AndroidDisplayHandle::new());
        let display = unsafe { Display::new(handle, DisplayApiPreference::Egl)? };
        let template = ConfigTemplateBuilder::new()
            .with_api(Api::GLES2)
            .with_alpha_size(8)
            .with_depth_size(0)
            .with_stencil_size(0)
            .build();
        let config = unsafe { display.find_configs(template)? }
            .next()
            .ok_or("No EGL configuration with transparency.")?;
        let attributes = ContextAttributesBuilder::new()
            .with_context_api(ContextApi::Gles(None))
            .build(None);
        let context = unsafe { display.create_context(&config, &attributes)? };
        let surface = attach(&display, &config, window, size)?;
        let context = context.make_current(&surface)?;
        let gl = unsafe {
            glow::Context::from_loader_function_cstr(|name| display.get_proc_address(name))
        };
        let painter = Painter::new(Arc::new(gl), "", None, true)?;
        let canvas = Self {
            display,
            config,
            context,
            painter,
        };
        Ok((canvas, surface))
    }
}

#[derive(Default)]
struct Panel {
    ctx: egui::Context,
    canvas: Option<Canvas>,
    window: Option<Window>,
    events: Vec<Event>,
    /// The finger that acts as the pointer.
    finger: Option<i32>,
    keyboard: i32,
    typing: bool,
}

impl Panel {
    fn close(&mut self) {
        if let Some(canvas) = &self.canvas {
            let _ = canvas.context.make_not_current_in_place();
        }
        self.window = None;
    }

    fn open(
        &mut self,
        window: NativeWindow,
        size: [u32; 2],
        density: f32,
    ) -> Result<(), Box<dyn Error>> {
        // Only one surface can use a window.
        self.close();
        let surface = match &self.canvas {
            Some(canvas) => {
                let surface = attach(&canvas.display, &canvas.config, &window, size)?;
                canvas.context.make_current(&surface)?;
                surface
            }
            None => {
                let (canvas, surface) = Canvas::new(&window, size)?;
                self.canvas = Some(canvas);
                surface
            }
        };
        self.window = Some(Window {
            surface,
            size,
            density,
            _window: window,
        });
        Ok(())
    }

    fn input(&mut self, input: Input) {
        match input {
            Input::Open(window, size, density) => {
                if let Err(e) = self.open(window, size, density) {
                    eprintln!("The panel cannot be drawn: {e}");
                    self.close();
                }
            }
            Input::Close(done) => {
                self.close();
                self.blur();
                (self.finger, self.keyboard, self.typing) = (None, 0, false);
                self.events = vec![Event::PointerGone];
                let _ = done.send(());
            }
            Input::Touch(action, finger, pixels) => {
                let density = self.window.as_ref().map_or(1., |w| w.density);
                touch(
                    &mut self.events,
                    &mut self.finger,
                    action,
                    finger,
                    pixels / density,
                );
            }
            Input::Type(text, erase) => {
                for _ in 0..erase {
                    press(&mut self.events, Key::Backspace);
                }
                let text: String = text.chars().filter(|c| !c.is_control()).collect();
                if !text.is_empty() {
                    self.events.push(Event::Text(text));
                }
            }
            Input::Key(code) => {
                if let Some(key) = key(code) {
                    press(&mut self.events, key);
                }
            }
            Input::Keyboard(height) => self.keyboard = height,
            Input::Blur => self.blur(),
        }
    }

    fn blur(&mut self) {
        self.ctx.memory_mut(|m| {
            if let Some(field) = m.focused() {
                m.surrender_focus(field);
            }
        });
    }

    /// Returns how long the page stays as it is without new input.
    fn draw(&mut self, trainer: &Mutex<Trainer>, time: f64) -> Option<Duration> {
        let (Some(window), Some(canvas)) = (&self.window, &mut self.canvas) else {
            return None;
        };
        let [width, height] = window.size.map(|side| side as f32 / window.density);
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, height),
            )),
            max_texture_side: Some(canvas.painter.max_texture_side()),
            time: Some(time),
            focused: true,
            events: std::mem::take(&mut self.events),
            ..Default::default()
        };
        let viewport = raw.viewports.entry(egui::ViewportId::ROOT).or_default();
        viewport.native_pixels_per_point = Some(window.density);
        let keyboard = self.keyboard;
        let output = self.ctx.run(raw, |ctx| {
            trainer.lock().unwrap().render_panel(ctx, keyboard);
        });
        let shapes = self.ctx.tessellate(output.shapes, output.pixels_per_point);
        canvas.painter.clear(window.size, [0.; 4]);
        canvas.painter.paint_and_update_textures(
            window.size,
            output.pixels_per_point,
            &shapes,
            &output.textures_delta,
        );
        if let Err(e) = window.surface.swap_buffers(&canvas.context) {
            eprintln!("The panel was not drawn: {e}");
        }
        let typing = output.platform_output.ime.is_some();
        if typing != self.typing {
            self.typing = typing;
            dispatch("typing", "", if typing { "1" } else { "" });
        }
        let viewport = output.viewport_output.get(&egui::ViewportId::ROOT);
        Some(viewport.map_or(Duration::MAX, |v| v.repaint_delay))
    }
}

/// Also moves the pointer, as egui's own backend does.
fn touch(
    events: &mut Vec<Event>,
    pointer: &mut Option<i32>,
    action: i32,
    finger: i32,
    pos: egui::Pos2,
) {
    let phase = match action {
        0 => TouchPhase::Start,
        1 => TouchPhase::End,
        2 => TouchPhase::Move,
        _ => TouchPhase::Cancel,
    };
    events.push(Event::Touch {
        device_id: egui::TouchDeviceId(0),
        id: egui::TouchId::from(finger as u64),
        phase,
        pos,
        force: None,
    });
    if pointer.is_some_and(|first| first != finger) {
        return;
    }
    let button = |pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    *pointer = Some(finger);
    match phase {
        TouchPhase::Start => events.extend([Event::PointerMoved(pos), button(true)]),
        TouchPhase::Move => events.push(Event::PointerMoved(pos)),
        TouchPhase::End => {
            *pointer = None;
            events.extend([button(false), Event::PointerGone]);
        }
        TouchPhase::Cancel => {
            *pointer = None;
            events.push(Event::PointerGone);
        }
    }
}

fn press(events: &mut Vec<Event>, key: Key) {
    events.extend([true, false].map(|pressed| Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    }));
}

/// From the numbers of Android's `KeyEvent`.
fn key(code: i32) -> Option<Key> {
    Some(match code {
        19 => Key::ArrowUp,
        20 => Key::ArrowDown,
        21 => Key::ArrowLeft,
        22 => Key::ArrowRight,
        61 => Key::Tab,
        66 | 160 => Key::Enter,
        67 => Key::Backspace,
        112 => Key::Delete,
        122 => Key::Home,
        123 => Key::End,
        _ => return None,
    })
}

fn run(trainer: Shared, inputs: mpsc::Receiver<Input>) {
    let start = Instant::now();
    let mut panel = Panel::default();
    trainer.lock().unwrap().install_style(&panel.ctx);
    // When to draw again without new input.
    let mut next: Option<Instant> = None;
    loop {
        let input = match next {
            None => inputs
                .recv()
                .map_err(|_| mpsc::RecvTimeoutError::Disconnected),
            Some(at) => inputs.recv_timeout(at.saturating_duration_since(Instant::now())),
        };
        match input {
            Ok(input) => panel.input(input),
            Err(mpsc::RecvTimeoutError::Timeout) => (),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        for input in inputs.try_iter() {
            panel.input(input);
        }
        next = panel
            .draw(&trainer, start.elapsed().as_secs_f64())
            .and_then(|delay| Instant::now().checked_add(delay));
    }
    if let Some(canvas) = &mut panel.canvas {
        canvas.painter.destroy();
    }
}

fn send(input: Input) {
    if let Some(panel) = &*PANEL.lock().unwrap() {
        let _ = panel.send(input);
    }
}

#[jni_mangle("io.github.gakomi.universalcheats.OverlayBubbleService")]
pub fn status(_: EnvUnowned, _: JClass) -> i32 {
    let trainer = TRAINER.lock().unwrap().clone();
    // This is Android's main thread, which must never wait for a frame.
    match trainer.as_ref().map(|t| t.try_lock()) {
        None => 0,
        Some(Ok(trainer)) => trainer.bubble(),
        Some(Err(TryLockError::WouldBlock)) => -1,
        Some(Err(TryLockError::Poisoned(_))) => 0,
    }
}

#[jni_mangle("io.github.gakomi.universalcheats.OverlayBubbleService")]
pub fn surface(
    mut env: EnvUnowned,
    _: JClass,
    surface: JObject,
    width: i32,
    height: i32,
    density: f32,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        if surface.is_null() {
            let (done, closed) = mpsc::sync_channel(1);
            send(Input::Close(done));
            // Ends at once if there is no thread.
            let _ = closed.recv();
            return Ok(());
        }
        // The Surface is a valid argument of this call.
        let window =
            unsafe { NativeWindow::from_surface(env.get_raw().cast(), surface.as_raw().cast()) };
        let (Some(window), Some(trainer)) = (window, TRAINER.lock().unwrap().clone()) else {
            return Ok(());
        };
        PANEL.lock().unwrap().get_or_insert_with(|| {
            let (sender, inputs) = mpsc::channel();
            std::thread::spawn(move || run(trainer, inputs));
            sender
        });
        let size = [width, height].map(|side| side.max(1) as u32);
        send(Input::Open(window, size, density));
        Ok(())
    })
    .resolve::<LogErrorAndDefault>()
}

#[jni_mangle("io.github.gakomi.universalcheats.OverlayBubbleService")]
pub fn finish(_: EnvUnowned, _: JClass) {
    let trainer = TRAINER.lock().unwrap().take();
    if let Some(Ok(mut trainer)) = trainer.as_ref().map(|t| t.lock()) {
        trainer.close();
    }
}

/// The service has ended.
#[jni_mangle("io.github.gakomi.universalcheats.OverlayBubbleService")]
pub fn end(_: EnvUnowned, _: JClass) {
    *PANEL.lock().unwrap() = None;
}

#[jni_mangle("io.github.gakomi.universalcheats.OverlayBubbleService", "touch")]
pub fn on_touch(_: EnvUnowned, _: JClass, action: i32, finger: i32, x: f32, y: f32) {
    send(Input::Touch(action, finger, egui::pos2(x, y)));
}

#[jni_mangle("io.github.gakomi.universalcheats.OverlayBubbleService", "type")]
pub fn on_type(mut env: EnvUnowned, _: JClass, text: JString, erase: i32) {
    env.with_env(|env| -> jni::errors::Result<()> {
        send(Input::Type(text.try_to_string(env)?, erase));
        Ok(())
    })
    .resolve::<LogErrorAndDefault>()
}

#[jni_mangle("io.github.gakomi.universalcheats.OverlayBubbleService", "key")]
pub fn on_key(_: EnvUnowned, _: JClass, code: i32) {
    send(Input::Key(code));
}

#[jni_mangle("io.github.gakomi.universalcheats.OverlayBubbleService")]
pub fn keyboard(_: EnvUnowned, _: JClass, height: i32) {
    send(Input::Keyboard(height));
}

#[jni_mangle("io.github.gakomi.universalcheats.OverlayBubbleService")]
pub fn blur(_: EnvUnowned, _: JClass) {
    send(Input::Blur);
}
