use crate::{android_proton as proton, bridges::Session};
use eframe::egui::{self, Ui};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
        mpsc,
    },
    time::Duration,
};

const ROOT: &str = "/storage/emulated/0";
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
        match dispatch("files", "", "") {
            1 => return true,
            0 => self.status = "Grant All files access, then try again.".into(),
            _ => self.status = "Enable All files access in Android Settings.".into(),
        }
        false
    }

    pub fn available(&self) -> bool {
        self.worker.is_none() && self.step == Step::Idle
    }

    pub fn begin(&mut self) {
        if !self.files() {
            return;
        }
        let (_, pkg) = RUNTIMES[self.mapping.runtime];
        if (self.mapping.existing || !self.mapping.target.trim().is_empty())
            && dispatch("installed", pkg, "") == 1
        {
            self.step = Step::Ready;
            return;
        }
        self.step = Step::Checking;
        let selected = self.selected.clone();
        let win = self.mapping.runtime != 0;
        self.start(move || {
            let runner = if let Some(p) = selected {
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
                return Err("Enter a positive Cmod container ID".into());
            }
            let shortcut = proton::shortcut(&Path::new(ROOT).join("Download"), exe)
                .map_err(|e| e.to_string())?;
            target = format!("{target}:{}", shortcut.path().display());
            self.shortcut = Some(shortcut);
        }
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
        self.step = Step::Idle;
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
        if self.step == Step::Ready {
            if dispatch("installed", pkg, "") == 1 {
                self.step = Step::Idle;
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
            self.step = Step::Install;
        }
        if matches!(self.step, Step::Idle | Step::Checking) {
            return false;
        }
        egui::Modal::new("runner setup".into()).show(ctx, |ui| {
            ui.set_max_width(320.);
            if self.step == Step::Choose {
                ui.heading("Choose a Proton version");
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
                if self.step == Step::Staged {
                    ui.label(&self.status);
                    ui.label("Import and activate this package in the runtime if needed.");
                }
                let installed = dispatch("installed", pkg, "") == 1;
                let verb = if installed { "Open" } else { "Install" };
                if ui.button(format!("{verb} {label}")).clicked() && dispatch("open", pkg, "") < 0 {
                    self.status = "Could not open runtime or browser".into();
                }
                if installed
                    && !self.config.as_os_str().is_empty()
                    && ui.button("Continue to game").clicked()
                {
                    self.mapping.existing = true;
                    self.step = Step::Ready;
                }
            }
            if ui.button("Close").clicked() {
                self.step = Step::Idle;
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
        match dir.read_dir() {
            Ok(entries) => {
                let mut paths: Vec<_> = entries
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        p.is_dir()
                            || proton::package(p)
                            || p.extension().is_some_and(|s| s.eq_ignore_ascii_case("exe"))
                    })
                    .collect();
                paths.sort();
                self.entries = Some(paths);
                self.status.clear();
            }
            Err(e) => {
                self.entries = None;
                self.status = format!("{e}. Enable All files access in Settings.");
            }
        }
    }

    pub fn picker(&mut self, ui: &mut Ui) -> Option<PathBuf> {
        let mut game = None;
        if let Some(rx) = &self.worker {
            match rx.try_recv() {
                Ok((choices, result)) => {
                    self.worker = None;
                    self.choices = choices;
                    let checking = self.step == Step::Checking;
                    self.step = Step::Idle;
                    self.status = match result {
                        Ok(Some(p)) => {
                            let name = p.file_name().unwrap().to_string_lossy().into_owned();
                            self.selected = Some(p);
                            if checking {
                                self.step = Step::Ready;
                                "Runner verified".into()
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
        ui.label("Game folder, .exe or Proton archive");
        if ui
            .add(egui::TextEdit::singleline(&mut self.path).desired_width(f32::INFINITY))
            .changed()
        {
            self.entries = None;
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("Browse").clicked() && self.files() {
                self.browse(ROOT.into());
            }
            if self.entries.is_some() && ui.button("Up").clicked() {
                self.browse(PathBuf::from(&self.path).parent().unwrap().to_owned());
            }
            if ui
                .add_enabled(self.worker.is_none(), egui::Button::new("Select Game"))
                .clicked()
                && self.files()
            {
                game = Some(self.path.clone().into());
                self.entries = None;
            }
        });
        if let Some(entries) = &self.entries {
            let mut next = None;
            egui::ScrollArea::vertical()
                .id_salt("browser")
                .max_height(160.)
                .show(ui, |ui| {
                    for path in entries {
                        if ui
                            .button(path.file_name().unwrap().to_string_lossy())
                            .clicked()
                        {
                            next = Some(path.clone());
                        }
                    }
                });
            if let Some(path) = next {
                if path.is_dir() {
                    self.browse(path);
                } else {
                    self.path = path.display().to_string();
                    self.entries = None;
                }
            }
        }
        if self.worker.is_some() {
            let n = self.progress.load(Ordering::Relaxed);
            ui.label(match n {
                0 => "Checking runners…",
                1..=75 => "Downloading…",
                76..=81 => "Verifying SHA-256…",
                82..=94 => "Extracting…",
                _ => "Staging in Download…",
            });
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
                    self.step = Step::Choose;
                }
                let (label, pkg) = RUNTIMES[self.mapping.runtime];
                if ui.button(format!("Install / Open {label}")).clicked()
                    && dispatch("open", pkg, "") < 0
                {
                    self.status = "Could not open runtime or browser".into();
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
        game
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
        egui::Area::new("touch toggle".into())
            .order(egui::Order::Foreground)
            .default_pos(ctx.screen_rect().right_bottom() - egui::vec2(96., 68.))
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
