use crate::{
    bridges::{self, Edit, Session},
    config::SharedSettings,
    detector::{self, Engine, EngineKind, Game, Runtime, Scripts},
    state::{ActorField, GameState, LockKey, Locks, Named, SharedState, toggle_lock},
    translator::Translator,
};
use eframe::egui::{self, Color32, RichText, Ui};
use quick::Quick;
use serde_json::Value;
use std::{borrow::Cow, collections::BTreeMap, path::PathBuf};
#[cfg(target_os = "android")]
mod native;
mod quick;
mod renpy;
mod scan;
mod unity;
mod wolfrpg;

fn change_speed(session: &Session, state: &mut GameState, speed: f32, message: &mut String) {
    if let Err(error) = session.set_speed(speed) {
        *message = error;
    } else {
        state
            .locks
            .remove(&LockKey::Unity("scale".into(), String::new()));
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
        if ui.add(slider).changed() {
            change_speed(session, state, speed, message);
        }
        for value in [1., 1.5, 2., 3., 5., 10.] {
            if ui
                .selectable_label(speed == value, format!("{value}×"))
                .clicked()
            {
                change_speed(session, state, value, message);
            }
        }
    });
}

/// Leaves 1066 points of the Steam Deck's 1280 pixels.
#[cfg(not(target_os = "android"))]
const DECK_ZOOM: f32 = 1.2;
const MINT: Color32 = Color32::from_rgb(103, 226, 190);
const WARNING: &str = "WARNING: For single-player offline games ONLY. Never use UniversalCheats on multiplayer, online, or anti-cheat protected games (VAC, EAC, BattlEye, etc.)—injecting runtime bridges or DLL proxies can trigger permanent account bans.";
const DETAIL_HEADING: Color32 = Color32::from_rgb(240, 244, 248);
const DETAIL_PATH: Color32 = Color32::from_rgb(185, 195, 210);

fn metadata(ui: &mut Ui, label: &str, value: impl ToString) {
    let mut job = egui::text::LayoutJob::default();
    for (text, bold, color) in [
        (format!("{label}: "), true, DETAIL_HEADING),
        (value.to_string(), false, DETAIL_PATH),
    ] {
        job.append(
            &text,
            0.,
            egui::TextFormat {
                font_id: egui::FontId::new(12.5, crate::fonts::details(bold)),
                color,
                ..Default::default()
            },
        );
    }
    ui.add(egui::Label::new(job).wrap());
}

/// Send an edit. Editing a locked value moves the lock to the new value.
fn submit(session: &Session, locks: &mut Locks, edit: Edit) -> String {
    if let Some(locked) = locks.get_mut(&edit.key()) {
        *locked = edit.clone();
    }
    session.send(edit).err().unwrap_or_default()
}

/// The 🔒 toggle beside an editable value. `edit` restores that value.
fn lock_button(ui: &mut Ui, locks: &mut Locks, edit: Edit) {
    let mut locked = locks.contains_key(&edit.key());
    let hint = if locked {
        "Unlock this value"
    } else {
        "Lock at the current value"
    };
    if ui
        .toggle_value(&mut locked, "🔒")
        .on_hover_text(hint)
        .changed()
    {
        toggle_lock(locks, edit);
    }
}

/// Tint a row whose value is locked. Call before adding its contents.
fn highlight(ui: &Ui, locked: bool, height: f32) {
    if locked {
        let rect =
            egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), height));
        ui.painter().rect_filled(rect, 4., LOCKED);
    }
}

fn status_banner(ui: &mut Ui, message: &str) {
    egui::Frame::new()
        .fill(Color32::from_rgb(62, 51, 35))
        .inner_margin(egui::Margin::symmetric(10, 8))
        .corner_radius(6)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(
                egui::Label::new(
                    RichText::new(message)
                        .size(13.0)
                        .color(Color32::LIGHT_YELLOW),
                )
                .wrap(),
            );
        });
}
/// Background of rows and fields held by a lock.
const LOCKED: Color32 = Color32::from_rgb(74, 58, 24);
/// Sent by RpgmCheatsBridge.js for values it cannot serialize.
const NON_JSON: &str = "[non-JSON object]";
const PANEL_BASE: [u8; 3] = [30, 35, 46];
const BG_BASE: [u8; 3] = [16, 18, 24];

fn rgba(rgb: [u8; 3], alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(rgb[0], rgb[1], rgb[2], alpha)
}

#[derive(Clone, Copy, PartialEq, Hash)]
enum Tab {
    Party,
    Items,
    Switches,
    Variables,
    Search,
}

#[derive(Default)]
struct Filter {
    query: String,
    hide_unnamed: bool,
}

/// A value in the lists of an RPG Maker game.
trait Listed {
    fn json(&self) -> Cow<'_, Value>;
}

impl Listed for u32 {
    fn json(&self) -> Cow<'_, Value> {
        Cow::Owned((*self).into())
    }
}

impl Listed for bool {
    fn json(&self) -> Cow<'_, Value> {
        Cow::Owned((*self).into())
    }
}

impl Listed for Value {
    fn json(&self) -> Cow<'_, Value> {
        Cow::Borrowed(self)
    }
}

/// Whether a value equals what was typed. `only` is false if names are searched
/// too: then text may contain it, and flags are left out.
fn holds(value: &Value, typed: &str, only: bool) -> bool {
    match value {
        Value::Number(number) => typed.parse().is_ok_and(|n: f64| number.as_f64() == Some(n)),
        Value::Bool(on) => {
            let words = if *on {
                ["true", "on", "1"]
            } else {
                ["false", "off", "0"]
            };
            only && words.contains(&typed)
        }
        Value::String(text) if text != NON_JSON => {
            let text = text.to_lowercase();
            text == typed || !only && text.contains(typed)
        }
        _ => false,
    }
}

/// `#42` is an ID, `=500` a value. Anything else can be an ID, a name or a value.
fn matches(id: u32, name: &str, english: Option<&str>, value: &Value, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    if let Some(number) = needle.strip_prefix('#') {
        return number.parse::<u32>() == Ok(id);
    }
    if let Some(typed) = needle.strip_prefix('=').map(str::trim_start) {
        return typed.is_empty() || holds(value, typed, true);
    }
    (needle.as_bytes()[0].is_ascii_digit() && format!("{id:04}").contains(needle))
        || name.to_lowercase().contains(needle)
        || english.is_some_and(|s| s.to_lowercase().contains(needle))
        || holds(value, needle, false)
}

/// Names of the eight stats. Empty if the version has no such stat.
fn stat_labels(version: Option<Engine>) -> [&'static str; 8] {
    match version {
        Some(Engine::XP) => [
            "Max HP ", "Max SP ", "STR ", "DEX ", "INT ", "PDEF ", "AGI ", "ATK ",
        ],
        Some(Engine::VX) => ["Max HP ", "Max MP ", "ATK ", "DEF ", "SPI ", "", "AGI ", ""],
        _ => [
            "Max HP ", "Max MP ", "ATK ", "DEF ", "MAT ", "MDF ", "AGI ", "LUK ",
        ],
    }
}

/// RPG Maker XP takes two stats from the equipment, and VX has only six.
fn editable_stat(version: Option<Engine>, index: usize) -> bool {
    !(matches!(version, Some(Engine::XP | Engine::VX)) && matches!(index, 5 | 7))
}

pub struct Trainer {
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
    #[cfg(not(target_os = "android"))]
    steam: Vec<crate::steam::App>,
    #[cfg(not(target_os = "android"))]
    scanning: Option<std::sync::mpsc::Receiver<Vec<crate::steam::App>>>,
    #[cfg(not(target_os = "android"))]
    overlay: crate::overlay::Overlay,
    #[cfg(not(target_os = "android"))]
    wrapped_game: bool,
    show_settings: bool,
    #[cfg(not(target_os = "android"))]
    download: Option<bridges::Download>,
    opacity_pct: f32,
    translator: Translator,
    filters: [Filter; 3],
    options: bridges::LaunchOptions,
    #[cfg(target_os = "linux")]
    protons: Vec<PathBuf>,
    state: SharedState,
    game: Option<Game>,
    tab: Tab,
    quick: Quick,
    search: scan::Bar,
    renpy: renpy::Inspector,
    unity: unity::Inspector,
    wolf: wolfrpg::Inspector,
    message: String,
    /// A copy of the game is running that we have no access to.
    #[cfg(target_os = "linux")]
    stray: bool,
    session: Option<Session>,
    draft: Option<(u32, String)>,
}

fn alpha_from_pct(pct: f32) -> u8 {
    (pct.clamp(50., 100.) / 100. * 255.).round() as u8
}

fn apply_theme(ctx: &egui::Context, alpha: u8) {
    let mut visuals = egui::Visuals::dark();
    let bg = rgba(BG_BASE, alpha);
    visuals.window_fill = bg;
    visuals.panel_fill = bg;
    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(36, 90, 83, alpha);
    ctx.set_visuals(visuals);
}

impl Trainer {
    pub fn new(
        #[cfg(not(target_os = "android"))] wrapped: Option<Vec<std::ffi::OsString>>,
    ) -> Self {
        let state = SharedState::default();
        #[cfg(target_os = "android")]
        let settings = SharedSettings::default();
        #[cfg(not(target_os = "android"))]
        let settings = SharedSettings::new(crate::config::AppSettings::load().into());
        #[cfg(not(target_os = "android"))]
        let start_hidden = wrapped.is_some();
        #[cfg(target_os = "android")]
        let start_hidden = false;
        let startup = !start_hidden && !cfg!(test);
        let trainer = Self {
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
            #[cfg(not(target_os = "android"))]
            steam: Vec::new(),
            #[cfg(not(target_os = "android"))]
            scanning: wrapped.as_ref().is_none_or(Vec::is_empty).then(scan),
            #[cfg(not(target_os = "android"))]
            overlay: crate::overlay::Overlay::new(start_hidden, settings.clone()),
            #[cfg(not(target_os = "android"))]
            wrapped_game: false,
            show_settings: false,
            #[cfg(not(target_os = "android"))]
            download: None,
            opacity_pct: 84.,
            translator: Translator::new(),
            filters: Default::default(),
            options: bridges::LaunchOptions {
                settings,
                ..Default::default()
            },
            #[cfg(target_os = "linux")]
            protons: Vec::new(),
            state,
            game: None,
            tab: Tab::Party,
            quick: Default::default(),
            search: Default::default(),
            renpy: Default::default(),
            unity: Default::default(),
            wolf: Default::default(),
            message: String::new(),
            #[cfg(target_os = "linux")]
            stray: false,
            session: None,
            draft: None,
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
        apply_theme(ctx, alpha_from_pct(self.opacity_pct));
    }

    #[cfg(not(target_os = "android"))]
    fn launch_wrapped(&mut self, args: Vec<std::ffi::OsString>) -> Result<(), String> {
        // Steam can prepend a runtime and Proton to the game's executable.
        let candidates = || {
            args.iter()
                .map(std::path::Path::new)
                .filter(|p| p.is_file())
        };
        // Steam prepends ELF helpers to Proton and native launch commands.
        let game = candidates()
            .find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")))
            .map(detector::detect)
            .transpose()?
            .or_else(|| candidates().rev().find_map(|p| detector::detect(p).ok()))
            .ok_or("No supported game executable in --wrap command.")?;
        let options = bridges::LaunchOptions {
            wrapped: args,
            settings: self.options.settings.clone(),
            ..Default::default()
        };
        self.wolf = wolfrpg::Inspector::new(&game);
        self.quick = Quick::new(&game);
        #[cfg(target_os = "linux")]
        {
            self.stray = game.engine == EngineKind::WolfRpg && !bridges::strays(&game).is_empty();
        }
        let game = self.game.insert(game);
        self.session = Some(
            bridges::launch_and_connect(game, self.state.clone(), &options)
                .map_err(|e| e.to_string())?,
        );
        self.quick.restore_locks(&self.state);
        self.wrapped_game = true;
        Ok(())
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
            if self.session.as_ref().is_some_and(Session::finished) {
                let restore = self
                    .game
                    .as_ref()
                    .is_some_and(|g| g.engine == EngineKind::GenericMemory);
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

    fn select(&mut self, path: Option<PathBuf>) {
        let Some(path) = path else { return };
        match detector::detect(&path) {
            Ok(game) => {
                #[cfg(not(target_os = "android"))]
                {
                    let folder = path.is_dir()
                        && !matches!(game.engine, EngineKind::Unity(_) | EngineKind::Unreal)
                        && !needs_wrapper(&game.scripts);
                    self.options.steam_id = self
                        .steam
                        .iter()
                        .find(|app| folder && app.root == game.root)
                        .map(|app| app.id);
                }
                self.filters = Default::default();
                self.search = Default::default();
                self.quick = Quick::new(&game);
                self.renpy = Default::default();
                self.unity = Default::default();
                self.wolf = wolfrpg::Inspector::new(&game);
                if matches!(game.scripts, Scripts::Unity | Scripts::Unreal) && !game.has_anticheat {
                    match bridges::runtime_plan(&game) {
                        Ok(plan) => self.unity.plan = plan,
                        Err(e) => self.unity.problem = Some(e.to_string()),
                    }
                }
                self.tab = Tab::Party;
                #[cfg(target_os = "linux")]
                {
                    self.protons = bridges::proton_scripts(&game);
                }
                #[cfg(target_os = "android")]
                if let Some(exe) = &game.executable {
                    self.mobile.select(exe);
                }
                self.game = Some(game);
                self.message.clear();
                *self.state.lock().unwrap() = Default::default();
            }
            Err(error) => {
                #[cfg(not(target_os = "android"))]
                {
                    self.options.steam_id = None;
                }
                self.game = None;
                self.quick = Default::default();
                self.message = error;
            }
        }
    }

    fn game_panel(&mut self, ui: &mut Ui) {
        // Keep enough room for the Proton picker and launch controls on each side.
        if self.session.is_none() && ui.available_width() >= 1000. {
            ui.columns(2, |cols| {
                self.picker(&mut cols[0]);
                self.launch_controls(&mut cols[1]);
            });
        } else {
            if self.session.is_none() {
                self.picker(ui);
            }
            self.launch_controls(ui);
        }
    }

    #[cfg(target_os = "android")]
    fn picker(&mut self, ui: &mut Ui) {
        self.mobile.poll();
        let mut windows = self.windows_tab;
        ui.add_enabled_ui(self.ready(), |ui| {
            ui.columns(2, |cols| {
                for (ui, (tab, title)) in cols.iter_mut().zip([
                    (false, "Native Android Apps"),
                    (true, "Windows Games (Wine / Proton)"),
                ]) {
                    let text = RichText::new(title).size(14.).strong();
                    let button = egui::Button::selectable(windows == tab, text)
                        .wrap()
                        .min_size(egui::vec2(ui.available_width(), 48.));
                    if ui.add(button).clicked() {
                        windows = tab;
                    }
                }
            });
        });
        ui.separator();
        let mut changed = std::mem::replace(&mut self.windows_tab, windows) != windows;
        let mut selected = None;
        let mut connected = None;
        if windows {
            let (edited, game) = self.mobile.picker(ui);
            changed |= edited;
            selected = game;
        } else {
            match self.native.show(ui, &self.state, &self.options.settings) {
                Some(native::Action::Clear) => changed = true,
                Some(native::Action::Connect(game)) => connected = Some(*game),
                None => (),
            }
        }
        if changed {
            self.game = None;
            self.message.clear();
            self.quick = Default::default();
        }
        self.select(selected);
        if let Some((game, session, handoff)) = connected {
            self.filters = Default::default();
            self.search = Default::default();
            self.quick = Quick::new(&game);
            self.renpy = Default::default();
            self.unity = Default::default();
            self.tab = Tab::Party;
            self.game = Some(game);
            self.message.clear();
            self.options.handoff = handoff;
            self.session = Some(session);
            self.quick.restore_locks(&self.state);
        }
    }

    #[cfg(not(target_os = "android"))]
    fn picker(&mut self, ui: &mut Ui) {
        if self.session.is_none() {
            let mut selected = None;
            ui.horizontal_wrapped(|ui| {
                ui.strong("Detected Steam Games");
                if self.scanning.is_some() {
                    ui.spinner();
                } else if ui.button("Refresh").clicked() {
                    self.scanning = Some(scan());
                }
                if self.steam.is_empty() && self.scanning.is_none() {
                    ui.weak("No games found");
                }
            });
            if !self.steam.is_empty() {
                egui::ScrollArea::vertical()
                    .id_salt("steam")
                    .max_height(105.)
                    .show(ui, |ui| {
                        for app in &self.steam {
                            let current = self.game.as_ref().is_some_and(|g| g.root == app.root);
                            if ui
                                .selectable_label(
                                    current,
                                    format!(
                                        "{}  ·  {}  ·  {}{}",
                                        app.title,
                                        app.id,
                                        app.engine.label(),
                                        if app.has_anticheat {
                                            " · Blocked: anti-cheat"
                                        } else {
                                            ""
                                        }
                                    ),
                                )
                                .clicked()
                            {
                                selected = Some(app.root.clone());
                            }
                        }
                    });
            }
            // A finished download launches the game it was started for.
            self.select(selected.filter(|_| self.download.is_none()));
            if let Some(app) = self.steam.iter().find(|a| {
                self.game.as_ref().is_some_and(|g| {
                    g.root == a.root
                        && !g.has_anticheat
                        && !needs_wrapper(&g.scripts)
                        && !matches!(
                            g.scripts,
                            Scripts::Unavailable | Scripts::Unity | Scripts::Unreal
                        )
                })
            }) {
                let mut enabled = self.options.steam_id.is_some();
                if ui
                    .checkbox(&mut enabled, "Launch via Steam for Achievements")
                    .changed()
                {
                    self.options.steam_id = enabled.then_some(app.id);
                }
                if enabled {
                    ui.small(format!(
                        "{} · AppID {} · Uses Steam’s compatibility and launch options",
                        app.title, app.id
                    ));
                }
            }
        }
        ui.horizontal_wrapped(|ui| {
            let idle = self.session.is_none() && self.download.is_none();
            if ui
                .add_enabled(idle, egui::Button::new("Select Game"))
                .clicked()
            {
                self.select(
                    rfd::FileDialog::new()
                        .set_title("Select game executable")
                        .pick_file(),
                );
            }
            if ui
                .add_enabled(idle, egui::Button::new("Select Folder"))
                .clicked()
            {
                self.select(rfd::FileDialog::new().pick_folder());
            }
        });
    }

    fn launch_controls(&mut self, ui: &mut Ui) {
        let idle = self.session.is_none();
        #[cfg(target_os = "android")]
        if idle && !self.windows_tab {
            if !self.message.is_empty() {
                status_banner(ui, &self.message);
            }
            return;
        }
        let ready = self.game.as_ref().is_some_and(|g| {
            !g.has_anticheat
                && g.executable.is_some()
                && match &g.scripts {
                    Scripts::Plugins { .. } | Scripts::Html(_) => true,
                    Scripts::Rgss(path) => path.is_file(),
                    Scripts::RenPy(dir) => dir.is_dir(),
                    Scripts::Godot | Scripts::Memory => true,
                    Scripts::Unity | Scripts::Unreal => self.unity.problem.is_none(),
                    Scripts::Packed(_) | Scripts::Unavailable => false,
                }
        });
        ui.horizontal_wrapped(|ui| {
            if let Some(game) = &self.game {
                ui.label(
                    RichText::new(format!(" {} ", game.engine.label()))
                        .background_color(Color32::from_rgb(26, 74, 66))
                        .color(MINT)
                        .strong(),
                );
            }
            if !idle {
                #[cfg(not(target_os = "android"))]
                self.overlay.controls(ui);
                if ui.button("Disconnect").clicked() {
                    self.disconnect();
                }
            } else if ui
                .add_enabled(
                    ready && self.ready(),
                    egui::Button::new(
                        RichText::new("Launch & Connect")
                            .color(Color32::BLACK)
                            .strong(),
                    )
                    .fill(MINT),
                )
                .clicked()
            {
                #[cfg(target_os = "android")]
                self.mobile.begin();
                #[cfg(not(target_os = "android"))]
                self.launch();
            }
            #[cfg(not(target_os = "android"))]
            if idle
                && let Some(game) = self
                    .game
                    .as_ref()
                    .filter(|g| g.engine == EngineKind::GenericMemory)
                && ui
                    .add_enabled(
                        ready && self.ready(),
                        egui::Button::new("Attach to Running Process"),
                    )
                    .on_hover_text("Attach only to a running copy of this offline game.")
                    .clicked()
            {
                match bridges::attach(game, self.state.clone()) {
                    Ok(session) => {
                        self.session = Some(session);
                        self.message.clear();
                    }
                    Err(e) => self.message = e.to_string(),
                }
            }
        });
        #[cfg(target_os = "android")]
        if self.session.is_none() && self.mobile.flow(ui.ctx(), &mut self.options.handoff) {
            if ready && self.ready() {
                self.launch();
            } else {
                self.message = "Select the game executable first.".into();
            }
        }
        #[cfg(not(target_os = "android"))]
        if let Some(download) = &self.download {
            ui.horizontal_wrapped(|ui| {
                ui.label(download.label());
                ui.add(
                    egui::ProgressBar::new(download.progress())
                        .desired_width(180.)
                        .show_percentage(),
                );
            });
        }
        ui.scope(|ui| self.game_details(ui));
    }

    /// Launch the selected game, downloading a missing loader first.
    fn launch(&mut self) {
        let Some(game) = &self.game else { return };
        #[cfg(target_os = "linux")]
        {
            self.stray = game.engine == EngineKind::WolfRpg && !bridges::strays(game).is_empty();
        }
        #[cfg(not(target_os = "android"))]
        match bridges::runtime_plan(game) {
            Ok(Some(runtime)) if runtime.cached().is_none() => {
                self.message.clear();
                self.download = Some(bridges::Download::start(runtime));
                return;
            }
            Ok(_) => (),
            Err(error) => {
                self.message = error.to_string();
                return;
            }
        }
        self.message = match bridges::launch_and_connect(game, self.state.clone(), &self.options) {
            Ok(session) => {
                self.session = Some(session);
                #[cfg(target_os = "android")]
                if let Err(error) = self.mobile.launch(game.executable.as_deref().unwrap()) {
                    self.disconnect();
                    self.message = format!("{error}\n{}", self.message);
                    return;
                }
                self.quick.restore_locks(&self.state);
                String::new()
            }
            Err(error) => {
                eprintln!("Launch failed: {error}");
                error.to_string()
            }
        };
    }

    #[cfg(not(target_os = "android"))]
    fn poll_download(&mut self, ctx: &egui::Context) {
        let Some(download) = &mut self.download else {
            return;
        };
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
        match download.finished() {
            None => return,
            Some(Ok(())) => self.launch(),
            Some(Err(error)) => self.message = error.to_string(),
        }
        self.download = None;
    }

    fn game_details(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 6.0;
        for font in ui.style_mut().text_styles.values_mut() {
            if font.family == egui::FontFamily::Proportional {
                font.family = crate::fonts::details(false);
            }
        }
        if self.session.is_none()
            && let Some(game) = &self.game
        {
            let folder = RichText::new(game.root.display().to_string())
                .family(crate::fonts::details(true))
                .size(15.5)
                .strong()
                .color(DETAIL_HEADING);
            ui.add(egui::Label::new(folder).wrap());
            if game.has_anticheat {
                status_banner(ui, detector::BLOCKED);
                return;
            }
            if matches!(game.scripts, Scripts::Unavailable) {
                if game.engine == EngineKind::GenericMemory {
                    status_banner(
                        ui,
                        "Generic process memory scanning is desktop-only (Linux, Steam Deck and Windows). Android cannot access another app's process.",
                    );
                    return;
                }
                #[cfg(target_os = "android")]
                status_banner(
                    ui,
                    &format!(
                        "{} cannot launch on Android. Supported games: RPG Maker, Ren'Py and Godot 3 or 4 for Windows.",
                        game.engine.label()
                    ),
                );
                #[cfg(not(target_os = "android"))]
                ui.label(
                    "Detection only. Live editing and launch are unavailable for this engine.",
                );
                return;
            }
            if let Some(exe) = &game.executable {
                metadata(ui, "Executable", exe.display());
            }
            let runtime = match game.runtime() {
                None => "Executable unclear. Use Select Game to choose it.",
                Some(Runtime::Native) if cfg!(target_os = "android") => {
                    "External GameNative / Winlator container"
                }
                Some(Runtime::Native) => "Native executable",
                #[cfg(target_os = "linux")]
                Some(Runtime::WineOrProton { .. }) => "Windows executable · Wine or Proton",
            };
            ui.label(
                RichText::new(runtime)
                    .size(13.5)
                    .color(Color32::from_rgb(145, 218, 234)),
            );
            #[cfg(target_os = "linux")]
            if self.options.steam_id.is_none() {
                linux_options(ui, game, &mut self.options, &mut self.protons);
            }
            match &game.scripts {
                Scripts::Unavailable => (),
                Scripts::Godot => {
                    ui.label("Adds a temporary script through override.cfg and removes both on disconnect. An existing override.cfg is restored.");
                }
                Scripts::Unity | Scripts::Unreal => {
                    if let Some(reason) = &self.unity.problem {
                        status_banner(ui, reason);
                    } else if let Some(runtime) = self.unity.plan {
                        ui.colored_label(MINT, runtime.notice());
                        ui.label(
                            "Launch & Connect installs it and removes it when the game closes.",
                        );
                        if runtime.slow_start() {
                            ui.weak("BepInEx needs internet access and may take several minutes to prepare an IL2CPP game before it starts.");
                        }
                    } else if game.engine == EngineKind::Unreal {
                        ui.label("Uses the installed UE4SS · Only our temporary mod is added and removed");
                    } else {
                        ui.label("Uses the installed BepInEx · Only our temporary plugin is added and removed");
                    }
                    #[cfg(not(target_os = "android"))]
                    if self.unity.problem.is_none() {
                        copy_launch_option(ui);
                    }
                }
                Scripts::Memory => {
                    ui.label("Reads and edits values in the running game's memory. No game files are added or changed.");
                    #[cfg(not(target_os = "android"))]
                    copy_launch_option(ui);
                }
                Scripts::RenPy(dir) => {
                    metadata(ui, "Ren'Py scripts", dir.display());
                    ui.label("The temporary script and compiled copy are removed on disconnect.");
                }
                Scripts::Html(index) => {
                    metadata(ui, "Custom plugin loader", index.display());
                    ui.label("The temporary bridge backs up this file on launch.");
                }
                Scripts::Rgss(p) => {
                    ui.label("RGSS · Creates a temporary .rpgmcheats.bak beside the scripts file.");
                    metadata(
                        ui,
                        "Scripts",
                        format!(
                            "{}{}",
                            p.display(),
                            if p.is_file() { "" } else { " (missing)" }
                        ),
                    );
                }
                Scripts::Packed(p) => {
                    metadata(ui, "Packed scripts", p.display());
                    ui.label("Live editing requires an unpacked project.");
                }
                Scripts::Plugins {
                    registry,
                    directory,
                } => {
                    metadata(ui, "Registry", registry.display());
                    metadata(ui, "Plugins", directory.display());
                }
            }
        } else if self.game.is_none() && self.message.is_empty() {
            ui.weak("Choose a game executable or its containing folder.");
        }
        if let Some(session) = &self.session {
            #[cfg(target_os = "android")]
            if !session.connected() {
                ui.label(&self.options.handoff);
            }
            ui.collapsing("Launch details", |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(&session.launch_details)
                            .size(12.5)
                            .color(DETAIL_PATH),
                    )
                    .wrap(),
                );
            });
        }
        if self.session.is_none()
            && let Some(game) = &self.game
            && bridges::has_backup(game)
        {
            let warning = if self.message.is_empty() {
                "Files from an earlier session found. Close the game, then restore, or launch again."
            } else {
                &self.message
            };
            status_banner(ui, warning);
            if ui.button("Restore Clean Backup")
                    .on_hover_text("Restore the original game files and remove temporary bridges and loaders. Changed files are kept or saved as .before-recovery.")
                    .clicked()
                {
                    self.message = match bridges::restore_backup(game) {
                        Ok(()) => "Backup restored and bridge cleaned. Ready to launch.".into(),
                        Err(e) => format!("Backup recovery failed: {e}"),
                    };
                }
        } else if !self.message.is_empty() {
            status_banner(ui, &self.message);
            #[cfg(target_os = "linux")]
            if self.stray
                && let Some(game) = &self.game
                && ui
                    .button("End Old Game Process")
                    .on_hover_text(
                        "Closes the running copy at once. Progress it has not saved is lost.",
                    )
                    .clicked()
            {
                self.stray = false;
                self.message = match bridges::end_strays(game) {
                    Ok(()) => "The old game process has ended. Ready to launch.".into(),
                    Err(e) => format!("Could not end the old game process: {e}"),
                };
            }
        }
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
            self.scanning.is_none() && self.download.is_none()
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
        self.draft = None;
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
            if !state.unity.speed_available && cfg!(target_os = "linux") {
                ui.weak("Speed Hack requires launching through Proton-SpeedHack.");
            }
        }
        ui.horizontal_wrapped(|ui| {
            let quick = &mut self.quick;
            quick.tab(ui);
            match engine {
                EngineKind::RpgMaker(_) => {
                    for (tab, title) in [
                        (Tab::Party, "Party & Gold"),
                        (Tab::Items, "Items"),
                        (Tab::Switches, "Switches"),
                        (Tab::Variables, "Variables"),
                        (Tab::Search, "Search by Value"),
                    ] {
                        quick::tab(ui, quick, &mut self.tab, tab, title);
                    }
                }
                EngineKind::RenPy => self.renpy.tabs(ui, quick),
                EngineKind::WolfRpg | EngineKind::GenericMemory => self.wolf.tabs(ui, quick),
                _ => self.unity.tabs(ui, quick, engine),
            }
        });
        ui.separator();
        let session = self.session.as_ref();
        if matches!(
            engine,
            EngineKind::Unity(_) | EngineKind::Unreal | EngineKind::Godot { .. }
        ) {
            self.unity.request(session, engine, self.quick.open);
        }
        let quick = &mut self.quick;
        let (state, translator, message) = (&self.state, &self.translator, &mut self.message);
        if quick.open {
            return quick.show(ui, session, state, translator, message);
        }
        match engine {
            EngineKind::RpgMaker(_) => (),
            EngineKind::RenPy => {
                let bar = &mut self.search;
                return self
                    .renpy
                    .show(ui, bar, quick, session, state, translator, message);
            }
            EngineKind::WolfRpg | EngineKind::GenericMemory => {
                let bar = &mut self.search;
                return self
                    .wolf
                    .show(ui, bar, quick, session, state, translator, message);
            }
            _ => {
                let bar = &mut self.search;
                return self
                    .unity
                    .show(ui, engine, bar, quick, session, state, translator, message);
            }
        }
        let Some(session) = session.filter(|s| s.live()) else {
            ui.weak("Launch a supported game and load a save to edit live values.");
            return;
        };
        let mut state = state.lock().unwrap();
        let state: &mut GameState = &mut state;
        if self.tab == Tab::Search {
            let bar = &mut self.search;
            return scan::show(ui, bar, quick, engine, session, state, translator, message);
        }
        if self.tab == Tab::Party {
            speed_bar(ui, session, state, message);
        }
        let locks = &mut state.locks;
        let mut edited = None;
        match self.tab {
            Tab::Party => {
                egui::ScrollArea::vertical()
                    .id_salt("party")
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.strong("Gold");
                            let gold = &mut state.gold;
                            edited =
                                lockable(ui, locks, quick, gold, "", |value| Edit::Gold { value })
                                    .or(edited.take());
                        });
                        ui.heading("Party");
                        if state.actors.is_empty() {
                            ui.weak("No party data loaded.");
                        }
                        let version = engine.rpg_version();
                        let xp = version == Some(Engine::XP);
                        let labels = stat_labels(version);
                        for (id, actor) in &mut state.actors {
                            ui.push_id(id, |ui| {
                                ui.label(format!(
                                    "#{id}  {}",
                                    translator.display_with_original(&actor.name)
                                ))
                                .on_hover_text(&actor.name);
                                ui.horizontal_wrapped(|ui| {
                                    let id = *id;
                                    for (field, label, n) in [
                                        (ActorField::Level, "LEVEL ", &mut actor.level),
                                        (ActorField::Hp, "HP ", &mut actor.hp),
                                        (
                                            ActorField::Mp,
                                            if xp { "SP " } else { "MP " },
                                            &mut actor.mp,
                                        ),
                                    ] {
                                        edited = lockable(ui, locks, quick, n, label, |n| {
                                            let value = n.into();
                                            Edit::Actor { id, field, value }
                                        })
                                        .or(edited.take());
                                    }
                                    let exp = &mut actor.exp;
                                    edited = lockable(ui, locks, quick, exp, "EXP ", |value| {
                                        let field = ActorField::Exp;
                                        Edit::Actor { id, field, value }
                                    })
                                    .or(edited.take());
                                });
                                ui.horizontal_wrapped(|ui| {
                                    for (index, label) in labels.iter().enumerate() {
                                        if label.is_empty() {
                                            continue;
                                        }
                                        let value = &mut actor.stats[index];
                                        if !editable_stat(version, index) {
                                            ui.label(format!("{label}{value}"));
                                            continue;
                                        }
                                        edited = lockable(ui, locks, quick, value, label, |v| {
                                            Edit::Stat {
                                                id: *id,
                                                index,
                                                value: v,
                                            }
                                        })
                                        .or(edited.take());
                                    }
                                });
                                ui.separator();
                            });
                        }
                    });
            }
            Tab::Items => rows(
                ui,
                self.tab,
                &mut self.filters[0],
                translator,
                quick,
                &mut state.items,
                locks,
                LockKey::Item,
                |id, n| Some(Edit::Item { id, value: *n }),
                |ui, id, n| {
                    if number(ui, n, "Quantity ") {
                        edited = Some(Edit::Item { id, value: *n });
                    }
                },
            ),
            Tab::Search => (),
            Tab::Switches => rows(
                ui,
                self.tab,
                &mut self.filters[1],
                translator,
                quick,
                &mut state.switches,
                locks,
                LockKey::Switch,
                |id, on| Some(Edit::Switch { id, value: *on }),
                |ui, id, on| {
                    if ui.checkbox(on, "Enabled").changed() {
                        edited = Some(Edit::Switch { id, value: *on });
                    }
                },
            ),
            Tab::Variables => rows(
                ui,
                self.tab,
                &mut self.filters[2],
                translator,
                quick,
                &mut state.variables,
                locks,
                LockKey::Variable,
                |id, value| {
                    lockable_variable(value).then(|| Edit::Variable {
                        id,
                        value: value.clone(),
                    })
                },
                |ui, id, value| {
                    if let Some((_, text)) = self.draft.as_mut().filter(|(key, _)| *key == id) {
                        ui.add(
                            egui::TextEdit::singleline(text)
                                .desired_width((ui.available_width() - 150.).clamp(60., 160.)),
                        );
                        let parsed = serde_json::from_str(text);
                        if ui
                            .add_enabled(parsed.is_ok(), egui::Button::new("Apply"))
                            .clicked()
                        {
                            edited = Some(Edit::Variable {
                                id,
                                value: parsed.unwrap(),
                            });
                            self.draft = None;
                        } else if ui.button("Cancel").clicked() {
                            self.draft = None;
                        } else if parsed.is_err() {
                            ui.colored_label(Color32::LIGHT_YELLOW, "!")
                                .on_hover_text("Enter valid JSON");
                        }
                    } else {
                        if ui.button("Edit JSON").clicked() {
                            self.draft = Some((id, value.to_string()));
                        }
                        ui.add(
                            egui::Label::new(RichText::new(value.to_string()).monospace())
                                .truncate(),
                        );
                    }
                },
            ),
        }
        if let Some(edit) = edited {
            *message = submit(session, locks, edit);
        }
    }
}

/// Linux only allows access to the memory of games that we start ourselves,
/// not to those started by the Steam client.
#[cfg(not(target_os = "android"))]
fn needs_wrapper(scripts: &Scripts) -> bool {
    cfg!(target_os = "linux") && *scripts == Scripts::Memory
}

#[cfg(not(target_os = "android"))]
fn copy_launch_option(ui: &mut Ui) {
    if let Ok(program) = std::env::current_exe()
        && ui
            .button("Copy Steam launch option")
            .on_hover_text("Paste into the game's Steam Properties → Launch Options to start it from Steam. Everything else is set up automatically.")
            .clicked()
    {
        ui.ctx()
            .copy_text(format!("\"{}\" --wrap %command%", program.display()));
    }
}

#[cfg(target_os = "linux")]
fn linux_options(
    ui: &mut Ui,
    game: &Game,
    options: &mut bridges::LaunchOptions,
    protons: &mut Vec<PathBuf>,
) {
    use bridges::Runner;
    const SPEED: &str = "SPEEDHACK_SPEED=4 SPEEDHACK_TOGGLE=1 SPEEDHACK_KEYS=page_down %command%";
    if matches!(game.runtime(), Some(Runtime::WineOrProton { .. })) {
        ui.horizontal_wrapped(|ui| {
            ui.label("Runner");
            egui::ComboBox::from_id_salt("linux-runner")
                .selected_text(options.runner.label())
                .width(255.)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut options.runner, Runner::Auto, "Automatic");
                    ui.selectable_value(&mut options.runner, Runner::Wine, "Wine");
                    for script in protons.iter() {
                        let runner = Runner::Proton(script.clone());
                        let label = runner.label();
                        ui.selectable_value(&mut options.runner, runner, label)
                            .on_hover_text(script.display().to_string());
                    }
                });
            if ui.button("Browse Proton…").clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .set_title("Select the proton executable")
                    .pick_file()
            {
                if !protons.contains(&path) {
                    protons.push(path.clone());
                }
                options.runner = Runner::Proton(path);
            }
        });
    }
    ui.horizontal_wrapped(|ui| {
        ui.label("Launch options");
        if ui
            .add_enabled(
                options.text.is_empty(),
                egui::Button::new("4× SpeedHack preset"),
            )
            .on_hover_text("Requires a SpeedHack-enabled Proton build. Toggle with Page Down.")
            .clicked()
        {
            options.text = SPEED.into();
        }
        if !options.text.is_empty() && ui.button("Clear").clicked() {
            options.text.clear();
        }
    });
    ui.add(
        egui::TextEdit::singleline(&mut options.text)
            .desired_width(f32::INFINITY)
            .hint_text("NAME=value %command% --game-argument"),
    );
}

fn number(ui: &mut Ui, value: &mut impl egui::emath::Numeric, label: &str) -> bool {
    ui.add(
        egui::DragValue::new(value)
            .prefix(label)
            .range(0..=9_007_199_254_740_991u64),
    )
    .changed()
}

/// A number field with its lock and star. Returns the edit when the number
/// changed.
fn lockable<N: egui::emath::Numeric>(
    ui: &mut Ui,
    locks: &mut Locks,
    quick: &mut Quick,
    value: &mut N,
    label: &str,
    edit: impl Fn(N) -> Edit,
) -> Option<Edit> {
    let locked = locks.contains_key(&edit(*value).key());
    // Keep the three together instead of wrapping between them.
    let digits = value.to_f64().to_string().len();
    if ui.available_size_before_wrap().x < 110. + 8. * (label.len() + digits) as f32 {
        ui.end_row();
    }
    let changed = ui
        .scope(|ui| {
            if locked {
                ui.visuals_mut().widgets.inactive.weak_bg_fill = LOCKED;
            }
            number(ui, value, label)
        })
        .inner;
    lock_button(ui, locks, edit(*value));
    quick.star(ui, edit(*value).key());
    changed.then(|| edit(*value))
}

/// Arrays and engine objects reach us as copies, null or a placeholder.
/// Holding one would overwrite the game's real object.
fn lockable_variable(value: &serde_json::Value) -> bool {
    value.is_number() || value.is_boolean() || value.as_str().is_some_and(|s| s != NON_JSON)
}

#[allow(clippy::too_many_arguments)]
fn rows<T: Listed>(
    ui: &mut Ui,
    tab: Tab,
    filter: &mut Filter,
    translator: &Translator,
    quick: &mut Quick,
    values: &mut BTreeMap<u32, Named<T>>,
    locks: &mut Locks,
    key: fn(u32) -> LockKey,
    lock: impl Fn(u32, &T) -> Option<Edit>,
    mut edit: impl FnMut(&mut Ui, u32, &mut T),
) {
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        let width = (ui.available_width() - 230.).clamp(140., 620.);
        changed |= ui
            .add(
                egui::TextEdit::singleline(&mut filter.query)
                    .id_salt(("search", tab))
                    .desired_width(width)
                    .hint_text("Search by ID, name, translation or value"),
            )
            .on_hover_text("500 finds IDs, names and values. #500 finds only this ID, =500 only values, and =on only switches that are on.")
            .changed();
        changed |= ui
            .checkbox(&mut filter.hide_unnamed, "Hide Empty / Unnamed")
            .on_hover_text("Hide blank labels. Zero quantities and off switches remain editable.")
            .changed();
    });
    let needle = filter.query.trim().to_lowercase();
    let mut keys = Vec::with_capacity(values.len());
    for (&id, entry) in values.iter() {
        let translated = if needle.is_empty() {
            None
        } else {
            translator.english(&entry.name)
        };
        let hidden = filter.hide_unnamed && entry.name.trim().is_empty();
        if !hidden && matches(id, &entry.name, translated, &entry.value.json(), &needle) {
            keys.push(id);
        }
    }
    ui.weak(format!("{} of {} entries", keys.len(), values.len()));
    let mut scroll = egui::ScrollArea::vertical().id_salt(tab);
    if changed {
        scroll = scroll.vertical_scroll_offset(0.);
    }
    let stacked = tab == Tab::Variables && ui.available_width() < 560.;
    let height = if stacked { 64. } else { 32. };
    scroll.show_rows(ui, height, keys.len(), |ui, range| {
        for &id in &keys[range] {
            let entry = values.get_mut(&id).unwrap();
            ui.push_id((tab, id), |ui| {
                let restore = lock(id, &entry.value);
                let locked = restore
                    .as_ref()
                    .is_some_and(|e| locks.contains_key(&e.key()));
                highlight(ui, locked, height);
                ui.horizontal(|ui| {
                    ui.set_height(32.);
                    if let Some(restore) = restore {
                        lock_button(ui, locks, restore);
                    }
                    quick.star(ui, key(id));
                    ui.monospace(format!("#{id:04}"));
                    let name = translator.display_with_original(&entry.name);
                    let width = if stacked {
                        ui.available_width()
                    } else {
                        (ui.available_width() - if tab == Tab::Variables { 340. } else { 190. })
                            .max(48.)
                    };
                    ui.add_sized([width, 32.], egui::Label::new(&name).truncate())
                        .on_hover_text(&entry.name);
                    if !stacked {
                        edit(ui, id, &mut entry.value);
                    }
                });
                if stacked {
                    ui.horizontal(|ui| edit(ui, id, &mut entry.value));
                }
            });
        }
    });
}

#[cfg(not(target_os = "android"))]
fn scan() -> std::sync::mpsc::Receiver<Vec<crate::steam::App>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(crate::steam::scan());
    });
    rx
}

impl eframe::App for Trainer {
    #[cfg(not(target_os = "android"))]
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        if self.overlay.is_overlay() {
            Color32::TRANSPARENT.to_normalized_gamma_f32()
        } else {
            rgba(BG_BASE, alpha_from_pct(self.opacity_pct)).to_normalized_gamma_f32()
        }
    }

    #[cfg(not(target_os = "android"))]
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.overlay.input(ctx, raw);
    }

    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.render(ctx);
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

    fn render(&mut self, ctx: &egui::Context) {
        // Use physical width so changing the zoom cannot flip the breakpoint.
        let pixels = ctx.screen_rect().width() * ctx.pixels_per_point();
        let compact = pixels < 1400.;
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
                    self.steam = apps;
                    // Refresh must never replace a direct runner with Steam.
                    self.options.steam_id = self.options.steam_id.filter(|id| {
                        self.steam.iter().any(|a| {
                            a.id == *id && self.game.as_ref().is_some_and(|g| g.root == a.root)
                        })
                    });
                    self.scanning = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.message = "Steam scan failed".into();
                    self.scanning = None;
                }
                Err(_) => {}
            }
        }
        if self.session.as_ref().is_some_and(Session::finished) {
            #[cfg(not(target_os = "android"))]
            if self.wrapped_game
                && !self
                    .game
                    .as_ref()
                    .is_some_and(|g| g.engine == EngineKind::GenericMemory)
            {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            self.disconnect();
        }
        self.quick.sync(self.session.as_ref(), &self.state);
        self.quick.save_when_due(ctx);
        #[cfg(target_os = "android")]
        if self.mobile.collapsed(ctx, self.session.as_ref()) {
            return;
        }
        #[cfg(not(target_os = "android"))]
        self.overlay.update(
            ctx,
            self.wrapped_game || self.session.as_ref().is_some_and(Session::connected),
            self.session.as_ref().is_some_and(Session::toggle),
        );
        #[cfg(not(target_os = "android"))]
        self.handle_speed_toggle();
        #[cfg(not(target_os = "android"))]
        self.poll_download(ctx);
        let alpha = alpha_from_pct(self.opacity_pct);
        let panel_fill = rgba(PANEL_BASE, alpha.saturating_add(15));
        #[cfg(target_os = "android")]
        let frame_fill = rgba(BG_BASE, 255);
        #[cfg(not(target_os = "android"))]
        let frame_fill = if self.overlay.is_overlay() {
            rgba(BG_BASE, alpha)
        } else {
            rgba(BG_BASE, 255)
        };
        egui::CentralPanel::default()
            .frame(
                egui::Frame::central_panel(&ctx.style())
                    .fill(frame_fill)
                    .inner_margin(if self.compact { 8 } else { 20 }),
            )
            .show(ctx, |ui| {
                if self.compact {
                    let spacing = ui.spacing_mut();
                    spacing.item_spacing = egui::vec2(6., 4.);
                    spacing.button_padding = egui::vec2(8., 5.);
                    spacing.interact_size.y = 30.;
                    spacing.slider_width = 86.;
                } else {
                    ui.spacing_mut().item_spacing = egui::vec2(8., 7.);
                    ui.spacing_mut().button_padding = egui::vec2(10., 6.);
                }
                #[cfg(not(target_os = "android"))]
                self.installer.modal(ctx);
                #[cfg(target_os = "android")]
                {
                    // Insets can arrive after NativeActivity startup and change on rotation.
                    let (last, height) = &mut self.status_bar;
                    if last.elapsed() >= std::time::Duration::from_millis(500) {
                        *height = crate::android_ui::dispatch("statusBarHeight", "", "");
                        *last = std::time::Instant::now();
                    }
                    ui.add_space((*height as f32 / ctx.pixels_per_point()).max(36.0));
                }
                self.updater.banner(ui, self.session.is_none() && self.ready());
                // Half a phone screen, with the game in the other half.
                #[cfg(target_os = "android")]
                let split = self.session.is_some() && crate::android_ui::split(ctx);
                #[cfg(not(target_os = "android"))]
                let split = false;
                if !split {
                    egui::Frame::new().fill(Color32::from_rgb(103, 31, 24)).inner_margin(8).corner_radius(6).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(egui::Label::new(RichText::new(WARNING).strong().color(Color32::WHITE)).wrap());
                    });
                }
                ui.horizontal_wrapped(|ui| {
                    if !split {
                        ui.heading("UniversalCheats");
                    }
                    #[cfg(target_os = "android")]
                    ui.toggle_value(&mut self.show_settings, "Settings");
                    ui.checkbox(&mut self.translator.enabled, "Translate to English")
                        .on_hover_text("100% offline built-in RPG glossary + local MarianMT (downloads ja/zh/ko model once on first use).");
                    #[cfg(not(target_os = "android"))]
                    {
                        let shortcuts = self.options.settings.lock().unwrap().shortcuts();
                        if ui
                            .selectable_label(self.overlay.is_overlay(), "Overlay Mode")
                            .on_hover_text(format!("Borderless translucent always-on-top overlay ({shortcuts})"))
                            .clicked()
                        {
                            self.overlay.toggle_overlay_mode(ctx);
                        }
                        let slider = egui::Slider::new(&mut self.opacity_pct, 50.0..=100.0)
                            .fixed_decimals(0)
                            .suffix("%")
                            .text("Opacity");
                        if ui.add(slider).changed() {
                            apply_theme(ctx, alpha_from_pct(self.opacity_pct));
                        }
                        if ui.toggle_value(&mut self.show_settings, "Settings").changed() && !self.show_settings {
                            self.overlay.cancel_capture();
                        }
                        ui.weak(format!("Toggle: {shortcuts}"));
                    }
                    ui.colored_label(
                        MINT,
                        self.session
                            .as_ref()
                            .map(Session::status)
                            .unwrap_or_else(|| "Offline".into()),
                    );
                    let locks = &mut self.state.lock().unwrap().locks;
                    if !locks.is_empty()
                        && ui
                            .button(format!("🔓 Unlock All ({})", locks.len()))
                            .on_hover_text("Let the game change every locked value again")
                            .clicked()
                    {
                        locks.clear();
                    }
                });
                if self.show_settings {
                    egui::Frame::new().fill(panel_fill).inner_margin(12).corner_radius(8).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        self.updater.settings(ui);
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
                let mut panel = |ui: &mut Ui| {
                    ui.set_width(ui.available_width());
                    egui::Frame::new()
                        .fill(panel_fill)
                        .inner_margin(if self.compact { 8 } else { 16 })
                        .corner_radius(10)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            self.game_panel(ui);
                        });
                    self.editor(ui);
                };
                if live {
                    panel(ui);
                } else {
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, panel);
                }
            });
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

/// Draws the trainer on a Steam Deck. Returns every visible text with its
/// place, after checking that nothing sticks out on the right.
#[cfg(test)]
fn deck_frame(
    ctx: &egui::Context,
    trainer: &mut Trainer,
    click: Option<egui::Pos2>,
) -> Vec<(String, egui::Rect)> {
    let size = egui::vec2(1280., 800.) / DECK_ZOOM;
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    let mut texts = Vec::new();
    // Press, release, and one frame to show the result.
    for step in 0..3 {
        let mut input = egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        if let Some(pos) = click.filter(|_| step < 2) {
            input.events = vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: step == 0,
                    modifiers: Default::default(),
                },
            ];
        }
        texts.clear();
        for egui::epaint::ClippedShape { clip_rect, shape } in
            ctx.run(input, |ctx| trainer.render(ctx)).shapes
        {
            let (rect, text) = match shape {
                egui::Shape::Text(text) => (
                    text.galley.rect.translate(text.pos.to_vec2()),
                    text.galley.text().to_owned(),
                ),
                egui::Shape::Rect(shape) => (shape.rect, String::new()),
                _ => continue,
            };
            if !clip_rect.intersects(rect) || !rect.is_finite() {
                continue;
            }
            // Text fields scroll their content, so only the field must fit.
            let field = clip_rect.width() < 400.;
            let right = if field {
                clip_rect.right()
            } else {
                rect.right()
            };
            let limit = if field {
                screen
            } else {
                clip_rect.intersect(screen)
            }
            .right()
                + 1.;
            assert!(right <= limit, "{text:?} {rect:?} past {limit}");
            if !text.is_empty() {
                texts.push((text, rect));
            }
        }
    }
    texts
}

#[test]
fn deck_launcher_and_settings_fit() {
    let ctx = egui::Context::default();
    let mut trainer = Trainer::new(None);
    trainer.install_style(&ctx);
    trainer.show_settings = true;
    trainer.scanning = None;
    let texts = deck_frame(&ctx, &mut trainer, None);
    assert!(trainer.compact);
    assert!(texts.iter().any(|(text, _)| text.contains("Speed Toggle")));
    assert!(
        texts
            .iter()
            .any(|(text, _)| text.contains("Press Controller Button"))
    );
}

#[test]
fn deck_game_panels_fit() {
    use crate::{
        detector::UnityBackend,
        state::{Actor, UnityRow},
    };
    let long = "とても長い名前 A very long name that does not fit into one line ".repeat(4);
    let row = |group: &str, kind: &str, value: &str| UnityRow {
        id: format!("{group}{kind}"),
        group: group.into(),
        owner: if group == "match" { group } else { &long }.into(),
        class_name: long.clone(),
        instance: 123_456,
        name: if group == "match" { "0012F4A8" } else { &long }.into(),
        kind: kind.into(),
        value: value.into(),
        previous: (group == "match").then(|| value.into()),
    };
    let rpg = &[
        "Party & Gold",
        "Items",
        "Switches",
        "Variables",
        "Search by Value",
    ][..];
    let unity = &[
        "Speed & TimeScale",
        "PlayerPrefs",
        "Class & Object Inspector",
    ][..];
    for (engine, scripts, tabs) in [
        (EngineKind::RpgMaker(Engine::MV), Scripts::Unavailable, rpg),
        (
            EngineKind::RenPy,
            Scripts::Unavailable,
            &["Store Variables", "Flags (Booleans)", "Search by Value"],
        ),
        (EngineKind::Unity(UnityBackend::Mono), Scripts::Unity, unity),
        (
            EngineKind::Unreal,
            Scripts::Unreal,
            &["Speed & TimeScale", "Globals"],
        ),
        (
            EngineKind::Godot {
                major: 4,
                csharp: false,
            },
            Scripts::Godot,
            &[
                "Speed & TimeScale",
                "Autoloads & Globals",
                "Search by Value",
            ],
        ),
        (EngineKind::WolfRpg, Scripts::Memory, &["Search by Value"]),
        (
            EngineKind::GenericMemory,
            Scripts::Memory,
            &["Search by Value"],
        ),
    ] {
        let ctx = egui::Context::default();
        let mut trainer = Trainer::new(None);
        trainer.install_style(&ctx);
        trainer.scanning = None;
        let game = Game {
            root: long.trim().into(),
            executable: Some(PathBuf::from(long.trim())),
            engine,
            has_anticheat: false,
            scripts,
        };
        trainer.quick = Quick::new(&game);
        trainer.game = Some(game);
        // The launcher with this game selected, then the connected game.
        deck_frame(&ctx, &mut trainer, None);
        trainer.session = Some(Session::test());
        {
            let mut state = trainer.state.lock().unwrap();
            state.gold = 99_999_999;
            state.unity.scale = 1.;
            state.unity.matches = 123_456;
            state.unity.message = long.clone();
            for group in ["pref", "field", "global", "match"] {
                for (kind, value) in [
                    ("Int", "-2147483648"),
                    ("Bool", "true"),
                    ("String", long.as_str()),
                ] {
                    state.unity.rows.push(row(group, kind, value));
                }
            }
            for id in 1..4 {
                state.actors.insert(
                    id,
                    Actor {
                        name: long.clone(),
                        level: 99,
                        hp: 999_999,
                        mp: 999_999,
                        exp: 999_999_999,
                        stats: [999_999; 8],
                    },
                );
                let name = || long.clone();
                state.items.insert(
                    id,
                    Named {
                        name: name(),
                        value: 99,
                    },
                );
                state.switches.insert(
                    id,
                    Named {
                        name: name(),
                        value: true,
                    },
                );
                let value = serde_json::json!({ "text": long });
                state.variables.insert(
                    id,
                    Named {
                        name: name(),
                        value,
                    },
                );
                let value: [serde_json::Value; 3] = [long.as_str().into(), true.into(), 5.into()];
                let value = value[id as usize - 1].clone();
                state.store.insert(format!("{id} {long}"), value);
            }
        }
        let click = |trainer: &mut Trainer, title: &str| {
            let texts = deck_frame(&ctx, trainer, None);
            let place = texts.iter().find(|(text, _)| text.starts_with(title));
            let (_, place) = place.unwrap_or_else(|| panic!("no {title} in {texts:?}"));
            deck_frame(&ctx, trainer, Some(place.center()))
        };
        for tab in tabs {
            let mut texts = click(&mut trainer, tab);
            if tab == &tabs[0] && engine != EngineKind::GenericMemory {
                for label in ["Speed Hack", "1×", "1.5×", "2×", "3×", "5×", "10×"] {
                    assert!(
                        texts.iter().any(|(text, _)| text == label),
                        "{engine:?}: {label}"
                    );
                }
            }
            let snapshot = !matches!(engine, EngineKind::Unity(_) | EngineKind::Godot { .. })
                && !matches!(engine, EngineKind::WolfRpg | EngineKind::GenericMemory);
            if *tab == "Search by Value" && snapshot {
                texts = click(&mut trainer, "Unknown Initial Value");
            }
            let rows = texts.iter().any(|(text, _)| text.contains("とても長い"));
            assert!(rows, "{engine:?} {tab} is empty");
            if texts.iter().any(|(text, _)| text == "☆") {
                click(&mut trainer, "☆");
            }
        }
        for path in trainer.quick.paths() {
            // The game now sends the pinned values under their paths.
            let mut row = row("path", "String", &long);
            row.id = path;
            trainer.state.lock().unwrap().unity.rows.push(row);
        }
        // One value from each tab, with the longest name and a lock.
        let texts = click(&mut trainer, "★ Quick (");
        let rows = texts.iter().filter(|(text, _)| text == "★").count();
        assert!((1..=tabs.len()).contains(&rows), "{engine:?} {texts:?}");
        assert!(!texts.iter().any(|(text, _)| text.contains("right now")));
        click(&mut trainer, "🔒");
        assert_eq!(trainer.state.lock().unwrap().locks.len(), 1);
        click(&mut trainer, "Add");
        trainer.disconnect();
        let texts = click(&mut trainer, "★ Quick (");
        assert!(texts.iter().any(|(text, _)| text == "★"));
    }
}

#[test]
fn match_ids_names_and_values() {
    use serde_json::json;
    let hit = |value: Value, q: &str| {
        matches(
            42,
            "薬草 Élite",
            Some("Healing Herb"),
            &value,
            &q.to_lowercase(),
        )
    };
    for q in [
        "0042", "#42", "薬", "ÉLITE", "hErB", "500", "=500", "= 500.0", "=",
    ] {
        assert!(hit(json!(500), q), "{q}");
    }
    for q in ["#4", "#500", "=42", "50", "5000", "sword"] {
        assert!(!hit(json!(500), q), "{q}");
    }
    assert!(hit(json!(-1.5), "-1.5") && hit(json!("500"), "=500"));
    assert!(hit(json!("Dark Sword"), "sword") && !hit(json!("Dark Sword"), "=sword"));
    // Half of all names contain "on".
    assert!(hit(json!(true), "=on") && hit(json!(false), "=0"));
    assert!(!hit(json!(true), "on") && !hit(json!(true), "=500"));
    assert!(!hit(json!([500]), "500") && !hit(json!(NON_JSON), "json"));
    assert!(matches(1, "", None, &json!(null), "1"));
    // A name can hold the number as well.
    assert!(matches(7, "Quest 500", None, &json!(0), "500"));
}

#[test]
fn only_scalar_variables_can_be_locked() {
    use serde_json::json;
    for value in [json!(3), json!(-1.5), json!(true), json!("name")] {
        assert!(lockable_variable(&value));
    }
    for value in [json!(null), json!([1]), json!({"a": 1}), json!(NON_JSON)] {
        assert!(!lockable_variable(&value));
    }
    assert!(include_str!("bridges/RpgmCheatsBridge.js").contains(NON_JSON));
}

#[test]
fn glyphs_of_buttons_have_a_font() {
    let ctx = egui::Context::default();
    crate::fonts::install(&ctx);
    let mut found = false;
    let _ = ctx.run(Default::default(), |ctx| {
        let font = egui::TextStyle::Button.resolve(&ctx.style());
        found = ctx.fonts(|f| f.has_glyphs(&font, "🔒🔓★☆↑↓≠↺−"));
    });
    assert!(found);
}
