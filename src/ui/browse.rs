//! Looks for a file inside of our own window. A dialog of the system opens below
//! the overlay, where nothing reaches it, and Gaming Mode and Android have none.
use super::{
    theme,
    widgets::{self, chip},
};
use eframe::egui::{self, RichText, Ui};
use std::{
    io,
    path::{Path, PathBuf},
};

/// The height of a row.
const ROW: f32 = 28.;

struct Entry {
    path: PathBuf,
    name: String,
    folder: bool,
}

pub(super) struct Browser {
    /// What the files end with, without the dot.
    kind: &'static str,
    at: PathBuf,
    /// Folders first.
    entries: Vec<Entry>,
    /// Folders to go to with one click.
    places: Vec<(String, PathBuf)>,
    problem: Option<String>,
}

/// The folders and the files of this kind, without hidden ones.
fn read(dir: &Path, kind: &str) -> io::Result<Vec<Entry>> {
    let entries = dir.read_dir()?.flatten().filter_map(|entry| {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        // Follows links.
        let folder = path.is_dir();
        let wanted = path
            .extension()
            .is_some_and(|end| end.eq_ignore_ascii_case(kind));
        (!name.starts_with('.') && (folder || wanted)).then_some(Entry { path, name, folder })
    });
    let mut entries: Vec<_> = entries.collect();
    entries.sort_by_cached_key(|entry| (!entry.folder, entry.name.to_lowercase()));
    Ok(entries)
}

fn places() -> Vec<(String, PathBuf)> {
    #[cfg(target_os = "android")]
    let places = {
        let root = Path::new(crate::android_ui::ROOT);
        vec![
            ("Download".into(), root.join("Download")),
            ("Storage".into(), root.into()),
        ]
    };
    #[cfg(not(target_os = "android"))]
    let places = {
        let own = [
            ("Downloads", dirs::download_dir()),
            ("Home", dirs::home_dir()),
        ];
        let own = own.into_iter();
        let places = own.filter_map(|(name, dir)| Some((name.to_owned(), dir?)));
        places.chain(drives()).collect()
    };
    places
}

/// The way up ends at the root of a drive.
#[cfg(target_os = "windows")]
fn drives() -> impl Iterator<Item = (String, PathBuf)> {
    let there = unsafe { windows_sys::Win32::Storage::FileSystem::GetLogicalDrives() };
    let there = (0..26u8).filter(move |drive| there & (1 << drive) != 0);
    there.map(|drive| {
        let name = format!("{}:", char::from(b'A' + drive));
        let root = format!("{name}\\").into();
        (name, root)
    })
}

#[cfg(not(any(target_os = "windows", target_os = "android")))]
fn drives() -> impl Iterator<Item = (String, PathBuf)> {
    // Other disks are in folders.
    std::iter::empty()
}

impl Browser {
    /// Starts in `dir`, or in the next folder above that exists.
    pub(super) fn open(dir: &Path, kind: &'static str) -> Self {
        let mut browser = Self {
            kind,
            at: dir.into(),
            entries: Vec::new(),
            places: places(),
            problem: None,
        };
        let there = dir.ancestors().find(|dir| dir.is_dir());
        browser.go(there.unwrap_or(dir).into());
        browser
    }

    /// Stays where it is if the folder cannot be read.
    fn go(&mut self, dir: PathBuf) {
        match read(&dir, self.kind) {
            Ok(entries) => (self.at, self.entries, self.problem) = (dir, entries, None),
            Err(e) => self.problem = Some(format!("Cannot open {}: {e}", dir.display())),
        }
    }

    /// Returns the chosen file.
    pub(super) fn show(&mut self, ui: &mut Ui) -> Option<PathBuf> {
        let (mut next, mut chosen) = (None, None);
        egui::Frame::new()
            .fill(ui.visuals().faint_bg_color)
            .corner_radius(theme::RADIUS)
            .inner_margin(8)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    let above = self.at.parent();
                    if ui.add_enabled(above.is_some(), chip("⬆ Up")).clicked() {
                        next = above.map(Into::into);
                    }
                    for (name, dir) in &self.places {
                        let here = *dir == self.at;
                        if ui.add(chip(name).selected(here)).clicked() {
                            next = Some(dir.clone());
                        }
                    }
                    ui.label(RichText::new(self.at.display().to_string()).color(theme::MUTED));
                });
                if let Some(problem) = &self.problem {
                    widgets::banner(ui, problem);
                }
                if !self.entries.iter().any(|entry| !entry.folder) {
                    ui.weak(format!("No .{} files in this folder.", self.kind));
                }
                let rows = self.entries.len();
                egui::ScrollArea::vertical()
                    // Every folder starts at its top.
                    .id_salt(&self.at)
                    .max_height((ui.available_height() / 2.).clamp(5. * ROW, 9. * ROW))
                    .auto_shrink([false, true])
                    .show_rows(ui, ROW, rows, |ui, shown| {
                        for entry in &self.entries[shown] {
                            let (icon, color) = if entry.folder {
                                ("🗀", theme::MUTED)
                            } else {
                                ("🗋", theme::CYAN)
                            };
                            let name = RichText::new(format!("{icon}  {}", entry.name));
                            let size = egui::vec2(ui.available_width(), ROW);
                            let layout = egui::Layout::left_to_right(egui::Align::Center);
                            let row = ui.allocate_ui_with_layout(size, layout, |ui| {
                                let button = egui::Button::new(name.color(color)).frame(false);
                                ui.add(button.truncate())
                            });
                            if row.inner.clicked() && entry.folder {
                                next = Some(entry.path.clone());
                            } else if row.inner.clicked() {
                                chosen = Some(entry.path.clone());
                            }
                        }
                    });
            });
        if let Some(dir) = next {
            self.go(dir);
        }
        chosen
    }
}

#[test]
fn folders_come_first_and_other_files_are_left_out() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    for folder in ["zoo", "Attic", ".hidden", "saves.json"] {
        std::fs::create_dir(dir.join(folder)).unwrap();
    }
    for file in ["b.json", "A.JSON", "notes.txt", ".c.json", "json"] {
        std::fs::write(dir.join(file), "").unwrap();
    }
    let names = |browser: &Browser| -> Vec<_> {
        let entries = browser.entries.iter();
        entries.map(|e| (e.name.clone(), e.folder)).collect()
    };
    let mut browser = Browser::open(&dir.join("not/there"), "json");
    assert_eq!(browser.at, dir);
    let expected = [
        ("Attic", true),
        ("saves.json", true),
        ("zoo", true),
        ("A.JSON", false),
        ("b.json", false),
    ];
    let expected = expected.map(|(name, folder)| (name.to_owned(), folder));
    assert_eq!(names(&browser), expected);
    // A folder that is gone changes nothing but the message.
    browser.go(dir.join("gone"));
    assert!(browser.at == dir && browser.problem.as_ref().unwrap().contains("gone"));
    assert_eq!(names(&browser), expected);
    browser.go(dir.join("zoo"));
    assert!(browser.at == dir.join("zoo") && browser.problem.is_none());
    assert!(browser.entries.is_empty());
}
