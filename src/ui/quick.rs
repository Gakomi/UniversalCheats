//! The ★ Quick tab. It holds the pinned values of every engine and keeps them
//! for the next session.
use super::{highlight, lock_button, stat_labels, submit};
use crate::{
    bridges::{Edit, Session},
    config::QuickList,
    detector::{EngineKind, Game},
    state::{
        ActorField, GameState, LockKey, Locks, MATCH, PATH, QuickEntry, SharedState, UnityRow,
        UnityState,
    },
    translator::Translator,
};
use eframe::egui::{self, Color32, RichText, Ui};
use serde_json::Value;
use std::{
    collections::{HashMap, VecDeque},
    time::{Duration, Instant},
};

const STAR: Color32 = Color32::from_rgb(255, 205, 96);
/// Commands sent per frame. The session and the bridges queue a limited number.
const BATCH: usize = 16;
const SAVE_DELAY: Duration = Duration::from_millis(500);
const PREFS: &str = "PlayerPrefs/";

pub(super) const MEMORY_KINDS: [(&str, &str, &str); 7] = [
    ("Int", "i32", "Whole number. Used by WOLF RPG variables."),
    ("Long", "i64", "Large whole number"),
    ("Float", "f32", "Decimal number"),
    ("Double", "f64", "Precise decimal number"),
    ("Tagged", "i32 · 2n+1", "Whole number stored as 2n+1"),
    ("Short", "i16", "Signed 16-bit integer"),
    ("Byte", "u8 / byte", "Unsigned byte, 0 to 255"),
];

pub(super) fn command(action: &str, id: &str, kind: &str, value: String) -> Edit {
    Edit::Unity {
        action: action.into(),
        id: id.into(),
        kind: kind.into(),
        value,
    }
}

pub(super) fn valid(kind: &str, value: &str) -> bool {
    match kind {
        "All" => MEMORY_KINDS[..4].iter().any(|(k, _, _)| valid(k, value)),
        "Int" => value.parse::<i32>().is_ok(),
        // Stored as 2n + 1 in 32 bits.
        "Tagged" => value
            .parse::<i32>()
            .is_ok_and(|n| n.checked_mul(2).is_some()),
        "Long" => value.parse::<i64>().is_ok(),
        "Short" => value.parse::<i16>().is_ok(),
        "SByte" => value.parse::<i8>().is_ok(),
        "UInt" => value.parse::<u32>().is_ok(),
        "UShort" => value.parse::<u16>().is_ok(),
        "Byte" => value.parse::<u8>().is_ok(),
        "Double" => value.parse::<f64>().is_ok_and(f64::is_finite),
        "Float" => value.parse::<f32>().is_ok_and(f32::is_finite),
        "Bool" => value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("false"),
        "String" => true,
        _ => false,
    }
}

/// Whether a value can be held without damaging it.
pub(super) fn lockable(now: &Edit) -> bool {
    match now {
        Edit::Variable { value, .. } => super::lockable_variable(value),
        Edit::Unity { kind, value, .. } => valid(kind, value),
        _ => true,
    }
}

pub(super) fn flag(now: &Edit) -> Option<bool> {
    match now {
        Edit::Switch { value, .. } => Some(*value),
        Edit::Store { value, .. } | Edit::Variable { value, .. } => value.as_bool(),
        Edit::Unity { kind, value, .. } => {
            (kind == "Bool").then(|| value.eq_ignore_ascii_case("true"))
        }
        _ => None,
    }
}

pub(super) fn text(now: &Edit) -> String {
    match now {
        Edit::Gold { value } | Edit::Actor { value, .. } => value.to_string(),
        Edit::Stat { value, .. } => value.to_string(),
        Edit::Item { value, .. } => value.to_string(),
        Edit::Switch { value, .. } => value.to_string(),
        Edit::Store { value, .. } | Edit::Variable { value, .. } => match value.as_str() {
            Some(text) => text.into(),
            None => value.to_string(),
        },
        Edit::Unity { value, .. } => value.clone(),
    }
}

fn is_number(now: &Edit) -> bool {
    match now {
        Edit::Store { value, .. } | Edit::Variable { value, .. } => value.is_number(),
        Edit::Unity { kind, .. } => !matches!(kind.as_str(), "Bool" | "String"),
        _ => flag(now).is_none(),
    }
}

/// `now` set to the number in `text` plus `step`, or to `text` itself. The value
/// keeps its type. `None` if it cannot hold that.
fn with(now: &Edit, text: &str, step: i64) -> Option<Edit> {
    /// The range in which JavaScript numbers are exact.
    const LARGEST: i64 = 9_007_199_254_740_991;
    let trimmed = text.trim();
    let whole = || trimmed.parse::<i64>().ok()?.checked_add(step);
    let count = || whole().filter(|n| (0..=LARGEST).contains(n));
    let decimal = || {
        let number = trimmed.parse::<f64>().ok()? + step as f64;
        number.is_finite().then_some(number)
    };
    let mut edit = now.clone();
    match &mut edit {
        Edit::Gold { value } | Edit::Actor { value, .. } => *value = count()?.try_into().ok()?,
        Edit::Stat { value, .. } => *value = count()?,
        Edit::Item { value, .. } => *value = count()?.try_into().ok()?,
        Edit::Switch { value, .. } => *value = trimmed.parse().ok()?,
        Edit::Store { value, .. } if value.is_f64() => *value = decimal()?.into(),
        Edit::Store { value, .. } if value.is_number() => *value = whole()?.into(),
        Edit::Variable { value, .. } if value.is_number() => {
            *value = whole()
                .map(Value::from)
                .or_else(|| decimal().map(Value::from))?;
        }
        Edit::Store { value, .. } | Edit::Variable { value, .. } => match value {
            Value::Bool(on) => *on = trimmed.parse().ok()?,
            Value::String(old) => text.clone_into(old),
            _ => return None,
        },
        Edit::Unity { kind, value, .. } => {
            *value = match kind.as_str() {
                "String" => text.into(),
                "Float" | "Double" if step != 0 => decimal()?.to_string(),
                "Float" | "Double" | "Bool" => trimmed.into(),
                _ => whole()?.to_string(),
            };
            if !valid(kind, value) {
                return None;
            }
        }
    }
    Some(edit)
}

/// The input field of any value. Keeps what was typed until it is applied.
#[derive(Default)]
pub(super) struct Editor(HashMap<LockKey, String>);

impl Editor {
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    /// Returns the edit to send.
    pub(super) fn show(&mut self, ui: &mut Ui, now: &Edit) -> Option<Edit> {
        if let Some(mut on) = flag(now) {
            let changed = ui.checkbox(&mut on, "").changed();
            return changed.then(|| with(now, &on.to_string(), 0)).flatten();
        }
        if with(now, &text(now), 0).is_none() && !is_number(now) {
            // Lists and objects are edited as JSON in the Variables tab.
            ui.add(egui::Label::new(RichText::new(text(now)).monospace()).truncate());
            return None;
        }
        let key = now.key();
        let mut draft = self.0.get(&key).cloned().unwrap_or_else(|| text(now));
        let mut field = egui::TextEdit::singleline(&mut draft).desired_width(124.);
        if matches!(now, Edit::Store { .. }) {
            // The most the Ren'Py bridge accepts.
            field = field.char_limit(256);
        }
        let field = ui.add(field);
        if field.changed() {
            self.0.insert(key.clone(), draft.clone());
        }
        let mut next = None;
        if is_number(now) {
            for (label, step) in [("−", -1), ("+", 1)] {
                if ui.button(label).clicked() {
                    next = with(now, &draft, step);
                }
            }
        }
        let parsed = with(now, &draft, 0);
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if ui
            .add_enabled(parsed.is_some(), egui::Button::new("Set"))
            .clicked()
            || enter
        {
            next = parsed;
        }
        let discard = self.0.contains_key(&key)
            && ui
                .small_button("↺")
                .on_hover_text("Discard the new value")
                .clicked();
        if discard || next.is_some() {
            self.0.remove(&key);
        }
        next
    }
}

/// The tab of one page. All engines share the Quick tab, which comes first.
pub(super) fn tab<T: PartialEq>(
    ui: &mut Ui,
    quick: &mut Quick,
    current: &mut T,
    page: T,
    title: &str,
) {
    let selected = !quick.open && *current == page;
    if ui.selectable_label(selected, title).clicked() {
        *current = page;
        quick.open = false;
    }
}

fn star(ui: &mut Ui, mut pinned: bool) -> bool {
    let (glyph, hint) = if pinned {
        ("★", "Remove from the Quick tab")
    } else {
        ("☆", "Pin to the Quick tab")
    };
    ui.toggle_value(&mut pinned, RichText::new(glyph).color(STAR))
        .on_hover_text(hint)
        .changed()
}

/// The name under which a bridge finds a value again after a restart.
fn path_of(engine: EngineKind, row: &UnityRow) -> String {
    match engine {
        _ if row.group == "pref" => format!("{PREFS}{}", row.name),
        // Object names have a new number in every session.
        EngineKind::Unreal => format!("{}.{}", row.class_name, row.name),
        // Godot 4 marks generated node names with an @.
        EngineKind::Godot { .. } if row.owner.contains('@') => {
            format!("{}.{}", row.class_name, row.name)
        }
        EngineKind::Godot { .. } => format!("{}.{}", row.owner, row.name),
        _ => format!("{}/{}.{}", row.owner, row.class_name, row.name),
    }
}

/// What can be added by hand, with a hint for the text field.
fn forms(engine: EngineKind) -> &'static [(&'static str, &'static str)] {
    match engine {
        EngineKind::RpgMaker(_) => &[
            ("Variable ID", "42"),
            ("Switch ID", "42"),
            ("Item ID", "42"),
            ("Gold", ""),
        ],
        EngineKind::RenPy => &[("Variable name", "money")],
        EngineKind::Unity(_) => &[
            ("Field", "PlayerStats.hp or Player/PlayerStats.hp"),
            ("PlayerPrefs key", "coins"),
        ],
        EngineKind::Unreal => &[("Property", "BP_Hero_C.Health or BP_Game_C.Items[0].Count")],
        EngineKind::Godot { .. } => &[("Value", "Global.gold or Player.stats[\"vit\"]")],
        // Same order as MEMORY_KINDS. All is a search, never a saved type.
        EngineKind::WolfRpg | EngineKind::GenericMemory => &[
            ("i32", ""),
            ("i64", ""),
            ("f32", ""),
            ("f64", ""),
            ("i32 · 2n+1", ""),
            ("i16", ""),
            ("u8 / byte", ""),
        ],
    }
}

fn typed_key(engine: EngineKind, form: usize, text: &str) -> Result<LockKey, &'static str> {
    let text = text.trim();
    Ok(match engine {
        EngineKind::RpgMaker(_) if form == 3 => LockKey::Gold,
        EngineKind::RpgMaker(_) => {
            let id = text.trim_start_matches('#').parse::<u32>();
            let id = id
                .ok()
                .filter(|id| *id > 0)
                .ok_or("Enter an ID, such as 42.")?;
            match form {
                0 => LockKey::Variable(id),
                1 => LockKey::Switch(id),
                _ => LockKey::Item(id),
            }
        }
        EngineKind::RenPy => {
            let name = text.strip_prefix("store.").unwrap_or(text);
            let plain = !name.is_empty() && name.chars().all(|c| c == '_' || c.is_alphanumeric());
            if !plain || name.starts_with(|c: char| c.is_numeric()) {
                return Err("Enter the name of a variable, such as money.");
            }
            LockKey::Store(name.into())
        }
        EngineKind::WolfRpg | EngineKind::GenericMemory => {
            LockKey::Unity(MATCH.into(), String::new())
        }
        EngineKind::Unity(_) if form == 1 => {
            if text.is_empty() {
                return Err("Enter the key of a saved preference.");
            }
            LockKey::Unity(PATH.into(), format!("{PREFS}{text}"))
        }
        _ => {
            let (left, right) = if matches!(engine, EngineKind::Unity(_)) {
                text.rsplit_once('.')
            } else {
                text.split_once('.')
            }
            .unwrap_or_default();
            if left.is_empty() || right.is_empty() || left.ends_with('/') {
                return Err("Enter a name with a dot, as in the example.");
            }
            LockKey::Unity(PATH.into(), text.into())
        }
    })
}

#[derive(Default)]
struct Form {
    kind: usize,
    text: String,
    label: String,
}

#[derive(Default)]
pub(super) struct Quick {
    pub open: bool,
    pub editor: Editor,
    engine: Option<EngineKind>,
    list: QuickList,
    unsaved: Option<Instant>,
    /// This connection knows the pinned values.
    following: bool,
    outbox: VecDeque<Edit>,
    /// Objects picked from a list in this session, by path.
    picked: HashMap<String, i64>,
    form: Form,
    note: String,
}

impl Drop for Quick {
    fn drop(&mut self) {
        self.save();
    }
}

impl Quick {
    pub(super) fn new(game: &Game) -> Self {
        let (list, problem) = QuickList::open(game);
        let mut quick = Self::default();
        // Saved values are what the user came for.
        quick.open = !list.entries.is_empty();
        quick.list = list;
        quick.engine = Some(game.engine);
        quick.note = problem.unwrap_or_default();
        quick
    }

    pub(super) fn tab(&mut self, ui: &mut Ui) {
        let title = match self.list.entries.len() {
            0 => "★ Quick".into(),
            n => format!("★ Quick ({n})"),
        };
        let title = RichText::new(title).color(STAR).strong();
        if ui
            .selectable_label(self.open, title)
            .on_hover_text("Your pinned values, saved for this game")
            .clicked()
        {
            self.open = true;
        }
    }

    fn changed(&mut self) {
        self.unsaved = Some(Instant::now());
    }

    fn save(&mut self) {
        if self.unsaved.take().is_some()
            && let Err(e) = self.list.save()
        {
            self.note = format!("The list was not saved: {e}");
            eprintln!("{}", self.note);
        }
    }

    /// Saves shortly after the last change, as the game may take us down.
    pub(super) fn save_when_due(&mut self, ctx: &egui::Context) {
        let Some(since) = self.unsaved else { return };
        if since.elapsed() >= SAVE_DELAY {
            self.save();
        } else {
            ctx.request_repaint_after(SAVE_DELAY);
        }
    }

    /// Holds the saved locks in a session that has just started.
    pub(super) fn restore_locks(&self, state: &SharedState) {
        let mut state = state.lock().unwrap();
        for lock in self.list.entries.iter().filter_map(|e| e.lock.as_ref()) {
            state.locks.insert(lock.key(), lock.clone());
        }
    }

    /// Notes which pinned values are locked in this session.
    pub(super) fn remember_locks(&mut self, state: &SharedState) {
        let locks = &state.lock().unwrap().locks;
        let mut changed = false;
        for entry in &mut self.list.entries {
            let lock = locks.get(&entry.key);
            if !entry.is_address() && entry.lock.as_ref() != lock {
                entry.lock = lock.cloned();
                changed = true;
            }
        }
        if changed {
            self.changed();
        }
    }

    /// Keeps the list and the running game up to date with each other.
    pub(super) fn sync(&mut self, session: Option<&Session>, state: &SharedState) {
        let Some(session) = session else { return };
        self.remember_locks(state);
        if !session.live() {
            if self.following && self.engine == Some(EngineKind::GenericMemory) {
                self.end_session();
            }
            self.following = false;
            self.outbox.clear();
            return;
        }
        if !self.following {
            self.following = true;
            for entry in &self.list.entries {
                if let LockKey::Unity(action, path) = &entry.key
                    && action == PATH
                {
                    self.outbox
                        .push_back(command("track", path, "", String::new()));
                }
            }
        }
        for _ in 0..BATCH {
            let Some(edit) = self.outbox.front() else {
                break;
            };
            if session.send(edit.clone()).is_err() {
                break;
            }
            self.outbox.pop_front();
        }
    }

    /// Forgets everything that belongs to the running game.
    pub(super) fn end_session(&mut self) {
        self.list.entries.iter_mut().for_each(QuickEntry::unbind);
        self.following = false;
        self.outbox.clear();
        self.picked.clear();
        self.editor.clear();
        self.save();
    }

    fn position(&self, key: &LockKey) -> Option<usize> {
        self.list.entries.iter().position(|e| e.key == *key)
    }

    fn remove(&mut self, index: usize) -> QuickEntry {
        self.changed();
        let entry = self.list.entries.remove(index);
        match &entry.key {
            LockKey::Unity(action, path) if action == PATH => {
                self.picked.remove(path);
                self.outbox
                    .push_back(command("untrack", path, "", String::new()));
            }
            LockKey::Unity(action, id) if action == MATCH && !id.is_empty() => {
                self.outbox
                    .push_back(command("pin", id, &entry.kind, "false".into()));
            }
            _ => (),
        }
        entry
    }

    /// The ★ of a value whose key stays the same in every session.
    pub(super) fn star(&mut self, ui: &mut Ui, key: LockKey) {
        let position = self.position(&key);
        if star(ui, position.is_some()) {
            match position {
                Some(index) => {
                    self.remove(index);
                }
                None => {
                    self.list.entries.push(QuickEntry::new(key));
                    self.changed();
                }
            }
        }
    }

    /// The path under which this row is pinned. Other objects can have the same
    /// path, apart from the number at its end.
    fn pinned_path(&self, data: &UnityState, row: &UnityRow) -> Option<&String> {
        let path = path_of(self.engine?, row);
        self.list.entries.iter().find_map(|entry| {
            let LockKey::Unity(action, id) = &entry.key else {
                return None;
            };
            let fits = action == PATH
                && id
                    .strip_prefix(&path)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with(" ["));
            let object = || match data.row(PATH, id) {
                Some(found) => Some(found.instance),
                None => self.picked.get(id).copied(),
            };
            (fits && object() == Some(row.instance)).then_some(id)
        })
    }

    /// Action and ID for edits and locks of a row. A pinned value uses its path
    /// everywhere, so that it cannot be locked twice.
    pub(super) fn address(&self, data: &UnityState, row: &UnityRow) -> (String, String) {
        match self.pinned_path(data, row) {
            Some(path) => (PATH.into(), path.clone()),
            None => (row.group.clone(), row.id.clone()),
        }
    }

    /// The ★ of a value inside the game.
    pub(super) fn star_row(
        &mut self,
        ui: &mut Ui,
        data: &UnityState,
        row: &UnityRow,
        locks: &mut Locks,
    ) {
        let own = LockKey::Unity(row.group.clone(), row.id.clone());
        let rename = |locks: &mut Locks, from: &LockKey, to: &LockKey| {
            if let (Some(lock), LockKey::Unity(action, id)) = (locks.remove(from), to)
                && let Edit::Unity { kind, value, .. } = lock
            {
                locks.insert(to.clone(), command(action, id, &kind, value));
            }
        };
        if matches!(
            self.engine,
            Some(EngineKind::WolfRpg | EngineKind::GenericMemory)
        ) {
            let position = self.position(&own);
            if star(ui, position.is_some()) {
                if let Some(index) = position {
                    self.remove(index);
                } else {
                    let index = self.list.entries.len();
                    self.list.entries.push(QuickEntry::new(own));
                    self.bind(index, row);
                }
            }
            return;
        }
        let pinned = self.pinned_path(data, row).cloned();
        if !star(ui, pinned.is_some()) {
            return;
        }
        if let Some(path) = pinned {
            let key = LockKey::Unity(PATH.into(), path);
            if let Some(index) = self.position(&key) {
                self.remove(index);
            }
            rename(locks, &key, &own);
            return;
        }
        let Some(engine) = self.engine else { return };
        let base = path_of(engine, row);
        let key = |path: &str| LockKey::Unity(PATH.into(), path.into());
        let path = std::iter::once(base.clone())
            .chain((2..).map(|n| format!("{base} [{n}]")))
            .find(|path| self.position(&key(path)).is_none())
            .unwrap();
        // Name the object, as others may have the same path.
        let object = if row.group == "pref" { "" } else { &row.id };
        self.outbox
            .push_back(command("track", &path, &row.group, object.into()));
        self.picked.insert(path.clone(), row.instance);
        rename(locks, &own, &key(&path));
        self.list.entries.push(QuickEntry::new(key(&path)));
        self.changed();
    }

    /// Gives an entry of a WOLF RPG game its address in this session.
    fn bind(&mut self, index: usize, row: &UnityRow) {
        let entry = &mut self.list.entries[index];
        entry.key = LockKey::Unity(MATCH.into(), row.id.clone());
        entry.kind.clone_from(&row.kind);
        self.outbox
            .push_back(command("pin", &row.id, &row.kind, "true".into()));
        self.changed();
    }

    /// Offers saved WOLF RPG entries which have no address yet.
    pub(super) fn bind_menu(&mut self, ui: &mut Ui, row: &UnityRow) {
        if self
            .position(&LockKey::Unity(MATCH.into(), row.id.clone()))
            .is_some()
            || !self.list.entries.iter().any(QuickEntry::is_unbound)
        {
            return;
        }
        ui.menu_button("Bind…", |ui| {
            let mut chosen = None;
            for (index, entry) in self.list.entries.iter().enumerate() {
                if entry.is_unbound() && ui.button(wolf_name(entry)).clicked() {
                    chosen = Some(index);
                    ui.close();
                }
            }
            if let Some(index) = chosen {
                self.bind(index, row);
            }
        })
        .response
        .on_hover_text("Use this result for a saved entry of the Quick tab");
    }

    /// The label of a pinned WOLF RPG address.
    pub(super) fn label(&self, row: &UnityRow) -> Option<&str> {
        let index = self.position(&LockKey::Unity(MATCH.into(), row.id.clone()))?;
        Some(&self.list.entries[index].label)
            .filter(|l| !l.is_empty())
            .map(String::as_str)
    }

    #[cfg(test)]
    pub(super) fn paths(&self) -> Vec<String> {
        let entries = self.list.entries.iter();
        entries
            .filter_map(|entry| match &entry.key {
                LockKey::Unity(action, path) if action == PATH => Some(path.clone()),
                _ => None,
            })
            .collect()
    }

    /// The labels given by the user, for translation.
    pub(super) fn names(&self) -> Vec<String> {
        self.list.entries.iter().map(|e| e.label.clone()).collect()
    }

    /// Entries that can be labelled from a list of names.
    pub(super) fn label_menu(&mut self, ui: &mut Ui, name: &str) {
        ui.add_enabled_ui(!self.list.entries.is_empty(), |ui| {
            ui.menu_button("Use for…", |ui| {
                let mut chosen = false;
                for entry in &mut self.list.entries {
                    if ui.button(wolf_name(entry)).clicked() {
                        entry.label = name.into();
                        chosen = true;
                        ui.close();
                    }
                }
                if chosen {
                    self.changed();
                }
            });
        });
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        session: Option<&Session>,
        state: &SharedState,
        translator: &Translator,
        message: &mut String,
    ) {
        let Some(engine) = self.engine else { return };
        self.form(ui, engine);
        if !self.note.is_empty() {
            super::status_banner(ui, &self.note);
        }
        let mut state = state.lock().unwrap();
        state.names = self.names();
        if self.list.entries.is_empty() {
            ui.weak("Choose ☆ next to any value to pin it here, or add one above. The list is saved for this game.");
            return;
        }
        let live = session.filter(|s| s.live());
        ui.weak(match (engine, live) {
            (EngineKind::WolfRpg | EngineKind::GenericMemory, _) => "Addresses change at every start, so only names and types are saved. Scan for the value, then choose Bind… next to the result.",
            (_, None) => "Saved for this game. Values appear once it is connected, and locked ones are held again.",
            _ => "Saved for this game, including names and locks.",
        });
        if !state.unity.message.is_empty() {
            super::status_banner(ui, &state.unity.message);
        }
        let stacked = ui.available_width() < 820.;
        let height = if stacked { 68. } else { 34. };
        let mut removed = None;
        egui::ScrollArea::vertical()
            .id_salt("quick")
            .auto_shrink(false)
            .show_rows(ui, height, self.list.entries.len(), |ui, range| {
                for index in range {
                    let row = ui.push_id(index, |ui| {
                        self.row(ui, index, stacked, live, &mut state, translator, message)
                    });
                    if row.inner {
                        removed = Some(index);
                    }
                }
            });
        if let Some(index) = removed {
            // Without its row, a lock on a path could not be found again.
            let entry = self.remove(index);
            if matches!(entry.key, LockKey::Unity(..)) {
                state.locks.remove(&entry.key);
            }
        }
    }

    /// Returns whether to remove the entry.
    #[allow(clippy::too_many_arguments)]
    fn row(
        &mut self,
        ui: &mut Ui,
        index: usize,
        stacked: bool,
        live: Option<&Session>,
        state: &mut GameState,
        translator: &Translator,
        message: &mut String,
    ) -> bool {
        let (editor, engine) = (&mut self.editor, self.engine);
        let entry = &mut self.list.entries[index];
        let key = entry.key.clone();
        let now = live.and_then(|_| state.current(&key));
        let locked = state.locks.contains_key(&key) || live.is_none() && entry.lock.is_some();
        highlight(ui, locked, if stacked { 66. } else { 32. });
        let mut removed = false;
        let mut changed = false;
        let mut unbind = false;
        ui.horizontal(|ui| {
            ui.set_height(32.);
            // A lock can wait for its value, but only a value can be locked.
            match (&now, state.locks.get(&key).cloned()) {
                (Some(now), None) if lockable(now) => {
                    lock_button(ui, &mut state.locks, now.clone());
                }
                (_, Some(held)) => lock_button(ui, &mut state.locks, held),
                _ => {
                    ui.add_enabled_ui(false, |ui| ui.selectable_label(locked, "🔒"));
                }
            }
            removed = star(ui, true);
            let name = describe(state, engine, &key, translator);
            changed = ui
                .add(
                    egui::TextEdit::singleline(&mut entry.label)
                        .hint_text("Name")
                        .char_limit(64)
                        .desired_width(170.),
                )
                .changed();
            if translator.enabled
                && let Some(english) = translator.english(&entry.label)
            {
                ui.add(egui::Label::new(RichText::new(english).weak()).truncate());
            }
            let width = if stacked {
                ui.available_width()
            } else {
                ui.available_width() - 330.
            };
            name_label(ui, width.max(60.), &name);
            if !stacked {
                unbind = value(ui, editor, &key, now.as_ref(), live, state, message);
            }
        });
        if stacked {
            ui.horizontal(|ui| {
                ui.set_height(30.);
                unbind = value(ui, editor, &key, now.as_ref(), live, state, message);
            });
        }
        if unbind {
            let entry = &mut self.list.entries[index];
            if let LockKey::Unity(_, id) = &key {
                self.outbox
                    .push_back(command("pin", id, &entry.kind, "false".into()));
            }
            state.locks.remove(&key);
            entry.unbind();
        }
        if changed || unbind {
            self.changed();
        }
        removed
    }

    fn form(&mut self, ui: &mut Ui, engine: EngineKind) {
        let kinds = forms(engine);
        let mut add = false;
        ui.horizontal_wrapped(|ui| {
            ui.label("Add");
            if kinds.len() == 1 {
                ui.label(kinds[0].0);
            } else {
                egui::ComboBox::from_id_salt("quick-kind")
                    .selected_text(kinds[self.form.kind].0)
                    .width(125.)
                    .show_ui(ui, |ui| {
                        for (i, (title, _)) in kinds.iter().enumerate() {
                            ui.selectable_value(&mut self.form.kind, i, *title);
                        }
                    });
            }
            let hint = kinds[self.form.kind].1;
            let mut fields = Vec::new();
            if !hint.is_empty() {
                let width = if hint.len() > 12 { 300. } else { 120. };
                fields.push(
                    ui.add(
                        egui::TextEdit::singleline(&mut self.form.text)
                            .hint_text(hint)
                            .char_limit(256)
                            .desired_width(width),
                    ),
                );
            }
            fields.push(
                ui.add(
                    egui::TextEdit::singleline(&mut self.form.label)
                        .hint_text("Name, such as Gold")
                        .char_limit(64)
                        .desired_width(150.),
                ),
            );
            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
            add = ui.button("Add").clicked() || enter && fields.iter().any(|f| f.lost_focus());
        });
        if !add {
            return;
        }
        self.note.clear();
        let label = self.form.label.trim().to_owned();
        let key = match typed_key(engine, self.form.kind, &self.form.text) {
            Err(problem) => {
                self.note = problem.into();
                return;
            }
            Ok(LockKey::Unity(action, _)) if action == MATCH && label.is_empty() => {
                self.note = "Enter a name. The value is chosen after a scan.".into();
                return;
            }
            Ok(key) => key,
        };
        let mut entry = QuickEntry::new(key);
        if entry.is_address() {
            entry.kind = MEMORY_KINDS[self.form.kind].0.into();
        } else if self.position(&entry.key).is_some() {
            self.note = "This value is already in the list.".into();
            return;
        }
        if let LockKey::Unity(action, path) = &entry.key
            && action == PATH
        {
            self.outbox
                .push_back(command("track", path, "", String::new()));
        }
        entry.label = label;
        self.list.entries.push(entry);
        self.changed();
        self.form = Form {
            kind: self.form.kind,
            ..Default::default()
        };
    }
}

/// The current value. Returns whether to take back a WOLF RPG address.
fn value(
    ui: &mut Ui,
    editor: &mut Editor,
    key: &LockKey,
    now: Option<&Edit>,
    live: Option<&Session>,
    state: &mut GameState,
    message: &mut String,
) -> bool {
    let unbound = matches!(key, LockKey::Unity(action, id) if action == MATCH && id.is_empty());
    if let (Some(session), Some(now)) = (live, now) {
        if let Some(edit) = editor.show(ui, now) {
            *message = submit(session, &mut state.locks, edit);
        }
    } else if live.is_some() {
        ui.weak(if unbound {
            "Not bound yet"
        } else {
            "Not in the game right now"
        });
    }
    live.is_some()
        && !unbound
        && matches!(key, LockKey::Unity(action, _) if action == MATCH)
        && ui
            .small_button("Unbind")
            .on_hover_text("Keep the name and choose another address")
            .clicked()
}

/// A name that takes a fixed width, so that the values line up.
pub(super) fn name_label(ui: &mut Ui, width: f32, name: &str) {
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(egui::vec2(width, 28.), layout, |ui| {
        ui.set_width(width);
        ui.add(egui::Label::new(name).truncate())
            .on_hover_text(name);
    });
}

fn wolf_name(entry: &QuickEntry) -> String {
    let address = match &entry.key {
        LockKey::Unity(_, id) => id.split(' ').next().unwrap_or(id),
        _ => "",
    };
    let kind = kind_label(&entry.kind);
    match (address, entry.label.as_str()) {
        ("", label) => format!("{label} · {kind}"),
        (_, "") => format!("{:0>8}", address.to_uppercase()),
        (_, label) => format!("{:0>8} {label}", address.to_uppercase()),
    }
}

pub(super) fn kind_label(kind: &str) -> &str {
    MEMORY_KINDS
        .iter()
        .find(|k| k.0 == kind)
        .map_or(kind, |k| k.1)
}

/// What the game calls a value, as far as it is known.
pub(super) fn describe(
    state: &GameState,
    engine: Option<EngineKind>,
    key: &LockKey,
    translator: &Translator,
) -> String {
    let version = engine.and_then(EngineKind::rpg_version);
    let actor = |id: &u32, what: &str| match state.actors.get(id) {
        Some(actor) => format!("{} · {what}", translator.display_with_original(&actor.name)),
        None => format!("Actor #{id} · {what}"),
    };
    let named = |what: &str, id: &u32, name: Option<&String>| match name {
        Some(name) if !name.trim().is_empty() => {
            format!(
                "{what} #{id:04} · {}",
                translator.display_with_original(name)
            )
        }
        _ => format!("{what} #{id:04}"),
    };
    match key {
        LockKey::Gold => "Gold".into(),
        LockKey::Actor(id, field) => {
            let xp = version == Some(crate::detector::Engine::XP);
            actor(
                id,
                match field {
                    ActorField::Level => "Level",
                    ActorField::Hp => "HP",
                    ActorField::Mp if xp => "SP",
                    ActorField::Mp => "MP",
                    ActorField::Exp => "EXP",
                },
            )
        }
        LockKey::Stat(id, index) => {
            let label = stat_labels(version)
                .get(*index)
                .copied()
                .unwrap_or_default();
            actor(id, label.trim())
        }
        LockKey::Item(id) => named("Item", id, state.items.get(id).map(|v| &v.name)),
        LockKey::Switch(id) => named("Switch", id, state.switches.get(id).map(|v| &v.name)),
        LockKey::Variable(id) => named("Variable", id, state.variables.get(id).map(|v| &v.name)),
        LockKey::Store(name) => translator.display_with_original(name),
        LockKey::Unity(action, _) if action == "scale" => "Time scale".into(),
        LockKey::Unity(action, id) if action == MATCH => {
            let (address, kind) = id.split_once(' ').unwrap_or_default();
            match address {
                "" => "Saved name".into(),
                _ => format!("{:0>8} · {}", address.to_uppercase(), kind_label(kind)),
            }
        }
        LockKey::Unity(_, path) => path.clone(),
    }
}

#[test]
fn edits_keep_the_type_of_the_value() {
    use serde_json::json;
    let store = |value: Value| Edit::Store {
        key: "x".into(),
        value,
    };
    let variable = |value: Value| Edit::Variable { id: 1, value };
    let unity = |kind: &str, value: &str| command("path", "A.b", kind, value.into());
    for (now, text, step, next) in [
        (store(json!(1)), "4", 1, Some(store(json!(5)))),
        (store(json!(1)), "2.5", 0, None),
        (store(json!(1)), "9223372036854775807", 1, None),
        (store(json!(1.0)), "NaN", 0, None),
        (store(json!(1.0)), "4", -1, Some(store(json!(3.0)))),
        (store(json!("")), " 夏", 0, Some(store(json!(" 夏")))),
        (variable(json!(1)), "2.5", 0, Some(variable(json!(2.5)))),
        (variable(json!(2.5)), "3", 0, Some(variable(json!(3)))),
        (variable(json!([1])), "3", 0, None),
        (Edit::Gold { value: 1 }, "0", -1, None),
        (
            Edit::Gold { value: 1 },
            " 7 ",
            1,
            Some(Edit::Gold { value: 8 }),
        ),
        (unity("Byte", "1"), "255", 1, None),
        (unity("Int", "1"), "41", 1, Some(unity("Int", "42"))),
        (unity("Float", "1"), "1.5", 1, Some(unity("Float", "2.5"))),
        (
            unity("Bool", "True"),
            "false",
            0,
            Some(unity("Bool", "false")),
        ),
    ] {
        assert_eq!(with(&now, text, step), next, "{now:?} {text}");
    }
}

#[test]
fn preference_validation() {
    assert!(valid("String", "夏"));
    assert!(valid("Int", "-42"));
    assert!(!valid("Int", "2147483648"));
    assert!(valid("Float", "0.125"));
    assert!(!valid("Float", "NaN"));
    assert!(!valid("Float", "1e60"));
    assert!(valid("Double", "1e60") && valid("Long", "5000000000"));
    assert!(!valid("Byte", "256") && !valid("UInt", "-1"));
}

#[test]
fn values_can_be_added_by_name() {
    use crate::detector::{Engine, UnityBackend};
    let rpg = EngineKind::RpgMaker(Engine::MZ);
    let unity = EngineKind::Unity(UnityBackend::Mono);
    let godot = EngineKind::Godot {
        major: 4,
        csharp: false,
    };
    let path = |text: &str| Some(LockKey::Unity(PATH.into(), text.into()));
    for (engine, form, text, key) in [
        (rpg, 0, "#42", Some(LockKey::Variable(42))),
        (rpg, 1, " 7 ", Some(LockKey::Switch(7))),
        (rpg, 0, "0", None),
        (rpg, 3, "", Some(LockKey::Gold)),
        (
            EngineKind::RenPy,
            0,
            "store.好感度",
            Some(LockKey::Store("好感度".into())),
        ),
        (EngineKind::RenPy, 0, "a.b", None),
        (EngineKind::RenPy, 0, "2a", None),
        (
            unity,
            0,
            "Player/Game.Stats.hp",
            path("Player/Game.Stats.hp"),
        ),
        (unity, 0, "hp", None),
        (unity, 0, "Player/.hp", None),
        (unity, 1, "coins", path("PlayerPrefs/coins")),
        (
            EngineKind::Unreal,
            0,
            "BP_Hero_C.Stats.HP",
            path("BP_Hero_C.Stats.HP"),
        ),
        (
            EngineKind::Unreal,
            0,
            "BP_Game_C.Currency[\"Gold\"]",
            path("BP_Game_C.Currency[\"Gold\"]"),
        ),
        (EngineKind::Unreal, 0, ".Health", None),
        (godot, 0, "Global.a[\"x.y\"]", path("Global.a[\"x.y\"]")),
        (godot, 0, "Global.", None),
    ] {
        assert_eq!(typed_key(engine, form, text).ok(), key, "{engine:?} {text}");
    }
    for engine in [EngineKind::WolfRpg, EngineKind::GenericMemory] {
        assert_eq!(forms(engine).len(), MEMORY_KINDS.len());
    }
}
