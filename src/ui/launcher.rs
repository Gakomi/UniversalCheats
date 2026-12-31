//! The home screen: recent games, choosing a game and starting it.
#[cfg(target_os = "android")]
use super::native;
use super::{
    Trainer, rpgmaker, theme, unity,
    widgets::{self, banner, chip},
};
#[cfg(not(target_os = "android"))]
use crate::launchers::App;
use crate::{
    bridges,
    config::Recent,
    detector::{self, EngineKind, Game, Runtime, Scripts},
};
use eframe::egui::{
    self, RichText, Sense, Stroke, Ui,
    containers::menu::{MenuButton, MenuConfig},
};
use std::path::{Path, PathBuf};

pub(super) fn metadata(ui: &mut Ui, label: &str, value: impl ToString) {
    ui.add(egui::Label::new(metadata_text(label, value)).wrap());
}

/// A path that may be long. A small screen needs the room for the values below,
/// so there it gets one line, and the rest of it shows under the pointer.
fn path_label(text: impl Into<egui::WidgetText>, short: bool) -> egui::Label {
    let label = egui::Label::new(text);
    if short && cfg!(not(target_os = "android")) {
        label.truncate()
    } else {
        label.wrap()
    }
}

fn metadata_text(label: &str, value: impl ToString) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    for (text, bold, color) in [
        (format!("{label}: "), true, theme::BRIGHT),
        (value.to_string(), false, theme::MUTED),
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
    job
}

/// A name for people. Most executables are called Game, so prefer the folder.
fn title(game: &Game) -> String {
    let plain = |name: &str| {
        let name = name.to_ascii_lowercase();
        ["www", "windows", "win64", "build", "bin", "game"].contains(&name.as_str())
    };
    game.root
        .ancestors()
        .filter_map(Path::file_name)
        .map(|name| name.to_string_lossy())
        .find(|name| !plain(name))
        .map_or_else(|| "Game".into(), |name| name.chars().take(60).collect())
}

/// A game whose files are being prepared and whose process is being started.
/// That takes seconds with a loader, so the window must not wait for it.
#[cfg(not(target_os = "android"))]
pub(super) struct Launching {
    result: std::sync::mpsc::Receiver<std::io::Result<bridges::Session>>,
    game: Game,
    title: String,
    since: std::time::Instant,
    cancelled: bool,
}

/// What the user did with a card of the recent games.
enum Choice {
    Launch,
    Show,
    Remove,
}

impl Trainer {
    /// The installed game at this place, if a launcher knows one.
    #[cfg(not(target_os = "android"))]
    fn installed(&self, game: &Game) -> Option<&App> {
        self.library.iter().find(|app| app.root == game.root)
    }

    #[cfg(not(target_os = "android"))]
    fn title(&self, game: &Game) -> String {
        self.installed(game)
            .map_or_else(|| title(game), |app| app.title.clone())
    }

    #[cfg(target_os = "android")]
    fn title(&self, game: &Game) -> String {
        title(game)
    }

    /// Empty tabs for another game.
    fn show_game(&mut self, game: &Game, title: String) {
        self.search = Default::default();
        self.quick = super::Quick::new(game, title);
        self.maker = rpgmaker::Inspector::default();
        self.renpy = Default::default();
        self.unity = unity::Inspector::default();
        self.wolf = super::wolfrpg::Inspector::new(game);
        self.ram = super::ram::Ram::new();
    }

    /// A session has just started. Remembers the game and gives it the saved
    /// locks and speed.
    fn started(&mut self, title: String) {
        let Some(game) = &self.game else { return };
        self.quick.restore(&self.state, false);
        self.recent.launched(Recent {
            path: self.selection.clone(),
            engine: game.engine,
            title,
            #[cfg(not(target_os = "android"))]
            steam_id: self.options.steam_id,
            #[cfg(target_os = "android")]
            steam_id: None,
            #[cfg(not(target_os = "android"))]
            epic: self.options.epic.clone(),
            #[cfg(target_os = "android")]
            epic: None,
            speed: 1.,
            #[cfg(target_os = "linux")]
            runner: self.options.runner.clone(),
            #[cfg(target_os = "linux")]
            options: self.options.text.clone(),
            #[cfg(not(target_os = "linux"))]
            options: String::new(),
        });
        // The trainer may stay hidden, or close with the game.
        self.recent.save();
        let speed = self.recent.games[0].speed;
        self.state.lock().unwrap().held.speed = Some(speed);
    }

    #[cfg(not(target_os = "android"))]
    pub(super) fn launch_wrapped(&mut self, args: Vec<std::ffi::OsString>) -> Result<(), String> {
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
        let selection = game.executable.clone().unwrap_or_else(|| game.root.clone());
        let title = self.title(&game);
        self.show_game(&game, title.clone());
        #[cfg(target_os = "linux")]
        {
            self.stray = game.engine == EngineKind::WolfRpg && !bridges::strays(&game).is_empty();
        }
        let game = self.game.insert(game);
        self.session = Some(
            bridges::launch_and_connect(game, self.state.clone(), &options)
                .map_err(|e| e.to_string())?,
        );
        self.selection = selection;
        self.started(title);
        self.wrapped_game = true;
        Ok(())
    }

    pub(super) fn select(&mut self, path: Option<PathBuf>) {
        let Some(path) = path else { return };
        #[cfg(not(target_os = "android"))]
        {
            self.options.steam_id = None;
            self.options.epic = None;
            self.library_reveal = true;
        }
        match detector::detect(&path) {
            #[cfg_attr(target_os = "android", allow(unused_mut))]
            Ok(mut game) => {
                #[cfg(target_os = "linux")]
                let same = self.game.as_ref().is_some_and(|g| g.root == game.root);
                #[cfg(target_os = "linux")]
                if !same {
                    // The prefix and options of one game are wrong for another.
                    self.options.runner = Default::default();
                    self.options.text.clear();
                }
                #[cfg(not(target_os = "android"))]
                if let Some(app) = self.library.iter().find(|app| app.root == game.root) {
                    let folder = path.is_dir()
                        && !matches!(game.engine, EngineKind::Unity(_) | EngineKind::Unreal)
                        && !needs_wrapper(&game.scripts);
                    self.options.steam_id = app.steam_id().filter(|_| folder);
                    // Launchers know the whole game, of which this can be a part.
                    game.has_anticheat |= app.has_anticheat;
                    #[cfg(target_os = "linux")]
                    if let Some(entry) = app.heroic().filter(|_| !same) {
                        let windows = matches!(game.runtime(), Some(Runtime::WineOrProton { .. }));
                        (self.options.runner, self.options.text) = entry.launch(windows);
                    }
                }
                let title = self.title(&game);
                self.show_game(&game, title);
                if matches!(game.scripts, Scripts::Unity | Scripts::Unreal) && !game.has_anticheat {
                    match bridges::runtime_plan(&game) {
                        Ok(plan) => self.unity.plan = plan,
                        Err(e) => self.unity.problem = Some(e.to_string()),
                    }
                }
                #[cfg(target_os = "linux")]
                {
                    self.protons = bridges::proton_scripts(&game);
                    if let bridges::Runner::Proton(script) = &self.options.runner
                        && !self.protons.contains(script)
                    {
                        self.protons.push(script.clone());
                    }
                }
                #[cfg(target_os = "android")]
                if let Some(exe) = &game.executable {
                    self.mobile.select(exe);
                }
                self.selection = path;
                self.game = Some(game);
                self.message.clear();
                *self.state.lock().unwrap() = Default::default();
            }
            Err(error) => {
                self.game = None;
                self.quick = Default::default();
                self.message = error;
            }
        }
    }

    pub(super) fn game_panel(&mut self, ui: &mut Ui) {
        let idle = self.session.is_none();
        // Where the window ends. Read first, as long contents move it down.
        let window = ui.max_rect().bottom();
        if idle {
            self.recent_games(ui);
        }
        // Keep enough room for the Proton picker and launch controls on each side.
        let ends = if idle && ui.available_width() >= 1000. {
            ui.columns(2, |cols| {
                self.picker(&mut cols[0]);
                self.launch_controls(&mut cols[1]);
                [0, 1].map(|side| cols[side].min_rect().bottom())
            })
        } else {
            if idle {
                self.picker(ui);
            }
            self.launch_controls(ui);
            // Nothing is beside it.
            [ui.min_rect().bottom(), f32::NEG_INFINITY]
        };
        #[cfg(not(target_os = "android"))]
        if idle {
            self.fit_library(ui, ends, window);
        }
        #[cfg(target_os = "android")]
        let _ = (ends, window);
    }

    /// Gives the list of installed games the height that is left. The buttons
    /// below it then end level with the details of the selected game on the
    /// right, or with the window if no game is selected.
    #[cfg(not(target_os = "android"))]
    fn fit_library(&mut self, ui: &mut Ui, [left, right]: [f32; 2], window: f32) {
        let mut end = right;
        if self.game.is_none() {
            // One point less, or rounding could make the page scroll.
            end = end.max(window - 1.);
            ui.expand_to_include_y(end);
        }
        if self.phone_tab {
            return;
        }
        // At least four games, if there are any.
        let least = if self.library.is_empty() { 0. } else { 132. };
        let height = (self.library_height + end - left).max(least);
        if (height - self.library_height).abs() > 0.5 {
            self.library_height = height;
            // Lays this frame out again, so that nobody sees the old height.
            ui.ctx()
                .request_discard("new height of the installed games");
        }
    }

    fn recent_games(&mut self, ui: &mut Ui) {
        if self.recent.games.is_empty() {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.strong("Recent Games");
            ui.weak("One click launches and connects");
        });
        let idle = self.ready();
        let mut chosen = None;
        let mut renamed = false;
        egui::ScrollArea::horizontal()
            .id_salt("recent")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (index, game) in self.recent.games.iter_mut().enumerate() {
                        let id = egui::Id::new(("recent", &game.path));
                        let old = game.title.clone();
                        let choice = ui.push_id(id, |ui| recent_card(ui, game, idle)).inner;
                        renamed |= game.title != old;
                        chosen = choice.map(|c| (index, c)).or(chosen.take());
                    }
                });
                ui.add_space(6.);
            });
        if renamed {
            self.recent.changed();
        }
        match chosen {
            Some((index, Choice::Remove)) => {
                self.recent.games.remove(index);
                self.recent.changed();
            }
            Some((index, choice)) => {
                let game = self.recent.games[index].clone();
                self.open_recent(game, matches!(choice, Choice::Launch));
            }
            None => (),
        }
        ui.separator();
    }

    fn open_recent(&mut self, recent: Recent, launch: bool) {
        #[cfg(target_os = "android")]
        {
            let package = recent.path.to_str().and_then(|p| p.strip_prefix("app:"));
            self.windows_tab = package.is_none();
            if let Some(package) = package {
                self.game = None;
                self.message.clear();
                self.native.choose(package, launch);
                return;
            }
        }
        #[cfg(not(target_os = "android"))]
        {
            let package = recent
                .path
                .to_str()
                .and_then(|p| p.strip_prefix(super::phone::PREFIX));
            self.phone_tab = package.is_some();
            if let Some(package) = package {
                self.game = None;
                self.message.clear();
                self.phones.choose(package, launch);
                return;
            }
        }
        if !recent.path.exists() {
            self.message = format!("The game is no longer at {}.", recent.path.display());
            return;
        }
        self.select(Some(recent.path));
        if self.game.is_none() {
            return;
        }
        #[cfg(not(target_os = "android"))]
        {
            self.options.steam_id = recent.steam_id;
            self.options.epic = recent.epic;
        }
        // Without its runner, keep the one that Heroic names or choose another.
        #[cfg(target_os = "linux")]
        {
            if recent.runner.exists() {
                if let bridges::Runner::Proton(script) = &recent.runner
                    && !self.protons.contains(script)
                {
                    self.protons.push(script.clone());
                }
                self.options.runner = recent.runner;
            }
            self.options.text = recent.options;
        }
        if launch && self.launchable() && self.ready() {
            #[cfg(target_os = "android")]
            self.mobile.begin();
            #[cfg(not(target_os = "android"))]
            self.launch();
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
                    let button = egui::Button::new(text)
                        .selected(windows == tab)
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
        if let Some(native::Connected {
            game,
            session,
            title,
            handoff,
        }) = connected
        {
            self.show_game(&game, title.clone());
            self.selection = game.root.clone();
            self.game = Some(game);
            self.message.clear();
            self.options.handoff = handoff;
            self.session = Some(session);
            self.started(title);
        }
    }

    /// The games of this computer, or those of a phone.
    #[cfg(not(target_os = "android"))]
    fn picker(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            for (phone, title) in [(false, "This Computer"), (true, "Unreal Games on a Phone")] {
                if widgets::tab(ui, self.phone_tab == phone, title).clicked()
                    && self.phone_tab != phone
                {
                    self.phone_tab = phone;
                    self.game = None;
                    self.message.clear();
                    self.quick = Default::default();
                }
            }
        });
        if !self.phone_tab {
            return self.computer(ui);
        }
        let connected = self.phones.show(ui, &self.state, &self.options.settings);
        if let Some(super::phone::Connected {
            game,
            session,
            title,
        }) = connected
        {
            self.options.steam_id = None;
            self.options.epic = None;
            self.show_game(&game, title.clone());
            self.selection = game.root.clone();
            self.game = Some(game);
            self.message.clear();
            self.session = Some(session);
            self.started(title);
        }
    }

    #[cfg(not(target_os = "android"))]
    fn computer(&mut self, ui: &mut Ui) {
        if self.session.is_none() {
            let mut selected = None;
            ui.horizontal_wrapped(|ui| {
                ui.strong("Installed Games").on_hover_text(
                    "A game is listed if its engine or game program can be told. For others use Select Game. The log file says why one is left out.",
                );
                ui.weak(if cfg!(windows) {
                    "Steam · Epic Games"
                } else {
                    "Steam · Heroic (Epic, GOG, Amazon)"
                });
                if self.scanning.is_some() {
                    ui.spinner();
                } else if ui.button("Refresh").clicked() {
                    self.scanning = Some(scan());
                }
                if self.library.is_empty() && self.scanning.is_none() {
                    ui.weak("No games found");
                }
            });
            if self.library.is_empty() {
                // The buttons do not move once the games are found.
                ui.add_space(self.library_height);
            } else {
                ui.horizontal(|ui| {
                    let width = (ui.available_width() - 40.).min(320.);
                    let search = &mut self.library_search;
                    widgets::search(ui, search, "Search by name or engine", width);
                });
                egui::ScrollArea::vertical()
                    .id_salt("library")
                    .auto_shrink(false)
                    .min_scrolled_height(self.library_height)
                    .max_height(self.library_height)
                    .show(ui, |ui| {
                        let search = &self.library_search;
                        let mut found =
                            self.library.iter().filter(|a| a.matches(search)).peekable();
                        if found.peek().is_none() {
                            ui.weak("No installed game has this name or engine.");
                        }
                        for app in found {
                            let current = self.game.as_ref().is_some_and(|g| g.root == app.root);
                            let row = ui.push_id(&app.root, |ui| library_row(ui, app, current));
                            if row.inner {
                                selected = Some(app.path.clone());
                            }
                            // Its details may have made the list shorter.
                            if current && std::mem::take(&mut self.library_reveal) {
                                row.response.scroll_to_me(None);
                            }
                        }
                    });
            }
            // A finished download launches the game it was started for.
            self.select(selected.filter(|_| self.download.is_none()));
            self.launcher_choice(ui);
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

    /// Lets the launcher which owns the selected game start it.
    #[cfg(not(target_os = "android"))]
    fn launcher_choice(&mut self, ui: &mut Ui) {
        let Some(game) = &self.game else { return };
        if game.has_anticheat || game.scripts == Scripts::Unavailable {
            return;
        }
        let Some(app) = self.library.iter().find(|app| app.root == game.root) else {
            return;
        };
        // These need our environment, which Steam does not pass on.
        let direct = needs_wrapper(&game.scripts)
            || matches!(
                game.scripts,
                // Steam always starts The Sims 4.
                Scripts::Unity | Scripts::Unreal | Scripts::Sims4
            );
        if let Some(id) = app.steam_id().filter(|_| !direct) {
            let mut enabled = self.options.steam_id.is_some();
            if ui
                .checkbox(&mut enabled, "Launch via Steam for Achievements")
                .changed()
            {
                self.options.steam_id = enabled.then_some(id);
            }
            if enabled {
                ui.small(format!(
                    "{} · AppID {id} · Uses Steam’s compatibility and launch options",
                    app.title
                ));
            }
        } else if let Some(url) = app.epic_url() {
            let mut enabled = self.options.epic.is_some();
            if ui
                .checkbox(&mut enabled, "Launch via Epic Games")
                .on_hover_text("For games that close at once or ask for the Epic Games Launcher. It gives them their login ticket.")
                .changed()
            {
                self.options.epic = enabled.then(|| url.to_owned());
            }
            if enabled {
                ui.small("The Epic Games Launcher starts the game. The bridge waits for it and is removed when the game closes.");
            }
        }
    }

    /// Whether the selected game can be started from here.
    fn launchable(&self) -> bool {
        self.game.as_ref().is_some_and(|g| {
            !g.has_anticheat
                && g.executable.is_some()
                && match &g.scripts {
                    Scripts::Plugins { .. } | Scripts::Html(_) => true,
                    Scripts::Rgss(path) | Scripts::Packed(path) => path.is_file(),
                    Scripts::RenPy(dir) => dir.is_dir(),
                    Scripts::Godot | Scripts::Memory | Scripts::Genome | Scripts::Sims4 => true,
                    Scripts::Unity | Scripts::Unreal => self.unity.problem.is_none(),
                    Scripts::Unavailable => false,
                }
        })
    }

    fn launch_controls(&mut self, ui: &mut Ui) {
        let idle = self.session.is_none();
        #[cfg(target_os = "android")]
        if idle && !self.windows_tab {
            if !self.message.is_empty() {
                banner(ui, &self.message);
            }
            return;
        }
        #[cfg(not(target_os = "android"))]
        if idle && self.phone_tab {
            if !self.message.is_empty() {
                banner(ui, &self.message);
            }
            return;
        }
        let ready = self.launchable();
        #[cfg(not(target_os = "android"))]
        let mut attached = false;
        ui.horizontal_wrapped(|ui| {
            if let Some(game) = &self.game {
                widgets::engine_pill(ui, game.engine);
            }
            if !idle {
                #[cfg(not(target_os = "android"))]
                self.overlay.controls(ui);
                if ui.button("Disconnect").clicked() {
                    self.disconnect();
                }
                widgets::switch(ui, &mut self.show_details, "Launch Details");
            } else if self.launch_status(ui) {
            } else if ui
                .add_enabled(ready && self.ready(), widgets::primary("Launch & Connect"))
                .clicked()
            {
                #[cfg(target_os = "android")]
                self.mobile.begin();
                #[cfg(not(target_os = "android"))]
                self.launch();
            }
            #[cfg(not(target_os = "android"))]
            if idle
                && let Some(game) = self.game.as_ref().filter(|g| g.engine.memory_only())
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
                        attached = true;
                    }
                    Err(e) => self.message = e.to_string(),
                }
            }
        });
        #[cfg(not(target_os = "android"))]
        if attached {
            let title = self.game.as_ref().map(|game| self.title(game));
            self.started(title.unwrap_or_default());
        }
        #[cfg(target_os = "android")]
        if self.session.is_none()
            && self
                .mobile
                .flow(ui.ctx(), &self.options.settings, &mut self.options.handoff)
        {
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

    /// What goes on while a game starts. False if none does.
    fn launch_status(&mut self, ui: &mut Ui) -> bool {
        #[cfg(not(target_os = "android"))]
        if let Some(launching) = &mut self.launching {
            ui.spinner();
            let seconds = launching.since.elapsed().as_secs();
            if launching.cancelled {
                ui.label("Cancelling…");
            } else {
                ui.label(format!("Starting {}… {seconds} s", launching.title));
                launching.cancelled = ui.button("Cancel").clicked();
            }
            return true;
        }
        let _ = ui;
        false
    }

    /// Runs `start` on a thread of its own. `poll_launch` takes its result.
    #[cfg(not(target_os = "android"))]
    pub(super) fn start_launch(
        &mut self,
        game: Game,
        start: impl FnOnce(&Game) -> std::io::Result<bridges::Session> + Send + 'static,
    ) {
        // A second request would start a second copy of the game.
        if self.launching.is_some() || self.session.is_some() {
            return;
        }
        let title = self.title(&game);
        crate::log(format_args!("Launching {title}."));
        let (send, result) = std::sync::mpsc::channel();
        let job = game.clone();
        let spawned = std::thread::Builder::new()
            .name("game-launch".into())
            .spawn(move || {
                // Without a receiver the session is dropped, which cleans up.
                let _ = send.send(start(&job));
            });
        match spawned {
            Ok(_) => {
                self.message.clear();
                self.launching = Some(Launching {
                    result,
                    game,
                    title,
                    since: std::time::Instant::now(),
                    cancelled: false,
                });
            }
            Err(error) => self.message = format!("Could not start the game: {error}"),
        }
    }

    #[cfg(not(target_os = "android"))]
    pub(super) fn poll_launch(&mut self, ctx: &egui::Context) {
        use std::sync::mpsc::TryRecvError;
        let Some(launching) = &self.launching else {
            return;
        };
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
        let result = match launching.result.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                Err(std::io::Error::other("The launch stopped unexpectedly."))
            }
            Ok(result) => result,
        };
        let Some(launching) = self.launching.take() else {
            return;
        };
        let took = launching.since.elapsed().as_secs_f32();
        match result {
            Ok(session) if launching.cancelled => {
                crate::log(format_args!("Launch cancelled after {took:.1} s."));
                // Disconnecting removes files, which takes a moment.
                std::thread::spawn(move || drop(session));
                self.message =
                    "Launch cancelled. A game that already started keeps running.".into();
            }
            Ok(session) => {
                crate::log(format_args!("Game started after {took:.1} s."));
                // The view may have been changed while waiting.
                if self
                    .game
                    .as_ref()
                    .is_none_or(|g| g.root != launching.game.root)
                {
                    self.show_game(&launching.game, launching.title.clone());
                }
                self.game = Some(launching.game);
                self.session = Some(session);
                self.message.clear();
                self.started(launching.title);
            }
            Err(error) => {
                crate::log(format_args!("Launch failed: {error}"));
                self.message = error.to_string();
            }
        }
    }

    /// Launch the selected game, downloading a missing loader first.
    pub(super) fn launch(&mut self) {
        let Some(game) = &self.game else { return };
        #[cfg(target_os = "linux")]
        {
            self.stray = game.engine == EngineKind::WolfRpg && !bridges::strays(game).is_empty();
        }
        #[cfg(not(target_os = "android"))]
        match bridges::runtime_plan(game) {
            Ok(Some(runtime)) if !runtime.ready() => {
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
        #[cfg(not(target_os = "android"))]
        {
            let game = game.clone();
            let (state, options) = (self.state.clone(), self.options.clone());
            self.start_launch(game, move |game| {
                bridges::launch_and_connect(game, state, &options)
            });
        }
        #[cfg(target_os = "android")]
        {
            self.message =
                match bridges::launch_and_connect(game, self.state.clone(), &self.options) {
                    Ok(session) => {
                        self.session = Some(session);
                        if let Err(error) = self.mobile.launch(game.executable.as_deref().unwrap())
                        {
                            self.disconnect();
                            self.message = format!("{error}\n{}", self.message);
                            return;
                        }
                        let title = self.title(game);
                        self.started(title);
                        String::new()
                    }
                    Err(error) => {
                        eprintln!("Launch failed: {error}");
                        error.to_string()
                    }
                };
        }
    }

    #[cfg(not(target_os = "android"))]
    pub(super) fn poll_download(&mut self, ctx: &egui::Context) {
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
                .color(theme::BRIGHT);
            ui.add(path_label(folder, self.compact));
            if game.has_anticheat {
                banner(ui, detector::BLOCKED);
                return;
            }
            if matches!(game.scripts, Scripts::Unavailable) {
                if game.engine.memory_only() {
                    banner(
                        ui,
                        "Generic process memory scanning is desktop-only (Linux, Steam Deck and Windows). Android cannot access another app's process.",
                    );
                    return;
                }
                #[cfg(target_os = "android")]
                banner(
                    ui,
                    &format!(
                        "{} cannot launch on Android. Supported Windows games: RPG Maker, Ren'Py and Godot 3 or 4.",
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
                ui.add(path_label(
                    metadata_text("Executable", exe.display()),
                    self.compact,
                ));
                #[cfg(not(target_os = "android"))]
                match self.running.check(ui.ctx(), exe) {
                    true => ui.colored_label(theme::EMERALD, "Game is running"),
                    false => ui.weak("Game is not running"),
                };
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
            ui.label(RichText::new(runtime).size(13.5).color(theme::CYAN));
            #[cfg(target_os = "linux")]
            if self.options.steam_id.is_none() {
                linux_options(ui, game, &mut self.options, &mut self.protons);
            }
            #[cfg(target_os = "linux")]
            let heroic = {
                let entry = self.installed(game).and_then(App::heroic);
                if let Some(entry) = entry {
                    heroic_wrapper(ui, entry);
                }
                entry.is_some()
            };
            #[cfg(windows)]
            let heroic = false;
            match &game.scripts {
                Scripts::Unavailable => (),
                Scripts::Godot => {
                    ui.label("Adds a temporary script through override.cfg and removes both on disconnect. An existing override.cfg is restored.");
                }
                Scripts::Unity | Scripts::Unreal => {
                    if let Some(reason) = &self.unity.problem {
                        banner(ui, reason);
                    } else if let Some(runtime) = self.unity.plan {
                        ui.colored_label(theme::EMERALD, runtime.notice());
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
                    if self.unity.problem.is_none() && !heroic {
                        copy_launch_option(ui);
                    }
                }
                Scripts::Genome => {
                    ui.label("Adds a temporary version.dll beside the game and removes it when the game closes. It shows your character's values by name.");
                    #[cfg(not(target_os = "android"))]
                    if !heroic {
                        copy_launch_option(ui);
                    }
                }
                Scripts::Sims4 => {
                    ui.label("Adds a temporary script mod to the game's Mods folder and removes it when the game closes. Turn on Script Mods Allowed in the game first, under Game Options → Other.");
                }
                Scripts::Memory => {
                    if game.engine == EngineKind::Unreal3 {
                        ui.colored_label(
                            theme::AMBER,
                            "Engine adapter unsupported: Unreal Engine 3 has no object browser or engine speed control. Search the game's memory instead.",
                        );
                    }
                    ui.label("Reads and edits values in the running game's memory. No game files are added or changed.");
                    #[cfg(not(target_os = "android"))]
                    if !heroic {
                        copy_launch_option(ui);
                    }
                }
                Scripts::RenPy(dir) => {
                    ui.add(path_label(
                        metadata_text("Ren'Py scripts", dir.display()),
                        self.compact,
                    ));
                    ui.label("The temporary script and compiled copy are removed on disconnect.");
                }
                Scripts::Html(index) => {
                    ui.add(path_label(
                        metadata_text("Custom plugin loader", index.display()),
                        self.compact,
                    ));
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
                    ui.label("RGSS · The scripts inside the game's archive are replaced until you disconnect. A .rpgmcheats.bak copy of the archive is kept beside it meanwhile.");
                    ui.add(path_label(
                        metadata_text("Archive", p.display()),
                        self.compact,
                    ));
                }
                Scripts::Plugins {
                    registry,
                    directory,
                } => {
                    ui.add(path_label(
                        metadata_text("Registry", registry.display()),
                        self.compact,
                    ));
                    ui.add(path_label(
                        metadata_text("Plugins", directory.display()),
                        self.compact,
                    ));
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
            if self.show_details {
                let details = RichText::new(&session.launch_details).size(12.5);
                ui.add(egui::Label::new(details.color(theme::MUTED)).wrap());
            }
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
            banner(ui, warning);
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
            banner(ui, &self.message);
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
}

/// Whether the selected game runs, looked up now and then.
#[cfg(not(target_os = "android"))]
#[derive(Default)]
pub(super) struct Running {
    system: sysinfo::System,
    seen: Option<(PathBuf, std::time::Instant, bool)>,
}

#[cfg(not(target_os = "android"))]
impl Running {
    const EVERY: std::time::Duration = std::time::Duration::from_secs(2);

    fn check(&mut self, ctx: &egui::Context, exe: &std::path::Path) -> bool {
        ctx.request_repaint_after(Self::EVERY);
        if let Some((path, when, running)) = &self.seen
            && path == exe
            && when.elapsed() < Self::EVERY
        {
            return *running;
        }
        let running = crate::steam::running(&mut self.system, exe);
        self.seen = Some((exe.to_owned(), std::time::Instant::now(), running));
        running
    }
}

/// Returns whether this game was chosen.
#[cfg(not(target_os = "android"))]
fn library_row(ui: &mut Ui, app: &App, current: bool) -> bool {
    let size = egui::vec2(ui.available_width(), 26.);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let hot = response.hovered() || response.has_focus();
    if current || hot {
        let color = theme::tint(theme::CYAN, if current { 50 } else { 20 });
        ui.painter().rect_filled(rect, 6., color);
    }
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    let inner = rect.shrink2(egui::vec2(6., 0.));
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(layout));
    ui.style_mut().interaction.selectable_labels = false;
    let color = match app.badge() {
        "Epic Games" => theme::BRIGHT,
        "Heroic" => theme::VIOLET,
        _ => theme::CYAN,
    };
    widgets::pill(&mut ui, app.badge(), color);
    widgets::engine_pill(&mut ui, app.engine);
    if app.has_anticheat {
        widgets::pill(&mut ui, "Blocked: anti-cheat", theme::ROSE);
    }
    ui.add(egui::Label::new(app.label()).truncate());
    response.clicked()
}

fn recent_card(ui: &mut Ui, game: &mut Recent, idle: bool) -> Option<Choice> {
    let mut choice = None;
    let builder = egui::UiBuilder::new().sense(Sense::click());
    let card = ui.scope_builder(builder, |ui| {
        ui.style_mut().interaction.selectable_labels = false;
        let response = ui.response();
        let hot = idle && (response.contains_pointer() || response.has_focus());
        let (fill, stroke) = if hot {
            (theme::tint(theme::CYAN, 26), theme::CYAN)
        } else {
            (theme::tint(theme::VIOLET, 20), theme::BORDER)
        };
        egui::Frame::new()
            .fill(fill)
            .stroke(Stroke::new(1_f32, stroke))
            .corner_radius(theme::RADIUS)
            .inner_margin(8)
            .show(ui, |ui| {
                ui.set_width(200.);
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        widgets::engine_pill(ui, game.engine);
                        if game.speed != 1. {
                            let speed = format!("{}×", game.speed);
                            widgets::pill(ui, &speed, theme::EMERALD)
                                .on_hover_text("Speed Hack, set when the game connects");
                        }
                        let layout = egui::Layout::right_to_left(egui::Align::Center);
                        ui.with_layout(layout, |ui| choice = recent_menu(ui, game));
                    });
                    let title = RichText::new(&game.title).strong().color(theme::BRIGHT);
                    ui.add(egui::Label::new(title).truncate());
                });
            });
    });
    let response = card.response.on_hover_text(game.path.display().to_string());
    if choice.is_none() && idle && response.clicked() {
        choice = Some(Choice::Launch);
    }
    choice
}

fn recent_menu(ui: &mut Ui, game: &mut Recent) -> Option<Choice> {
    let mut choice = None;
    let keep_open = egui::PopupCloseBehavior::CloseOnClickOutside;
    MenuButton::from_button(chip("…"))
        .config(MenuConfig::new().close_behavior(keep_open))
        .ui(ui, |ui| {
            ui.label("Title");
            ui.add(
                widgets::field(&mut game.title)
                    .char_limit(60)
                    .desired_width(180.),
            );
            for (title, value) in [
                ("Select Without Launching", Choice::Show),
                ("Remove From This List", Choice::Remove),
            ] {
                if ui.button(title).clicked() {
                    choice = Some(value);
                    ui.close();
                }
            }
        });
    choice
}

/// Linux only allows access to the memory of games that we start ourselves,
/// not to those started by the Steam client.
#[cfg(not(target_os = "android"))]
fn needs_wrapper(scripts: &Scripts) -> bool {
    // The same goes for the setting that makes Wine load our library.
    cfg!(target_os = "linux") && matches!(scripts, Scripts::Memory | Scripts::Genome)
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

/// How to connect a game that Heroic starts itself.
#[cfg(target_os = "linux")]
fn heroic_wrapper(ui: &mut Ui, entry: &crate::launchers::heroic::Entry) {
    let Ok(program) = std::env::current_exe() else {
        return;
    };
    ui.weak("Uses the runner, prefix and environment from Heroic's settings for this game.");
    ui.horizontal_wrapped(|ui| {
        if ui
            .button("Copy Heroic wrapper")
            .on_hover_text("For games that need their store login. In Heroic open the game's Settings → Advanced → Wrapper command, paste this as the wrapper and enter --wrap as its arguments. Then start the game from Heroic.")
            .clicked()
        {
            ui.ctx().copy_text(program.display().to_string());
        }
        ui.weak("Wrapper arguments: --wrap");
    });
    if entry.is_flatpak() {
        ui.horizontal_wrapped(|ui| {
            if ui.button("Copy Flatpak permission").clicked() {
                let folder = program.parent().unwrap_or(&program);
                ui.ctx().copy_text(format!(
                    "flatpak override --user --filesystem=\"{}\" com.heroicgameslauncher.hgl",
                    folder.display()
                ));
            }
            ui.weak("The wrapper needs this once, as Heroic's Flatpak cannot see UniversalCheats.");
        });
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
                    if let custom @ Runner::Custom(_) = options.runner.clone() {
                        let label = custom.label();
                        ui.selectable_value(&mut options.runner, custom, label);
                    }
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
        widgets::field(&mut options.text)
            .desired_width(f32::INFINITY)
            .hint_text("NAME=value %command% --game-argument"),
    );
}

#[cfg(not(target_os = "android"))]
pub(super) fn scan() -> std::sync::mpsc::Receiver<Vec<App>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(crate::launchers::scan());
    });
    rx
}

#[test]
fn titles_prefer_the_folder() {
    for (root, name) in [
        ("/games/My Game", "My Game"),
        ("/games/My Game/www", "My Game"),
        ("/games/My Game/Game/Windows", "My Game"),
        ("/", "Game"),
    ] {
        let game = Game {
            root: root.into(),
            executable: None,
            engine: EngineKind::RenPy,
            has_anticheat: false,
            scripts: Scripts::Unavailable,
        };
        assert_eq!(title(&game), name, "{root}");
    }
}

#[cfg(all(test, not(target_os = "android")))]
mod launch_tests {
    use super::*;
    use crate::bridges::Session;
    use std::{
        io,
        sync::{Arc, atomic::AtomicUsize, atomic::Ordering, mpsc},
        time::{Duration, Instant},
    };

    fn game() -> (tempfile::TempDir, Game) {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(temp.path().join("Test_Data/Managed")).unwrap();
        for file in [
            "Test_Data/Managed/Assembly-CSharp.dll",
            "UnityPlayer.dll",
            "Test.exe",
        ] {
            std::fs::write(temp.path().join(file), "game").unwrap();
        }
        let game = detector::detect(temp.path()).unwrap();
        (temp, game)
    }

    fn wait(trainer: &mut Trainer) {
        let start = Instant::now();
        while trainer.launching.is_some() {
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
            trainer.poll_launch(&egui::Context::default());
        }
    }

    #[test]
    fn a_slow_start_does_not_wait_and_starts_only_one_game() {
        let (_temp, game) = game();
        let mut trainer = Trainer::new(None);
        let (go, wait_for_go) = mpsc::channel::<()>();
        let started = Arc::new(AtomicUsize::new(0));
        let count = started.clone();
        trainer.start_launch(game.clone(), move |_| {
            count.fetch_add(1, Ordering::SeqCst);
            wait_for_go.recv().unwrap();
            Ok(Session::test())
        });
        // Back here while the start is still blocked.
        trainer.poll_launch(&egui::Context::default());
        assert!(trainer.session.is_none() && !trainer.ready());
        trainer.start_launch(game, |_| panic!("a second game"));
        go.send(()).unwrap();
        wait(&mut trainer);
        assert!(trainer.session.is_some());
        assert_eq!(started.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_failed_or_cancelled_start_can_be_repeated() {
        let (_temp, game) = game();
        let mut trainer = Trainer::new(None);
        trainer.scanning = None;
        trainer.start_launch(game.clone(), |_| Err(io::Error::other("No loader")));
        wait(&mut trainer);
        assert_eq!(trainer.message, "No loader");
        assert!(trainer.session.is_none() && trainer.ready());

        trainer.start_launch(game.clone(), |_| Ok(Session::test()));
        trainer.launching.as_mut().unwrap().cancelled = true;
        wait(&mut trainer);
        assert!(trainer.session.is_none() && trainer.ready());

        trainer.start_launch(game, |_| panic!("the thread dies"));
        wait(&mut trainer);
        assert!(trainer.message.contains("unexpectedly"));
        assert!(trainer.ready());
    }
}
