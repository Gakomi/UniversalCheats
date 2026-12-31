//! The ★ Quick tab. It holds the pinned values of every engine and keeps them
//! for the next session.
use super::{
    bulk::Bulk,
    lock_button,
    ram::Ram,
    rpgmaker::{lockable_variable, stat_labels},
    share::Share,
    submit, theme,
    widgets::{self, chip},
};
use crate::{
    bridges::{Edit, Session},
    config::{QuickList, Unsaved},
    detector::{Engine, EngineKind, Game},
    groups::{Line, Node},
    script::{ListReply, ListRequest, Listed, Place},
    state::{
        ActorField, Followed, GameState, Held, LockKey, MATCH, MEMORY, PATH, QuickAction,
        QuickEntry, RouteState, SharedState, UnityRow, UnityState, is_memory_path, rival,
        toggle_lock,
    },
    translator::Translator,
    variables::is_path,
};
use eframe::egui::{self, RichText, Ui, containers::menu::MenuButton};
use groups::{Goal, HEADER, Look, Order};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
mod groups;
mod hotkeys;
#[cfg(all(test, not(target_os = "android")))]
mod tests;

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
        // Names of Unreal, which the game looks up.
        "Enum" | "Name" | "Object" => value.len() <= 1024,
        _ => false,
    }
}

/// Whether a value can be held without damaging it.
pub(super) fn lockable(now: &Edit) -> bool {
    match now {
        Edit::Variable { value, .. } => lockable_variable(value),
        Edit::Unity { kind, value, .. } => valid(kind, value),
        _ => true,
    }
}

/// What a lock of this entry would hold. None if it has one, cannot have one, or
/// if it would take the place of another lock.
fn unlocked(state: &GameState, entry: &QuickEntry) -> Option<Edit> {
    let held = |key: &LockKey| state.held.locks.contains_key(key);
    if held(&entry.key) || rival(&entry.key).is_some_and(|key| held(&key)) {
        return None;
    }
    let now = state.current(&entry.key)?;
    (lockable(&now) && !state.read_only(&entry.key)).then_some(now)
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

pub(super) fn is_number(now: &Edit) -> bool {
    match now {
        Edit::Store { value, .. } | Edit::Variable { value, .. } => value.is_number(),
        Edit::Unity { kind, .. } => !matches!(
            kind.as_str(),
            "Bool" | "String" | "Enum" | "Name" | "Object" | "Text" | "Reference"
        ),
        _ => flag(now).is_none(),
    }
}

/// Lists and objects are only shown.
fn settable(now: &Edit) -> bool {
    is_number(now) || with(now, &text(now), 0).is_some()
}

/// `now` set to the number in `text` plus `step`, or to `text` itself. The value
/// keeps its type. `None` if it cannot hold that.
pub(super) fn with(now: &Edit, text: &str, step: i64) -> Option<Edit> {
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
        Edit::Store { key, value } if key.starts_with("Plugin: ") && value.is_number() => {
            let n = decimal().filter(|n| n.abs() <= LARGEST as f64)?;
            *value = whole().map(Value::from).unwrap_or_else(|| n.into());
        }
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
                "Float" | "Double" | "Bool" | "Enum" | "Name" | "Object" => trimmed.into(),
                _ => whole()?.to_string(),
            };
            if !valid(kind, value) {
                return None;
            }
        }
    }
    Some(edit)
}

/// The quick buttons beside a number.
#[derive(Debug, PartialEq)]
struct Amounts {
    steps: &'static [(&'static str, i64)],
    most: Option<i64>,
}

const LARGE: &[(&str, i64)] = &[("+100", 100), ("+1,000", 1_000), ("+10,000", 10_000)];
const SMALL: &[(&str, i64)] = &[("+1", 1), ("+10", 10)];

/// Small steps for levels, affection and the like, large ones for the rest.
fn amounts(now: &Edit, name: &str) -> Amounts {
    let (steps, most) = match now {
        Edit::Actor { field, .. } => match field {
            ActorField::Level | ActorField::Sp => (SMALL, None),
            ActorField::Exp => (LARGE, None),
            ActorField::Hp | ActorField::Mp => (&LARGE[..2], Some(9_999)),
        },
        Edit::Stat { .. } => (SMALL, Some(999)),
        Edit::Item { .. } => (SMALL, Some(99)),
        Edit::Unity { kind, .. } if kind == "Byte" => (SMALL, Some(255)),
        Edit::Unity { kind, .. } if kind == "SByte" => (SMALL, Some(127)),
        Edit::Unity { kind, .. } if kind == "Short" => (LARGE, Some(32_767)),
        Edit::Unity { kind, .. } if kind == "UShort" => (LARGE, Some(65_535)),
        _ => {
            let name = name.to_lowercase();
            let small = [
                "level",
                "lvl",
                "affection",
                "affinity",
                "love",
                "friend",
                "trust",
                "heart",
                "relation",
                "rank",
                "skill",
                "好感",
                "レベル",
            ]
            .iter()
            .any(|word| name.contains(word));
            if small {
                (SMALL, None)
            } else {
                (LARGE, Some(999_999))
            }
        }
    };
    Amounts { steps, most }
}

fn grouped(number: i64) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// The width of an editor with and without room for the quick buttons.
const WIDE: f32 = 500.;
const NARROW: f32 = 292.;

/// The space to keep free for the editor in a row of this width.
pub(super) fn editor_width(row: f32) -> f32 {
    if row >= 940. { WIDE } else { NARROW }
}

impl Amounts {
    /// Returns the edit of the button that was chosen. They count from `draft`.
    fn show(&self, ui: &mut Ui, now: &Edit, draft: &str, inline: bool) -> Option<Edit> {
        let mut next = None;
        let mut buttons = |ui: &mut Ui| {
            for (label, step) in self.steps {
                let edit = with(now, draft, *step);
                if ui.add_enabled(edit.is_some(), chip(*label)).clicked() {
                    next = edit;
                }
            }
            if let Some(most) = self.most {
                let edit = with(now, &most.to_string(), 0);
                let label = if inline {
                    "Max".into()
                } else {
                    format!("Max ({})", grouped(most))
                };
                if ui
                    .add_enabled(edit.is_some(), chip(label))
                    .on_hover_text(format!("Set to {}", grouped(most)))
                    .clicked()
                {
                    next = edit;
                }
            }
        };
        if inline {
            buttons(ui);
        } else {
            MenuButton::from_button(chip("+…"))
                .ui(ui, |ui| buttons(ui))
                .0
                .on_hover_text("Add an amount");
        }
        next
    }
}

/// A value that the bridge only reads.
pub(super) fn fixed(ui: &mut Ui, now: &Edit) {
    let label = RichText::new(text(now)).monospace().color(theme::MUTED);
    ui.add(egui::Label::new(label).truncate())
        .on_hover_text("Only shown: changing it could damage the progress in this game.");
}

/// The quick buttons of a field that has no room for them.
pub(super) fn amount_menu(ui: &mut Ui, now: &Edit) -> Option<Edit> {
    amounts(now, "").show(ui, now, &text(now), false)
}

/// The input field of any value. Keeps what was typed until it is applied.
#[derive(Default)]
pub(super) struct Editor(HashMap<LockKey, String>);

impl Editor {
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    /// What was typed for this value, if the game can store it.
    pub(super) fn take(&mut self, now: &Edit) -> Option<Edit> {
        let typed = with(now, self.0.get(&now.key())?, 0)?;
        self.0.remove(&now.key());
        Some(typed)
    }

    /// Returns the edit to send. `name` tells which quick buttons to offer.
    pub(super) fn show(&mut self, ui: &mut Ui, now: &Edit, name: &str) -> Option<Edit> {
        if let Some(mut on) = flag(now) {
            let title = if on { "On" } else { "Off" };
            let changed = ui.checkbox(&mut on, title).changed();
            return changed.then(|| with(now, &on.to_string(), 0)).flatten();
        }
        let number = is_number(now);
        if !settable(now) {
            // Lists and objects are edited as JSON in the Variables tab.
            ui.add(egui::Label::new(RichText::new(text(now)).monospace()).truncate());
            return None;
        }
        let inline = ui.available_size_before_wrap().x >= WIDE - 40.;
        let key = now.key();
        let typed = self.0.contains_key(&key);
        let mut draft = self.0.get(&key).cloned().unwrap_or_else(|| text(now));
        let mut next = None;
        let mut step = |ui: &mut Ui, label: &str, hint: &str, draft: &str, step| {
            if number && ui.add(chip(label)).on_hover_text(hint).clicked() {
                next = with(now, draft, step);
            }
        };
        step(ui, "−", "One less", &draft, -1);
        // In a window above a game, the buttons after it need the rest.
        let (width, rest) = if number { (96., 134.) } else { (160., 96.) };
        let width = (ui.available_size_before_wrap().x - rest).clamp(40., width);
        let mut field = widgets::field(&mut draft).desired_width(width);
        if matches!(now, Edit::Store { .. }) {
            // The most the Ren'Py bridge accepts.
            field = field.char_limit(256);
        }
        let field = ui.add(field);
        if field.changed() {
            self.0.insert(key.clone(), draft.clone());
        }
        step(ui, "+", "One more", &draft, 1);
        let parsed = with(now, &draft, 0);
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let set = if typed && parsed.is_some() {
            widgets::primary("Set").corner_radius(theme::RADIUS - 2)
        } else {
            chip("Set")
        };
        if ui.add_enabled(parsed.is_some(), set).clicked() || enter {
            next = parsed;
        }
        // A phone has no room for these and the button to discard.
        if number
            && (inline || !typed)
            && let Some(edit) = amounts(now, name).show(ui, now, &draft, inline)
        {
            next = Some(edit);
        }
        let discard = typed
            && ui
                .add(chip("↺"))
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
    if widgets::tab(ui, selected, title).clicked() {
        *current = page;
        quick.open = false;
    }
}

fn star(ui: &mut Ui, pinned: bool) -> bool {
    let (glyph, hint) = if pinned {
        ("★", "Remove from the Quick tab")
    } else {
        ("☆", "Pin to the Quick tab")
    };
    widgets::toggle(ui, pinned, glyph, theme::AMBER)
        .on_hover_text(hint)
        .clicked()
}

/// Opens the step and the shortcuts of an entry. It stands out if there are any.
fn drawer_button(ui: &mut Ui, entry: &QuickEntry, open: bool) -> bool {
    #[cfg(target_os = "android")]
    let (glyph, set, hint) = (
        "±",
        entry.step_amount.is_some(),
        "Step, Set Value & Group".to_owned(),
    );
    #[cfg(not(target_os = "android"))]
    let (glyph, set, hint) = {
        let mut hint = String::from("Hotkeys, Step, Set Value & Group");
        let set = entry.bindings().into_iter().filter(|(_, b)| !b.is_empty());
        let set = set.map(|(action, binding)| {
            hint += &format!("\n{action:?}: {}", binding.label());
        });
        let set = set.count() > 0;
        ("⌨", set, hint)
    };
    widgets::toggle(ui, open || set, glyph, theme::CYAN)
        .on_hover_text(hint)
        .clicked()
}

fn path_key(path: &str) -> LockKey {
    LockKey::Unity(PATH.into(), path.into())
}

/// The name under which a bridge finds a value again after a restart.
fn path_of(engine: EngineKind, row: &UnityRow) -> String {
    match engine {
        _ if row.group == "pref" => format!("{PREFS}{}", row.name),
        // Object names have a new number in every session.
        EngineKind::Unreal | EngineKind::Genome { .. } | EngineKind::Sims4 => {
            format!("{}.{}", row.class_name, row.name)
        }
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
        EngineKind::ChronoTrigger => &[("Item ID", "260"), ("Story value ID", "0"), ("Gold", "")],
        EngineKind::RenPy => &[("Variable", "money, hero.hp or persistent.x")],
        EngineKind::Unity(_) => &[
            ("Field", "PlayerStats.hp or Player/PlayerStats.hp"),
            ("PlayerPrefs key", "coins"),
        ],
        EngineKind::Unreal => &[("Property", "BP_Hero_C.Health or BP_Game_C.Items[0].Count")],
        EngineKind::Genome { bridge: true } => {
            &[("Value", "gCSkillsPlayer_PS.Strength or gCSkills_PS.STR")]
        }
        EngineKind::Sims4 => &[("Value", "Household.Simoleons or Bella Goth.Hunger")],
        EngineKind::Godot { .. } => &[("Value", "Global.gold or Player.stats[\"vit\"]")],
        // Same order as MEMORY_KINDS. All is a search, never a saved type.
        EngineKind::WolfRpg
        | EngineKind::GenericMemory
        | EngineKind::Unreal3
        | EngineKind::Genome { bridge: false }
        | EngineKind::Cocos => &[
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
        EngineKind::ChronoTrigger if form == 2 => LockKey::Gold,
        EngineKind::ChronoTrigger => {
            let id = text.trim_start_matches('#').parse();
            let id = id.map_err(|_| "Enter an ID, such as 42.")?;
            if form == 0 {
                LockKey::Item(id)
            } else {
                LockKey::Variable(id)
            }
        }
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
            // Other stores keep the word in front, as in `store.gui.size`.
            let name = text.strip_prefix("store.");
            let name = name
                .filter(|name| !name.contains(['.', '[']))
                .unwrap_or(text);
            if name.len() > 1000 || !is_path(name) {
                return Err("Enter the name of a variable, such as money or hero.stats[\"str\"].");
            }
            LockKey::Store(name.into())
        }
        EngineKind::WolfRpg
        | EngineKind::GenericMemory
        | EngineKind::Unreal3
        | EngineKind::Genome { bridge: false }
        | EngineKind::Cocos => LockKey::Unity(MATCH.into(), String::new()),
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
    title: String,
    list: QuickList,
    unsaved: Unsaved,
    /// Whether the game was there at the last look.
    connected: bool,
    form: Form,
    bulk: Bulk,
    share: Share,
    note: String,
    /// The entry whose step and shortcuts are shown, and how high that is.
    drawer: Option<usize>,
    drawer_height: f32,
    /// What is typed as its step.
    step_text: Option<String>,
    /// The group whose name is typed next.
    rename: Option<u32>,
    /// What to scroll to.
    reveal: Option<Node>,
    recent: hotkeys::Recent,
    #[cfg(not(target_os = "android"))]
    keys: hotkeys::Keys,
}

/// An entry or a group on its way to another place in the list.
#[derive(Clone, Copy)]
struct Lifted {
    node: Node,
    /// How many entries and groups there are. The drag ends if one comes or goes.
    count: (usize, usize),
    /// Where it was last held. egui forgets this outside of the window.
    at: egui::Pos2,
    /// Where it was taken. The way to the side leads into groups and out.
    from: f32,
}

/// What to do after a row was drawn.
enum Chosen {
    Remove,
    Step(QuickAction),
    Order(Order),
}

impl Drop for Quick {
    fn drop(&mut self) {
        self.save();
    }
}

/// The current value of a memory entry.
fn memory_value(data: &UnityState, id: &str) -> Option<String> {
    let group = if id.starts_with(MEMORY) { PATH } else { MATCH };
    data.row(group, id).map(|row| row.value.clone())
}

/// A value as the memory search shows it.
pub(super) fn show_value(kind: &str, bytes: &[u8]) -> String {
    let mut all = [0; 8];
    all[..bytes.len().min(8)].copy_from_slice(&bytes[..bytes.len().min(8)]);
    let low = u32::from_le_bytes(all[..4].try_into().unwrap());
    match kind {
        "Long" => i64::from_le_bytes(all).to_string(),
        "Float" => f32::from_bits(low).to_string(),
        "Double" => f64::from_le_bytes(all).to_string(),
        "Short" => (low as u16 as i16).to_string(),
        "Byte" => all[0].to_string(),
        "Tagged" => (low as i32 >> 1).to_string(),
        _ => (low as i32).to_string(),
    }
}

impl Quick {
    /// What a script or the pointer scanner asks of the list. `id` is the
    /// address or path of an entry, or its name.
    pub(super) fn script(
        &mut self,
        request: ListRequest,
        state: &mut GameState,
        live: bool,
    ) -> Result<ListReply, String> {
        if !live {
            return Err("The game is not connected anymore.".into());
        }
        let memory = |entry: &QuickEntry| match &entry.key {
            LockKey::Unity(_, id) if entry.in_memory() && !id.is_empty() => Some(id.clone()),
            _ => None,
        };
        let find = |list: &QuickList, id: &str| {
            let entries = &list.entries;
            entries
                .iter()
                .position(|e| memory(e).is_some_and(|own| own == id))
                .or_else(|| {
                    entries
                        .iter()
                        .position(|e| memory(e).is_some() && !id.is_empty() && e.label == id)
                })
                .ok_or_else(|| format!("There is no saved value {id}."))
        };
        match request {
            ListRequest::Add { place, kind, label } => {
                let (key, id) = match place {
                    Place::Address(address) => {
                        let id = format!("{address:x} {kind}");
                        (LockKey::Unity(MATCH.into(), id.clone()), id)
                    }
                    Place::Path(path) => {
                        let id = format!("{MEMORY}{kind}:{}", path.encode());
                        (path_key(&id), id)
                    }
                };
                if self.position(&key).is_none() {
                    let mut entry = QuickEntry::new(key);
                    entry.kind = kind.clone();
                    entry.label = label;
                    if entry.is_address() {
                        let pin = command("pin", &id, &kind, "true".into());
                        state.held.outbox.push_back(pin);
                    } else {
                        follow_entry(&mut state.held, &entry);
                    }
                    self.push(entry);
                }
                Ok(ListReply::Added(id))
            }
            ListRequest::Remove { id } => {
                let index = find(&self.list, &id)?;
                let entry = self.remove(index, &mut state.held);
                state.held.locks.remove(&entry.key);
                Ok(ListReply::Done)
            }
            ListRequest::List => {
                let entries = self.list.entries.iter();
                let entries = entries.filter_map(|entry| {
                    let id = memory(entry)?;
                    Some(Listed {
                        value: memory_value(&state.unity, &id),
                        frozen: state.held.locks.contains_key(&entry.key),
                        label: entry.label.clone(),
                        kind: entry.kind.clone(),
                        id,
                    })
                });
                Ok(ListReply::List(entries.collect()))
            }
            ListRequest::Freeze { id, frozen, value } => {
                let entry = &self.list.entries[find(&self.list, &id)?];
                let key = entry.key.clone();
                if !frozen {
                    state.held.locks.remove(&key);
                    return Ok(ListReply::Done);
                }
                let LockKey::Unity(action, own) = &key else {
                    return Err("This value cannot be frozen.".into());
                };
                let value = value
                    .or_else(|| memory_value(&state.unity, own))
                    .ok_or("Its value is not known yet. Give one to freeze at.")?;
                if !valid(&entry.kind, &value) {
                    return Err(format!("{value} does not fit the value's type."));
                }
                let lock = command(action, own, &entry.kind, value);
                state.held.locks.insert(key.clone(), lock);
                Ok(ListReply::Done)
            }
        }
    }

    /// `title` names the game in shared lists.
    pub(super) fn new(game: &Game, title: String) -> Self {
        let (list, problem) = QuickList::open(game);
        let mut quick = Self::default();
        // Saved values are what the user came for.
        quick.open = !list.is_empty();
        quick.list = list;
        quick.engine = Some(game.engine);
        quick.title = title;
        quick.note = problem.unwrap_or_default();
        quick
    }

    pub(super) fn tab(&mut self, ui: &mut Ui) {
        let title = match self.list.entries.len() {
            0 => "★ Quick".into(),
            n => format!("★ Quick ({n})"),
        };
        let title = RichText::new(title).color(theme::AMBER);
        if widgets::tab(ui, self.open, title)
            .on_hover_text("Your pinned values, saved for this game")
            .clicked()
        {
            self.open = true;
        }
    }

    fn save(&mut self) {
        if self.unsaved.take()
            && let Err(e) = self.list.save()
        {
            self.note = format!("The list was not saved: {e}");
            eprintln!("{}", self.note);
        }
    }

    pub(super) fn save_when_due(&mut self, ctx: &egui::Context) {
        if self.unsaved.due(ctx) {
            self.save();
        }
    }

    /// Follows the pinned values and holds the saved locks in a session that has
    /// just started. `apart` is for the memory of an Unreal game.
    pub(super) fn restore(&self, state: &SharedState, apart: bool) {
        let held = &mut state.lock().unwrap().held;
        let entries = self.list.entries.iter();
        for entry in entries.filter(|e| is_apart(self.engine, e) == apart) {
            follow_entry(held, entry);
            if let Some(lock) = &entry.lock {
                held.locks.insert(lock.key(), lock.clone());
            }
        }
    }

    /// Whether such a session can find values as soon as the game runs.
    pub(super) fn needs_memory(&self) -> bool {
        let mut entries = self.list.entries.iter();
        entries.any(|e| is_apart(self.engine, e) && is_memory_path(&e.key))
    }

    /// Pinned addresses get the path by which they are found from now on.
    pub(super) fn adopt(&mut self, state: &SharedState) {
        let state = &mut *state.lock().unwrap();
        for (id, route) in &state.unity.routes {
            let own = LockKey::Unity(MATCH.into(), id.clone());
            let (RouteState::Found(path), Some(index)) = (route, self.position(&own)) else {
                continue;
            };
            let (held, key) = (&mut state.held, path_key(path));
            let known = self.position(&key).is_some();
            let entry = &mut self.list.entries[index];
            held.outbox
                .push_back(command("pin", id, &entry.kind, "false".into()));
            held.followed.entry(path.clone()).or_default().pinned = true;
            if let Some(Edit::Unity { kind, value, .. }) = held.locks.remove(&own) {
                let lock = command(PATH, path, &kind, value);
                held.locks.insert(key.clone(), lock);
            }
            if let Some(typed) = self.editor.0.remove(&own) {
                self.editor.0.insert(key.clone(), typed);
            }
            if known {
                // Found by hand although it was in the list already.
                self.take(index);
            } else {
                entry.key = key;
            }
            self.unsaved.mark();
        }
    }

    /// Notes which pinned values are locked in this session. Those in memory are
    /// not locked again by themselves: the user has to see first that the path
    /// still leads to the right value.
    pub(super) fn remember_locks(&mut self, state: &SharedState) {
        let locks = &state.lock().unwrap().held.locks;
        for entry in &mut self.list.entries {
            let lock = locks.get(&entry.key);
            if !entry.in_memory() && entry.lock.as_ref() != lock {
                entry.lock = lock.cloned();
                self.unsaved.mark();
            }
        }
    }

    /// Keeps the list up to date with the running game.
    pub(super) fn sync(&mut self, session: Option<&Session>, state: &SharedState) {
        let Some(session) = session else { return };
        if self.engine == Some(EngineKind::RenPy) {
            let keys = self.list.entries.iter().map(|entry| &entry.key);
            state.lock().unwrap().held.pinned = keys
                .filter_map(|key| match key {
                    LockKey::Store(path) => Some(path.clone()),
                    _ => None,
                })
                .collect();
        }
        self.adopt(state);
        self.remember_locks(state);
        let live = session.live();
        if std::mem::replace(&mut self.connected, live)
            && !live
            && matches!(
                self.engine,
                Some(
                    EngineKind::GenericMemory
                        | EngineKind::Unreal3
                        | EngineKind::Genome { bridge: false }
                        | EngineKind::Cocos
                )
            )
        {
            self.end_session();
        }
    }

    /// Forgets the addresses of a process that has ended.
    pub(super) fn unbind(&mut self) {
        self.list.entries.iter_mut().for_each(QuickEntry::unbind);
    }

    /// Forgets everything that belongs to the running game.
    pub(super) fn end_session(&mut self) {
        self.unbind();
        self.connected = false;
        self.editor.clear();
        self.recent.clear();
        self.save();
    }

    fn position(&self, key: &LockKey) -> Option<usize> {
        self.list.entries.iter().position(|e| e.key == *key)
    }

    fn take(&mut self, index: usize) -> QuickEntry {
        self.unsaved.mark();
        self.drawer = self.drawer.filter(|open| *open != index);
        if let Some(open) = &mut self.drawer {
            *open -= usize::from(*open > index);
        }
        #[cfg(not(target_os = "android"))]
        self.keys.reset();
        self.list.remove(index)
    }

    /// Moves something into a group or to the top, in front of `before` or to the
    /// end, and saves the new order right away.
    fn place(&mut self, node: Node, parent: Option<u32>, before: Option<Node>) {
        let Some(places) = self.list.put(node, parent, before) else {
            return;
        };
        self.reveal = match node {
            Node::Entry(old) => places.iter().position(|p| *p == old).map(Node::Entry),
            group => Some(group),
        };
        self.moved(&places);
    }

    /// The entries have another order now. `places` has the old place of each.
    fn moved(&mut self, places: &[usize]) {
        let now = |old: usize| places.iter().position(|place| *place == old);
        self.drawer = self.drawer.and_then(now);
        #[cfg(not(target_os = "android"))]
        self.keys.reset();
        self.unsaved.mark();
        self.save();
    }

    fn remove(&mut self, index: usize, held: &mut Held) -> QuickEntry {
        let entry = self.take(index);
        match &entry.key {
            // The session stops following it, unless it is still locked.
            LockKey::Unity(action, path) if action == PATH => {
                if let Some(value) = held.followed.get_mut(path) {
                    value.pinned = false;
                }
            }
            LockKey::Unity(action, id) if action == MATCH && !id.is_empty() => {
                held.outbox
                    .push_back(command("pin", id, &entry.kind, "false".into()));
            }
            _ => (),
        }
        entry
    }

    /// Takes an entry out of the list for good. `far` is for the memory of an
    /// Unreal game.
    fn discard(&mut self, index: usize, near: &mut Held, far: &mut Held) {
        let apart = is_apart(self.engine, &self.list.entries[index]);
        let held = if apart { far } else { near };
        let entry = self.remove(index, held);
        // Without its row, this lock would be hard to find again.
        if matches!(entry.key, LockKey::Unity(..)) {
            held.locks.remove(&entry.key);
        }
    }

    fn push(&mut self, entry: QuickEntry) {
        self.list.entries.push(entry);
        self.unsaved.mark();
    }

    /// The ★ of a value whose key stays the same in every session.
    pub(super) fn star(&mut self, ui: &mut Ui, key: LockKey) {
        let position = self.position(&key);
        if star(ui, position.is_some()) {
            match position {
                Some(index) => {
                    self.take(index);
                }
                None => self.push(QuickEntry::new(key)),
            }
        }
    }

    /// The path under which the game follows this row. Other objects can have
    /// the same path, apart from the number at its end.
    fn path<'a>(
        &self,
        data: &UnityState,
        followed: &'a BTreeMap<String, Followed>,
        row: &UnityRow,
    ) -> Option<&'a String> {
        if row.group == MATCH && row.class_name.is_empty() {
            // Another way to the same address.
            let mut paths = followed.keys().filter(|path| path.starts_with(MEMORY));
            return paths.find(|path| {
                data.row(PATH, path)
                    .is_some_and(|now| now.instance == row.instance && now.kind == row.kind)
            });
        }
        let base = path_of(self.engine?, row);
        followed
            .range(base.clone()..)
            .take_while(|(path, _)| path.starts_with(&base))
            .find(|(path, value)| {
                let object = match data.row(PATH, path) {
                    Some(found) => Some(found.instance),
                    None => value.picked.as_ref().map(|picked| picked.2),
                };
                let rest = &path[base.len()..];
                (rest.is_empty() || rest.starts_with(" [")) && object == Some(row.instance)
            })
            .map(|(path, _)| path)
    }

    /// Action and ID for edits and locks of a row. A followed value uses its
    /// path everywhere, so that it cannot be locked twice.
    pub(super) fn address(
        &self,
        data: &UnityState,
        held: &Held,
        row: &UnityRow,
    ) -> (String, String) {
        match self.path(data, &held.followed, row) {
            Some(path) => (PATH.into(), path.clone()),
            None => (row.group.clone(), row.id.clone()),
        }
    }

    /// Follows a row by its path from now on. Memory addresses have none, and
    /// their rows no class.
    fn follow(&self, data: &UnityState, held: &mut Held, row: &UnityRow) -> Option<String> {
        if let Some(path) = self.path(data, &held.followed, row) {
            return Some(path.clone());
        }
        let engine = self.engine.filter(|e| match e {
            EngineKind::WolfRpg
            | EngineKind::GenericMemory
            | EngineKind::Unreal3
            | EngineKind::Genome { bridge: false }
            | EngineKind::Cocos => false,
            EngineKind::Unreal => !row.class_name.is_empty(),
            _ => true,
        })?;
        let base = path_of(engine, row);
        let path = std::iter::once(base.clone())
            .chain((2..).map(|n| format!("{base} [{n}]")))
            .find(|path| !held.followed.contains_key(path))?;
        let value = Followed {
            pinned: false,
            picked: Some((row.group.clone(), row.id.clone(), row.instance)),
        };
        held.followed.insert(path.clone(), value);
        Some(path)
    }

    /// The edit that locks a row. It holds after a scene change as well.
    pub(super) fn lock_edit(&self, data: &UnityState, held: &mut Held, row: &UnityRow) -> Edit {
        let (action, id) = match self.follow(data, held, row) {
            Some(path) => (PATH.into(), path),
            None => (row.group.clone(), row.id.clone()),
        };
        command(&action, &id, &row.kind, row.value.clone())
    }

    /// The 🔒 of a value inside the game. `now` has the address of the row.
    pub(super) fn lock_row(
        &mut self,
        ui: &mut Ui,
        data: &UnityState,
        row: &UnityRow,
        held: &mut Held,
        now: &Edit,
    ) {
        let locked = held.locks.contains_key(&now.key());
        if !super::lock_toggle(ui, locked) {
            return;
        }
        let mut edit = now.clone();
        if !locked {
            edit = self.lock_edit(data, held, row);
            if let (Edit::Unity { value, .. }, Some(Edit::Unity { value: typed, .. })) =
                (&mut edit, self.editor.take(now))
            {
                *value = typed;
            }
        }
        toggle_lock(&mut held.locks, edit);
    }

    /// The ★ of a value inside the game.
    pub(super) fn star_row(
        &mut self,
        ui: &mut Ui,
        data: &UnityState,
        row: &UnityRow,
        held: &mut Held,
    ) {
        let (action, id) = self.address(data, held, row);
        let position = self.position(&LockKey::Unity(action, id));
        if !star(ui, position.is_some()) {
            return;
        }
        if let Some(index) = position {
            self.remove(index, held);
        } else if let Some(path) = self.follow(data, held, row) {
            held.followed.entry(path.clone()).or_default().pinned = true;
            let own = LockKey::Unity(row.group.clone(), row.id.clone());
            if let Some(typed) = self.editor.0.remove(&own) {
                self.editor.0.insert(path_key(&path), typed);
            }
            let mut entry = QuickEntry::new(path_key(&path));
            if entry.in_memory() {
                entry.kind.clone_from(&row.kind);
            }
            self.push(entry);
        } else {
            let own = LockKey::Unity(row.group.clone(), row.id.clone());
            self.push(QuickEntry::new(own));
            self.bind(self.list.entries.len() - 1, row, held);
        }
    }

    /// Gives an entry its address in this session.
    fn bind(&mut self, index: usize, row: &UnityRow, held: &mut Held) {
        let entry = &mut self.list.entries[index];
        entry.key = LockKey::Unity(MATCH.into(), row.id.clone());
        entry.kind.clone_from(&row.kind);
        held.outbox
            .push_back(command("pin", &row.id, &row.kind, "true".into()));
        self.unsaved.mark();
    }

    /// Offers saved entries which have no address yet.
    pub(super) fn bind_menu(
        &mut self,
        ui: &mut Ui,
        data: &UnityState,
        row: &UnityRow,
        held: &mut Held,
    ) {
        if self.pinned(data, held, row).is_some()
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
                self.bind(index, row, held);
            }
        })
        .response
        .on_hover_text("Use this result for a saved entry of the Quick tab");
    }

    fn pinned(&self, data: &UnityState, held: &Held, row: &UnityRow) -> Option<usize> {
        let (action, id) = self.address(data, held, row);
        self.position(&LockKey::Unity(action, id))
    }

    /// The label of a pinned address.
    pub(super) fn label(&self, data: &UnityState, held: &Held, row: &UnityRow) -> Option<&str> {
        let index = self.pinned(data, held, row)?;
        Some(&self.list.entries[index].label)
            .filter(|l| !l.is_empty())
            .map(String::as_str)
    }

    /// Values of the demo in groups, one of them closed.
    #[cfg(test)]
    pub(super) fn sort_sample(&mut self, state: &mut GameState) {
        self.push(QuickEntry::new(LockKey::Gold));
        for (group, parent, ids) in [
            ("Player Stats", None, &[2, 3][..]),
            ("Skills", Some(0), &[1]),
            ("Inventory", None, &[6, 7]),
            ("Story", None, &[]),
        ] {
            let id = self.list.add_group(group);
            let parent: Option<usize> = parent;
            let parent = parent.map(|index| self.list.groups[index].id);
            self.place(Node::Group(id), parent, None);
            for value in ids {
                self.push(QuickEntry::new(LockKey::Variable(*value)));
                let last = self.list.entries.len() - 1;
                self.place(Node::Entry(last), Some(id), None);
            }
            self.list.group_mut(id).unwrap().collapsed = group == "Inventory";
        }
        for id in [2, 6] {
            let now = state.current(&LockKey::Variable(id)).unwrap();
            state.held.locks.insert(now.key(), now);
        }
        self.reveal = None;
        self.open = true;
    }

    #[cfg(test)]
    pub(super) fn name_first(&mut self, label: &str) {
        self.list.entries[0].label = label.into();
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

    /// The pinned values that the game has right now, for its player.
    #[cfg(not(target_os = "android"))]
    pub(super) fn watched(
        &self,
        session: &Session,
        state: &SharedState,
        ram: &Ram,
        translator: &Translator,
    ) -> Vec<super::toast::Pinned> {
        let near = state.lock().unwrap();
        let far = ram.state.lock().unwrap();
        let entries = self.list.entries.iter().filter_map(|entry| {
            let apart = is_apart(self.engine, entry);
            let live = if apart { ram.live() } else { Some(session) };
            let state: &GameState = if apart { &far } else { &near };
            let now = live.and_then(|_| state.current(&entry.key))?;
            const MOST: usize = 32;
            let name = if entry.label.is_empty() {
                // The end of a path tells more than its start.
                let name = describe(state, self.engine, &entry.key, translator);
                match name.char_indices().rev().nth(MOST - 1) {
                    Some((start, _)) if start > 0 => format!("…{}", &name[start..]),
                    _ => name,
                }
            } else {
                entry.label.clone()
            };
            let mut value = text(&now);
            if let Some((end, _)) = value.char_indices().nth(MOST) {
                value.replace_range(end.., "…");
            }
            let locked = state.held.locks.contains_key(&entry.key);
            Some((name, value, locked))
        });
        // More would hide the game.
        entries.take(12).collect()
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
                    self.unsaved.mark();
                }
            });
        });
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        session: Option<&Session>,
        state: &SharedState,
        ram: &Ram,
        translator: &Translator,
        message: &mut String,
    ) {
        let Some(engine) = self.engine else { return };
        let mut state = state.lock().unwrap();
        let state: &mut GameState = &mut state;
        let live = session.filter(|s| s.live());
        let mut memory = ram.state.lock().unwrap();
        let apart = |entry: &QuickEntry| is_apart(Some(engine), entry);
        let far = ram.live().map(|_| &mut memory.held);
        self.form(ui, engine, &mut state.held, far, session.is_some());
        if !self.note.is_empty() {
            widgets::banner(ui, &self.note);
        }
        state.names = self.names();
        if self.list.is_empty() {
            ui.weak("Choose ☆ next to any value to pin it here, or add one above. The list is saved for this game.");
            return;
        }
        let mut memory_entries = self.list.entries.iter().filter(|e| e.in_memory());
        ui.weak(match (memory_entries.next(), live) {
            (Some(_), _) if self.list.entries.iter().any(QuickEntry::is_address) => "Saved for this game. Addresses in memory change at every start, so a lasting path to each value is searched. Without one, scan again after a restart and choose Bind… next to the result.",
            (Some(_), _) => "Saved for this game. Values in memory are found again by their path. Check them after a restart, then lock them again.",
            (None, None) => "Saved for this game. Values appear once it is connected, and locked ones are held again.",
            _ => "Saved for this game, including names and locks.",
        });
        if live.or(ram.live()).is_some() {
            // Values in a collapsed group are not shown, and stay as they are.
            let entries = &self.list.entries;
            let shown = self.list.visible().into_iter();
            let shown: Vec<_> = shown
                .filter_map(|line| match line.node {
                    Node::Entry(index) => entries.get(index),
                    Node::Group(_) => None,
                })
                .collect();
            let label = if shown.len() < entries.len() {
                format!("{} of {} values shown", shown.len(), entries.len())
            } else {
                format!("{} values", entries.len())
            };
            let chosen = self.bulk.show(ui, &label, shown.len());
            if let Some(action) = chosen {
                let rows = |state: &GameState, far: bool| -> Vec<_> {
                    let entries = shown.iter().filter(|e| apart(e) == far);
                    entries.filter_map(|e| state.current(&e.key)).collect()
                };
                let (near, far) = (rows(state, false), rows(&memory, true));
                let lists = [(near, &mut state.held), (far, &mut memory.held)];
                self.bulk.apply_to(&action, lists);
            }
        }
        for message in [&state.unity.message, &memory.unity.message] {
            if !message.is_empty() {
                widgets::banner(ui, message);
            }
        }
        let mut chosen = None;
        self.rows(ui, |quick, ui, node, look| {
            let action = match node {
                Node::Entry(index) => {
                    let (live, state) = if apart(&quick.list.entries[index]) {
                        (ram.live().or(live), &mut *memory)
                    } else {
                        (live, &mut *state)
                    };
                    quick.row(ui, index, look, live, state, translator, message)
                }
                Node::Group(id) => {
                    let locked = |entry: &QuickEntry| {
                        let (live, held) = if apart(entry) {
                            (ram.live(), &memory.held)
                        } else {
                            (live, &state.held)
                        };
                        held.locks.contains_key(&entry.key)
                            || live.is_none() && entry.lock.is_some()
                    };
                    let free = |entry: &QuickEntry| {
                        let (live, state) = if apart(entry) {
                            (ram.live(), &*memory)
                        } else {
                            (live, &*state)
                        };
                        live.is_some() && unlocked(state, entry).is_some()
                    };
                    let connected = live.or(ram.live()).is_some();
                    let order = quick.header(ui, id, look, connected, locked, free);
                    order.map(Chosen::Order)
                }
            };
            if let Some(action) = action {
                chosen = Some((node, action));
            }
        });
        let (index, action) = match chosen {
            Some((Node::Entry(index), Chosen::Step(action))) => (index, action),
            Some((Node::Entry(index), Chosen::Remove)) => {
                return self.discard(index, &mut state.held, &mut memory.held);
            }
            Some((_, Chosen::Order(Order::Delete(id)))) => {
                let inside = self.list.inside(id);
                for node in inside.iter().rev() {
                    if let Node::Entry(index) = node {
                        self.discard(*index, &mut state.held, &mut memory.held);
                    }
                }
                let gone = |id: u32| inside.contains(&Node::Group(id));
                self.list.groups.retain(|g| g.id != id && !gone(g.id));
                return self.unsaved.mark();
            }
            Some((_, Chosen::Order(Order::Hold(id, on)))) => {
                let (mut done, mut total) = (0, 0);
                for node in self.list.inside(id) {
                    let Node::Entry(index) = node else { continue };
                    let entry = &self.list.entries[index];
                    let (live, state) = if apart(entry) {
                        (ram.live(), &mut *memory)
                    } else {
                        (live, &mut *state)
                    };
                    total += 1;
                    let changed = if !on {
                        state.held.locks.remove(&entry.key).is_some()
                    } else if let Some(now) = live.and_then(|_| unlocked(state, entry)) {
                        toggle_lock(&mut state.held.locks, now);
                        true
                    } else {
                        false
                    };
                    done += usize::from(changed);
                }
                let verb = if on { "Locked" } else { "Unlocked" };
                return self.bulk.report(verb, done, total);
            }
            Some((_, Chosen::Order(order))) => return self.obey(order),
            _ => return,
        };
        let (live, state) = if apart(&self.list.entries[index]) {
            (ram.live(), &mut *memory)
        } else {
            (live, state)
        };
        let done = self.act(index, action, live, state, translator);
        *message = done.err().unwrap_or_default();
    }

    /// The list, whose rows can be dragged to another place. `row` draws one of
    /// them. While it is dragged, it is drawn above the others.
    fn rows(&mut self, ui: &mut Ui, mut row: impl FnMut(&mut Self, &mut Ui, Node, Look)) {
        let stacked = ui.available_width() < 820.;
        let height = if stacked { 68. } else { 34. };
        let step = if stacked { 12. } else { 22. };
        let (pressed, pointer) = ui.input(|i| {
            let pointer = &i.pointer;
            (pointer.any_pressed(), pointer.interact_pos())
        });
        let count = (self.list.entries.len(), self.list.groups.len());
        let lines = self.list.visible();
        let mut lifted = egui::DragAndDrop::payload::<Lifted>(ui.ctx()).map(|lifted| *lifted);
        lifted.take_if(|l| l.count != count);
        if lifted.is_some() && pressed {
            // The system took the finger away without letting go. This is a new
            // touch somewhere else.
            egui::DragAndDrop::clear_payload(ui.ctx());
            lifted = None;
        }
        // The lifted row, and what a group takes along.
        let own = lifted.and_then(|l| lines.iter().position(|line| line.node == l.node));
        let own = own.map_or(0..0, |own| {
            let inside = lines[own + 1..].iter();
            let inside = inside.take_while(|line| line.depth > lines[own].depth);
            own..own + 1 + inside.count()
        });
        let pointer = pointer.or(lifted.map(|l| l.at));
        let (open, drawer) = (self.drawer.map(Node::Entry), self.drawer_height);
        let tall = |node: Node| match node {
            Node::Group(_) => HEADER,
            _ if open == Some(node) => height + drawer,
            Node::Entry(_) => height,
        };
        widgets::list(ui, "quick").show_viewport(ui, |ui, _| {
            let gap = ui.spacing().item_spacing.y;
            let area = ui.max_rect();
            // Where every row starts, and where the next one would.
            let mut tops = vec![area.top()];
            for line in &lines {
                tops.push(tops[tops.len() - 1] + tall(line.node) + gap);
            }
            ui.set_height(tops[lines.len()] - gap - area.top());
            let place = |index: usize| {
                let line = &lines[index];
                let left = area.left() + line.depth as f32 * step;
                let size = egui::vec2(area.right() - left, tall(line.node));
                egui::Rect::from_min_size(egui::pos2(left, tops[index]), size)
            };
            if let Some(index) = self.revealed(&lines) {
                ui.scroll_to_rect(place(index), None);
            }
            let seen = ui.clip_rect();
            for (number, line) in lines.iter().enumerate() {
                let place = place(number);
                let builder = egui::UiBuilder::new().id_salt(line.node).max_rect(place);
                let look = Look {
                    number,
                    indent: place.left() - area.left(),
                    stacked,
                    lifted: !own.is_empty() && own.start == number,
                };
                if look.lifted {
                    let slot = match line.node {
                        Node::Entry(_) => place.with_max_y(place.top() + height),
                        Node::Group(_) => place,
                    };
                    let line = egui::Stroke::new(1_f32, theme::tint(theme::CYAN, 70));
                    ui.painter().rect_stroke(
                        slot,
                        theme::RADIUS - 2,
                        line,
                        egui::StrokeKind::Inside,
                    );
                    let layer = egui::LayerId::new(egui::Order::Tooltip, "lifted value".into());
                    ui.scope_builder(builder.layer_id(layer), |ui| {
                        ui.set_clip_rect(egui::Rect::EVERYTHING);
                        ui.set_opacity(0.8);
                        let card = egui::Frame::new()
                            .fill(theme::CARD)
                            .stroke(egui::Stroke::new(1.5_f32, theme::CYAN))
                            .corner_radius(theme::RADIUS)
                            .shadow(ui.visuals().popup_shadow);
                        ui.painter().add(card.paint(slot.expand(2.)));
                        row(self, ui, lines[number].node, look);
                    });
                    let up = pointer.map_or(0., |pointer| pointer.y - slot.center().y);
                    let moved = egui::emath::TSTransform::from_translation(egui::vec2(0., up));
                    ui.ctx().transform_layer_shapes(layer, moved);
                } else if place.intersects(seen) {
                    for level in 0..line.depth {
                        // Shows how far the group goes.
                        let x = area.left() + level as f32 * step + step / 2. - 3.;
                        let stroke = egui::Stroke::new(1_f32, theme::tint(theme::CYAN, 60));
                        let y = place.top() - gap..=place.bottom();
                        ui.painter().vline(x, y, stroke);
                    }
                    ui.scope_builder(builder, |ui| {
                        if own.contains(&number) {
                            ui.multiply_opacity(0.4);
                        }
                        row(self, ui, line.node, look);
                    });
                } else {
                    // The widgets keep their numbers while the list scrolls.
                    ui.skip_ahead_auto_ids(1);
                }
            }
            if let (Some(lifted), Some(at), false) = (lifted, pointer, own.is_empty()) {
                let goal = self.goal(&lines, &tops, height, own, at, lifted.from);
                self.drag(ui, Lifted { at, ..lifted }, goal, &lines, &tops, step);
            }
        });
    }

    /// The row to scroll to, or that of the collapsed group it is in.
    fn revealed(&mut self, lines: &[Line]) -> Option<usize> {
        let mut node = self.reveal.take()?;
        loop {
            if let Some(index) = lines.iter().position(|line| line.node == node) {
                return Some(index);
            }
            node = Node::Group(self.list.parent(node)?);
        }
    }

    /// Shows where a dragged row would go, and puts it there.
    fn drag(
        &mut self,
        ui: &Ui,
        lifted: Lifted,
        goal: Goal,
        lines: &[Line],
        tops: &[f32],
        step: f32,
    ) {
        if ui.input(|i| i.pointer.any_released()) {
            egui::DragAndDrop::clear_payload(ui.ctx());
            match goal {
                Goal::Into { id, .. } => self.place(lifted.node, Some(id), None),
                Goal::Gap { row, parent, .. } => {
                    let before = lines.get(row).map(|line| line.node);
                    self.place(lifted.node, parent, before);
                }
                Goal::Stay | Goal::Refused { .. } => (),
            }
            return;
        }
        egui::DragAndDrop::set_payload(ui.ctx(), lifted);
        let seen = ui.clip_rect();
        let area = ui.max_rect();
        // Above the lifted row, which is at the same place.
        let layer = egui::LayerId::new(egui::Order::Debug, "drop value".into());
        let painter = ui.ctx().layer_painter(layer);
        match goal {
            Goal::Stay => (),
            Goal::Into { row, .. } | Goal::Refused { row } => {
                let left = area.left() + lines[row].depth as f32 * step;
                let size = egui::vec2(area.right() - left, HEADER);
                let header = egui::Rect::from_min_size(egui::pos2(left, tops[row]), size);
                let color = if matches!(goal, Goal::Refused { .. }) {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::NotAllowed);
                    theme::ROSE
                } else {
                    theme::CYAN
                };
                painter.with_clip_rect(seen).rect(
                    header.expand2(egui::vec2(3., 1.)),
                    theme::RADIUS - 2,
                    theme::tint(color, 50),
                    egui::Stroke::new(3_f32, color),
                    egui::StrokeKind::Inside,
                );
            }
            Goal::Gap { row, depth, .. } => {
                let y = tops[row] - ui.spacing().item_spacing.y / 2.;
                let y = y.clamp(seen.top() + 2., seen.bottom() - 2.);
                let across = area.left() + depth as f32 * step..=area.right();
                let left = *across.start();
                painter.hline(across, y, egui::Stroke::new(3_f32, theme::CYAN));
                painter.circle_filled(egui::pos2(left + 3., y), 5., theme::CYAN);
            }
        }
        // Near an edge, the list moves on.
        let past =
            (lifted.at.y - seen.bottom() + 34.).max(0.) - (seen.top() + 34. - lifted.at.y).max(0.);
        if past != 0. {
            let time = ui.input(|i| i.stable_dt).min(0.1);
            let delta = egui::vec2(0., -past.clamp(-60., 60.) * 12. * time);
            ui.scroll_with_delta_animation(delta, egui::style::ScrollAnimation::none());
        }
        ui.ctx().request_repaint();
    }

    /// The handle on the left. It takes no part in the way of the controller
    /// from one button to the next.
    fn handle(&self, ui: &mut Ui, node: Node, lifted: bool) {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(22., 30.), egui::Sense::empty());
        let id = egui::Id::new(("quick handle", node));
        let grip = ui.interact(rect.expand2(egui::vec2(3., 1.)), id, egui::Sense::DRAG);
        if grip.drag_started() {
            let from = grip.interact_pointer_pos().unwrap_or(rect.center());
            let lifted = Lifted {
                node,
                count: (self.list.entries.len(), self.list.groups.len()),
                at: rect.center(),
                from: from.x,
            };
            egui::DragAndDrop::set_payload(ui.ctx(), lifted);
            ui.ctx().request_repaint();
        }
        let color = if lifted || grip.hovered() {
            theme::CYAN
        } else {
            theme::MUTED
        };
        for x in [-3., 3.] {
            for y in [-6., 0., 6.] {
                let dot = rect.center() + egui::vec2(x, y);
                ui.painter().circle_filled(dot, 1.6, color);
            }
        }
        if !lifted {
            grip.on_hover_cursor(egui::CursorIcon::Grab)
                .on_hover_text("Drag to change the order, or onto a group");
        }
    }

    /// Returns what was chosen in the row.
    #[allow(clippy::too_many_arguments)]
    fn row(
        &mut self,
        ui: &mut Ui,
        index: usize,
        look: Look,
        live: Option<&Session>,
        state: &mut GameState,
        translator: &Translator,
        message: &mut String,
    ) -> Option<Chosen> {
        let engine = self.engine;
        let Look {
            stacked, lifted, ..
        } = look;
        let key = self.list.entries[index].key.clone();
        let now = live.and_then(|_| state.current(&key));
        let held = state.held.locks.get(&key).cloned();
        let locked = held.is_some() || live.is_none() && self.list.entries[index].lock.is_some();
        let height = if stacked { 66. } else { 32. };
        theme::row(ui, look.number, locked, height);
        let mut background = groups::background(ui, Node::Entry(index), height);
        let mut chosen = None;
        let mut unbind = false;
        ui.horizontal(|ui| {
            ui.set_height(32.);
            self.handle(ui, Node::Entry(index), lifted);
            let (editor, entry) = (&mut self.editor, &mut self.list.entries[index]);
            // A lock can wait for its value, but only a value can be locked.
            match (&now, held) {
                (Some(now), None) if lockable(now) && !state.read_only(&key) => {
                    lock_button(ui, &mut state.held.locks, now.clone(), editor);
                }
                (_, Some(held)) => lock_button(ui, &mut state.held.locks, held, editor),
                _ => {
                    ui.add_enabled_ui(false, |ui| widgets::toggle(ui, locked, "🔒", theme::AMBER));
                }
            }
            if star(ui, true) {
                chosen = Some(Chosen::Remove);
            }
            let open = self.drawer == Some(index);
            if drawer_button(ui, entry, open) {
                self.drawer = (!open).then_some(index);
                self.step_text = None;
                #[cfg(not(target_os = "android"))]
                self.keys.reset();
            }
            let name = describe(state, engine, &key, translator);
            let space = ui.available_width() - 90.;
            let label = widgets::field(&mut entry.label)
                .hint_text("Name")
                .char_limit(64)
                .desired_width(space.clamp(80., 150.));
            if ui.add(label).changed() {
                self.unsaved.mark();
            }
            if translator.enabled
                && let Some(english) = translator.english(&entry.label)
            {
                ui.add(egui::Label::new(RichText::new(english).weak()).truncate());
            }
            if let LockKey::Unity(_, id) = &key
                && state.unity.routes.get(id) == Some(&RouteState::Missing)
                && ui
                    .small_button("↻")
                    .on_hover_text("Search again for a path that lasts after a restart. It helps to do this at another place in the game.")
                    .clicked()
            {
                let search = command("route", id, "", String::new());
                state.held.outbox.push_back(search);
            }
            let width = if stacked {
                ui.available_width()
            } else {
                // Values in memory have the button Unbind, too.
                let unbind = if entry.in_memory() { 72. } else { 0. };
                // The handle and the button of the drawer are only in this tab.
                let editor = editor_width(ui.max_rect().width() + look.indent - 74.);
                ui.available_width() - editor - unbind
            };
            // Its text can be selected, so it takes the clicks itself.
            background |= name_label(ui, width.max(60.), &name);
            if !stacked {
                unbind = value(
                    ui,
                    editor,
                    &entry.label,
                    &name,
                    now.as_ref(),
                    live,
                    state,
                    &key,
                    message,
                );
            }
        });
        if stacked {
            let name = describe(state, engine, &key, translator);
            let (editor, entry) = (&mut self.editor, &self.list.entries[index]);
            ui.horizontal(|ui| {
                ui.set_height(30.);
                unbind = value(
                    ui,
                    editor,
                    &entry.label,
                    &name,
                    now.as_ref(),
                    live,
                    state,
                    &key,
                    message,
                );
            });
        }
        if self.drawer == Some(index) && !lifted {
            let drawer = ui.scope(|ui| self.drawer(ui, index, now.as_ref()));
            chosen = chosen.or(drawer.inner);
            let height = drawer.response.rect.height() + ui.spacing().item_spacing.y;
            if (height - self.drawer_height).abs() > 0.5 {
                self.drawer_height = height;
                ui.ctx().request_repaint();
            }
        }
        let order = self.context(&background, Node::Entry(index), Default::default());
        chosen = chosen.or(order.map(Chosen::Order));
        if unbind {
            let entry = &mut self.list.entries[index];
            match &key {
                LockKey::Unity(action, path) if action == PATH => {
                    state.held.followed.remove(path);
                }
                LockKey::Unity(_, id) => {
                    let unpin = command("pin", id, &entry.kind, "false".into());
                    state.held.outbox.push_back(unpin);
                }
                _ => (),
            }
            state.held.locks.remove(&key);
            entry.release();
            self.unsaved.mark();
        }
        chosen
    }

    /// Adding values by hand, and sharing the list.
    /// `far` is for the memory of an Unreal game.
    fn form(
        &mut self,
        ui: &mut Ui,
        engine: EngineKind,
        held: &mut Held,
        far: Option<&mut Held>,
        connected: bool,
    ) {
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
                        widgets::field(&mut self.form.text)
                            .hint_text(hint)
                            .char_limit(256)
                            .desired_width(width),
                    ),
                );
            }
            fields.push(
                ui.add(
                    widgets::field(&mut self.form.label)
                        .hint_text("Name, such as Gold")
                        .char_limit(64)
                        .desired_width(150.),
                ),
            );
            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
            add = ui.button("Add").clicked() || enter && fields.iter().any(|f| f.lost_focus());
            let group = ui.button("New Group").on_hover_text(
                "Add a header to sort values under. It takes the name typed beside it, if there is one.",
            );
            if group.clicked() {
                let name = std::mem::take(&mut self.form.label);
                self.add_group(name.trim());
            }
            if self.list.groups.len() > 1 {
                let sort = ui.button("Sort Groups A–Z").on_hover_text(
                    "Put the groups in alphabetical order. Values keep their places, and you can still drag everything.",
                );
                if sort.clicked() {
                    let places = self.list.sort_groups();
                    self.moved(&places);
                }
            }
            ui.separator();
            self.share
                .buttons(ui, engine, &self.title, &self.list);
        });
        let shared = self.share.take(ui, engine, &self.title, &self.list);
        if let Some(result) = shared {
            self.note = match result {
                Ok(list) => self.merge(engine, &list, held, far, connected),
                Err(note) => note,
            };
        }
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
        entry.label = label;
        if connected {
            follow_entry(held, &entry);
        }
        self.push(entry);
        self.form = Form {
            kind: self.form.kind,
            ..Default::default()
        };
    }
}

/// The memory of a game with a bridge belongs to a session of its own.
fn is_apart(engine: Option<EngineKind>, entry: &QuickEntry) -> bool {
    engine.is_some_and(EngineKind::memory_beside) && entry.in_memory()
}

fn follow_entry(held: &mut Held, entry: &QuickEntry) {
    if let LockKey::Unity(action, path) = &entry.key
        && action == PATH
    {
        held.followed.entry(path.clone()).or_default().pinned = true;
    }
}

impl Quick {
    /// Adds the entries of a shared list that are new here. Returns what
    /// happened.
    fn merge(
        &mut self,
        engine: EngineKind,
        list: &QuickList,
        held: &mut Held,
        mut far: Option<&mut Held>,
        connected: bool,
    ) -> String {
        let empty = self.list.is_empty();
        let mut new = Vec::new();
        // The groups of the file and what they are here.
        let mut groups = HashMap::new();
        let (mut added, mut known, mut unusable) = (0, 0, 0);
        for line in list.lines() {
            let mut entry = match line.node {
                Node::Entry(index) => list.entries[index].clone(),
                Node::Group(id) => {
                    let Some(group) = list.group(id) else {
                        continue;
                    };
                    let parent = group.parent.and_then(|id| groups.get(&id).copied());
                    // The same one, if this list was exported here.
                    let own = self.list.group(id).filter(|own| own.name == group.name);
                    let own = own.map(|own| own.id).filter(|id| !new.contains(id));
                    let own = own.unwrap_or_else(|| {
                        let own = self.list.add_group(&group.name);
                        new.push(own);
                        let copy = self.list.group_mut(own).unwrap();
                        (copy.parent, copy.collapsed) = (parent, group.collapsed);
                        own
                    });
                    groups.insert(id, own);
                    continue;
                }
            };
            if !fits(engine, &entry) {
                unusable += 1;
                continue;
            }
            let same = |old: &QuickEntry| {
                // Addresses have only a name and a type.
                old.key == entry.key && (!entry.is_address() || old.label == entry.label)
            };
            if self.list.entries.iter().any(same) {
                known += 1;
                continue;
            }
            let memory = is_memory_path(&entry.key);
            entry.lock.take_if(|lock| memory || !lockable(lock));
            if is_apart(Some(engine), &entry) {
                // Without its session yet, `restore` follows it.
                if let Some(far) = &mut far {
                    follow_entry(far, &entry);
                }
            } else if connected {
                follow_entry(held, &entry);
                if let Some(lock) = &entry.lock {
                    held.locks.insert(lock.key(), lock.clone());
                }
            }
            entry.group = entry.group.and_then(|id| groups.get(&id).copied());
            self.push(entry);
            added += 1;
        }
        let places = self.list.mend();
        let now = |old: usize| places.iter().position(|place| *place == old);
        self.drawer = self.drawer.and_then(now);
        // Its values can all be here already, in other places.
        for id in new.into_iter().rev().filter(|_| !empty) {
            if self.list.inside(id).is_empty() {
                self.list.dissolve(id);
            }
        }
        self.unsaved.mark();
        let mut note = format!("Imported {added} values.");
        if known > 0 {
            note += &format!(" {known} were already in the list.");
        }
        if unusable > 0 {
            note += &format!(" {unusable} do not fit this game.");
        }
        note
    }
}

/// Whether this engine could have created the entry. Shared lists can hold
/// anything.
fn fits(engine: EngineKind, entry: &QuickEntry) -> bool {
    match (&entry.key, engine) {
        (LockKey::Store(name), EngineKind::RpgMaker(Engine::MV | Engine::MZ)) => {
            name.starts_with("Plugin: ")
        }
        (LockKey::Store(name), EngineKind::RenPy) => {
            typed_key(engine, 0, name).is_ok_and(|key| key == entry.key)
        }
        (
            LockKey::Gold
            | LockKey::Actor(..)
            | LockKey::Item(_)
            | LockKey::Switch(_)
            | LockKey::Variable(_),
            EngineKind::RpgMaker(_),
        ) => true,
        (
            LockKey::Gold | LockKey::Actor(..) | LockKey::Item(_) | LockKey::Variable(_),
            EngineKind::ChronoTrigger,
        ) => true,
        (LockKey::Stat(_, index), EngineKind::RpgMaker(_) | EngineKind::ChronoTrigger) => {
            *index < stat_labels(engine).len()
        }
        (
            LockKey::Unity(action, id),
            EngineKind::WolfRpg
            | EngineKind::GenericMemory
            | EngineKind::Unreal3
            | EngineKind::Genome { .. }
            | EngineKind::Sims4
            | EngineKind::Cocos
            | EngineKind::Unreal,
        ) if action == MATCH => {
            id.is_empty()
                && !entry.label.is_empty()
                && MEMORY_KINDS.iter().any(|kind| kind.0 == entry.kind)
        }
        (
            LockKey::Unity(_, path),
            EngineKind::WolfRpg
            | EngineKind::GenericMemory
            | EngineKind::Unreal3
            | EngineKind::Genome { .. }
            | EngineKind::Sims4
            | EngineKind::Cocos
            | EngineKind::Unreal,
        ) if is_memory_path(&entry.key) => {
            path.len() <= 4000
                && path.chars().all(|c| c.is_ascii_graphic())
                && MEMORY_KINDS.iter().any(|kind| kind.0 == entry.kind)
                && memory_kind(path) == entry.kind
        }
        (
            LockKey::Unity(..),
            EngineKind::WolfRpg
            | EngineKind::GenericMemory
            | EngineKind::Unreal3
            | EngineKind::Genome { bridge: false }
            | EngineKind::Cocos,
        ) => false,
        (LockKey::Unity(action, path), _) => {
            action == PATH
                && path.len() <= 256
                && !path.chars().any(char::is_control)
                && match path.strip_prefix(PREFS) {
                    Some(key) => matches!(engine, EngineKind::Unity(_)) && !key.is_empty(),
                    None => typed_key(engine, 0, path).is_ok_and(|key| key == entry.key),
                }
        }
        _ => false,
    }
}

/// The type of a value in process memory, from its path.
fn memory_kind(path: &str) -> &str {
    let rest = path.strip_prefix(MEMORY).unwrap_or_default();
    rest.split(':').next().unwrap_or_default()
}

/// The current value. Returns whether to take back an address or memory path.
#[allow(clippy::too_many_arguments)]
fn value(
    ui: &mut Ui,
    editor: &mut Editor,
    label: &str,
    name: &str,
    now: Option<&Edit>,
    live: Option<&Session>,
    state: &mut GameState,
    key: &LockKey,
    message: &mut String,
) -> bool {
    let unbound = matches!(key, LockKey::Unity(action, id) if action == MATCH && id.is_empty());
    if let Some(now) = now.filter(|_| state.read_only(key)) {
        fixed(ui, now);
    } else if let (Some(session), Some(now)) = (live, now) {
        let name = if label.is_empty() { name } else { label };
        if let Some(edit) = editor.show(ui, now, name) {
            *message = submit(session, &mut state.held.locks, edit);
        }
    } else if live.is_some() {
        let outdated = |id| state.unity.routes.get(id) == Some(&RouteState::Outdated);
        ui.weak(match key {
            _ if unbound => "Not bound yet",
            LockKey::Unity(_, id) if outdated(id) => "The game was updated · scan again",
            _ => "Not in the game right now",
        });
    }
    let address = matches!(key, LockKey::Unity(action, _) if action == MATCH);
    live.is_some()
        && !unbound
        && (address || is_memory_path(key))
        && ui
            .small_button("Unbind")
            .on_hover_text("Keep the name and choose another address")
            .clicked()
}

/// A name that takes a fixed width, so that the values line up.
pub(super) fn name_label(ui: &mut Ui, width: f32, name: &str) -> egui::Response {
    column(ui, width, name.into())
}

fn column(ui: &mut Ui, width: f32, text: RichText) -> egui::Response {
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(egui::vec2(width, 24.), layout, |ui| {
        ui.set_width(width);
        let name = text.text().to_owned();
        ui.add(egui::Label::new(text).truncate())
            .on_hover_text(name)
    })
    .inner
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
                    ActorField::Sp => "Skill points (SP)",
                },
            )
        }
        LockKey::Stat(id, index) => {
            let labels = engine.map_or(&[][..], stat_labels);
            let label = labels.get(*index).copied().unwrap_or_default();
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
                _ => {
                    let route = match state.unity.routes.get(id) {
                        Some(RouteState::Searching(part)) => {
                            format!(" · finding a lasting path… {part}%")
                        }
                        Some(RouteState::Missing) => " · only until the game closes".into(),
                        _ => String::new(),
                    };
                    let address = address.to_uppercase();
                    format!("{address:0>8} · {}{route}", kind_label(kind))
                }
            }
        }
        LockKey::Unity(_, path) if is_memory_path(key) => {
            let kind = kind_label(memory_kind(path));
            match state.unity.row(PATH, path) {
                Some(row) => format!("{} · {kind} · lasting path", row.name),
                None => format!("Memory · {kind} · lasting path"),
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
    let plugin = |value: Value| Edit::Store {
        key: "Plugin: Party._tokens[1]".into(),
        value,
    };
    let unity = |kind: &str, value: &str| command("path", "A.b", kind, value.into());
    for (now, text, step, next) in [
        (store(json!(1)), "4", 1, Some(store(json!(5)))),
        (store(json!(1)), "2.5", 0, None),
        (plugin(json!(1)), "2.5", 0, Some(plugin(json!(2.5)))),
        (plugin(json!(1)), "9007199254740992", 0, None),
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
fn a_lock_takes_what_was_typed() {
    let gold = Edit::Gold { value: 1 };
    let mut editor = Editor::default();
    assert_eq!(editor.take(&gold), None);
    editor.0.insert(LockKey::Gold, "7x".into());
    assert_eq!(editor.take(&gold), None);
    editor.0.insert(LockKey::Gold, "7".into());
    assert_eq!(editor.take(&gold), Some(Edit::Gold { value: 7 }));
    assert!(editor.0.is_empty());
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
            EngineKind::ChronoTrigger,
            0,
            "260",
            Some(LockKey::Item(260)),
        ),
        (
            EngineKind::ChronoTrigger,
            1,
            "0",
            Some(LockKey::Variable(0)),
        ),
        (EngineKind::ChronoTrigger, 1, "x", None),
        (EngineKind::ChronoTrigger, 2, "", Some(LockKey::Gold)),
        (
            EngineKind::RenPy,
            0,
            "store.好感度",
            Some(LockKey::Store("好感度".into())),
        ),
        (EngineKind::RenPy, 0, "a.b.", None),
        (
            EngineKind::RenPy,
            0,
            "store.gui.a[\"b\"]",
            Some(LockKey::Store("store.gui.a[\"b\"]".into())),
        ),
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
    for engine in [
        EngineKind::WolfRpg,
        EngineKind::GenericMemory,
        EngineKind::Cocos,
    ] {
        assert_eq!(forms(engine).len(), MEMORY_KINDS.len());
    }
}
