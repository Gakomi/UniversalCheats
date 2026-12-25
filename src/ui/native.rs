//! The "Native Android Apps" tab: choose, patch, install and start a game.
use super::{
    launcher::metadata,
    theme,
    widgets::{self, banner, primary},
};
use crate::{
    android_native::{
        axml, bubble,
        inspector::{self, Kind, Unreal},
        jobs::{App, Folders, Job},
        patch::Signer,
    },
    android_ui::{self, Host, dispatch},
    bridges::{self, Session},
    config::SharedSettings,
    detector::{EngineKind, Game, Scripts},
    state::SharedState,
};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use eframe::egui::{self, Color32, RichText, Ui};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    time::Duration,
};

/// Android copies the APKs once more, and the cache should not fill up.
const SPARE: u64 = 200 << 20;

fn total(files: &[PathBuf]) -> u64 {
    let size = |path: &PathBuf| path.metadata().map_or(0, |m| m.len());
    files.iter().map(size).sum()
}

/// The engine of an app, and all that is known about it if it is Unreal.
type Found = Result<(Kind, Option<Unreal>), String>;

fn inspect(apks: &[PathBuf]) -> Found {
    inspector::inspect(apks).map(|report| (report.kind, report.unreal))
}

enum Scanned {
    Apps(Vec<App>, Vec<Job>),
    Kind(String, Found),
    Failed(String),
}

enum Selected {
    App(String),
    File {
        path: PathBuf,
        package: String,
        kind: Found,
    },
}

/// What the user asked for on the way to a new installation.
enum Step {
    Idle,
    Opening(Receiver<Result<Selected, String>>),
    Building(Receiver<Result<Job, String>>, u64),
    Uninstalling(Job),
    /// Copying the APKs to Android.
    Staging(Job, Receiver<Result<(), String>>),
    Installing(Job),
}

pub enum Action {
    /// The selection changed.
    Clear,
    Connect(Box<Connected>),
}

/// A patched game that is starting.
pub struct Connected {
    pub game: Game,
    pub session: Session,
    pub title: String,
    /// What to tell the user until the game answers.
    pub handoff: String,
}

pub struct Native {
    apps: Vec<App>,
    kinds: HashMap<String, Found>,
    pending: Vec<Job>,
    scan: Option<Receiver<Scanned>>,
    started: bool,
    query: String,
    all: bool,
    selected: Option<Selected>,
    /// Start the selected app once it is checked.
    launch: bool,
    backed_up: bool,
    /// Open the game in split screen.
    beside: bool,
    /// Asked once more before its files are deleted.
    deleting: Option<String>,
    browser: Option<(PathBuf, Vec<PathBuf>)>,
    step: Step,
    progress: Arc<AtomicU64>,
    status: String,
}

impl Default for Native {
    fn default() -> Self {
        Self {
            apps: Vec::new(),
            kinds: HashMap::new(),
            pending: Vec::new(),
            scan: None,
            started: false,
            query: String::new(),
            all: false,
            selected: None,
            launch: false,
            backed_up: false,
            beside: false,
            deleting: None,
            browser: None,
            step: Step::Idle,
            progress: Default::default(),
            status: String::new(),
        }
    }
}

fn folders() -> Result<Folders, String> {
    Ok(Folders {
        data: crate::APP_DATA
            .get()
            .ok_or("Android app storage unavailable.")?
            .join("native"),
        cache: android_ui::cache_dir()
            .ok_or("Android cache directory unavailable.")?
            .join("patched_apks"),
    })
}

fn spawn<T: Send + 'static>(job: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(job());
    });
    rx
}

/// The result of a worker, or an error if it ended without one.
fn finished<T>(rx: &Receiver<Result<T, String>>) -> Option<Result<T, String>> {
    match rx.try_recv() {
        Ok(result) => Some(result),
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => Some(Err("The operation failed.".into())),
    }
}

fn scan(host: Host, folders: Folders) -> Receiver<Scanned> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let apps = host
            .call("apps", "")
            .and_then(|json| serde_json::from_str::<Vec<App>>(&json).map_err(|e| e.to_string()));
        let mut apps = match apps {
            Ok(apps) => apps,
            Err(e) => {
                let _ = tx.send(Scanned::Failed(e));
                return;
            }
        };
        apps.sort_by_cached_key(|app| app.name.to_lowercase());
        let pending = folders.settle(&apps);
        if tx.send(Scanned::Apps(apps.clone(), pending)).is_err() {
            return;
        }
        for app in apps {
            let kind = inspect(&app.apks);
            if tx.send(Scanned::Kind(app.package, kind)).is_err() {
                return;
            }
        }
    });
    rx
}

fn build(
    host: &Host,
    folders: &Folders,
    name: &str,
    apks: &[PathBuf],
    progress: &AtomicU64,
) -> Result<Job, String> {
    let decode = |text: String| BASE64_STANDARD.decode(text).map_err(|e| e.to_string());
    let sign = |data: &[u8]| decode(host.call("sign", &BASE64_STANDARD.encode(data))?);
    let signer = Signer {
        certificate: decode(host.call("certificate", "")?)?,
        public_key: decode(host.call("publicKey", "")?)?,
        sign: &sign,
    };
    folders.patch(name, apks, &signer, progress)
}

fn badge(kind: Option<&Found>) -> (&str, Color32) {
    match kind {
        None => ("Checking…", theme::MUTED),
        Some(Ok((Kind::Supported(engine), _))) => (engine.label(), theme::engine(*engine)),
        Some(Ok((kind, _))) => (kind.label(), theme::MUTED),
        Some(Err(e)) if e == inspector::BLOCKED => {
            ("Blocked: anti-cheat or multiplayer", theme::ROSE)
        }
        Some(Err(e)) if e == inspector::PROTECTED => ("Protected by Google Play", theme::ROSE),
        Some(Err(_)) => ("Unreadable APK", theme::ROSE),
    }
}

impl Native {
    pub fn idle(&self) -> bool {
        matches!(self.step, Step::Idle)
    }

    fn app(&self, package: &str) -> Option<&App> {
        self.apps.iter().find(|app| app.package == package)
    }

    /// Shows an app, and starts it if it is still patched.
    pub fn choose(&mut self, package: &str, launch: bool) {
        if !self.idle() {
            return;
        }
        self.status.clear();
        self.backed_up = false;
        self.browser = None;
        self.launch = launch;
        self.selected = Some(Selected::App(package.into()));
        if self.started && self.scan.is_none() && self.app(package).is_none() {
            self.refresh();
        }
    }

    fn refresh(&mut self) {
        match Host::current().and_then(|host| Ok(scan(host, folders()?))) {
            Ok(rx) => self.scan = Some(rx),
            Err(e) => self.status = e,
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if !std::mem::replace(&mut self.started, true) {
            self.refresh();
        }
        while let Some(rx) = &self.scan {
            match rx.try_recv() {
                Ok(Scanned::Apps(apps, pending)) => {
                    self.kinds
                        .retain(|package, _| apps.iter().any(|a| a.package == *package));
                    self.apps = apps;
                    // A cancelled installation is offered again above the list.
                    if let Some(Selected::App(package)) = &self.selected
                        && self.app(package).is_none()
                    {
                        if std::mem::take(&mut self.launch) {
                            self.status = "This game is no longer installed.".into();
                        }
                        self.selected = None;
                    }
                    self.pending = pending;
                }
                Ok(Scanned::Kind(package, kind)) => {
                    self.kinds.insert(package, kind);
                }
                Ok(Scanned::Failed(e)) => {
                    self.status = format!("Cannot list installed apps: {e}");
                    self.scan = None;
                }
                Err(TryRecvError::Disconnected) => self.scan = None,
                Err(TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(100));
                    break;
                }
            }
        }
        if self.idle() {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(150));
        self.step = match std::mem::replace(&mut self.step, Step::Idle) {
            Step::Idle => Step::Idle,
            Step::Opening(rx) => match finished(&rx) {
                None => Step::Opening(rx),
                Some(result) => {
                    match result {
                        Ok(file) => self.selected = Some(file),
                        Err(e) => self.status = e,
                    }
                    Step::Idle
                }
            },
            Step::Building(rx, total) => match finished(&rx) {
                None => Step::Building(rx, total),
                Some(Ok(job)) => self.deliver(job),
                Some(Err(e)) => self.stop(e),
            },
            Step::Uninstalling(job) => match self.answer() {
                None => Step::Uninstalling(job),
                Some(Ok(())) => self.install(job),
                Some(Err(e)) => self.stop(format!("The game was not changed. {e}")),
            },
            Step::Staging(job, rx) => match finished(&rx) {
                None => Step::Staging(job, rx),
                Some(Ok(())) => Step::Installing(job),
                Some(Err(e)) => self.stop(e),
            },
            Step::Installing(job) => match self.answer() {
                None => Step::Installing(job),
                Some(Ok(())) => {
                    let message = if job.restore {
                        format!("The original {} is installed again.", job.name)
                    } else {
                        format!("{} is patched. Tap Launch & Connect.", job.name)
                    };
                    self.selected = Some(Selected::App(job.package.clone()));
                    let result = folders().and_then(|f| f.finish(&job));
                    self.stop(result.err().unwrap_or(message))
                }
                Some(Err(e)) => self.stop(format!("Not installed. {e}")),
            },
        };
    }

    /// End the current operation. The new scan also cleans up its files.
    fn stop(&mut self, message: String) -> Step {
        self.status = message;
        self.backed_up = false;
        self.refresh();
        Step::Idle
    }

    /// Android's answer to an install or uninstall request.
    fn answer(&self) -> Option<Result<(), String>> {
        let status = Host::current().and_then(|host| {
            let status = host.call("status", "")?;
            if status == "confirm" {
                return host.call("confirm", "");
            }
            Ok(status)
        });
        match status {
            Ok(status) if status.is_empty() => None,
            Ok(status) if status == "done" => Some(Ok(())),
            Ok(error) | Err(error) => Some(Err(error)),
        }
    }

    /// Whether Android would refuse to replace the installed app.
    fn must_uninstall(&self, package: &str, restore: bool) -> bool {
        self.app(package).is_some_and(|app| app.mine == restore)
    }

    fn deliver(&mut self, job: Job) -> Step {
        let result = Host::current().and_then(|host| {
            host.call(
                "verify",
                &serde_json::to_string(&job).map_err(|e| e.to_string())?,
            )?;
            let remove = self.must_uninstall(&job.package, job.restore);
            if remove {
                host.call("uninstall", &job.package)?;
            }
            Ok(remove)
        });
        match result {
            Ok(true) => Step::Uninstalling(job),
            Ok(false) => self.install(job),
            Err(e) => self.stop(e),
        }
    }

    fn install(&mut self, job: Job) -> Step {
        let started = Host::current().and_then(|host| {
            let argument = serde_json::to_string(&job).map_err(|e| e.to_string())?;
            Ok(spawn(move || host.call("install", &argument).map(drop)))
        });
        match started {
            Ok(rx) => Step::Staging(job, rx),
            Err(e) => self.stop(e),
        }
    }

    /// Check everything that could fail later, then build the new APKs.
    fn start(
        &mut self,
        apks: &[PathBuf],
        work: impl FnOnce(&Host, &Folders, &AtomicU64) -> Result<Job, String> + Send + 'static,
    ) {
        self.status.clear();
        let size = total(apks);
        let ready = Host::current().and_then(|host| {
            if host.call("allowed", "")? != "1" {
                return Err("Allow installs from UniversalCheats, then try again.".into());
            }
            let space: u64 = host.call("space", "")?.parse().unwrap_or(0);
            let needed = size * 2 + SPARE;
            if space < needed {
                return Err(format!(
                    "Not enough free storage: {} MB needed, {} MB free.",
                    needed >> 20,
                    space >> 20
                ));
            }
            Ok((host, folders()?))
        });
        match ready {
            Ok((host, folders)) => {
                self.progress.store(0, Ordering::Relaxed);
                let progress = self.progress.clone();
                let rx = spawn(move || work(&host, &folders, &progress));
                self.step = Step::Building(rx, size);
            }
            Err(e) => self.status = e,
        }
    }

    fn patch(&mut self, name: &str, apks: &[PathBuf]) {
        let (name, sources) = (name.to_owned(), apks.to_vec());
        self.start(apks, move |host, folders, progress| {
            build(host, folders, &name, &sources, progress)
        });
    }

    fn restore(&mut self, package: &str, name: &str, apks: &[PathBuf]) {
        let (package, name, patched) = (package.to_owned(), name.to_owned(), apks.to_vec());
        self.start(apks, move |_, folders, progress| {
            folders.undo(&package, &name, &patched, progress)
        });
    }

    fn connect(
        &self,
        app: &App,
        engine: EngineKind,
        state: &SharedState,
        settings: &SharedSettings,
    ) -> Result<Action, String> {
        let token = folders()?.token(&app.package).ok_or(
            "The connection data of this copy is missing. Install the original game and patch it again.",
        )?;
        let mut session = bridges::native::connect(engine, &token, state.clone(), settings.clone())
            .map_err(|e| e.to_string())?;
        let launch = if self.beside {
            "launchBeside"
        } else {
            "launch"
        };
        if dispatch(launch, &app.package, "") < 0 {
            let _ = session.disconnect();
            return Err("Android could not start the game.".into());
        }
        let game = Game {
            // Pinned values are saved under this name.
            root: PathBuf::from(format!("app:{}", app.package)),
            executable: None,
            engine,
            has_anticheat: false,
            scripts: match engine {
                EngineKind::Cocos => Scripts::Memory,
                _ => Scripts::Unavailable,
            },
        };
        let handoff = format!(
            "Starting {}. Return to UniversalCheats to change values.",
            app.name
        );
        Ok(Action::Connect(Box::new(Connected {
            game,
            session,
            title: app.name.clone(),
            handoff,
        })))
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        state: &SharedState,
        settings: &SharedSettings,
    ) -> Option<Action> {
        self.poll(ui.ctx());
        if !self.idle() {
            self.working(ui);
            return None;
        }
        let mut action = None;
        if self.browser.is_some() {
            self.browse(ui);
        } else if self.selected.is_some() {
            if ui.button("← All apps").clicked() {
                self.selected = None;
                self.launch = false;
                self.backed_up = false;
                self.status.clear();
                return Some(Action::Clear);
            }
            action = self.details(ui, state, settings);
        } else {
            self.waiting(ui);
            self.list(ui);
        }
        if !self.status.is_empty() {
            banner(ui, &self.status);
        }
        action
    }

    fn working(&mut self, ui: &mut Ui) {
        let (text, part) = match &self.step {
            Step::Building(_, total) => (
                "Preparing the new APK…",
                Some(self.progress.load(Ordering::Relaxed) as f32 / (*total).max(1) as f32),
            ),
            Step::Staging(..) => ("Copying the APK to Android…", None),
            Step::Uninstalling(_) => ("Confirm in Android to uninstall the current version.", None),
            Step::Installing(_) => ("Confirm in Android to install the new version.", None),
            Step::Idle | Step::Opening(_) => ("Reading the APK…", None),
        };
        ui.horizontal_wrapped(|ui| {
            ui.spinner();
            ui.label(text);
        });
        if let Some(part) = part {
            ui.add(egui::ProgressBar::new(part.min(1.)).show_percentage());
        }
        // Closing Android's dialog does not always send an answer.
        if matches!(self.step, Step::Uninstalling(_) | Step::Installing(_))
            && ui.button("Cancel").clicked()
        {
            let _ = Host::current().and_then(|host| host.call("cancel", ""));
            self.step = self.stop("Cancelled.".into());
        }
    }

    /// Games that were uninstalled, but whose new version is not installed yet.
    fn waiting(&mut self, ui: &mut Ui) {
        for job in self.pending.clone() {
            banner(
                ui,
                &format!(
                    "{} is not installed. Its {} is ready.",
                    job.name,
                    if job.restore {
                        "original"
                    } else {
                        "patched copy"
                    }
                ),
            );
            ui.horizontal_wrapped(|ui| {
                if ui.add(primary("Install")).clicked() {
                    self.status.clear();
                    let allowed = Host::current().and_then(|host| host.call("allowed", ""));
                    if allowed.as_deref() == Ok("1") {
                        self.pending.retain(|j| *j != job);
                        self.step = self.deliver(job.clone());
                    } else {
                        self.status = "Allow installs from UniversalCheats, then try again.".into();
                    }
                }
                if !job.restore && ui.button("Restore Original").clicked() {
                    self.restore(&job.package, &job.name, &job.files);
                }
                let sure = self.deleting.as_ref() == Some(&job.package);
                let text = if sure {
                    "Delete it for good?"
                } else {
                    "Delete"
                };
                if ui.button(text).clicked() {
                    if sure {
                        if let Ok(folders) = folders() {
                            folders.discard(&job.package);
                        }
                        self.pending.retain(|j| *j != job);
                        self.deleting = None;
                    } else {
                        self.deleting = Some(job.package.clone());
                    }
                }
            });
            ui.separator();
        }
    }

    fn list(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.strong("Installed Games / Apps");
            if self.scan.is_some() {
                ui.spinner();
                ui.weak(format!("{} of {}", self.kinds.len(), self.apps.len()));
            } else if ui.button("Refresh").clicked() {
                self.status.clear();
                self.kinds.clear();
                self.refresh();
            }
        });
        ui.add(
            widgets::field(&mut self.query)
                .hint_text("Search by name or package")
                .desired_width(f32::INFINITY),
        );
        let mut supported = !self.all;
        ui.checkbox(&mut supported, "Show only supported game engines");
        self.all = !supported;
        let needle = self.query.trim().to_lowercase();
        let found: Vec<_> = self
            .apps
            .iter()
            .filter(|app| {
                needle.is_empty()
                    || app.name.to_lowercase().contains(&needle)
                    || app.package.to_lowercase().contains(&needle)
            })
            .collect();
        let mut tapped = None;
        let mut shown = 0;
        for app in found {
            let kind = self.kinds.get(&app.package);
            if supported && !matches!(kind, Some(Ok((Kind::Supported(_), _)))) {
                continue;
            }
            shown += 1;
            if row(ui, app, kind).clicked() {
                tapped = Some(app.package.clone());
            }
        }
        if shown == 0 && self.scan.is_none() {
            ui.weak(if supported {
                "No supported games found. RPG Maker MV/MZ, Ren'Py, Unity, Unreal, Godot 3/4 and Cocos2d-x games can be patched."
            } else {
                "No apps found."
            });
        }
        if let Some(package) = tapped {
            dispatch("notifications", "", "");
            self.selected = Some(Selected::App(package));
            self.launch = false;
            self.backed_up = false;
            self.status.clear();
        }
        ui.separator();
        if ui.button("Select .apk File…").clicked() {
            self.status.clear();
            match android_ui::file_access() {
                Ok(()) => self.open(Path::new(android_ui::ROOT)),
                Err(e) => self.status = e,
            }
        }
    }

    fn open(&mut self, dir: &Path) {
        let apk = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("apk"));
        match android_ui::list(dir, apk) {
            Ok(paths) => self.browser = Some((dir.into(), paths)),
            Err(e) => self.status = e.to_string(),
        }
    }

    fn browse(&mut self, ui: &mut Ui) {
        let Some((dir, paths)) = &self.browser else {
            return;
        };
        let (dir, mut next) = (dir.clone(), None);
        ui.horizontal_wrapped(|ui| {
            if ui.button("Close").clicked() {
                next = Some(None);
            }
            if dir != Path::new(android_ui::ROOT) && ui.button("Up").clicked() {
                next = Some(dir.parent().map(Path::to_owned));
            }
        });
        metadata(ui, "Folder", dir.display());
        if let Some(path) = android_ui::entries(ui, "apks", paths, 420.) {
            next = Some(Some(path));
        }
        match next {
            None => (),
            Some(None) => self.browser = None,
            Some(Some(path)) if path.is_dir() => self.open(&path),
            Some(Some(path)) => {
                self.browser = None;
                self.step = Step::Opening(spawn(move || {
                    let manifest = inspector::read(
                        &mut inspector::open(&path)?,
                        "AndroidManifest.xml",
                        16 << 20,
                    )?;
                    let (package, _) = axml::package(&manifest)?;
                    let kind = inspect(std::slice::from_ref(&path));
                    Ok(Selected::File {
                        path,
                        package,
                        kind,
                    })
                }));
            }
        }
    }

    fn details(
        &mut self,
        ui: &mut Ui,
        state: &SharedState,
        settings: &SharedSettings,
    ) -> Option<Action> {
        let (app, kind) = match self.selected.as_ref()? {
            Selected::App(package) => {
                let Some(app) = self.app(package).cloned() else {
                    ui.spinner();
                    return None;
                };
                (app, self.kinds.get(package).cloned())
            }
            Selected::File {
                path,
                package,
                kind,
            } => {
                let app = App {
                    package: package.clone(),
                    name: path
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into(),
                    version: String::new(),
                    apks: vec![path.clone()],
                    mine: false,
                };
                (app, Some(kind.clone()))
            }
        };
        ui.label(RichText::new(&app.name).size(18.).strong());
        let (label, color) = badge(kind.as_ref());
        widgets::pill(ui, label, color);
        metadata(ui, "Package", &app.package);
        if !app.version.is_empty() {
            metadata(ui, "Version", &app.version);
        }
        metadata(
            ui,
            "Size",
            format!("{} MB", total(&app.apks).div_ceil(1 << 20)),
        );
        if let Some(Ok((_, Some(unreal)))) = &kind {
            metadata(ui, "Engine", unreal.label());
        }
        let engine = match kind {
            None => {
                ui.spinner();
                return None;
            }
            Some(Err(reason)) => {
                banner(ui, &reason);
                return None;
            }
            Some(Ok((Kind::Supported(engine), _))) => engine,
            Some(Ok((kind, _))) => {
                banner(
                    ui,
                    &format!(
                        "{} cannot be patched on Android. Supported: RPG Maker MV/MZ, Ren'Py, Unity, Unreal Engine 4/5, Godot 3/4 and Cocos2d-x.",
                        kind.label()
                    ),
                );
                return None;
            }
        };
        self.launch &= app.mine;
        if app.mine {
            let mut action = None;
            // Waits for the answer if the bubble is not allowed yet.
            self.launch |= ui.add(primary("Launch & Connect")).clicked();
            if self.launch && bubble::ready(ui.ctx(), settings) {
                self.launch = false;
                self.status.clear();
                match self.connect(&app, engine, state, settings) {
                    Ok(connect) => action = Some(connect),
                    Err(e) => self.status = e,
                }
            }
            ui.checkbox(&mut self.beside, "Open beside the trainer (split screen)");
            ui.weak("Most games pause in the background. They apply changes and send new values when they are visible again.");
            ui.collapsing("Restore the original game", |ui| {
                self.confirm_backup(ui, "the patched game");
                if ui
                    .add_enabled(self.backed_up, egui::Button::new("Restore Original"))
                    .clicked()
                {
                    self.restore(&app.package, &app.name, &app.apks);
                }
            });
            return action;
        }
        ui.label("Adds the UniversalCheats bridge to a copy of this game, signs the copy on this device and installs it.");
        let replace = self.must_uninstall(&app.package, false);
        if replace {
            self.confirm_backup(ui, "the original game");
        }
        ui.weak("Store updates stop until you restore the original.");
        if ui
            .add_enabled(!replace || self.backed_up, primary("Patch & Install"))
            .clicked()
        {
            self.patch(&app.name, &app.apks);
        }
        None
    }

    fn confirm_backup(&mut self, ui: &mut Ui, old: &str) {
        banner(
            ui,
            &format!(
                "Back up your saves first! The signatures differ, so Android has to uninstall {old}. This deletes its save data. Use the game's cloud save or export, or copy its save files."
            ),
        );
        ui.checkbox(
            &mut self.backed_up,
            "I backed up my saves or do not need them",
        );
    }
}

fn row(ui: &mut Ui, app: &App, kind: Option<&Found>) -> egui::Response {
    let mut text = egui::text::LayoutJob::default();
    let mut add = |part: &str, size: f32, bold: bool, color| {
        text.append(
            part,
            0.,
            egui::TextFormat {
                font_id: egui::FontId::new(size, crate::fonts::details(bold)),
                color,
                ..Default::default()
            },
        );
    };
    add(&app.name, 15., true, theme::BRIGHT);
    let (label, color) = badge(kind);
    add(&format!("\n{label}"), 12.5, true, color);
    if app.mine {
        add(" · Patched", 12.5, true, theme::AMBER);
    }
    add(
        &format!("\n{} · {}", app.package, app.version),
        11.5,
        false,
        theme::MUTED,
    );
    ui.add(
        egui::Button::new(text)
            .right_text("")
            .wrap()
            .min_size(egui::vec2(ui.available_width(), 0.)),
    )
}
