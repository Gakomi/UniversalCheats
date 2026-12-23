//! User settings shared by the UI, the overlay input loop and the bridges.
use crate::{detector::Game, state::QuickEntry};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

pub type SharedSettings = Arc<Mutex<AppSettings>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub toggle_key: ToggleKey,
    pub toggle_pad: PadCombo,
    pub speed_key: Option<ToggleKey>,
    pub speed_pad: PadCombo,
    pub fast_percent: u16,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            toggle_key: ToggleKey::default(),
            toggle_pad: PadCombo::default(),
            speed_key: None,
            speed_pad: PadCombo::Disabled,
            fast_percent: 300,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToggleKey {
    #[default]
    PageUp,
    PageDown,
    Home,
    End,
    Insert,
    Pause,
    Grave,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
}

impl ToggleKey {
    pub const ALL: [Self; 19] = [
        Self::PageUp,
        Self::PageDown,
        Self::Home,
        Self::End,
        Self::Insert,
        Self::Pause,
        Self::Grave,
        Self::F1,
        Self::F2,
        Self::F3,
        Self::F4,
        Self::F5,
        Self::F6,
        Self::F7,
        Self::F8,
        Self::F9,
        Self::F10,
        Self::F11,
        Self::F12,
    ];

    /// Legacy DOM keyCode. Older NW.js runtimes lack `KeyboardEvent.code`.
    pub fn dom_code(self) -> u32 {
        match self {
            Self::PageUp => 33,
            Self::PageDown => 34,
            Self::End => 35,
            Self::Home => 36,
            Self::Insert => 45,
            Self::Pause => 19,
            Self::Grave => 192,
            _ => {
                let f1 = Self::ALL.iter().position(|k| *k == Self::F1).unwrap();
                let index = Self::ALL.iter().position(|k| *k == self).unwrap();
                112 + (index - f1) as u32
            }
        }
    }
}

#[cfg(not(target_os = "android"))]
impl ToggleKey {
    pub fn label(self) -> String {
        match self {
            Self::Grave => "Grave (`/~)".into(),
            key => format!("{key:?}"),
        }
    }

    /// The X11 name of the key.
    #[cfg(target_os = "linux")]
    pub fn keysym(self) -> u32 {
        match self {
            Self::PageUp => 0xff55,
            Self::PageDown => 0xff56,
            Self::Home => 0xff50,
            Self::End => 0xff57,
            Self::Insert => 0xff63,
            Self::Pause => 0xff13,
            Self::Grave => 0x60,
            // F1 is 112 there and 0xffbe here. The rest follow in order.
            _ => 0xffbe + self.dom_code() - 112,
        }
    }

    /// egui has no Pause key, so Pause can only be picked from the list.
    pub fn egui(self) -> Option<eframe::egui::Key> {
        use eframe::egui::Key;
        match self {
            Self::Pause => None,
            Self::Grave => Some(Key::Backtick),
            key => Key::from_name(&format!("{key:?}")),
        }
    }

    pub fn from_egui(key: eframe::egui::Key) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.egui() == Some(key))
    }

    pub fn code(self) -> Option<global_hotkey::hotkey::Code> {
        match self {
            Self::Grave => "Backquote".parse().ok(),
            key => format!("{key:?}").parse().ok(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PadCombo {
    #[default]
    ViewAOrBumpersView,
    ViewA,
    BumpersView,
    Sticks,
    ViewStart,
    #[cfg(not(target_os = "android"))]
    Custom([Option<crate::gamepad::Control>; 3]),
    Disabled,
}

#[cfg(not(target_os = "android"))]
impl PadCombo {
    pub const ALL: [Self; 6] = [
        Self::ViewAOrBumpersView,
        Self::ViewA,
        Self::BumpersView,
        Self::Sticks,
        Self::ViewStart,
        Self::Disabled,
    ];

    pub fn label(self) -> String {
        match self {
            Self::Custom(keys) => {
                return keys
                    .into_iter()
                    .flatten()
                    .map(|k| k.label())
                    .collect::<Vec<_>>()
                    .join(" + ");
            }
            Self::ViewAOrBumpersView => "View + A or L1 + R1 + View",
            Self::ViewA => "View + A",
            Self::BumpersView => "L1 + R1 + View",
            Self::Sticks => "L3 + R3",
            Self::ViewStart => "View + Start",
            Self::Disabled => "Disabled",
        }
        .into()
    }
}

#[cfg(not(target_os = "android"))]
impl AppSettings {
    pub fn fast_speed(self) -> f32 {
        f32::from(self.fast_percent.clamp(105, 1000)) / 100.0
    }
    /// Active shortcuts for the header and tooltips.
    pub fn shortcuts(&self) -> String {
        match self.toggle_pad {
            PadCombo::Disabled => self.toggle_key.label(),
            pad => format!("{} · {}", self.toggle_key.label(), pad.label()),
        }
    }

    fn path() -> Option<PathBuf> {
        Some(folder()?.join("settings.json"))
    }

    pub fn load() -> Self {
        Self::path().map_or_else(Self::default, |p| Self::read(&p))
    }

    pub fn save(&self) -> io::Result<()> {
        self.write(&Self::path().ok_or_else(|| io::Error::other("No config directory"))?)
    }

    fn read(path: &Path) -> Self {
        let parsed = match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Self::default(),
            Err(e) => Err(e),
        };
        parsed.unwrap_or_else(|e| {
            eprintln!("Using default settings; {}: {e}", path.display());
            Self::default()
        })
    }

    fn write(&self, path: &Path) -> io::Result<()> {
        write_json(path, self)
    }
}

/// Where the trainer keeps its files. Tests must not use the user's own.
fn folder() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    #[cfg(target_os = "android")]
    return crate::APP_DATA.get().cloned();
    #[cfg(not(target_os = "android"))]
    Some(dirs::config_dir()?.join("UniversalCheats"))
}

fn write_json(path: &Path, value: &impl Serialize) -> io::Result<()> {
    let dir = path.parent().unwrap();
    fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer_pretty(&mut file, value)?;
    file.persist(path)?;
    Ok(())
}

/// The pinned values of one game, saved as `quick_lists/<hash>.json`. The hash
/// covers `engine` and `game`, which are in the file for the user to read.
#[derive(Default, Serialize, Deserialize)]
pub struct QuickList {
    engine: String,
    game: String,
    pub entries: Vec<QuickEntry>,
    #[serde(skip)]
    path: Option<PathBuf>,
}

impl QuickList {
    /// Also returns why saved entries could not be read.
    pub fn open(game: &Game) -> (Self, Option<String>) {
        Self::open_in(folder(), game.engine.label(), &identify(game))
    }

    fn open_in(folder: Option<PathBuf>, engine: &str, game: &str) -> (Self, Option<String>) {
        let hash = Sha256::digest(format!("{engine}\n{game}"));
        let name: String = hash[..16].iter().map(|b| format!("{b:02x}")).collect();
        let path = folder.map(|dir| dir.join("quick_lists").join(name + ".json"));
        let read = |path: &PathBuf| match fs::read(path) {
            Ok(bytes) => serde_json::from_slice::<Self>(&bytes).map_err(io::Error::other),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        };
        let (mut list, problem) = match path.as_ref().map_or_else(|| Ok(Self::default()), read) {
            Ok(list) => (list, None),
            Err(e) => {
                // Keep the damaged file, as the next save would replace it.
                let path = path.as_ref().unwrap();
                let kept = path.with_extension("json.damaged");
                let _ = fs::rename(path, &kept);
                let problem = format!(
                    "Could not read the saved list ({e}). See {}",
                    kept.display()
                );
                (Self::default(), Some(problem))
            }
        };
        for entry in &mut list.entries {
            entry.unbind();
            // Never hold a value under the key of another one.
            entry.lock.take_if(|lock| lock.key() != entry.key);
        }
        list.engine = engine.into();
        list.game = game.into();
        list.path = path;
        (list, problem)
    }

    pub fn save(&self) -> io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if self.entries.is_empty() {
            return match fs::remove_file(path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        let mut entries = self.entries.clone();
        entries.iter_mut().for_each(QuickEntry::unbind);
        write_json(
            path,
            &serde_json::json!({
                "engine": self.engine, "game": self.game, "entries": entries,
            }),
        )
    }
}

/// Steam games keep their list when the library moves.
fn identify(game: &Game) -> String {
    #[cfg(not(target_os = "android"))]
    if let Some((id, apps)) = crate::steam::installed(&game.root) {
        // One app can hold several games.
        let inside = game.root.strip_prefix(apps.join("common"));
        let folder: PathBuf = inside.iter().flat_map(|p| p.iter().skip(1)).collect();
        return format!("Steam app {id} {}", folder.display())
            .trim_end()
            .into();
    }
    game.root.display().to_string()
}

#[test]
fn settings_round_trip_and_fall_back() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("nested/settings.json");
    assert_eq!(AppSettings::read(&path), AppSettings::default());
    for toggle_key in ToggleKey::ALL {
        for toggle_pad in PadCombo::ALL {
            let settings = AppSettings {
                toggle_key,
                toggle_pad,
                speed_key: Some(ToggleKey::F6),
                speed_pad: PadCombo::Sticks,
                fast_percent: 155,
            };
            settings.write(&path).unwrap();
            assert_eq!(AppSettings::read(&path), settings);
        }
    }
    fs::write(&path, r#"{"toggle_key":"F8"}"#).unwrap();
    assert_eq!(AppSettings::read(&path).toggle_key, ToggleKey::F8);
    assert_eq!(AppSettings::read(&path).speed_key, None);
    assert_eq!(AppSettings::read(&path).speed_pad, PadCombo::Disabled);
    assert_eq!(AppSettings::read(&path).fast_speed(), 3.);
    fs::write(&path, r#"{"toggle_key":"Nope"}"#).unwrap();
    assert_eq!(AppSettings::read(&path), AppSettings::default());
}

#[test]
fn quick_lists_are_kept_per_game() {
    use crate::{bridges::Edit, state::LockKey};
    let temp = tempfile::tempdir().unwrap();
    let open = |engine, game| QuickList::open_in(Some(temp.path().into()), engine, game);
    let (mut list, _) = open("Engine", "/games/a");
    list.save().unwrap();
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 0);

    let mut gold = QuickEntry::new(LockKey::Gold);
    gold.label = "お金 \"x\"".into();
    gold.lock = Some(Edit::Gold { value: 999 });
    let path = LockKey::Unity("path".into(), "Player/Stats.hp".into());
    let mut address = QuickEntry::new(LockKey::Unity("match".into(), "12f4 Int".into()));
    address.kind = "Int".into();
    address.lock = Some(Edit::Gold { value: 1 });
    let hp = LockKey::Actor(3, crate::state::ActorField::Hp);
    list.entries = [
        LockKey::Variable(42),
        hp,
        LockKey::Store("money".into()),
        path,
    ]
    .map(QuickEntry::new)
    .into();
    list.entries.extend([gold, address]);
    list.save().unwrap();
    let (again, problem) = open("Engine", "/games/a");
    // The address is only good for this run of the game.
    let last = list.entries.last_mut().unwrap();
    assert!(!last.is_unbound());
    last.unbind();
    assert!(last.is_unbound() && last.lock.is_none() && last.kind == "Int");
    assert_eq!(again.entries, list.entries);
    assert_eq!(problem, None);
    assert!(open("Engine", "/games/b").0.entries.is_empty());
    assert!(open("Other", "/games/a").0.entries.is_empty());

    // A damaged file is set aside, not overwritten.
    let file = again.path.clone().unwrap();
    fs::write(&file, "{oops").unwrap();
    let (list, problem) = open("Engine", "/games/a");
    assert!(list.entries.is_empty() && problem.unwrap().contains("damaged"));
    assert_eq!(
        fs::read_to_string(file.with_extension("json.damaged")).unwrap(),
        "{oops"
    );
    // A lock that belongs to another value is not applied.
    let entry = r#"{"key":"gold","lock":{"type":"item","id":1,"value":5}}"#;
    fs::write(
        &file,
        format!(r#"{{"engine":"","game":"","entries":[{entry}]}}"#),
    )
    .unwrap();
    let (list, _) = open("Engine", "/games/a");
    assert_eq!(list.entries, [QuickEntry::new(LockKey::Gold)]);
}

#[test]
fn toggle_keys_map_to_every_input_api() {
    for key in ToggleKey::ALL {
        assert!(key.code().is_some(), "{key:?}");
        match key.egui() {
            Some(egui) => assert_eq!(ToggleKey::from_egui(egui), Some(key)),
            None => assert_eq!(key, ToggleKey::Pause),
        }
    }
    assert_eq!(ToggleKey::F1.dom_code(), 112);
    assert_eq!(ToggleKey::F12.dom_code(), 123);
    #[cfg(target_os = "linux")]
    assert_eq!(ToggleKey::F12.keysym(), 0xffc9);
}
