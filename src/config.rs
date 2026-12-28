//! User settings shared by the UI, the overlay input loop and the bridges.
use crate::{
    detector::{EngineKind, Game},
    groups::{self, Group},
    state::QuickEntry,
};
#[cfg(not(target_os = "android"))]
use eframe::egui::{Event, Key};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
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
    /// Keep the pinned values above the game while the trainer is hidden.
    #[cfg(not(target_os = "android"))]
    pub watch: bool,
    /// Ren'Py games show what the choices of an open menu do.
    pub choices: bool,
    /// Show the bubble above a running game, if Android allows it.
    #[cfg(target_os = "android")]
    pub bubble: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            toggle_key: ToggleKey::default(),
            toggle_pad: PadCombo::default(),
            speed_key: None,
            speed_pad: PadCombo::Disabled,
            fast_percent: 300,
            #[cfg(not(target_os = "android"))]
            watch: false,
            choices: true,
            #[cfg(target_os = "android")]
            bubble: true,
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
    /// Any other key, also one with Ctrl, Alt or Shift.
    #[cfg(not(target_os = "android"))]
    Custom(KeyCombo),
}

impl ToggleKey {
    /// Those to pick from the list.
    #[cfg(not(target_os = "android"))]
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

    /// The names of the key for the system, as in `KeyboardEvent.code`.
    fn names(self) -> Vec<String> {
        match self {
            Self::Grave => vec!["Backquote".into()],
            #[cfg(not(target_os = "android"))]
            Self::Custom(combo) => KeyCombo::names(combo.key),
            key => vec![format!("{key:?}")],
        }
    }

    /// What the script in an RPG Maker MV/MZ game listens for. Older NW.js
    /// runtimes lack `KeyboardEvent.code`, so it compares the legacy numbers.
    pub fn message(self) -> String {
        let codes: Vec<_> = self.names().iter().map(|name| numbers(name).0).collect();
        #[cfg(not(target_os = "android"))]
        let (ctrl, alt, shift) = match self {
            Self::Custom(combo) => (combo.ctrl, combo.alt, combo.shift),
            _ => Default::default(),
        };
        #[cfg(target_os = "android")]
        let (ctrl, alt, shift) = (false, false, false);
        serde_json::json!({
            "type": "hotkey", "codes": codes, "ctrl": ctrl, "alt": alt, "shift": shift,
        })
        .to_string()
    }
}

/// The legacy DOM keyCode of a key, and its X11 name.
fn numbers(name: &str) -> (u32, u32) {
    let sign = |code, sign: char| (code, u32::from(sign));
    match name {
        "Pause" => (19, 0xff13),
        "PageUp" => (33, 0xff55),
        "PageDown" => (34, 0xff56),
        "End" => (35, 0xff57),
        "Home" => (36, 0xff50),
        "ArrowLeft" => (37, 0xff51),
        "ArrowUp" => (38, 0xff52),
        "ArrowRight" => (39, 0xff53),
        "ArrowDown" => (40, 0xff54),
        "Insert" => (45, 0xff63),
        "Delete" => (46, 0xffff),
        "NumpadAdd" => (107, 0xffab),
        "NumpadSubtract" => (109, 0xffad),
        "NumpadDecimal" => (110, 0xffae),
        "NumpadDivide" => (111, 0xffaf),
        "Semicolon" => sign(186, ';'),
        "Equal" => sign(187, '='),
        "Comma" => sign(188, ','),
        "Minus" => sign(189, '-'),
        "Period" => sign(190, '.'),
        "Slash" => sign(191, '/'),
        "Backquote" => sign(192, '`'),
        "BracketLeft" => sign(219, '['),
        "Backslash" => sign(220, '\\'),
        "BracketRight" => sign(221, ']'),
        _ => {
            if let Some(letter) = name.strip_prefix("Key").and_then(|k| k.chars().next()) {
                return (letter.into(), letter.to_ascii_lowercase().into());
            }
            let number = |kind| name.strip_prefix(kind)?.parse::<u32>().ok();
            let digit = number("Digit").map(|n| (48 + n, 0x30 + n));
            let pad = || number("Numpad").map(|n| (96 + n, 0xffb0 + n));
            let function = || number("F").map(|n| (111 + n, 0xffbd + n));
            digit.or_else(pad).or_else(function).unwrap_or_default()
        }
    }
}

#[cfg(not(target_os = "android"))]
impl From<KeyCombo> for ToggleKey {
    fn from(combo: KeyCombo) -> Self {
        let plain = !(combo.ctrl || combo.alt || combo.shift);
        let mut listed = Self::ALL.into_iter().filter(|_| plain);
        listed
            .find(|key| key.egui() == Some(combo.key))
            .unwrap_or(Self::Custom(combo))
    }
}

#[cfg(not(target_os = "android"))]
impl ToggleKey {
    pub fn label(self) -> String {
        match self {
            Self::Grave => "Grave (`/~)".into(),
            Self::Custom(combo) => combo.into(),
            key => format!("{key:?}"),
        }
    }

    /// The X11 names of the key.
    #[cfg(target_os = "linux")]
    pub fn keysyms(self) -> Vec<u32> {
        self.names().iter().map(|name| numbers(name).1).collect()
    }

    /// egui has no Pause key, so Pause can only be picked from the list.
    pub fn egui(self) -> Option<Key> {
        match self {
            Self::Pause => None,
            Self::Grave => Some(Key::Backtick),
            Self::Custom(combo) => Some(combo.key),
            key => Key::from_name(&format!("{key:?}")),
        }
    }

    /// Whether a text field needs the key more than we do. With Alt it does not,
    /// and a full screen game on Windows would not pass it on either.
    pub fn types(self) -> bool {
        matches!(self, Self::Custom(combo) if combo.types() && !combo.alt)
    }

    /// What to reserve system-wide.
    pub fn hotkeys(self) -> Vec<global_hotkey::hotkey::HotKey> {
        use global_hotkey::hotkey::HotKey;
        if let Self::Custom(combo) = self {
            return combo.hotkeys();
        }
        let codes = self.names().into_iter();
        codes
            .filter_map(|name| Some(HotKey::new(None, name.parse().ok()?)))
            .collect()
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

/// A key with those to hold, for a pinned value or the overlay. Saved as text,
/// such as `Ctrl+F6`.
#[cfg(not(target_os = "android"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct KeyCombo {
    ctrl: bool,
    alt: bool,
    shift: bool,
    key: Key,
}

#[cfg(not(target_os = "android"))]
impl KeyCombo {
    /// The names of the key for the system. Those of the number pad count as
    /// the same key, as egui does not tell them apart.
    fn names(key: Key) -> Vec<String> {
        let name = key.name();
        let names: &[&str] = match key {
            Key::Minus => &["Minus", "NumpadSubtract"],
            Key::Slash => &["Slash", "NumpadDivide"],
            Key::Period => &["Period", "NumpadDecimal"],
            Key::Plus => &["NumpadAdd"],
            Key::Equals => &["Equal"],
            Key::Backtick => &["Backquote"],
            Key::OpenBracket => &["BracketLeft"],
            Key::CloseBracket => &["BracketRight"],
            Key::Comma | Key::Semicolon | Key::Backslash => &[name],
            Key::Insert | Key::Delete | Key::Home | Key::End => &[name],
            Key::PageUp | Key::PageDown => &[name],
            Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight => {
                return vec![format!("Arrow{name}")];
            }
            _ if name.len() == 1 && name.as_bytes()[0].is_ascii_digit() => {
                return vec![format!("Digit{name}"), format!("Numpad{name}")];
            }
            _ if name.len() == 1 => return vec![format!("Key{name}")],
            _ if Self::function(key) => &[name],
            _ => &[],
        };
        names.iter().map(|name| (*name).into()).collect()
    }

    /// F1 to F24.
    fn function(key: Key) -> bool {
        let number = key.name().strip_prefix('F').and_then(|n| n.parse().ok());
        number.is_some_and(|n: u32| n <= 24)
    }

    /// The key that was pressed, if it can be a shortcut.
    pub fn pressed(event: &Event) -> Option<Self> {
        let Event::Key {
            key,
            physical_key,
            pressed: true,
            repeat: false,
            modifiers,
        } = event
        else {
            return None;
        };
        let known = |key: Key| !Self::names(key).is_empty();
        let digit = |key: Key| key.name().len() == 1 && key.name().as_bytes()[0].is_ascii_digit();
        let key = match physical_key {
            // Shift and French keyboards type other characters with them, and
            // the number pad has arrows without Num Lock. X11 only needs to know
            // the place of the key, while Windows has the arrow in mind.
            Some(place) if digit(*place) && (!cfg!(windows) || !known(*key)) => *place,
            Some(Key::Equals) if *key == Key::Plus => Key::Equals,
            // This + is a key of its own, which has no name for the system.
            Some(place) if *key == Key::Plus && *place != Key::Plus => return None,
            _ => *key,
        };
        known(key).then_some(Self {
            ctrl: modifiers.ctrl,
            alt: modifiers.alt,
            shift: modifiers.shift,
            key,
        })
    }

    /// Whether a text field has its own use for it.
    pub fn types(self) -> bool {
        !Self::function(self.key) && !matches!(self.key, Key::Insert | Key::PageUp | Key::PageDown)
    }

    pub fn is(self, key: ToggleKey) -> bool {
        ToggleKey::from(self) == key
    }

    /// What to reserve system-wide.
    pub fn hotkeys(self) -> Vec<global_hotkey::hotkey::HotKey> {
        use global_hotkey::hotkey::{HotKey, Modifiers};
        let mut hold = Modifiers::empty();
        hold.set(Modifiers::CONTROL, self.ctrl);
        hold.set(Modifiers::ALT, self.alt);
        hold.set(Modifiers::SHIFT, self.shift);
        let names = Self::names(self.key);
        let codes = names.iter().filter_map(|name| name.parse().ok());
        codes.map(|code| HotKey::new(Some(hold), code)).collect()
    }
}

#[cfg(not(target_os = "android"))]
impl From<KeyCombo> for String {
    fn from(combo: KeyCombo) -> Self {
        let hold = [
            (combo.ctrl, "Ctrl+"),
            (combo.alt, "Alt+"),
            (combo.shift, "Shift+"),
        ];
        let hold = hold.iter().filter(|(on, _)| *on).map(|(_, name)| *name);
        hold.chain([combo.key.name()]).collect()
    }
}

#[cfg(not(target_os = "android"))]
impl TryFrom<String> for KeyCombo {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        let mut parts: Vec<_> = text.split('+').collect();
        let key = parts.pop().and_then(Key::from_name);
        let key = key.filter(|key| !Self::names(*key).is_empty());
        let mut hold = |name| {
            let place = parts.iter().position(|part| *part == name);
            place.map(|place| parts.remove(place)).is_some()
        };
        let (ctrl, alt, shift) = (hold("Ctrl"), hold("Alt"), hold("Shift"));
        match key {
            Some(key) if parts.is_empty() => Ok(Self {
                ctrl,
                alt,
                shift,
                key,
            }),
            _ => Err(format!("Unknown key {text}")),
        }
    }
}

/// What was pressed to trigger a shortcut of a pinned value.
#[cfg(not(target_os = "android"))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Press {
    Key(KeyCombo),
    Pad(PadCombo),
}

/// The shortcuts for one action of a pinned value. Either one triggers it.
#[cfg(not(target_os = "android"))]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Binding {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<KeyCombo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pad: Option<PadCombo>,
}

#[cfg(not(target_os = "android"))]
impl Binding {
    pub fn is_empty(&self) -> bool {
        self.key.is_none() && self.pad.is_none()
    }

    pub fn set(&mut self, press: Press) {
        match press {
            Press::Key(key) => self.key = Some(key),
            Press::Pad(pad) => self.pad = Some(pad),
        }
    }

    pub fn is(&self, press: Press) -> bool {
        match press {
            Press::Key(key) => self.key == Some(key),
            Press::Pad(pad) => self.pad == Some(pad),
        }
    }

    pub fn label(&self) -> String {
        let key = self.key.map(String::from);
        let parts = [key, self.pad.map(PadCombo::label)];
        parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
    }
}

/// Android tells no app what is pressed in a game. Shortcuts of an imported
/// list are kept as they are, for when it goes back to a computer.
#[cfg(target_os = "android")]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Binding(serde_json::Value);

#[cfg(target_os = "android")]
impl Binding {
    pub fn is_empty(&self) -> bool {
        self.0.is_null()
    }
}

/// A shortcut from another version must not make the whole list unreadable.
pub fn lenient<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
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
}

impl AppSettings {
    fn path() -> Option<PathBuf> {
        Some(folder()?.join("settings.json"))
    }

    pub fn load() -> Self {
        Self::path().map_or_else(Self::default, |p| Self::read(&p))
    }

    pub fn save(&self) -> io::Result<()> {
        self.write(&Self::path().ok_or_else(|| io::Error::other("No config directory."))?)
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
pub(crate) fn folder() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    #[cfg(target_os = "android")]
    return crate::APP_DATA.get().cloned();
    #[cfg(not(target_os = "android"))]
    Some(dirs::config_dir()?.join("UniversalCheats"))
}

/// Copies of games from a phone, and what connects them. They can be large.
#[cfg(not(target_os = "android"))]
pub fn android_folder() -> Option<PathBuf> {
    let folder = folder().and_then(|_| dirs::data_local_dir());
    Some(folder?.join("UniversalCheats").join("android"))
}

fn write_json(path: &Path, value: &impl Serialize) -> io::Result<()> {
    let dir = path.parent().unwrap();
    fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    io::Write::write_all(&mut file, &serde_json::to_vec_pretty(value)?)?;
    file.persist(path)?;
    Ok(())
}

/// Saves shortly after the last change, as the game may take us down.
#[derive(Default)]
pub struct Unsaved(Option<Instant>);

impl Unsaved {
    const DELAY: Duration = Duration::from_millis(500);

    pub fn mark(&mut self) {
        self.0 = Some(Instant::now());
    }

    /// Whether there was a change. It counts as saved from here on.
    pub fn take(&mut self) -> bool {
        self.0.take().is_some()
    }

    /// Whether to save now. Asks for another frame if it is too early.
    pub fn due(&self, ctx: &eframe::egui::Context) -> bool {
        let Some(since) = self.0 else { return false };
        if since.elapsed() < Self::DELAY {
            ctx.request_repaint_after(Self::DELAY);
            return false;
        }
        true
    }
}

/// A game on the home screen, with the choices made for it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Recent {
    /// What was selected: an executable, a folder or `app:<package>`.
    pub path: PathBuf,
    pub engine: EngineKind,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steam_id: Option<u32>,
    /// The address for the Epic Games Launcher, if it starts the game.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epic: Option<String>,
    /// Set again when the game connects.
    #[serde(default = "normal")]
    pub speed: f32,
    #[cfg(target_os = "linux")]
    #[serde(default)]
    pub runner: crate::bridges::Runner,
    /// Launch options for Linux.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub options: String,
}

fn normal() -> f32 {
    1.
}

/// The games launched last, newest first, saved as `recent_games.json`.
#[derive(Default)]
pub struct RecentGames {
    pub games: Vec<Recent>,
    path: Option<PathBuf>,
    unsaved: Unsaved,
}

impl RecentGames {
    pub const LIMIT: usize = 8;

    pub fn load() -> Self {
        Self::open(folder().map(|dir| dir.join("recent_games.json")))
    }

    fn open(path: Option<PathBuf>) -> Self {
        let mut games: Vec<Recent> = match path.as_ref().map(fs::read) {
            Some(Ok(bytes)) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                eprintln!("Recent games not loaded: {e}");
                Vec::new()
            }),
            _ => Vec::new(),
        };
        games.retain(|game| (0.25..=10.).contains(&game.speed));
        games.truncate(Self::LIMIT);
        Self {
            games,
            path,
            unsaved: Unsaved::default(),
        }
    }

    /// Moves a launched game to the front. Its title and speed are kept.
    pub fn launched(&mut self, mut game: Recent) {
        if let Some(old) = self.games.iter().position(|g| g.path == game.path) {
            let old = self.games.remove(old);
            (game.title, game.speed) = (old.title, old.speed);
        }
        self.games.insert(0, game);
        self.games.truncate(Self::LIMIT);
        self.unsaved.mark();
    }

    /// For a change to `games`.
    pub fn changed(&mut self) {
        self.unsaved.mark();
    }

    pub fn set_speed(&mut self, path: &Path, speed: f32) {
        if let Some(game) = self.games.iter_mut().find(|g| g.path == path) {
            game.speed = speed;
            self.unsaved.mark();
        }
    }

    pub fn save_when_due(&mut self, ctx: &eframe::egui::Context) {
        if self.unsaved.due(ctx) {
            self.save();
        }
    }

    pub fn save(&mut self) {
        if self.unsaved.take()
            && let Some(path) = &self.path
            && let Err(e) = write_json(path, &self.games)
        {
            eprintln!("Recent games not saved: {e}");
        }
    }
}

impl Drop for RecentGames {
    fn drop(&mut self) {
        self.save();
    }
}

/// The pinned values of one game, saved as `quick_lists/<hash>.json`. The hash
/// covers `engine` and `game`, which are in the file for the user to read.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct QuickList {
    engine: String,
    game: String,
    pub entries: Vec<QuickEntry>,
    #[serde(
        default,
        deserialize_with = "groups::readable",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub groups: Vec<Group>,
    #[serde(skip)]
    path: Option<PathBuf>,
}

impl QuickList {
    /// Also returns why saved entries could not be read.
    pub fn open(game: &Game) -> (Self, Option<String>) {
        Self::open_in(folder(), game.engine.label(), &identify(game))
    }

    pub fn open_in(folder: Option<PathBuf>, engine: &str, game: &str) -> (Self, Option<String>) {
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
            entry.step_amount.take_if(|step| !is_step(step));
            entry.set_value.take_if(|value| !is_set_value(value));
        }
        list.mend();
        list.engine = engine.into();
        list.game = game.into();
        list.path = path;
        (list, problem)
    }

    pub fn save(&self) -> io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if self.is_empty() {
            return match fs::remove_file(path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        let mut list = self.clone();
        list.entries.iter_mut().for_each(QuickEntry::unbind);
        write_json(path, &list)
    }
}

/// A list for another player or computer. It names the game but not its folder,
/// which can hold the name of the user.
#[derive(Serialize, Deserialize)]
struct Shared {
    format: String,
    version: u32,
    engine: String,
    title: String,
    entries: Vec<QuickEntry>,
    /// Versions before 0.4.16 leave these out and read the entries.
    #[serde(
        default,
        deserialize_with = "groups::readable",
        skip_serializing_if = "Vec::is_empty"
    )]
    groups: Vec<Group>,
}

const FORMAT: &str = "UniversalCheats Quick List";
/// Far more than anyone pins by hand.
const ENTRIES: usize = 1000;

/// The list as a file to share. Addresses are left out, as in saved lists.
pub fn export_list(
    engine: EngineKind,
    title: &str,
    list: &QuickList,
) -> serde_json::Result<String> {
    let QuickList {
        mut entries,
        groups,
        ..
    } = list.clone();
    entries.iter_mut().for_each(QuickEntry::unbind);
    serde_json::to_string_pretty(&Shared {
        format: FORMAT.into(),
        version: 1,
        engine: engine.family().into(),
        title: title.into(),
        entries,
        groups,
    })
}

/// Reads a shared list. The file can come from anyone, so everything the user
/// interface could not have created itself is refused.
pub fn import_list(engine: EngineKind, path: &Path) -> Result<QuickList, String> {
    use io::Read;
    let mut text = String::new();
    fs::File::open(path)
        .and_then(|file| file.take((1 << 20) + 1).read_to_string(&mut text))
        .map_err(|e| format!("Cannot read the file: {e}"))?;
    if text.len() > 1 << 20 {
        return Err("This file is too large for a Quick list.".into());
    }
    parse_list(engine, &text)
}

fn parse_list(engine: EngineKind, text: &str) -> Result<QuickList, String> {
    let mut list = serde_json::from_str::<Shared>(text)
        .ok()
        .filter(|list| list.format == FORMAT)
        .ok_or("This is not a Quick list of UniversalCheats.")?;
    if list.version != 1 {
        return Err("This list needs a newer version of UniversalCheats.".into());
    }
    if list.engine != engine.family() {
        return Err(format!(
            "This list is for a {} game, but this game uses {}.",
            list.engine.chars().take(40).collect::<String>(),
            engine.family()
        ));
    }
    let name = |text: &str| -> String {
        let text = text.chars().filter(|c| !c.is_control());
        text.take(groups::NAME).collect()
    };
    list.entries.truncate(ENTRIES);
    list.groups.truncate(ENTRIES);
    for group in &mut list.groups {
        group.name = name(&group.name);
    }
    for entry in &mut list.entries {
        entry.unbind();
        entry.label = name(&entry.label);
        entry.lock.take_if(|lock| lock.key() != entry.key);
        entry.step_amount.take_if(|step| !is_step(step));
        entry.set_value.take_if(|value| !is_set_value(value));
    }
    let mut read = QuickList {
        entries: list.entries,
        groups: list.groups,
        ..Default::default()
    };
    read.mend();
    Ok(read)
}

/// The direction comes from the shortcut, so an amount has no sign.
fn is_step(step: &serde_json::Number) -> bool {
    step.as_f64().is_some_and(|step| step > 0.)
}

/// The longest text to set, which is the most the Ren'Py bridge accepts.
pub const SET_VALUE: usize = 256;

fn is_set_value(value: &str) -> bool {
    (1..=SET_VALUE).contains(&value.chars().count())
}

/// Reads an amount for the shortcuts that count up and down.
pub fn parse_step(text: &str) -> Option<serde_json::Number> {
    let text = text.trim();
    let step = match text.parse::<i64>() {
        Ok(whole) => whole.into(),
        // 2.0 is a whole number, too.
        Err(_) => match text.parse::<f64>().ok()? {
            number if number.fract() == 0. && number.abs() < 9e15 => (number as i64).into(),
            number => serde_json::Number::from_f64(number)?,
        },
    };
    is_step(&step).then_some(step)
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
    let custom = ["7", "G", "Ctrl+Shift+F6"].map(|text| {
        let combo = KeyCombo::try_from(text.to_owned()).unwrap();
        ToggleKey::Custom(combo)
    });
    for toggle_key in ToggleKey::ALL.into_iter().chain(custom) {
        for toggle_pad in PadCombo::ALL {
            let settings = AppSettings {
                toggle_key,
                toggle_pad,
                speed_key: Some(ToggleKey::F6),
                speed_pad: PadCombo::Sticks,
                fast_percent: 155,
                watch: true,
                choices: false,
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
fn groups_are_saved_with_the_list() {
    use crate::{bridges::Edit, state::LockKey};
    let temp = tempfile::tempdir().unwrap();
    let open = || QuickList::open_in(Some(temp.path().into()), "Engine", "/games/a").0;
    let mut list = open();
    let mut gold = QuickEntry::new(LockKey::Gold);
    gold.lock = Some(Edit::Gold { value: 999 });
    gold.step_amount = Some(250.into());
    gold.lock_binding = serde_json::from_str(r#"{"key":"Ctrl+1"}"#).unwrap();
    let mut typed = QuickEntry::new(LockKey::Unity("path".into(), "Player/Stats.hp".into()));
    typed.kind = "Int".into();
    list.entries = vec![gold, typed, QuickEntry::new(LockKey::Variable(42))];
    list.save().unwrap();

    // A list from before there were groups. Saving it again adds nothing.
    let file = list.path.clone().unwrap();
    let old = fs::read_to_string(&file).unwrap();
    assert!(!old.contains("group"), "{old}");
    let mut list = open();
    assert_eq!((list.entries.len(), list.groups.len()), (3, 0));
    list.save().unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), old);

    let entries = list.entries.clone();
    let [stats, skills, empty] = ["Stats", "Stats", "Empty"].map(|name| list.add_group(name));
    let entry = groups::Node::Entry;
    list.put(groups::Node::Group(skills), Some(stats), None);
    list.put(entry(0), Some(skills), None);
    list.group_mut(stats).unwrap().collapsed = true;
    list.group_mut(empty).unwrap().collapsed = true;
    list.save().unwrap();
    let again = open();
    assert_eq!(
        (&again.entries, &again.groups),
        (&list.entries, &list.groups)
    );
    assert!(again.group(stats).unwrap().collapsed && !again.group(skills).unwrap().collapsed);
    // Only the place has changed.
    let mut same = again.entries.clone();
    same.iter_mut().for_each(|entry| entry.group = None);
    let place = |entry: &QuickEntry| entries.iter().position(|e| e.key == entry.key);
    same.sort_by_key(place);
    assert_eq!(same, entries);

    // Groups that cannot be read cost no value.
    let mut text: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    for broken in ["7", "null", r#"[{"id":"x"}]"#, r#"{"id":1}"#] {
        text["groups"] = serde_json::from_str(broken).unwrap();
        fs::write(&file, text.to_string()).unwrap();
        let read = open();
        assert_eq!((read.entries.len(), read.groups.len()), (3, 0), "{broken}");
        assert!(read.entries.iter().all(|entry| entry.group.is_none()));
    }
    // A list of only headers is kept as well.
    list.entries.clear();
    list.groups.retain(|group| group.id == empty);
    list.mend();
    list.save().unwrap();
    assert_eq!(open().groups.len(), 1);
}

#[test]
fn recent_games_keep_their_choices() {
    use crate::detector::Engine;
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("recent_games.json");
    let open = || RecentGames::open(Some(file.clone()));
    let game = |n: u32| Recent {
        path: format!("/games/{n}/Game.exe").into(),
        engine: EngineKind::RpgMaker(Engine::MZ),
        title: format!("Game {n}"),
        steam_id: (n == 1).then_some(480),
        epic: (n == 2).then(|| "com.epicgames.launcher://apps/x".into()),
        speed: 1.,
        #[cfg(target_os = "linux")]
        runner: Default::default(),
        options: String::new(),
    };
    let mut recent = open();
    for n in 0..10 {
        recent.launched(game(n));
    }
    assert_eq!(recent.games.len(), RecentGames::LIMIT);
    let five = &game(5).path;
    recent.set_speed(five, 2.5);
    recent.games[4].title = "My game".into();
    // Launching it again moves it to the front.
    recent.launched(game(5));
    assert_eq!(recent.games.len(), RecentGames::LIMIT);
    recent.save();
    let again = open();
    assert_eq!(again.games, recent.games);
    let first = &again.games[0];
    assert_eq!((first.title.as_str(), first.speed), ("My game", 2.5));
    fs::write(&file, "[{}]").unwrap();
    assert!(open().games.is_empty());
}

#[test]
fn shared_lists_are_checked() {
    use crate::{bridges::Edit, detector::Engine, state::LockKey};
    let engine = EngineKind::RpgMaker(Engine::MZ);
    let mut gold = QuickEntry::new(LockKey::Gold);
    gold.label = "Money".into();
    gold.lock = Some(Edit::Gold { value: 999 });
    let list = QuickList {
        entries: vec![gold, QuickEntry::new(LockKey::Variable(42))],
        ..Default::default()
    };
    let entries = &list.entries;
    let text = export_list(engine, "My Game", &list).unwrap();
    assert!(!text.contains("group"));
    assert_eq!(parse_list(engine, &text).unwrap().entries, *entries);
    // Versions of one engine share their kinds of values.
    assert!(parse_list(EngineKind::RpgMaker(Engine::XP), &text).is_ok());
    let error = parse_list(EngineKind::RenPy, &text).unwrap_err();
    assert!(error.contains("RPG Maker") && error.contains("Ren'Py"));
    for broken in [
        "",
        "[]",
        "{}",
        &text.replace(FORMAT, "Other"),
        &text.replace("\"version\": 1", "\"version\": 2"),
    ] {
        assert!(parse_list(engine, broken).is_err(), "{broken}");
    }
    let other = text.replace("\"value\": 999", "\"value\": 999, \"x\": 1");
    assert_eq!(parse_list(engine, &other).unwrap().entries[0], entries[0]);
    // The lock belongs to another value.
    let other = text.replace("\"type\": \"gold\"", "\"type\": \"item\", \"id\": 1");
    assert_eq!(parse_list(engine, &other).unwrap().entries[0].lock, None);
    let long = text.replace("Money", &"x".repeat(500));
    assert_eq!(
        parse_list(engine, &long).unwrap().entries[0].label.len(),
        64
    );
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("list.json");
    fs::write(&file, " ".repeat(2 << 20)).unwrap();
    assert!(import_list(engine, &file).unwrap_err().contains("large"));
    assert!(import_list(engine, temp.path()).is_err());
}

#[test]
fn toggle_keys_map_to_every_input_api() {
    let combo = |key: Key| KeyCombo {
        ctrl: false,
        alt: false,
        shift: false,
        key,
    };
    for key in ToggleKey::ALL {
        assert_eq!(key.hotkeys().len(), 1, "{key:?}");
        assert!(!key.types());
        match key.egui() {
            Some(egui) => assert_eq!(ToggleKey::from(combo(egui)), key),
            None => assert_eq!(key, ToggleKey::Pause),
        }
    }
    let mut seen = std::collections::HashSet::new();
    for key in Key::ALL {
        for name in KeyCombo::names(*key) {
            let numbers = numbers(&name);
            assert!(numbers.0 > 0 && numbers.1 > 0, "{name}");
            assert!(seen.insert(numbers.0) && seen.insert(numbers.1 | 1 << 20));
        }
    }
    let message =
        |key: ToggleKey| -> serde_json::Value { serde_json::from_str(&key.message()).unwrap() };
    assert_eq!(message(ToggleKey::F1)["codes"], serde_json::json!([112]));
    assert_eq!(message(ToggleKey::F12)["codes"], serde_json::json!([123]));
    // The digits of the number pad are the same key.
    let seven = ToggleKey::from(combo(Key::Num7));
    assert_eq!((seven.label().as_str(), seven.hotkeys().len()), ("7", 2));
    assert_eq!(message(seven)["codes"], serde_json::json!([55, 103]));
    assert!(seven.types());
    let held = KeyCombo {
        ctrl: true,
        ..combo(Key::Home)
    };
    assert_eq!(ToggleKey::from(held).label(), "Ctrl+Home");
    assert!(ToggleKey::from(held).types());
    let alt = |combo: KeyCombo| ToggleKey::from(KeyCombo { alt: true, ..combo });
    assert!(!alt(held).types() && !alt(combo(Key::G)).types());
    assert_eq!(message(held.into())["ctrl"], true);
    assert!(!held.is(ToggleKey::Home) && combo(Key::Home).is(ToggleKey::Home));
    #[cfg(target_os = "linux")]
    {
        assert_eq!(ToggleKey::F12.keysyms(), [0xffc9]);
        assert_eq!(seven.keysyms(), [0x37, 0xffb7]);
    }
}

#[cfg(all(test, not(target_os = "android")))]
fn typed(key: Key, place: Option<Key>, modifiers: eframe::egui::Modifiers) -> Option<String> {
    let event = Event::Key {
        key,
        physical_key: place,
        pressed: true,
        repeat: false,
        modifiers,
    };
    KeyCombo::pressed(&event).map(String::from)
}

#[cfg(not(target_os = "android"))]
#[test]
fn keys_of_values_are_saved_as_text() {
    use eframe::egui::Modifiers as Hold;
    let mut usable = 0;
    for key in Key::ALL {
        let names = KeyCombo::names(*key);
        let Some(text) = typed(*key, None, Hold::CTRL | Hold::SHIFT) else {
            assert!(names.is_empty(), "{key:?}");
            continue;
        };
        usable += 1;
        assert_eq!(text, format!("Ctrl+Shift+{}", key.name()));
        let combo = KeyCombo::try_from(text).unwrap();
        // The system knows every name.
        assert_eq!(combo.hotkeys().len(), names.len(), "{key:?}");
        let json = serde_json::to_string(&combo).unwrap();
        assert_eq!(serde_json::from_str::<KeyCombo>(&json).unwrap(), combo);
    }
    assert!(usable > 75, "{usable}");
    // These are needed to use the window, or do not exist for the system.
    for key in [Key::Enter, Key::Tab, Key::Escape, Key::Space, Key::F30] {
        assert_eq!(typed(key, None, Hold::NONE), None, "{key:?}");
    }
    for broken in ["", "Ctrl", "Ctrl+", "Meta+A", "Ctrl+Ctrl+A", "Enter", "+"] {
        assert!(KeyCombo::try_from(broken.to_owned()).is_err(), "{broken}");
    }
    // The place on the keyboard counts for numbers and the plus.
    let shift = Hold::SHIFT;
    let press = |key, place| typed(key, Some(place), shift).unwrap();
    assert_eq!(press(Key::Exclamationmark, Key::Num1), "Shift+1");
    assert_eq!(press(Key::Plus, Key::Equals), "Shift+Equals");
    assert_eq!(typed(Key::Plus, Some(Key::CloseBracket), shift), None);
    let plain = |key, place| typed(key, Some(place), Hold::NONE).unwrap();
    assert_eq!(plain(Key::Plus, Key::Plus), "Plus");
    assert_eq!(plain(Key::A, Key::Q), "A");
    let field = |key| KeyCombo::try_from(String::from(key)).unwrap().types();
    assert!(field("A") && field("Ctrl+V") && !field("F6") && !field("PageUp"));
}

#[test]
fn steps_are_positive_numbers() {
    for (text, step) in [
        ("100", Some("100")),
        (" 2.0 ", Some("2")),
        ("0.25", Some("0.25")),
        ("1e3", Some("1000")),
        ("0", None),
        ("-5", None),
        ("", None),
        ("x", None),
        ("NaN", None),
        ("inf", None),
    ] {
        let parsed = parse_step(text).map(|step| step.to_string());
        assert_eq!(parsed.as_deref(), step, "{text}");
    }
}

#[cfg(not(target_os = "android"))]
#[test]
fn shortcuts_of_values_are_saved_and_shared() {
    use crate::{
        detector::Engine,
        gamepad::Control,
        state::{LockKey, QuickAction},
    };
    use gilrs::Button;
    let mut gold = QuickEntry::new(LockKey::Gold);
    let text = serde_json::to_string(&gold).unwrap();
    assert!(!text.contains("binding") && !text.contains("step") && !text.contains("set_"));
    let key = |text: &str| Press::Key(KeyCombo::try_from(text.to_owned()).unwrap());
    let pad = [Some(Button::Select), Some(Button::DPadUp), None];
    let pad = Press::Pad(PadCombo::Custom(pad.map(|b| b.map(Control::Button))));
    gold.binding_mut(QuickAction::Lock).set(key("F6"));
    gold.binding_mut(QuickAction::Increase).set(key("Ctrl+1"));
    gold.binding_mut(QuickAction::Increase).set(pad);
    gold.step_amount = parse_step("250");
    gold.binding_mut(QuickAction::Set).set(key("F8"));
    gold.set_value = Some("77777".into());
    assert_eq!(gold.increase_binding.label(), "Ctrl+1 · View + D-pad Up");
    let up = &gold.increase_binding;
    assert!(up.is(key("Ctrl+1")) && up.is(pad) && !up.is(key("1")));

    let temp = tempfile::tempdir().unwrap();
    let open = || QuickList::open_in(Some(temp.path().into()), "Engine", "/games/a");
    let mut list = open().0;
    // An address keeps them although it is only good for one session.
    let mut address = QuickEntry::new(LockKey::Unity("match".into(), "12f4 Int".into()));
    address.label = "HP".into();
    address.lock_binding = gold.lock_binding.clone();
    address.step_amount = parse_step("0.5");
    list.entries = vec![gold.clone(), address.clone()];
    list.save().unwrap();
    address.unbind();
    assert!(!address.lock_binding.is_empty() && address.step_amount.is_some());
    let entries = vec![gold, address];
    assert_eq!(open().0.entries, entries);
    let file = list.path.take().unwrap();
    list.entries.clone_from(&entries);
    let saved = fs::read_to_string(&file).unwrap();
    for name in [
        "lock_binding",
        "increase_binding",
        "decrease_binding",
        "step_amount",
        "set_binding",
        "set_value",
    ] {
        // The empty one is left out.
        assert_eq!(saved.contains(name), name != "decrease_binding", "{name}");
    }

    let engine = EngineKind::RpgMaker(Engine::MZ);
    let shared = export_list(engine, "My Game", &list).unwrap();
    assert_eq!(parse_list(engine, &shared).unwrap().entries, entries);
    // A key of a newer version costs neither the entry nor its other shortcuts.
    for (old, new) in [("Ctrl+1", "Hyper+1"), ("250", "-250"), ("250", "\"x\"")] {
        let read = parse_list(engine, &shared.replace(old, new))
            .unwrap()
            .entries;
        assert_eq!((read.len(), &read[1]), (2, &entries[1]));
        assert_eq!(read[0].lock_binding, entries[0].lock_binding);
        let kept = read[0].step_amount.is_some();
        assert_eq!(kept, old == "Ctrl+1");
        assert_eq!(read[0].increase_binding.is_empty(), kept);
        fs::write(&file, saved.replace(old, new)).unwrap();
        assert_eq!(open().0.entries[0].step_amount.is_some(), kept);
    }
    // Neither does a value that nothing can be set to.
    for new in ["5", "\"\"", &format!("\"{}\"", "x".repeat(SET_VALUE + 1))] {
        let read = parse_list(engine, &shared.replace("\"77777\"", new));
        let read = read.unwrap().entries;
        assert_eq!((read.len(), &read[0].set_value), (2, &None));
        assert_eq!(read[0].set_binding, entries[0].set_binding);
        fs::write(&file, saved.replace("\"77777\"", new)).unwrap();
        assert_eq!(open().0.entries[0].set_value, None);
    }
}
