use crate::{android_proton as proton, bridges::Session};
use eframe::egui::{self, Ui};
use std::{
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

const ROOT: &str = "/storage/emulated/0";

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
        "Android/media/app.gamenative",
        "Android/media/com.winlator",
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
        };
        this.start(|| Ok(None));
        this
    }
}

impl Mobile {
    fn start(&mut self, job: impl FnOnce() -> std::io::Result<Option<PathBuf>> + Send + 'static) {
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

    pub fn picker(&mut self, ui: &mut Ui, handoff: &mut String) -> Option<PathBuf> {
        let mut game = None;
        if let Some(rx) = &self.worker {
            match rx.try_recv() {
                Ok((choices, result)) => {
                    self.worker = None;
                    self.choices = choices;
                    self.status = match result {
                        Ok(Some(p)) => {
                            self.selected = Some(p);
                            "Package ready".into()
                        }
                        Ok(None) => "Scan complete".into(),
                        Err(e) => e,
                    };
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.worker = None;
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
            if ui.button("Browse").clicked() {
                self.browse(ROOT.into());
            }
            if self.entries.is_some() && ui.button("Up").clicked() {
                self.browse(PathBuf::from(&self.path).parent().unwrap().to_owned());
            }
            if ui.button("Select Game").clicked() {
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
        ui.collapsing("GameNative / Winlator runners", |ui| {
            if self.worker.is_some() {
                ui.spinner();
            } else {
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Rescan").clicked() {
                        self.start(|| Ok(None));
                    }
                    if ui.button("Import path").clicked() {
                        let source = PathBuf::from(&self.path);
                        self.start(move || proton::import(&runners(), &source, false).map(Some));
                    }
                });
                ui.collapsing("Download from GameNative", |ui| {
                    for name in proton::PACKAGES {
                        if ui.button(name).clicked() {
                            self.start(move || {
                                proton::import(&runners(), Path::new(name), true).map(Some)
                            });
                        }
                    }
                });
                ui.selectable_value(&mut self.selected, None, "Existing container");
                egui::ScrollArea::vertical()
                    .id_salt("runners")
                    .max_height(160.)
                    .show(ui, |ui| {
                        for p in &self.choices {
                            ui.selectable_value(
                                &mut self.selected,
                                Some(p.clone()),
                                p.display().to_string(),
                            );
                        }
                    });
                if let Some(p) = self.selected.clone().filter(|p| p.starts_with(runners()))
                    && ui.button("Export to Download").clicked()
                {
                    self.start(move || {
                        proton::export(&p, &Path::new(ROOT).join("Download")).map(Some)
                    });
                }
            }
        });
        ui.small(&self.status);
        *handoff = match &self.selected {
            Some(p) => {
                let app = if p.extension().is_some_and(|e| e == "xz") {
                    "Winlator"
                } else if proton::package(p) {
                    "GameNative"
                } else {
                    "your container manager"
                };
                format!(
                    "Switch to {app}, select {} and run the same game executable.",
                    p.file_name().unwrap().to_string_lossy()
                )
            }
            None => {
                "Switch to GameNative or Winlator and run the same executable in your container."
                    .into()
            }
        };
        if self
            .selected
            .as_ref()
            .is_some_and(|p| p.starts_with(runners()))
        {
            ui.label("Export to Download and import into the container manager before connecting.");
        }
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
