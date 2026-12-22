//! User settings shared by the UI, the overlay input loop and the bridges.
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
#[cfg(not(target_os = "android"))]
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub type SharedSettings = Arc<Mutex<AppSettings>>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub toggle_key: ToggleKey,
    pub toggle_pad: PadCombo,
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
    /// Active shortcuts for the header and tooltips.
    pub fn shortcuts(&self) -> String {
        match self.toggle_pad {
            PadCombo::Disabled => self.toggle_key.label(),
            pad => format!("{} · {}", self.toggle_key.label(), pad.label()),
        }
    }

    fn path() -> Option<PathBuf> {
        Some(dirs::config_dir()?.join("UniversalCheats/settings.json"))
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
        let dir = path.parent().unwrap();
        fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(&mut file, self)?;
        file.persist(path)?;
        Ok(())
    }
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
            };
            settings.write(&path).unwrap();
            assert_eq!(AppSettings::read(&path), settings);
        }
    }
    fs::write(&path, r#"{"toggle_key":"F8"}"#).unwrap();
    assert_eq!(AppSettings::read(&path).toggle_key, ToggleKey::F8);
    fs::write(&path, r#"{"toggle_key":"Nope"}"#).unwrap();
    assert_eq!(AppSettings::read(&path), AppSettings::default());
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
