use crate::{android_proton as proton, bridges::Session};
use eframe::egui::{self, Ui};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

pub const ROOT: &str = "/storage/emulated/0";
const RUNTIMES: [(&str, &str); 3] = [
    ("GameNative", "app.gamenative"),
    ("Winlator", "com.winlator"),
    ("Winlator Cmod", "com.winlator.cmod"),
];

thread_local! {
    pub static ACTIVITY: std::cell::RefCell<Option<android_activity::AndroidApp>> = const { std::cell::RefCell::new(None) };
}

pub fn cache_dir() -> Option<PathBuf> {
    use jni::{
        JavaVM, jni_sig, jni_str,
        objects::{JObject, JString},
    };
    ACTIVITY.with_borrow(|app| {
        let app = app.as_ref()?;
        JavaVM::singleton()
            .and_then(|vm| {
                vm.with_local_frame(8, |env| {
                    // AndroidApp owns the Activity reference throughout this JNI frame.
                    let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
                    let result = env
                        .call_method(
                            &activity,
                            jni_str!("updateCache"),
                            jni_sig!("()Ljava/lang/String;"),
                            &[],
                        )?
                        .l()?;
                    Ok(PathBuf::from(
                        JString::cast_local(env, result)?.try_to_string(env)?,
                    ))
                })
            })
            .ok()
    })
}

/// The Activity's installed-app functions, also usable from worker threads.
#[derive(Clone)]
pub struct Host(Arc<jni::objects::Global<jni::objects::JObject<'static>>>);

impl Host {
    pub fn current() -> Result<Self, String> {
        use jni::{JavaVM, objects::JObject};
        ACTIVITY.with_borrow(|app| {
            let app = app.as_ref().ok_or("Android activity unavailable.")?;
            JavaVM::singleton()
                .and_then(|vm| {
                    vm.with_local_frame(8, |env| {
                        // AndroidApp owns the Activity reference throughout this JNI frame.
                        let activity =
                            unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
                        env.new_global_ref(activity)
                    })
                })
                .map(|activity| Self(Arc::new(activity)))
                .map_err(|e| e.to_string())
        })
    }

    pub fn call(&self, action: &str, argument: &str) -> Result<String, String> {
        use jni::{
            JavaVM, jni_sig, jni_str,
            objects::{JString, JValue},
        };
        let answer = JavaVM::singleton()
            .and_then(|vm| {
                vm.attach_current_thread(|env| {
                    let args = [env.new_string(action)?, env.new_string(argument)?];
                    let answer = env
                        .call_method(
                            &*self.0,
                            jni_str!("nativeApps"),
                            jni_sig!("(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;"),
                            &args.each_ref().map(|s| JValue::Object(s)),
                        )?
                        .l()?;
                    JString::cast_local(env, answer)?.try_to_string(env)
                })
            })
            .map_err(|e: jni::errors::Error| e.to_string())?;
        match answer.split_once(':') {
            Some(("ok", value)) => Ok(value.into()),
            Some((_, error)) => Err(error.into()),
            None => Err("Unexpected answer from Android.".into()),
        }
    }
}

/// Folders and wanted files of one folder, for the in-app browsers.
pub fn list(dir: &Path, keep: impl Fn(&Path) -> bool) -> std::io::Result<Vec<PathBuf>> {
    let mut paths: Vec<_> = dir
        .read_dir()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() || keep(p))
        .collect();
    paths.sort();
    Ok(paths)
}

/// The trainer has about half of a phone screen, next to the game.
pub fn split(ctx: &egui::Context) -> bool {
    ctx.screen_rect().size().max_elem() < 600.
}

/// Ask for All files access unless it is granted.
pub fn file_access() -> Result<(), String> {
    match dispatch("files", "", "") {
        1 => Ok(()),
        0 => Err("Grant All files access, then try again.".into()),
        _ => Err("Enable All files access in Android Settings.".into()),
    }
}

/// Returns the entry the user tapped.
pub fn entries(ui: &mut Ui, id: &str, paths: &[PathBuf], height: f32) -> Option<PathBuf> {
    let mut tapped = None;
    egui::ScrollArea::vertical()
        .id_salt(id)
        .max_height(height)
        .show(ui, |ui| {
            for path in paths {
                if ui
                    .button(path.file_name().unwrap().to_string_lossy())
                    .clicked()
                {
                    tapped = Some(path.clone());
                }
            }
        });
    tapped
}

/// Moves the page up while the keyboard would cover the field that is edited.
pub fn above_keyboard(ctx: &egui::Context) {
    let page = egui::LayerId::background();
    let mut lift = 0.;
    if ctx.output(|o| o.ime.is_some()) {
        let field = ctx.memory(|m| m.focused());
        let field = field.and_then(|id| ctx.read_response(id));
        let keyboard = dispatch("keyboardHeight", "", "").max(0) as f32 / ctx.pixels_per_point();
        if keyboard > 0.
            && let Some(field) = field.filter(|f| f.layer_id == page)
        {
            let visible = ctx.screen_rect().bottom() - keyboard;
            lift = (field.rect.bottom() + 16. - visible).max(0.);
        }
        // It slides in after the field got the focus.
        ctx.request_repaint_after(Duration::from_millis(100));
    }
    let moved = ctx.layer_transform_to_global(page).unwrap_or_default();
    if (moved.translation.y + lift).abs() > 0.5 {
        let up = egui::vec2(0., -lift);
        ctx.set_transform_layer(page, egui::emath::TSTransform::from_translation(up));
        ctx.request_repaint();
    }
}

pub fn dispatch(action: &str, pkg: &str, target: &str) -> i32 {
    use jni::{
        JavaVM, jni_sig, jni_str,
        objects::{JObject, JValue},
    };
    let result = JavaVM::singleton().and_then(|vm| {
        vm.with_local_frame(8, |env| {
            ACTIVITY.with_borrow(|app| {
                let Some(app) = app else { return Ok(-1) };
                // AndroidApp owns the Activity reference throughout this JNI frame.
                let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
                let args = [
                    env.new_string(action)?,
                    env.new_string(pkg)?,
                    env.new_string(target)?,
                ];
                env.call_method(
                    &activity,
                    jni_str!("dispatch"),
                    jni_sig!("(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)I"),
                    &args.each_ref().map(|s| JValue::Object(s)),
                )?
                .i()
            })
        })
    });
    result.unwrap_or_else(|e| {
        eprintln!("Android {action}: {e}");
        -1
    })
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Mapping {
    runtime: usize,
    target: String,
    existing: bool,
}

#[derive(PartialEq, Default)]
enum Step {
    #[default]
    Idle,
    Checking,
    DownloadingRuntime,
    Provisioning,
    Choose,
    Install,
    Staged,
    Ready,
}

fn runners() -> PathBuf {
    crate::APP_DATA.get().unwrap().join("runners")
}

fn scan() -> Vec<PathBuf> {
    let mut roots = vec![runners()];
    for sub in [
        "Download",
        "GameNative",
        "Winlator",
        "Android/data/app.gamenative/files",
        "Android/data/com.winlator/files",
        "Android/data/com.winlator.cmod/files",
        "Android/media/app.gamenative",
        "Android/media/com.winlator",
        "Android/media/com.winlator.cmod",
    ] {
        roots.push(Path::new(ROOT).join(sub));
    }
    proton::discover(roots)
}

type ResultMessage = (Vec<PathBuf>, Result<Option<PathBuf>, String>);

pub struct Mobile {
    path: String,
    scan_at: Option<Instant>,
    waiting_files: bool,
    resume_launch: bool,
    entries: Option<Vec<PathBuf>>,
    selected: Option<PathBuf>,
    choices: Vec<PathBuf>,
    worker: Option<mpsc::Receiver<ResultMessage>>,
    status: String,
    hidden: bool,
    toggle: bool,
    progress: Arc<AtomicU8>,
    step: Step,
    mapping: Mapping,
    config: PathBuf,
    shortcut: Option<tempfile::NamedTempFile>,
}

impl Default for Mobile {
    fn default() -> Self {
        let mut this = Self {
            path: ROOT.into(),
            scan_at: None,
            waiting_files: false,
            resume_launch: false,
            entries: None,
            selected: None,
            choices: vec![],
            worker: None,
            status: String::new(),
            hidden: false,
            toggle: false,
            progress: Default::default(),
            step: Step::Idle,
            mapping: Default::default(),
            config: Default::default(),
            shortcut: None,
        };
        this.start(|| Ok(None));
        this
    }
}

impl Mobile {
    pub fn select(&mut self, exe: &Path) {
        use sha2::{Digest, Sha256};
        self.step = Step::Idle;
        self.resume_launch = false;
        self.selected = None;
        dispatch("notifications", "", "");
        let key: String = Sha256::digest(exe.as_os_str().as_encoded_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        self.config = runners().join(format!("{key}.json"));
        self.mapping = std::fs::read(&self.config)
            .ok()
            .and_then(|data| serde_json::from_slice::<Mapping>(&data).ok())
            .filter(|m| m.runtime < RUNTIMES.len())
            .unwrap_or_else(|| Mapping {
                runtime: RUNTIMES
                    .iter()
                    .position(|(_, pkg)| dispatch("installed", pkg, "") == 1)
                    .unwrap_or_default(),
                ..Default::default()
            });
    }

    fn files(&mut self) -> bool {
        file_access().map_err(|e| self.status = e).is_ok()
    }

    pub fn available(&self) -> bool {
        self.worker.is_none() && self.step == Step::Idle && self.scan_at.is_none()
    }

    fn download_runtime(&mut self, resume: bool) {
        let Some(cache) = cache_dir() else {
            self.status = "Android cache directory unavailable".into();
            return;
        };
        let pkg = RUNTIMES[self.mapping.runtime].1;
        self.resume_launch = resume;
        self.step = Step::DownloadingRuntime;
        let progress = self.progress.clone();
        self.start(move || {
            crate::android_runtime::fetch(pkg, &cache, &progress)?;
            Ok(None)
        });
    }

    fn handoff_runner(&self) -> Result<(), String> {
        let name = self
            .selected
            .as_deref()
            .filter(|p| proton::package(p))
            .and_then(Path::file_name)
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if dispatch("runner", "", name) < 0 {
            return Err("Cannot share the staged Proton package. Check Download/.".into());
        }
        Ok(())
    }

    pub fn begin(&mut self) {
        if !self.files() {
            return;
        }
        self.resume_launch = true;
        let (_, pkg) = RUNTIMES[self.mapping.runtime];
        if dispatch("installed", pkg, "") != 1 {
            self.download_runtime(true);
            return;
        }
        if self.selected.is_none()
            && (self.mapping.existing || !self.mapping.target.trim().is_empty())
        {
            self.step = Step::Ready;
            return;
        }
        self.step = Step::Checking;
        let selected = self.selected.clone();
        let win = self.mapping.runtime != 0;
        self.start(move || {
            let runner = if let Some(p) = selected {
                if proton::package(&p) && p.extension().is_some_and(|ext| (ext == "xz") != win) {
                    return Err(std::io::Error::other(
                        "Choose .wcp for GameNative or .wcp.xz for Winlator.",
                    ));
                }
                proton::check(&p)?;
                Some(p)
            } else {
                scan().into_iter().find(|p| {
                    if p.is_dir() {
                        return !p.starts_with(runners())
                            && p.to_string_lossy().to_ascii_lowercase().contains(if win {
                                "winlator"
                            } else {
                                "gamenative"
                            })
                            && proton::installed(p);
                    }
                    p.starts_with(runners())
                        && p.extension().is_some_and(|e| (e == "xz") == win)
                        && proton::check(p).is_ok()
                })
            };
            if let Some(p) = &runner
                && proton::package(p)
            {
                proton::export(p, &Path::new(ROOT).join("Download"))?;
            }
            Ok(runner)
        });
    }

    pub fn disconnect(&mut self) {
        dispatch("stop", "", "");
        self.shortcut = None;
    }

    pub fn launch(&mut self, exe: &Path) -> Result<(), String> {
        let pkg = RUNTIMES[self.mapping.runtime].1;
        let mut target = self.mapping.target.trim().to_owned();
        if self.mapping.runtime == 2 && !target.is_empty() && !target.contains(':') {
            if !target.parse::<i32>().is_ok_and(|n| n > 0) {
                return Err("Enter a positive Cmod container ID.".into());
            }
            let shortcut = proton::shortcut(&Path::new(ROOT).join("Download"), exe)
                .map_err(|e| e.to_string())?;
            target = format!("{target}:{}", shortcut.path().display());
            self.shortcut = Some(shortcut);
        }
        self.handoff_runner()?;
        if dispatch("launch", pkg, &target) < 0 {
            return Err(
                "Runtime launch failed. Check the game ID or shortcut and runtime version.".into(),
            );
        }
        if let Ok(data) = serde_json::to_vec(&self.mapping) {
            let _ = std::fs::create_dir_all(runners());
            let _ = std::fs::write(&self.config, data);
        }
        Ok(())
    }

    fn provision(&mut self, source: PathBuf, download: bool) {
        if !self.files() {
            return;
        }
        self.step = Step::Provisioning;
        let progress = self.progress.clone();
        self.start(move || {
            let path = proton::import(&runners(), &source, download, &progress)?;
            proton::export(&path, &Path::new(ROOT).join("Download"))?;
            progress.store(100, Ordering::Relaxed);
            Ok(Some(path))
        })
    }

    pub fn flow(&mut self, ctx: &egui::Context, handoff: &mut String) -> bool {
        let (label, pkg) = RUNTIMES[self.mapping.runtime];
        if self.step == Step::Install && dispatch("installed", pkg, "") == 1 {
            self.step = Step::Idle;
            self.status = format!("{label} installed");
            if self.resume_launch {
                self.begin();
            }
        }
        if self.step == Step::Ready {
            if dispatch("installed", pkg, "") == 1 {
                self.step = Step::Idle;
                self.resume_launch = false;
                if !self.files() {
                    return false;
                }
                *handoff = if self.mapping.target.trim().is_empty() {
                    format!("Opening {label}. Start the selected game in your container.")
                } else {
                    format!("Launching {} in {label}…", self.mapping.target)
                };
                return true;
            }
            self.download_runtime(true);
        }
        if matches!(
            self.step,
            Step::Idle | Step::Checking | Step::DownloadingRuntime | Step::Provisioning
        ) {
            return false;
        }
        egui::Modal::new("runner setup".into()).show(ctx, |ui| {
            ui.set_max_width(320.);
            if self.step == Step::Choose {
                ui.heading("Choose a Proton version");
                if self.status != "Scan complete" && !self.status.is_empty() {
                    ui.label(&self.status);
                }
                ui.label(format!(
                    "{label} • arm64ec recommended for compatible Snapdragon / Adreno devices."
                ));
                let win = self.mapping.runtime != 0;
                for pkg in proton::PACKAGES
                    .iter()
                    .filter(|p| p.name.ends_with(".xz") == win)
                {
                    if ui.button(pkg.name).clicked() {
                        self.provision(pkg.name.into(), true);
                    }
                }
                if ui.button("Use existing container").clicked() {
                    self.mapping.existing = true;
                    self.step = if self.config.as_os_str().is_empty() {
                        Step::Idle
                    } else {
                        Step::Ready
                    };
                }
            } else {
                ui.heading(format!("Set up {label}"));
                ui.label(&self.status);
                if self.step == Step::Staged {
                    ui.label("Import and activate this package in the runtime if needed.");
                }
                let installed = dispatch("installed", pkg, "") == 1;
                if !installed && ui.button(format!("Download & Install {label}")).clicked() {
                    self.download_runtime(self.resume_launch);
                }
                if installed && ui.button(format!("Open {label}")).clicked() {
                    if let Err(e) = self.handoff_runner() {
                        self.status = e;
                    } else if dispatch("open", pkg, "") < 0 {
                        self.status = "Could not open runtime".into();
                    }
                }
                if installed
                    && !self.config.as_os_str().is_empty()
                    && ui.button("Continue to game").clicked()
                {
                    self.mapping.existing = true;
                    self.step = Step::Ready;
                }
            }
            if self.worker.is_none() && ui.button("Close").clicked() {
                self.step = Step::Idle;
                self.resume_launch = false;
            }
        });
        ctx.request_repaint_after(Duration::from_millis(300));
        false
    }

    fn start(&mut self, job: impl FnOnce() -> std::io::Result<Option<PathBuf>> + Send + 'static) {
        self.progress.store(0, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        self.worker = Some(rx);
        self.status = "Working…".into();
        std::thread::spawn(move || {
            let result = job().map_err(|e| e.to_string());
            let _ = tx.send((scan(), result));
        });
    }

    fn browse(&mut self, dir: PathBuf) {
        if !dir.starts_with(ROOT) || dir.is_symlink() {
            return;
        }
        self.path = dir.display().to_string();
        self.scan_at = None;
        self.waiting_files = false;
        let exe = |p: &Path| p.extension().is_some_and(|s| s.eq_ignore_ascii_case("exe"));
        match list(&dir, |p| proton::package(p) || exe(p)) {
            Ok(paths) => {
                self.entries = Some(paths);
                self.status.clear();
            }
            Err(e) => {
                self.entries = None;
                self.status = format!("{e}. Enable All files access in Settings.");
            }
        }
    }

    /// Take the result of a background job.
    pub fn poll(&mut self) {
        if let Some(rx) = &self.worker {
            match rx.try_recv() {
                Ok((choices, result)) => {
                    self.worker = None;
                    self.choices = choices;
                    let checking = self.step == Step::Checking;
                    let runtime = self.step == Step::DownloadingRuntime;
                    self.step = Step::Idle;
                    self.status = match result {
                        Ok(_) if runtime => {
                            let (label, pkg) = RUNTIMES[self.mapping.runtime];
                            self.step = Step::Install;
                            match dispatch("installRuntime", pkg, "") {
                                1 => format!("Confirm installation of {label} in Android."),
                                0 => "Allow installs from UniversalCheats, then return.".into(),
                                _ => "Could not install runtime. Check APK signature and device compatibility.".into(),
                            }
                        }
                        Ok(Some(p)) => {
                            let name = p.file_name().unwrap().to_string_lossy().into_owned();
                            self.selected = Some(p);
                            if checking || self.resume_launch {
                                self.step = Step::Ready;
                                self.resume_launch = false;
                                if self.selected.as_deref().is_some_and(proton::package) {
                                    format!(
                                        "Staged Download/{name}. Activate it in the runtime if needed."
                                    )
                                } else {
                                    "Runner verified".into()
                                }
                            } else {
                                self.step = Step::Staged;
                                format!("Ready in Download/{name}")
                            }
                        }
                        Ok(None) => {
                            if checking {
                                self.step = Step::Choose;
                            }
                            "Scan complete".into()
                        }
                        Err(e) => {
                            if checking {
                                self.selected = None;
                                self.step = Step::Choose;
                            } else {
                                self.resume_launch = false;
                            }
                            e
                        }
                    };
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.worker = None;
                    self.step = Step::Idle;
                    self.status = "Runner operation failed".into();
                }
                Err(_) => {}
            }
        }
    }

    pub fn picker(&mut self, ui: &mut Ui) -> (bool, Option<PathBuf>) {
        let mut game = None;
        let mut clear = false;
        ui.label("Windows game folder, .exe or Proton archive");
        let edit = ui.add_enabled(
            self.step == Step::Idle,
            crate::ui::widgets::field(&mut self.path).desired_width(f32::INFINITY),
        );
        if edit.changed() {
            clear = true;
            self.waiting_files = false;
            self.scan_at =
                (!self.path.trim().is_empty()).then(|| Instant::now() + Duration::from_millis(400));
            self.entries = None;
        }
        if edit.lost_focus() && self.scan_at.is_some() {
            self.scan_at = Some(Instant::now());
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(self.step == Step::Idle, egui::Button::new("Browse"))
                .clicked()
                && self.files()
            {
                clear = true;
                self.browse(ROOT.into());
            }
            if self.entries.is_some() && self.step == Step::Idle && ui.button("Up").clicked() {
                clear = true;
                self.browse(PathBuf::from(&self.path).parent().unwrap().to_owned());
            }
            if ui
                .add_enabled(self.step == Step::Idle, egui::Button::new("Select Game"))
                .clicked()
            {
                self.waiting_files = false;
                self.scan_at = Some(Instant::now());
            }
        });
        if self.step == Step::Idle
            && let Some(paths) = &self.entries
            && let Some(path) = entries(ui, "browser", paths, 160.)
        {
            clear = true;
            if path.is_dir() {
                self.browse(path);
            } else {
                self.path = path.display().to_string();
                self.entries = None;
                self.scan_at = Some(Instant::now());
            }
        }
        if clear {
            self.config.clear();
            self.resume_launch = false;
            self.mapping = Mapping::default();
            self.selected = None;
        }
        if let Some(at) = self.scan_at {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
            let path = PathBuf::from(self.path.trim().trim_matches('"'));
            if proton::package(&path) || path.as_os_str().is_empty() {
                self.scan_at = None;
            } else if self.step == Step::Idle && Instant::now() >= at {
                if !self.waiting_files || dispatch("hasFiles", "", "") == 1 {
                    self.waiting_files = !self.files();
                }
                if !self.waiting_files {
                    self.scan_at = None;
                    self.entries = None;
                    self.status.clear();
                    game = Some(path);
                }
            }
        }
        if self.worker.is_some() {
            let n = self.progress.load(Ordering::Relaxed);
            if self.step == Step::DownloadingRuntime {
                ui.label(format!(
                    "Downloading and verifying {} APK…",
                    RUNTIMES[self.mapping.runtime].0
                ));
            } else {
                ui.label(match n {
                    0 => "Checking runners…",
                    1..=75 => "Downloading…",
                    76..=81 => "Verifying SHA-256…",
                    82..=94 => "Extracting…",
                    _ => "Staging in Download…",
                });
            }
            ui.add(egui::ProgressBar::new(n as f32 / 100.).show_percentage());
        } else {
            ui.horizontal_wrapped(|ui| {
                for (i, (label, _)) in RUNTIMES.iter().enumerate() {
                    if ui
                        .selectable_value(&mut self.mapping.runtime, i, *label)
                        .changed()
                    {
                        self.mapping.target.clear();
                        self.mapping.existing = false;
                        self.selected = None;
                    }
                }
            });
            if self.mapping.runtime != 1 {
                ui.label(if self.mapping.runtime == 0 {
                    "GameNative app ID (optional)"
                } else {
                    "Cmod container ID (Download = D:) or ID:/path/to/game.desktop"
                });
                ui.text_edit_singleline(&mut self.mapping.target);
            }
            if self.mapping.target.trim().is_empty() {
                ui.small("Opens the runtime for manual game selection.");
            }
            let (label, pkg) = RUNTIMES[self.mapping.runtime];
            let installed = dispatch("installed", pkg, "") == 1;
            if !installed {
                ui.small("Launch & Connect downloads the selected runtime APK before setup.");
                if ui
                    .button(format!("Download & Install Runtime ({label})"))
                    .clicked()
                {
                    self.download_runtime(false);
                }
            }
            ui.collapsing("GameNative / Winlator runners", |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Rescan").clicked() {
                        self.start(|| Ok(None));
                    }
                    if ui.button("Import path").clicked() {
                        let source = PathBuf::from(&self.path);
                        self.provision(source, false);
                    }
                });
                if ui.button("Download Proton").clicked() {
                    self.resume_launch = false;
                    self.status.clear();
                    self.step = Step::Choose;
                }
                if installed
                    && ui.button(format!("Open {label}")).clicked()
                    && dispatch("open", pkg, "") < 0
                {
                    self.status = "Could not open runtime".into();
                }
                ui.checkbox(&mut self.mapping.existing, "Already configured in runtime");
                egui::ScrollArea::vertical()
                    .id_salt("runners")
                    .max_height(160.)
                    .show(ui, |ui| {
                        for p in &self.choices {
                            if ui
                                .selectable_value(
                                    &mut self.selected,
                                    Some(p.clone()),
                                    p.display().to_string(),
                                )
                                .changed()
                            {
                                self.mapping.existing = false;
                            }
                        }
                    });
                if let Some(p) = self.selected.clone().filter(|p| proton::package(p))
                    && ui.button("Export to Download").clicked()
                {
                    self.provision(p, false);
                }
            });
        }
        ui.small(&self.status);
        (clear, game)
    }

    pub fn collapsed(&mut self, ctx: &egui::Context, session: Option<&Session>) -> bool {
        if self.worker.is_some() || session.is_some() {
            ctx.request_repaint_after(Duration::from_millis(150));
        }
        let Some(session) = session else {
            self.hidden = false;
            self.toggle = false;
            return false;
        };
        if session.toggle() != self.toggle {
            self.toggle = session.toggle();
            self.hidden = !self.hidden;
        }
        // The game is visible anyway.
        if split(ctx) {
            self.hidden = false;
            return false;
        }
        egui::Area::new("touch toggle".into())
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::RIGHT_BOTTOM, [-16., -20.])
            .show(ctx, |ui| {
                if ui
                    .add_sized(
                        [80., 48.],
                        egui::Button::new(if self.hidden { "Show" } else { "Hide" }),
                    )
                    .clicked()
                {
                    self.hidden = !self.hidden;
                }
            });
        self.hidden
    }
}
