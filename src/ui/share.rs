//! Quick lists as files, to back them up or to give them to others.
//!
//! A file dialog could open behind the overlay, and Gaming Mode and Android
//! have none, so there is one folder for these files.
use super::{
    theme::MUTED,
    widgets::{self, chip},
};
use crate::{
    config::{export_list, import_list},
    detector::EngineKind,
    state::QuickEntry,
};
use eframe::egui::{self, RichText, Ui};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

type Imported = Result<Vec<QuickEntry>, String>;

#[derive(Default)]
pub(super) struct Share {
    /// The files to choose from, while importing.
    files: Option<Vec<PathBuf>>,
    result: Option<Imported>,
}

fn folder() -> Result<PathBuf, String> {
    #[cfg(target_os = "android")]
    {
        crate::android_ui::file_access()?;
        Ok(Path::new(crate::android_ui::ROOT).join("Download/UniversalCheats"))
    }
    #[cfg(not(target_os = "android"))]
    {
        let dir = dirs::download_dir()
            .or_else(dirs::document_dir)
            .or_else(dirs::home_dir);
        Ok(dir
            .ok_or("No folder for downloads found.")?
            .join("UniversalCheats"))
    }
}

/// Writes a new file and never replaces one.
fn write(dir: &Path, title: &str, text: &str) -> io::Result<PathBuf> {
    let name: String = title
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_".contains(c) {
                c
            } else {
                '_'
            }
        })
        .take(60)
        .collect();
    let name = match name.trim() {
        "" => "Quick list",
        name => name,
    };
    fs::create_dir_all(dir)?;
    for n in 1..1000 {
        let number = if n == 1 {
            String::new()
        } else {
            format!(" ({n})")
        };
        let path = dir.join(format!("{name}{number}.json"));
        match fs::File::create_new(&path) {
            Ok(mut file) => {
                io::Write::write_all(&mut file, text.as_bytes())?;
                return Ok(path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("Too many files with this name."))
}

fn lists(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let json = |p: &PathBuf| {
        p.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("json"))
    };
    let mut files: Vec<_> = match dir.read_dir() {
        Ok(entries) => entries.flatten().map(|e| e.path()).filter(json).collect(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    files.sort();
    Ok(files)
}

impl Share {
    pub(super) fn buttons(
        &mut self,
        ui: &mut Ui,
        engine: EngineKind,
        title: &str,
        entries: &[QuickEntry],
    ) {
        if ui
            .add_enabled(!entries.is_empty(), egui::Button::new("Export Quick List"))
            .on_hover_text("Save this list as a .json file, to keep or to share")
            .clicked()
        {
            let saved = folder().and_then(|dir| {
                let text = export_list(engine, title, entries).map_err(|e| e.to_string())?;
                write(&dir, title, &text).map_err(|e| e.to_string())
            });
            self.result = Some(Err(match saved {
                Ok(path) => format!("Exported to {}", path.display()),
                Err(e) => format!("The list was not exported: {e}"),
            }));
        }
        let mut importing = self.files.is_some();
        if widgets::switch(ui, &mut importing, "Import Quick List") {
            self.files = None;
            if importing {
                match folder().and_then(|dir| lists(&dir).map_err(|e| e.to_string())) {
                    Ok(files) => self.files = Some(files),
                    Err(e) => self.result = Some(Err(e)),
                }
            }
        }
    }

    /// Shows the files to choose from. Returns imported entries, or a message.
    pub(super) fn take(&mut self, ui: &mut Ui, engine: EngineKind) -> Option<Imported> {
        if let Some(files) = &self.files {
            let mut chosen = None;
            ui.horizontal_wrapped(|ui| {
                if let Ok(dir) = folder() {
                    let text = if files.is_empty() {
                        "No .json files yet in"
                    } else {
                        "Choose a file from"
                    };
                    ui.label(RichText::new(format!("{text} {}", dir.display())).color(MUTED));
                }
                for file in files {
                    let name = file.file_stem().unwrap_or_default().to_string_lossy();
                    if ui.add(chip(name).truncate()).clicked() {
                        chosen = Some(file.clone());
                    }
                }
                #[cfg(not(target_os = "android"))]
                if !*crate::GAMESCOPE && ui.button("Browse…").clicked() {
                    chosen = rfd::FileDialog::new()
                        .set_title("Import a Quick list")
                        .add_filter("Quick list", &["json"])
                        .pick_file();
                }
            });
            if let Some(file) = chosen {
                self.files = None;
                self.result = Some(import_list(engine, &file));
            }
        }
        self.result.take()
    }
}

#[test]
fn exports_get_a_free_name() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("UniversalCheats");
    assert!(lists(&dir).unwrap().is_empty());
    let name = |title| {
        let path = write(&dir, title, "{}").unwrap();
        path.file_name().unwrap().to_str().unwrap().to_owned()
    };
    assert_eq!(name("../My: Game/夏"), "___My_ Game_夏.json");
    assert_eq!(name(" "), "Quick list.json");
    assert_eq!(name("Quick list"), "Quick list (2).json");
    assert_eq!(lists(&dir).unwrap().len(), 3);
}
