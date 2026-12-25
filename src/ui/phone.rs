//! The "Unreal Games on a Phone" tab on a computer: phones, their games, and how
//! each one can be connected.
use super::{
    launcher::metadata,
    theme,
    widgets::{self, banner, primary},
};
use crate::{
    android_native::{
        adb::{self, Adb, Device, State},
        copies::Copies,
        inspector, link,
        strategy::{self, Installed, Phone},
    },
    bridges::Session,
    config::SharedSettings,
    detector::{EngineKind, Game, Scripts},
    state::SharedState,
};
use eframe::egui::{self, RichText, Ui};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender, TryRecvError},
    },
    time::Duration,
};

/// The path under which a game on a phone is remembered.
pub(super) const PREFIX: &str = "app:";

enum News {
    Devices(Result<(Adb, Vec<Device>), String>),
    Phone(Result<Phone, String>),
    /// An Unreal game which is looked at next.
    Found(String),
    Game(Result<Installed, String>),
    /// A change on this computer or the phone is done.
    Done(Result<String, String>),
}

/// What a worker does. Its news belong to the device that is selected.
struct Work {
    news: Receiver<News>,
    /// What to say meanwhile, and the bytes to copy, if known.
    title: String,
    total: u64,
}

pub(super) struct Connected {
    pub game: Game,
    pub session: Session,
    pub title: String,
}

#[derive(Default)]
pub(super) struct Phones {
    started: bool,
    adb: Option<Adb>,
    devices: Vec<Device>,
    serial: String,
    phone: Option<Phone>,
    games: Vec<Installed>,
    /// Found, but not looked at yet.
    checking: Vec<String>,
    selected: Option<String>,
    /// Start this one as soon as it is found.
    launch: Option<String>,
    work: Option<Work>,
    progress: Arc<AtomicU64>,
    status: String,
}

fn copies(serial: &str) -> Option<Copies> {
    Some(Copies::new(&crate::config::android_folder()?, serial))
}

fn chosen_adb() -> Option<PathBuf> {
    let saved = std::fs::read_to_string(crate::config::android_folder()?.join("adb.txt")).ok()?;
    Some(PathBuf::from(saved.trim()))
}

fn inspect(device: &Device, phone: &Phone, package: &str, tx: &Sender<News>) -> bool {
    let game = strategy::inspect(device, phone, package);
    tx.send(News::Game(game.map_err(|e| format!("{package}: {e}"))))
        .is_ok()
}

impl Phones {
    /// Some games on a made-up phone.
    #[cfg(test)]
    pub(super) fn test(screen: &str) -> Self {
        let unreal = |version: &str, patched: bool| inspector::Unreal {
            version: version.into(),
            configuration: "Shipping".into(),
            patched,
            containers: vec!["pak", "ucas"],
            abis: vec!["arm64-v8a".into()],
            signs: vec!["libUnreal.so", "manifest", "UECommandLine.txt"],
            ..Default::default()
        };
        let game = |package: &str, unreal| Installed {
            package: package.into(),
            version: "1.2.0".into(),
            apks: vec!["/data/app/base.apk".into()],
            abi: "arm64-v8a".into(),
            running: false,
            unreal,
        };
        let serial = "192.168.100.101:5555".to_owned();
        let selected = match screen {
            "devices-game" => Some("com.example.patched".into()),
            "devices-patch" => Some("com.example.adventure".into()),
            _ => None,
        };
        Self {
            started: true,
            devices: vec![{
                let mut device = Device::test(std::path::Path::new("/nowhere/adb"));
                (device.serial, device.model) = (serial.clone(), "Example Phone 14".into());
                device
            }],
            serial,
            phone: Some(Phone {
                name: "Example Phone 14".into(),
                release: "16".into(),
                sdk: 36,
                abis: vec!["arm64-v8a".into()],
                ..Default::default()
            }),
            games: vec![
                game("com.example.adventure", Ok(unreal("5.4.4", false))),
                game(
                    "com.example.online.battle.royale",
                    Err(inspector::BLOCKED.into()),
                ),
                game("com.example.patched", Ok(unreal("4.27.2", true))),
            ],
            selected,
            ..Default::default()
        }
    }

    fn work(&mut self, title: &str, total: u64, job: impl FnOnce(&Sender<News>) + Send + 'static) {
        let (tx, news) = mpsc::channel();
        std::thread::spawn(move || job(&tx));
        self.work = Some(Work {
            news,
            title: title.into(),
            total,
        });
    }

    pub(super) fn idle(&self) -> bool {
        self.work.is_none()
    }

    /// Looks for phones, then for games on the selected one.
    fn refresh(&mut self) {
        self.status.clear();
        self.work("Looking for phones…", 0, |tx| {
            let found = Adb::find(chosen_adb().as_deref()).ok_or(adb::MISSING.to_owned());
            let _ = tx.send(News::Devices(found.and_then(|adb| {
                let devices = adb.devices()?;
                Ok((adb, devices))
            })));
        });
    }

    fn device(&self) -> Option<&Device> {
        self.devices
            .iter()
            .find(|device| device.serial == self.serial)
    }

    fn scan(&mut self) {
        (self.phone, self.checking) = (None, Vec::new());
        self.games.clear();
        let ready = self
            .device()
            .filter(|device| device.state == State::Ready)
            .cloned();
        let Some(device) = ready else {
            self.work = None;
            return;
        };
        self.work("Looking for Unreal games…", 0, move |tx| {
            let phone = Phone::read(&device);
            if tx.send(News::Phone(phone.clone())).is_err() {
                return;
            }
            let Ok(phone) = phone else { return };
            let mut packages = Vec::new();
            let searched = strategy::search(&device, |package| {
                packages.push(package.to_owned());
                tx.send(News::Found(package.into())).is_ok()
            });
            if let Err(e) = searched {
                let _ = tx.send(News::Done(Err(e)));
                return;
            }
            for package in packages {
                if !inspect(&device, &phone, &package, tx) {
                    return;
                }
            }
        });
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if !std::mem::replace(&mut self.started, true) && !cfg!(test) {
            self.refresh();
        }
        while let Some(work) = &self.work {
            match work.news.try_recv() {
                Ok(news) => self.take(news),
                Err(TryRecvError::Disconnected) => {
                    self.work = None;
                    self.checking.clear();
                    if self.launch.take().is_some() {
                        self.status = "This game was not found on the phone.".into();
                    }
                }
                Err(TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(100));
                    break;
                }
            }
        }
    }

    fn take(&mut self, news: News) {
        match news {
            News::Devices(Ok((adb, devices))) => {
                self.adb = Some(adb);
                self.devices = devices;
                if self.device().is_none() {
                    let ready = self
                        .devices
                        .iter()
                        .find(|device| device.state == State::Ready);
                    let device = ready.or(self.devices.first());
                    self.serial = device
                        .map(|device| device.serial.clone())
                        .unwrap_or_default();
                }
                self.scan();
            }
            News::Devices(Err(e)) => {
                self.devices.clear();
                self.games.clear();
                (self.phone, self.work) = (None, None);
                self.status = e;
            }
            News::Phone(Ok(phone)) => self.phone = Some(phone),
            News::Phone(Err(e)) => self.status = e,
            News::Found(package) => self.checking.push(package),
            News::Game(Ok(game)) => {
                self.checking.retain(|package| *package != game.package);
                self.games.retain(|other| other.package != game.package);
                self.games.push(game);
                self.games.sort_by(|a, b| a.package.cmp(&b.package));
            }
            News::Game(Err(e)) | News::Done(Err(e)) => self.status = e,
            News::Done(Ok(text)) => self.status = text,
        }
    }

    /// Shows a game that was played before, and starts it if asked.
    pub(super) fn choose(&mut self, package: &str, launch: bool) {
        self.selected = Some(package.into());
        self.launch = launch.then(|| package.into());
        self.started = true;
        if self.idle() {
            self.refresh();
        }
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        state: &SharedState,
        settings: &SharedSettings,
    ) -> Option<Connected> {
        self.poll(ui.ctx());
        self.phones(ui);
        let mut connected = None;
        let game = self.selected.as_ref();
        let game = game.and_then(|name| self.games.iter().find(|game| game.package == *name));
        if let (Some(game), Some(phone)) = (game.cloned(), self.phone.clone()) {
            if ui.horizontal(|ui| ui.button("← All games")).inner.clicked() {
                (self.selected, self.launch) = (None, None);
                self.status.clear();
                return None;
            }
            connected = self.details(ui, &phone, &game, state, settings);
        } else {
            self.list(ui);
        }
        if !self.status.is_empty() {
            banner(ui, &self.status);
        }
        connected
    }

    fn phones(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            let mut serial = self.serial.clone();
            for device in &self.devices {
                let label = if device.model == device.serial {
                    device.model.clone()
                } else {
                    format!("{} ({})", device.model, device.serial)
                };
                ui.add_enabled_ui(self.work.is_none(), |ui| {
                    ui.selectable_value(&mut serial, device.serial.clone(), label);
                });
            }
            if serial != self.serial {
                self.serial = serial;
                self.selected = None;
                self.status.clear();
                self.scan();
            }
            if self.work.is_none() && ui.button("Refresh").clicked() {
                self.refresh();
            }
        });
        if let Some(phone) = &self.phone {
            ui.weak(phone.label());
        }
        if let Some(State::Problem(reason)) = self.device().map(|device| &device.state) {
            banner(ui, reason);
        }
        if self.devices.is_empty() && self.work.is_none() {
            ui.label("Connect an Android phone with a USB cable. Turn on USB debugging in its developer options and allow this computer.");
            #[cfg(not(test))]
            if self.adb.is_none()
                && ui.button("Choose adb…").clicked()
                && let Some(path) = rfd::FileDialog::new().set_title("Select adb").pick_file()
                && let Some(folder) = crate::config::android_folder()
            {
                let saved = std::fs::create_dir_all(&folder).and_then(|()| {
                    std::fs::write(folder.join("adb.txt"), path.display().to_string())
                });
                match saved {
                    Ok(()) => self.refresh(),
                    Err(e) => self.status = e.to_string(),
                }
            }
        }
        if let Some(work) = &self.work {
            ui.horizontal_wrapped(|ui| {
                ui.spinner();
                ui.label(&work.title);
            });
            if work.total > 0 {
                let part = self.progress.load(Ordering::Relaxed) as f32 / work.total as f32;
                ui.add(egui::ProgressBar::new(part.min(1.)).show_percentage());
            }
        }
    }

    fn list(&mut self, ui: &mut Ui) {
        for game in &self.games {
            let mut text = egui::text::LayoutJob::default();
            let mut add = |part: &str, size: f32, bold: bool, color| {
                let format = egui::TextFormat {
                    font_id: egui::FontId::new(size, crate::fonts::details(bold)),
                    color,
                    ..Default::default()
                };
                text.append(part, 0., format);
            };
            add(&game.package, 14., true, theme::BRIGHT);
            match &game.unreal {
                Ok(unreal) => add(
                    &format!("\n{}", unreal.label()),
                    12.5,
                    true,
                    theme::engine(EngineKind::Unreal),
                ),
                Err(reason) if reason == inspector::BLOCKED => {
                    add(
                        "\nBlocked: anti-cheat or multiplayer",
                        12.5,
                        true,
                        theme::ROSE,
                    );
                }
                Err(reason) => add(&format!("\n{reason}"), 12.5, true, theme::ROSE),
            }
            if game.unreal.as_ref().is_ok_and(|unreal| unreal.patched) {
                add(" · Patched", 12.5, true, theme::AMBER);
            }
            if game.running {
                add(" · Running", 12.5, true, theme::EMERALD);
            }
            let size = egui::vec2(ui.available_width(), 0.);
            if ui
                .add(egui::Button::new(text).wrap().min_size(size))
                .clicked()
            {
                self.selected = Some(game.package.clone());
                self.status.clear();
            }
        }
        for package in &self.checking {
            ui.weak(format!("{package} · Checking…"));
        }
        if self.phone.is_some() && self.games.is_empty() && self.work.is_none() {
            ui.weak("No Unreal Engine games found on this phone.");
        }
    }

    fn details(
        &mut self,
        ui: &mut Ui,
        phone: &Phone,
        game: &Installed,
        state: &SharedState,
        settings: &SharedSettings,
    ) -> Option<Connected> {
        ui.label(RichText::new(&game.package).size(16.).strong());
        ui.horizontal(|ui| widgets::engine_pill(ui, EngineKind::Unreal));
        if !game.version.is_empty() {
            metadata(ui, "Version", &game.version);
        }
        let unreal = match &game.unreal {
            Ok(unreal) => unreal,
            Err(reason) => {
                banner(ui, reason);
                return None;
            }
        };
        metadata(ui, "Engine", unreal.label());
        metadata(ui, "Runs as", &game.abi);
        metadata(
            ui,
            "Debuggable",
            if unreal.debuggable { "Yes" } else { "No" },
        );
        metadata(ui, "Recognized by", unreal.signs.join(", "));
        let copies = copies(&self.serial);
        let token = copies
            .as_ref()
            .and_then(|copies| copies.token(&game.package));
        let ways = strategy::ways(phone, game, token.is_some());
        let usable = strategy::usable(&ways);
        ui.collapsing("Ways to connect", |ui| {
            for (way, open) in &ways {
                match open {
                    Ok(()) => {
                        ui.colored_label(theme::EMERALD, format!("✔ {}", way.label()));
                        ui.weak(way.abilities());
                    }
                    Err(reason) => {
                        ui.weak(format!("✖ {}: {reason}", way.label()));
                    }
                }
            }
        });
        if !link::available() {
            banner(
                ui,
                "This build of UniversalCheats was made without the bridge for Android.",
            );
            return None;
        }
        let device = self.device()?.clone();
        if !usable.is_empty() {
            let clicked = ui
                .add_enabled(self.idle(), primary("Launch & Connect"))
                .clicked();
            // One from the recent games starts as soon as it is known here.
            let asked = self.launch.as_ref() == Some(&game.package);
            let mut result = None;
            if clicked || asked {
                self.launch = None;
                self.status.clear();
                let token = match token.clone().filter(|_| unreal.patched) {
                    Some(token) => Ok(token),
                    None => crate::bridges::native::token(),
                };
                let session = token.and_then(|token| {
                    link::connect(
                        &device,
                        phone,
                        game,
                        usable,
                        &token,
                        state.clone(),
                        settings.clone(),
                    )
                    .map_err(|e| e.to_string())
                });
                match session {
                    Ok(session) => {
                        // The scan would slow the phone down.
                        self.work = None;
                        result = Some(Connected {
                            game: Game {
                                root: PathBuf::from(format!("{PREFIX}{}", game.package)),
                                executable: None,
                                engine: EngineKind::Unreal,
                                has_anticheat: false,
                                scripts: Scripts::Unavailable,
                            },
                            session,
                            title: game.package.clone(),
                        });
                    }
                    Err(e) => self.status = e,
                }
            }
            ui.weak("The game stays on the phone. Keep it visible, as Android pauses games in the background.");
            if unreal.patched {
                self.restore(ui, &device, phone, game, copies.as_ref());
            }
            return result;
        }
        self.launch = None;
        if let Err(reason) = strategy::patchable(phone, game) {
            banner(ui, &reason);
            self.restore(ui, &device, phone, game, copies.as_ref());
            return None;
        }
        let copies = copies?;
        ui.label("Android protects this game from outside. A copy with the bridge inside can be connected without root.");
        if let Some(job) = copies.waiting(&game.package) {
            ui.label("The patched copy is ready on this computer.");
            banner(
                ui,
                "Android only replaces a game that has the same signature. If it refuses, back up your saves, uninstall the game on the phone yourself, and install the copy again. Uninstalling deletes its saves.",
            );
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(self.idle(), primary("Install Patched Copy"))
                    .clicked()
                {
                    self.install(device.clone(), phone.clone(), copies.clone(), job);
                }
                if ui
                    .add_enabled(self.idle(), egui::Button::new("Delete Copy"))
                    .clicked()
                {
                    copies.discard(&game.package);
                }
            });
        } else if ui
            .add_enabled(self.idle(), primary("Make Patched Copy"))
            .clicked()
        {
            self.status.clear();
            self.progress.store(0, Ordering::Relaxed);
            let (progress, game) = (self.progress.clone(), game.clone());
            let paths: Vec<_> = game.apks.iter().map(|path| adb::quoted(path)).collect();
            let sizes = device.shell(&format!("stat -L -c %s {}", paths.join(" ")));
            let size: u64 = sizes
                .iter()
                .flat_map(|s| s.lines())
                .filter_map(|n| n.parse::<u64>().ok())
                .sum();
            self.work(
                "Copying the game to this computer and adding the bridge…",
                size * 2,
                move |tx| {
                    let made = copies.make(&device, &game, &progress);
                    let text = "The patched copy is ready. Nothing on the phone was changed yet.";
                    let _ = tx.send(News::Done(made.map(|_| text.into())));
                },
            );
        } else {
            ui.weak("This only copies the game to this computer. The phone is not changed before you install the copy.");
        }
        None
    }

    fn install(
        &mut self,
        device: Device,
        phone: Phone,
        copies: Copies,
        job: crate::android_native::jobs::Job,
    ) {
        self.status.clear();
        self.work(
            "Installing. Confirm it on the phone if it asks…",
            0,
            move |tx| {
                let result = copies
                    .install(&device, &job)
                    .map(|()| "Installed.".to_owned());
                let done = result.is_ok();
                let _ = tx.send(News::Done(result));
                if done {
                    inspect(&device, &phone, &job.package, tx);
                }
            },
        );
    }

    /// The way back from a patched copy.
    fn restore(
        &mut self,
        ui: &mut Ui,
        device: &Device,
        phone: &Phone,
        game: &Installed,
        copies: Option<&Copies>,
    ) {
        let Some(copies) = copies else { return };
        let Some(job) = copies.original(&game.package) else {
            return;
        };
        ui.collapsing("Restore the original game", |ui| {
            banner(
                ui,
                "The signatures differ, so Android asks you to uninstall the patched copy first. Do that on the phone yourself after you have backed up its saves, as this deletes them.",
            );
            if ui.add_enabled(self.idle(), egui::Button::new("Install Original")).clicked() {
                self.install(device.clone(), phone.clone(), copies.clone(), job);
            }
        });
    }
}
