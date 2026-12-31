//! The trainer's window: header, home screen and the tabs of each engine.
#[cfg(target_os = "android")]
use crate::android_native::bubble;
use crate::{
    bridges::{self, Edit, Health, Session},
    config::{RecentGames, SharedSettings},
    detector::{EngineKind, Game, Scripts},
    state::{GameState, LockKey, Locks, SharedState, toggle_lock},
    translator::Translator,
};
use eframe::egui::{self, Color32, RichText, Ui};
use quick::Quick;
use std::path::PathBuf;
mod browse;
mod bulk;
mod launcher;
mod licenses;
#[cfg(target_os = "android")]
mod native;
#[cfg(not(target_os = "android"))]
mod phone;
mod quick;
mod ram;
mod renpy;
mod rpgmaker;
mod scan;
mod search;
mod share;
#[cfg(test)]
mod tests;
pub(crate) mod theme;
#[cfg(not(target_os = "android"))]
mod toast;
mod tools;
mod unity;
pub(crate) mod widgets;
mod wolfrpg;
mod world;

fn change_speed(session: &Session, state: &mut GameState, speed: f32, message: &mut String) {
    if let Err(error) = session.set_speed(speed) {
        *message = error;
    } else {
        let scale = LockKey::Unity("scale".into(), String::new());
        state.held.locks.remove(&scale);
        state.held.speed = Some(speed);
        state.speed = Some(speed);
    }
}

fn speed_bar(ui: &mut Ui, session: &Session, state: &mut GameState, message: &mut String) {
    let mut speed = state.speed.unwrap_or(1.);
    ui.horizontal_wrapped(|ui| {
        ui.strong("Speed Hack");
        let slider = egui::Slider::new(&mut speed, 0.25..=10.)
            .step_by(0.05)
            .fixed_decimals(2)
            .suffix("×")
            .clamping(egui::SliderClamping::Edits);
        let mut chosen = ui.add(slider).changed().then_some(speed);
        for value in [1., 1.5, 2., 3., 5., 10.] {
            if ui
                .selectable_label(speed == value, format!("{value}×"))
                .clicked()
            {
                chosen = Some(value);
            }
        }
        if let Some(speed) = chosen {
            change_speed(session, state, speed, message);
            // Kept for this game, unlike a change by shortcut.
            state.held.chosen_speed = Some(speed);
        }
    });
}

/// Leaves 1066 points of the Steam Deck's 1280 pixels.
#[cfg(not(target_os = "android"))]
const DECK_ZOOM: f32 = 1.2;
const WARNING: &str = "WARNING: For single-player offline games ONLY. Never use UniversalCheats on multiplayer, online, or anti-cheat protected games (VAC, EAC, BattlEye, etc.)—injecting runtime bridges or DLL proxies can trigger permanent account bans.";

/// Send an edit. Editing a locked value moves the lock to the new value.
fn submit(session: &Session, locks: &mut Locks, edit: Edit) -> String {
    if let Some(locked) = locks.get_mut(&edit.key()) {
        *locked = edit.clone();
    }
    session.send(edit).err().unwrap_or_default()
}

/// The 🔒 beside an editable value. Returns whether it was clicked.
fn lock_toggle(ui: &mut Ui, locked: bool) -> bool {
    let hint = if locked {
        "Unlock this value"
    } else {
        "Lock at this value"
    };
    widgets::toggle(ui, locked, "🔒", theme::AMBER)
        .on_hover_text(hint)
        .clicked()
}

/// `edit` is what a lock restores, unless another value was typed.
fn lock_button(ui: &mut Ui, locks: &mut Locks, edit: Edit, editor: &mut quick::Editor) {
    let locked = locks.contains_key(&edit.key());
    if lock_toggle(ui, locked) {
        let typed = if locked { None } else { editor.take(&edit) };
        toggle_lock(locks, typed.unwrap_or(edit));
    }
}

pub struct Trainer {
    logo: widgets::Logo,
    #[cfg(target_os = "android")]
    status_bar: (std::time::Instant, i32),
    updater: crate::updater::Updater,
    #[cfg(not(target_os = "android"))]
    installer: crate::installer::Installer,
    compact: bool,
    #[cfg(target_os = "android")]
    mobile: crate::android_ui::Mobile,
    #[cfg(target_os = "android")]
    native: native::Native,
    #[cfg(target_os = "android")]
    windows_tab: bool,
    /// The height of the keyboard, while the page is drawn above a game.
    #[cfg(target_os = "android")]
    panel: Option<i32>,
    /// Go to the game once the bubble is allowed.
    #[cfg(target_os = "android")]
    minimizing: bool,
    #[cfg(not(target_os = "android"))]
    phones: phone::Phones,
    /// The games of a phone are shown, not those of this computer.
    #[cfg(not(target_os = "android"))]
    phone_tab: bool,
    #[cfg(not(target_os = "android"))]
    library: Vec<crate::launchers::App>,
    /// Shows only these games of the library.
    #[cfg(not(target_os = "android"))]
    library_search: String,
    /// What the rest of the launcher leaves for the list.
    #[cfg(not(target_os = "android"))]
    library_height: f32,
    /// Scroll the list to the selected game once.
    #[cfg(not(target_os = "android"))]
    library_reveal: bool,
    #[cfg(not(target_os = "android"))]
    scanning: Option<std::sync::mpsc::Receiver<Vec<crate::launchers::App>>>,
    #[cfg(not(target_os = "android"))]
    overlay: crate::overlay::Overlay,
    #[cfg(target_os = "windows")]
    ingame: crate::ingame::Host,
    #[cfg(not(target_os = "android"))]
    toast: toast::Toast,
    #[cfg(not(target_os = "android"))]
    wrapped_game: bool,
    show_settings: bool,
    show_details: bool,
    #[cfg(not(target_os = "android"))]
    download: Option<bridges::Download>,
    /// A game that is being started on another thread.
    #[cfg(not(target_os = "android"))]
    launching: Option<launcher::Launching>,
    opacity_pct: f32,
    translator: Translator,
    options: bridges::LaunchOptions,
    #[cfg(target_os = "linux")]
    protons: Vec<PathBuf>,
    state: SharedState,
    game: Option<Game>,
    /// What the user selected to get this game.
    selection: PathBuf,
    recent: RecentGames,
    #[cfg(not(target_os = "android"))]
    running: launcher::Running,
    quick: Quick,
    search: scan::Bar,
    maker: rpgmaker::Inspector,
    renpy: renpy::Inspector,
    unity: unity::Inspector,
    wolf: wolfrpg::Inspector,
    ram: ram::Ram,
    message: String,
    /// A copy of the game is running that we have no access to.
    #[cfg(target_os = "linux")]
    stray: bool,
    session: Option<Session>,
}

fn alpha_from_pct(pct: f32) -> u8 {
    (pct.clamp(50., 100.) / 100. * 255.).round() as u8
}

impl Trainer {
    pub fn new(
        #[cfg(not(target_os = "android"))] wrapped: Option<Vec<std::ffi::OsString>>,
    ) -> Self {
        let state = SharedState::default();
        let settings = SharedSettings::new(crate::config::AppSettings::load().into());
        #[cfg(not(target_os = "android"))]
        let start_hidden = wrapped.is_some();
        #[cfg(target_os = "android")]
        let start_hidden = false;
        let startup = !start_hidden && !cfg!(test);
        let trainer = Self {
            logo: Default::default(),
            #[cfg(target_os = "android")]
            status_bar: (
                std::time::Instant::now(),
                crate::android_ui::dispatch("statusBarHeight", "", ""),
            ),
            updater: crate::updater::Updater::new(startup),
            #[cfg(not(target_os = "android"))]
            installer: if startup {
                crate::installer::Installer::new()
            } else {
                Default::default()
            },
            compact: false,
            #[cfg(target_os = "android")]
            mobile: Default::default(),
            #[cfg(target_os = "android")]
            native: Default::default(),
            #[cfg(target_os = "android")]
            windows_tab: false,
            #[cfg(target_os = "android")]
            panel: None,
            #[cfg(target_os = "android")]
            minimizing: false,
            #[cfg(not(target_os = "android"))]
            phones: Default::default(),
            #[cfg(not(target_os = "android"))]
            phone_tab: false,
            #[cfg(not(target_os = "android"))]
            library: Vec::new(),
            #[cfg(not(target_os = "android"))]
            library_search: String::new(),
            #[cfg(not(target_os = "android"))]
            library_height: 0.,
            #[cfg(not(target_os = "android"))]
            library_reveal: false,
            #[cfg(not(target_os = "android"))]
            scanning: wrapped
                .as_ref()
                .is_none_or(Vec::is_empty)
                .then(launcher::scan),
            #[cfg(not(target_os = "android"))]
            overlay: crate::overlay::Overlay::new(start_hidden, settings.clone()),
            #[cfg(target_os = "windows")]
            ingame: Default::default(),
            #[cfg(not(target_os = "android"))]
            toast: Default::default(),
            #[cfg(not(target_os = "android"))]
            wrapped_game: false,
            show_settings: false,
            show_details: false,
            #[cfg(not(target_os = "android"))]
            download: None,
            #[cfg(not(target_os = "android"))]
            launching: None,
            opacity_pct: 84.,
            translator: Translator::new(),
            options: bridges::LaunchOptions {
                settings,
                ..Default::default()
            },
            #[cfg(target_os = "linux")]
            protons: Vec::new(),
            state,
            game: None,
            selection: PathBuf::new(),
            recent: RecentGames::load(),
            #[cfg(not(target_os = "android"))]
            running: Default::default(),
            quick: Default::default(),
            search: Default::default(),
            maker: Default::default(),
            renpy: Default::default(),
            unity: Default::default(),
            wolf: Default::default(),
            ram: Default::default(),
            message: String::new(),
            #[cfg(target_os = "linux")]
            stray: false,
            session: None,
        };
        #[cfg(not(target_os = "android"))]
        let mut trainer = trainer;
        #[cfg(not(target_os = "android"))]
        if let Some(args) = wrapped.filter(|args| !args.is_empty())
            && let Err(message) = trainer.launch_wrapped(args)
        {
            trainer.message = message;
            trainer.overlay = crate::overlay::Overlay::new(false, trainer.options.settings.clone());
        }
        trainer
    }

    pub fn install_style(&self, ctx: &egui::Context) {
        crate::fonts::install(ctx);
        #[cfg(not(target_os = "android"))]
        crate::overlay::show_cursor(ctx);
        theme::install(ctx, alpha_from_pct(self.opacity_pct));
    }

    /// Lets the overlay open above a game without taking the focus from it
    /// (Linux), or hide while it goes on being painted (Windows).
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub fn attach(&mut self, cc: &eframe::CreationContext<'_>) {
        self.overlay.attach(cc);
    }

    #[cfg(target_os = "linux")]
    pub fn wait_for_wrapper(&mut self) -> bool {
        // Native Wayland cannot hide a mapped surface. Delay creating it
        // until the first controller, global shortcut or in-game toggle.
        while self
            .overlay
            .waiting_for_toggle(self.session.as_ref().is_some_and(Session::toggle))
        {
            self.handle_speed_toggle();
            self.follow_values();
            self.handle_value_keys();
            if self.session.as_ref().is_some_and(Session::finished) {
                let restore = self.game.as_ref().is_some_and(|g| g.engine.memory_only());
                self.disconnect();
                if restore {
                    self.overlay =
                        crate::overlay::Overlay::new(false, self.options.settings.clone());
                    return true;
                }
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(33));
        }
        true
    }

    fn ready(&self) -> bool {
        if self.updater.installing {
            return false;
        }
        #[cfg(target_os = "android")]
        {
            self.mobile.available() && self.native.idle()
        }
        #[cfg(not(target_os = "android"))]
        {
            self.scanning.is_none() && self.download.is_none() && self.launching.is_none()
        }
    }

    fn disconnect(&mut self) {
        #[cfg(not(target_os = "android"))]
        {
            self.wrapped_game = false;
        }
        if self.session.is_some() {
            self.quick.remember_locks(&self.state);
        }
        if let Some(mut session) = self.session.take() {
            #[cfg(target_os = "android")]
            self.mobile.disconnect();
            self.message = session.disconnect().unwrap_or_else(|e| e.to_string());
            eprintln!("{}", self.message);
            self.message
                .push_str(&format!("\n{}", session.launch_details));
        }
        self.ram.close();
        self.maker.end_session();
        self.quick.end_session();
        *self.state.lock().unwrap() = Default::default();
    }

    fn editor(&mut self, ui: &mut Ui) {
        let Some(game) = &self.game else { return };
        let engine = game.engine;
        if game.scripts == Scripts::Memory
            && let Some(session) = self.session.as_ref().filter(|s| s.live())
        {
            let mut state = self.state.lock().unwrap();
            if state.unity.speed_available || engine == EngineKind::WolfRpg {
                ui.add_enabled_ui(state.unity.speed_available, |ui| {
                    speed_bar(ui, session, &mut state, &mut self.message)
                });
            }
            if !state.unity.speed_available {
                if engine == EngineKind::Cocos {
                    ui.weak("The speed of this game cannot be changed, or it has not drawn anything yet.");
                } else if cfg!(target_os = "linux") {
                    ui.weak("Speed Hack requires launching through Proton-SpeedHack.");
                }
            }
        }
        ui.horizontal_wrapped(|ui| {
            let quick = &mut self.quick;
            quick.tab(ui);
            match engine {
                EngineKind::RpgMaker(_) | EngineKind::ChronoTrigger => {
                    self.maker.tabs(ui, quick, engine)
                }
                EngineKind::RenPy => {
                    let settings = &self.options.settings;
                    self.renpy.tabs(ui, quick, settings, &mut self.message)
                }
                EngineKind::WolfRpg
                | EngineKind::GenericMemory
                | EngineKind::Unreal3
                | EngineKind::Genome { bridge: false }
                | EngineKind::Cocos => self.wolf.tabs(ui, quick),
                _ => {
                    let world = self.state.lock().unwrap().unity.world.is_some();
                    self.unity.tabs(ui, quick, engine, world)
                }
            }
        });
        ui.separator();
        let session = self.session.as_ref();
        if matches!(
            engine,
            EngineKind::Unity(_)
                | EngineKind::Unreal
                | EngineKind::Godot { .. }
                | EngineKind::Genome { bridge: true }
                | EngineKind::Sims4
        ) {
            self.unity.request(session, engine, self.quick.open);
        }
        if engine == EngineKind::RenPy {
            let choices = self.options.settings.lock().unwrap().choices;
            self.renpy.request(session, choices, self.quick.open);
        }
        let quick = &mut self.quick;
        let (state, translator, message) = (&self.state, &self.translator, &mut self.message);
        if quick.open {
            return quick.show(ui, session, state, &self.ram, translator, message);
        }
        let bar = &mut self.search;
        // Only a game that was started from here lets us read its memory.
        let here = game.executable.is_some();
        let has_ram = engine.memory_beside() && session.is_some() && here;
        if has_ram && self.ram.on && self.unity.searching() {
            return self.ram.show(ui, game, bar, quick, translator, message);
        }
        match engine {
            EngineKind::RpgMaker(_) | EngineKind::ChronoTrigger => self
                .maker
                .show(ui, engine, bar, quick, session, state, translator, message),
            EngineKind::RenPy => self
                .renpy
                .show(ui, bar, quick, session, state, translator, message),
            EngineKind::WolfRpg
            | EngineKind::GenericMemory
            | EngineKind::Unreal3
            | EngineKind::Genome { bridge: false }
            | EngineKind::Cocos => {
                self.wolf
                    .show(ui, bar, quick, session, state, translator, message, |_| ())
            }
            _ => {
                let ram = has_ram.then_some(&mut self.ram.on);
                self.unity.show(
                    ui, engine, bar, quick, session, state, translator, message, ram,
                )
            }
        }
    }
}

impl eframe::App for Trainer {
    #[cfg(not(target_os = "android"))]
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        if self.overlay.is_overlay() || self.overlay.is_hidden() {
            Color32::TRANSPARENT.to_normalized_gamma_f32()
        } else {
            theme::tint(theme::SPACE, alpha_from_pct(self.opacity_pct)).to_normalized_gamma_f32()
        }
    }

    #[cfg(not(target_os = "android"))]
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        #[cfg(target_os = "windows")]
        self.ingame.input(ctx, raw);
        self.overlay.input(ctx, raw);
    }

    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.render(ctx);
    }
}

#[cfg(target_os = "android")]
impl Trainer {
    /// Draws the page in the window above a game.
    pub fn render_panel(&mut self, ctx: &egui::Context, keyboard: i32) {
        self.panel = Some(keyboard);
        self.render(ctx);
        self.panel = None;
    }

    /// The Activity is gone, and the process ends next.
    pub fn close(&mut self) {
        self.disconnect();
        // Saves the values that are pinned.
        self.quick = Default::default();
        self.recent.save();
    }

    /// What the bubble shows: 0 for no bubble, 1 for a game that is starting
    /// or paused, 2 if values arrive.
    pub fn bubble(&self) -> i32 {
        let wanted = self.options.settings.lock().unwrap().bubble;
        match &self.session {
            Some(session) if wanted && !session.finished() => {
                1 + i32::from(session.health().0 == Health::Live)
            }
            _ => 0,
        }
    }
}

impl Trainer {
    #[cfg(not(target_os = "android"))]
    fn handle_speed_toggle(&mut self) {
        if std::mem::take(&mut self.overlay.speed_toggle)
            && let Some(session) = self.session.as_ref().filter(|s| s.live())
        {
            let fast = self.options.settings.lock().unwrap().fast_speed();
            let mut state = self.state.lock().unwrap();
            if self
                .game
                .as_ref()
                .is_some_and(|game| game.scripts == Scripts::Memory)
                && !state.unity.speed_available
            {
                return;
            }
            let speed = if state.speed.unwrap_or(1.) == 1. {
                fast
            } else {
                1.
            };
            change_speed(session, &mut state, speed, &mut self.message);
        }
    }

    /// Shortcuts of the pinned values, also while the trainer is hidden.
    #[cfg(not(target_os = "android"))]
    fn handle_value_keys(&mut self) {
        let mut said = Vec::new();
        for press in std::mem::take(&mut self.overlay.pressed) {
            let session = self.session.as_ref();
            let quick = &mut self.quick;
            said.extend(quick.press(press, session, &self.state, &self.ram, &self.translator));
        }
        if self.overlay.is_hidden() {
            // Not every place can show a message above the game.
            said.iter().for_each(|line| eprintln!("{line}"));
        }
        self.toast.say(said);
        self.quick
            .sync_keys(&mut self.overlay, self.session.is_some());
    }

    /// Shows messages, and above the game also the pinned values. Returns true
    /// if the window has no space for anything else.
    #[cfg(not(target_os = "android"))]
    fn above_game(&mut self, ctx: &egui::Context) -> bool {
        if !self.overlay.is_hidden() {
            self.toast.show(ctx);
            return false;
        }
        let session = self.session.as_ref().filter(|s| s.live());
        let pinned = match session.filter(|_| self.overlay.shows_values()) {
            Some(session) => self
                .quick
                .watched(session, &self.state, &self.ram, &self.translator),
            None => Vec::new(),
        };
        // The text stays for the trainer if there is no place above the game.
        let message = self.overlay.can_watch().then(|| self.toast.current(ctx));
        let passive = toast::Passive {
            pinned: &pinned,
            message: message.flatten(),
        };
        #[cfg(target_os = "linux")]
        if self.overlay.watch(ctx, passive.size(ctx)) {
            passive.show(ctx);
            return true;
        }
        #[cfg(not(target_os = "linux"))]
        passive.window(ctx);
        false
    }

    /// Keeps the pinned values up to date with the running game.
    fn follow_values(&mut self) {
        self.quick.sync(self.session.as_ref(), &self.state);
        let running = self.game.as_ref().filter(|_| self.session.is_some());
        self.ram.sync(&mut self.quick, running);
    }

    /// The connection as a colored pill, with details for the pointer.
    fn connection(&self, ui: &mut Ui) {
        let Some(session) = &self.session else {
            widgets::pill(ui, "● Offline", theme::MUTED);
            return;
        };
        let (health, mut text, detail) = session.health();
        let mut color = match health {
            Health::Live => theme::EMERALD,
            Health::Quiet => theme::AMBER,
            Health::Waiting => theme::CYAN,
        };
        if session.live() && self.state.lock().unwrap().unity.paused {
            text = "Connected · Live refresh is off".into();
            color = theme::VIOLET;
        }
        let pill = widgets::pill(ui, &format!("● {text}"), color);
        if !detail.is_empty() {
            pill.on_hover_text(detail);
        }
    }

    fn header(&mut self, ui: &mut Ui, split: bool) {
        ui.horizontal_wrapped(|ui| {
            if !split {
                self.logo.show(ui, if self.compact { 34. } else { 48. });
            }
            self.connection(ui);
            {
                let locks = &mut self.state.lock().unwrap().held.locks;
                let memory = &mut self.ram.state.lock().unwrap().held.locks;
                let count = locks.len() + memory.len();
                if count > 0
                    && ui
                        .button(
                            RichText::new(format!("🔓 Unlock All ({count})")).color(theme::AMBER),
                        )
                        .on_hover_text("Let the game change every locked value again")
                        .clicked()
                {
                    locks.clear();
                    memory.clear();
                }
            }
            #[cfg(target_os = "android")]
            {
                let title = if self.panel.is_some() {
                    "Minimize to Bubble"
                } else {
                    "Bubble"
                };
                if self.session.is_some() && ui.button(title).clicked() {
                    bubble::enable(&self.options.settings, true);
                    self.minimizing = true;
                }
                widgets::switch(ui, &mut self.show_settings, "Settings");
            }
            ui.checkbox(&mut self.translator.enabled, "Translate to English")
                .on_hover_text("100% offline built-in RPG glossary + local MarianMT (downloads ja/zh/ko model once on first use).");
            #[cfg(not(target_os = "android"))]
            {
                let shortcuts = self.options.settings.lock().unwrap().shortcuts();
                let overlay = egui::Button::new("Overlay Mode").selected(self.overlay.is_overlay());
                if ui
                    .add(overlay)
                    .on_hover_text(format!(
                        "Borderless translucent always-on-top overlay ({shortcuts})"
                    ))
                    .clicked()
                {
                    self.overlay.toggle_overlay_mode(ui.ctx());
                }
                if ui.available_size_before_wrap().x < 240. {
                    // A slider does not wrap by itself.
                    ui.end_row();
                }
                let slider = egui::Slider::new(&mut self.opacity_pct, 50.0..=100.0)
                    .fixed_decimals(0)
                    .suffix("%")
                    .text("Opacity");
                if ui.add(slider).changed() {
                    theme::install(ui.ctx(), alpha_from_pct(self.opacity_pct));
                }
                if widgets::switch(ui, &mut self.show_settings, "Settings") && !self.show_settings {
                    self.overlay.cancel_capture();
                }
                // Rows are precious while playing.
                if self.session.is_none() || ui.available_size_before_wrap().x > 330. {
                    let hint = RichText::new(format!("Toggle: {shortcuts}")).weak();
                    ui.add(egui::Label::new(hint).extend());
                }
            }
        });
        // Fingers cannot hover over the pill.
        #[cfg(target_os = "android")]
        if let Some(session) = &self.session
            && let (Health::Quiet, _, detail) = session.health()
        {
            ui.weak(detail);
        }
    }

    /// Everything above the page that scrolls.
    fn top(&mut self, ui: &mut Ui, panel: bool) {
        if !panel {
            self.updater
                .banner(ui, self.session.is_none() && self.ready());
        }
        // Half a phone screen, with the game in the other half.
        #[cfg(target_os = "android")]
        let split = panel || self.session.is_some() && crate::android_ui::split(ui.ctx());
        #[cfg(not(target_os = "android"))]
        let split = false;
        if !split {
            let text = RichText::new(WARNING).size(12.5).strong();
            widgets::notice(
                ui,
                theme::ROSE,
                text.color(Color32::from_rgb(255, 214, 220)),
            );
        }
        self.header(ui, split);
        if self.show_settings {
            widgets::card(ui, self.compact, |ui| {
                #[cfg(target_os = "android")]
                bubble::settings_ui(ui, &self.options.settings);
                self.updater.settings(ui);
                licenses::show(ui);
                #[cfg(not(target_os = "android"))]
                ui.add_enabled_ui(!self.updater.installing, |ui| self.installer.settings(ui));
                #[cfg(not(target_os = "android"))]
                self.overlay.settings_ui(ui);
            });
        }
        let live = self.session.as_ref().is_some_and(Session::live);
        self.translator.update(live.then_some(&self.state));
        if self.translator.enabled && !self.translator.status.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.small(&self.translator.status);
                if let Some(progress) = self.translator.progress {
                    ui.add(
                        egui::ProgressBar::new(progress)
                            .desired_width(180.)
                            .show_percentage(),
                    );
                }
            });
        }
    }

    fn render(&mut self, ctx: &egui::Context) {
        // Use physical width so changing the zoom cannot flip the breakpoint.
        let pixels = ctx.screen_rect().width() * ctx.pixels_per_point();
        #[cfg(target_os = "android")]
        let panel = self.panel.is_some();
        #[cfg(not(target_os = "android"))]
        let panel = false;
        let compact = pixels < 1400. || panel;
        #[cfg(not(target_os = "android"))]
        if self.compact != compact && *crate::GAMESCOPE {
            // Readable on a 7 inch screen, and larger targets for the trackpad.
            ctx.set_pixels_per_point(if compact {
                DECK_ZOOM
            } else {
                ctx.native_pixels_per_point().unwrap_or(1.)
            });
        }
        self.compact = compact;
        #[cfg(not(target_os = "android"))]
        if let Some(rx) = &self.scanning {
            match rx.try_recv() {
                Ok(apps) => {
                    self.library = apps;
                    // Refresh must never replace a direct runner with Steam.
                    let app = self
                        .game
                        .as_ref()
                        .and_then(|g| self.library.iter().find(|app| app.root == g.root));
                    let steam = app.and_then(crate::launchers::App::steam_id);
                    self.options.steam_id = self.options.steam_id.filter(|id| Some(*id) == steam);
                    self.scanning = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.message = "The search for installed games failed.".into();
                    self.scanning = None;
                }
                Err(_) => {}
            }
        }
        if self.session.as_ref().is_some_and(Session::finished) {
            crate::log(format_args!("The game session has ended."));
            #[cfg(not(target_os = "android"))]
            if self.wrapped_game && !self.game.as_ref().is_some_and(|g| g.engine.memory_only()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            self.disconnect();
        }
        self.follow_values();
        self.wolf
            .tools
            .pump(&mut self.quick, &self.state, self.session.as_ref());
        self.ram.pump(&mut self.quick);
        self.quick.save_when_due(ctx);
        if let Some(speed) = self.state.lock().unwrap().held.chosen_speed.take() {
            self.recent.set_speed(&self.selection, speed);
        }
        self.recent.save_when_due(ctx);
        #[cfg(target_os = "android")]
        if self.mobile.collapsed(ctx, self.session.as_ref(), panel) {
            return;
        }
        #[cfg(target_os = "android")]
        if self.minimizing && bubble::ready(ctx, &self.options.settings) {
            self.minimizing = false;
            if self.session.is_some() && self.options.settings.lock().unwrap().bubble {
                crate::android_ui::dispatch("minimize", "", "");
            }
        }
        #[cfg(not(target_os = "android"))]
        self.poll_launch(ctx);
        #[cfg(target_os = "linux")]
        self.overlay
            .set_engine(self.game.as_ref().map(|g| g.engine));
        #[cfg(target_os = "windows")]
        self.overlay.set_game(
            self.game
                .as_ref()
                .filter(|_| self.session.is_some())
                .and_then(|game| game.executable.as_deref()),
        );
        #[cfg(target_os = "windows")]
        {
            self.ingame.follow(
                self.game
                    .as_ref()
                    .filter(|_| self.session.as_ref().is_some_and(Session::connected))
                    .and_then(|game| game.executable.as_deref()),
            );
            self.overlay.set_ingame(ctx, self.ingame.covers_screen());
        }
        #[cfg(not(target_os = "android"))]
        self.overlay.update(
            ctx,
            self.wrapped_game || self.session.as_ref().is_some_and(Session::connected),
            self.session.as_ref().is_some_and(Session::toggle),
        );
        #[cfg(target_os = "windows")]
        self.ingame.frame(ctx, self.overlay.draws_ingame());
        #[cfg(not(target_os = "android"))]
        self.handle_speed_toggle();
        #[cfg(not(target_os = "android"))]
        self.handle_value_keys();
        #[cfg(not(target_os = "android"))]
        self.poll_download(ctx);
        #[cfg(not(target_os = "android"))]
        if self.above_game(ctx) {
            return;
        }
        #[cfg(target_os = "android")]
        let above_game = false;
        #[cfg(not(target_os = "android"))]
        let above_game = self.overlay.is_overlay();
        let frame_fill = if above_game {
            theme::tint(theme::SPACE, alpha_from_pct(self.opacity_pct))
        } else {
            theme::SPACE
        };
        let mut frame = egui::Frame::central_panel(&ctx.style())
            .fill(frame_fill)
            .inner_margin(if self.compact { 8 } else { 20 });
        // Keep the version in the bottom margin, outside the scrolling content.
        frame.inner_margin.bottom = 20;
        if panel {
            // The rest of the window stays transparent.
            frame = frame
                .corner_radius(theme::RADIUS + 8)
                .stroke(egui::Stroke::new(1_f32, theme::BORDER));
        }
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            if !above_game && !panel {
                theme::nebula(ui);
            }
            ui.painter().text(
                ui.max_rect().right_bottom() + egui::vec2(0., 10.),
                egui::Align2::RIGHT_CENTER,
                concat!("v", env!("CARGO_PKG_VERSION")),
                egui::FontId::proportional(11.),
                theme::MUTED,
            );
            if self.compact {
                let spacing = ui.spacing_mut();
                spacing.item_spacing = egui::vec2(6., 4.);
                spacing.button_padding = egui::vec2(8., 5.);
                spacing.interact_size.y = 30.;
                spacing.slider_width = 86.;
            } else {
                let spacing = ui.spacing_mut();
                spacing.item_spacing = egui::vec2(8., 7.);
                spacing.button_padding = egui::vec2(10., 5.);
                spacing.interact_size.y = 28.;
            }
            #[cfg(not(target_os = "android"))]
            self.installer.modal(ctx);
            #[cfg(target_os = "android")]
            if !panel {
                // Insets can arrive after NativeActivity startup and change on rotation.
                let (last, height) = &mut self.status_bar;
                if last.elapsed() >= std::time::Duration::from_millis(500) {
                    *height = crate::android_ui::dispatch("statusBarHeight", "", "");
                    *last = std::time::Instant::now();
                }
                ui.add_space((*height as f32 / ctx.pixels_per_point()).max(36.0));
            }
            // egui counts widgets to recognize them. Rows that come and go up here
            // must not take the focus from a text field further down.
            ui.scope(|ui| self.top(ui, panel));
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    widgets::card(ui, self.compact, |ui| self.game_panel(ui));
                    self.editor(ui);
                });
        });
        #[cfg(target_os = "android")]
        crate::android_ui::above_keyboard(ctx, self.panel);
        #[cfg(not(target_os = "android"))]
        if *crate::GAMESCOPE
            && let Some(pos) = ctx.pointer_hover_pos()
        {
            // Gamescope may suppress the hardware cursor even while sending motion.
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Tooltip,
                "deck cursor".into(),
            ));
            painter.circle_filled(pos, 5., Color32::BLACK);
            painter.circle_filled(pos, 3.5, Color32::WHITE);
        }
    }
}
