//! Quick lists as files, to back them up or to give them to others.
//!
//! All of them go to one folder, as there is no dialog to choose another above a
//! game. A list can be read from anywhere.
use super::{
    browse::Browser,
    widgets::{self, chip},
};
use crate::{
    config::{QuickList, export_list, import_list},
    detector::EngineKind,
};
use eframe::egui::{self, Ui};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

type Imported = Result<QuickList, String>;

#[derive(Default)]
pub(super) struct Share {
    /// Looks for the file to import.
    browser: Option<Browser>,
    /// The last export of this list, while asking whether to replace it.
    earlier: Option<PathBuf>,
    result: Option<Imported>,
    /// Tests must not use the user's own.
    #[cfg(test)]
    pub(super) folder: Option<PathBuf>,
}

/// A game's title as the name of a file.
fn file_name(title: &str) -> String {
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
    match name.trim() {
        "" => "Quick list".into(),
        name => name.into(),
    }
}

/// The file that was exported last under this title. Something else with the
/// same name, such as the list of a game with another engine, does not count.
fn earlier(dir: &Path, engine: EngineKind, title: &str) -> Option<PathBuf> {
    let name = file_name(title);
    let mut files = lists(dir).ok()?;
    files.retain(|file| {
        let stem = file.file_stem().and_then(|stem| stem.to_str());
        let rest = stem.and_then(|stem| stem.strip_prefix(&name));
        let number = |rest: &str| {
            let number = rest.strip_prefix(" (")?.strip_suffix(')')?;
            number.parse::<u32>().ok()
        };
        rest.is_some_and(|rest| rest.is_empty() || number(rest).is_some())
    });
    files.sort_by_key(|file| file.metadata().and_then(|data| data.modified()).ok());
    let mut newest = files.into_iter().rev();
    newest.find(|file| import_list(engine, file).is_ok())
}

/// Puts a list in the place of an earlier one, which stays if this fails.
fn replace(path: &Path, text: &str) -> io::Result<PathBuf> {
    let part = path.with_extension("json.part");
    let done = fs::write(&part, text).and_then(|()| fs::rename(&part, path));
    if done.is_err() {
        let _ = fs::remove_file(&part);
    }
    done.map(|()| path.into())
}

/// Writes a new file and never replaces one.
fn write(dir: &Path, title: &str, text: &str) -> io::Result<PathBuf> {
    let name = file_name(title);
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
    fn folder(&self) -> Result<PathBuf, String> {
        #[cfg(test)]
        return self.folder.clone().ok_or("No folder for this test.".into());
        #[cfg(all(not(test), target_os = "android"))]
        {
            crate::android_ui::file_access()?;
            Ok(Path::new(crate::android_ui::ROOT).join("Download/UniversalCheats"))
        }
        #[cfg(not(any(test, target_os = "android")))]
        {
            let dir = dirs::download_dir()
                .or_else(dirs::document_dir)
                .or_else(dirs::home_dir);
            Ok(dir
                .ok_or("No folder for downloads found.")?
                .join("UniversalCheats"))
        }
    }

    /// Saves the list in the place of `over`, or as a new file.
    fn export(&mut self, engine: EngineKind, title: &str, list: &QuickList, over: Option<&Path>) {
        let saved = self.folder().and_then(|dir| {
            let text = export_list(engine, title, list).map_err(|e| e.to_string())?;
            match over {
                Some(file) => replace(file, &text),
                None => write(&dir, title, &text),
            }
            .map_err(|e| e.to_string())
        });
        self.result = Some(Err(match saved {
            Ok(path) if over.is_some() => format!("Exported over {}", path.display()),
            Ok(path) => format!("Exported to {}", path.display()),
            Err(e) => format!("The list was not exported: {e}"),
        }));
    }

    pub(super) fn buttons(
        &mut self,
        ui: &mut Ui,
        engine: EngineKind,
        title: &str,
        list: &QuickList,
    ) {
        if ui
            .add_enabled(!list.is_empty(), egui::Button::new("Export Quick List"))
            .on_hover_text("Save this list as a .json file, to keep or to share")
            .clicked()
        {
            self.browser = None;
            let dir = self.folder().ok();
            self.earlier = dir.and_then(|dir| earlier(&dir, engine, title));
            if self.earlier.is_some() {
                // The note of the last time would look like an answer.
                self.result = Some(Err(String::new()));
            } else {
                self.export(engine, title, list, None);
            }
        }
        let mut importing = self.browser.is_some();
        if widgets::switch(ui, &mut importing, "Import Quick List") {
            self.browser = None;
            self.earlier = None;
            if importing {
                match self.folder() {
                    Ok(dir) => self.browser = Some(Browser::open(&dir, "json")),
                    Err(e) => self.result = Some(Err(e)),
                }
            }
        }
    }

    /// Asks about an earlier export, or for the file to import. Returns an
    /// imported list, or a message.
    pub(super) fn take(
        &mut self,
        ui: &mut Ui,
        engine: EngineKind,
        title: &str,
        list: &QuickList,
    ) -> Option<Imported> {
        // An empty list would only erase the file.
        if let Some(file) = self.earlier.take().filter(|_| !list.is_empty()) {
            ui.horizontal_wrapped(|ui| {
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                ui.strong(format!("{name} already exists."))
                    .on_hover_text(file.display().to_string());
                let over = ui
                    .add(widgets::danger("Overwrite"))
                    .on_hover_text("Replace that file with the list as it is now");
                let new = ui
                    .add(chip("New File"))
                    .on_hover_text("Keep that file and save this list beside it");
                if over.clicked() {
                    self.export(engine, title, list, Some(&file));
                } else if new.clicked() {
                    self.export(engine, title, list, None);
                } else if !ui.add(chip("Cancel")).clicked() {
                    self.earlier = Some(file);
                }
            });
        }
        if let Some(file) = self.browser.as_mut().and_then(|browser| browser.show(ui)) {
            let list = import_list(engine, &file);
            if list.is_ok() {
                self.browser = None;
            }
            self.result = Some(list);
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

#[test]
fn only_an_earlier_export_can_be_replaced() {
    use crate::{
        detector::Engine,
        state::{LockKey, QuickEntry},
    };
    use std::time::{Duration, SystemTime};
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let mv = EngineKind::RpgMaker(Engine::MV);
    let mut list = QuickList::default();
    list.entries.push(QuickEntry::new(LockKey::Gold));
    let text = export_list(mv, "Game", &list).unwrap();
    let last = || {
        let file = earlier(dir, mv, "Game")?;
        Some(file.file_name()?.to_str()?.to_owned())
    };
    assert_eq!(earlier(&dir.join("none"), mv, "Game"), None);
    // Of `age` minutes ago.
    let put = |name: &str, text: &str, age: u64| {
        fs::write(dir.join(name), text).unwrap();
        let file = fs::File::options().write(true).open(dir.join(name));
        let time = SystemTime::now() - Duration::from_secs(age * 60);
        file.unwrap().set_modified(time).unwrap();
    };
    // Another game, another engine, and no list at all.
    put("Game 2.json", &text, 1);
    put("Game (old).json", &text, 1);
    put("Game.txt", &text, 1);
    let other = export_list(EngineKind::RenPy, "Game", &list).unwrap();
    put("Game.json", &other, 1);
    put("Game (2).json", "{}", 1);
    assert_eq!(last(), None);
    put("Game (3).json", &text, 9);
    assert_eq!(last().unwrap(), "Game (3).json");
    put("Game (4).json", &text, 20);
    assert_eq!(last().unwrap(), "Game (3).json");
    put("Game (4).json", &text, 5);
    assert_eq!(last().unwrap(), "Game (4).json");

    let before = lists(dir).unwrap();
    replace(&dir.join("Game (4).json"), "new").unwrap();
    assert_eq!(
        fs::read_to_string(dir.join("Game (4).json")).unwrap(),
        "new"
    );
    // What cannot be replaced stays, and nothing is left behind.
    fs::create_dir(dir.join("folder.json")).unwrap();
    fs::write(dir.join("folder.json/x"), "x").unwrap();
    assert!(replace(&dir.join("folder.json"), "new").is_err());
    assert!(dir.join("folder.json/x").exists() && !dir.join("folder.json.part").exists());
    assert_eq!(lists(dir).unwrap().len(), before.len() + 1);
}
