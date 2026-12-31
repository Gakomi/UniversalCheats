use crate::{
    bridges::Edit,
    config::{Binding, lenient},
    variables::Tree,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    sync::{Arc, Mutex},
};

pub type SharedState = Arc<Mutex<GameState>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ActorField {
    Level,
    Hp,
    Mp,
    Exp,
    Sp,
}

/// Bridge action for values followed by name. See `QuickEntry`.
pub const PATH: &str = "path";
/// Bridge action for search results, including desktop memory searches.
pub const MATCH: &str = "match";
/// How the path of a value in process memory starts. Its type and the routes to
/// it follow, which only the memory search understands.
pub const MEMORY: &str = "memory:";

/// Whether a lock or pinned value is found through process memory by its path.
pub fn is_memory_path(key: &LockKey) -> bool {
    matches!(key, LockKey::Unity(action, path) if action == PATH && path.starts_with(MEMORY))
}

/// What is known about finding a pinned address again after a restart.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteState {
    /// In percent.
    Searching(u32),
    /// The path under which it is found from now on.
    Found(String),
    Missing,
    /// This path belongs to another version of the game.
    Outdated,
}

/// Identifies one editable value, independent of what it is set to.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LockKey {
    Gold,
    Actor(u32, ActorField),
    Stat(u32, usize),
    Item(u32),
    Switch(u32),
    Variable(u32),
    Store(String),
    /// Bridge action (scale, pref, field, global, match, path) and row ID.
    Unity(String, String),
}

/// The edit that puts a locked value back.
pub type LockedValue = Edit;
pub type Locks = HashMap<LockKey, LockedValue>;

pub fn toggle_lock(locks: &mut Locks, edit: LockedValue) {
    let key = edit.key();
    if locks.remove(&key).is_some() {
        return;
    }
    if let Some(rival) = rival(&key) {
        locks.remove(&rival);
    }
    locks.insert(key, edit);
}

/// Level and EXP derive from each other. Holding both could fight forever.
pub fn rival(key: &LockKey) -> Option<LockKey> {
    match key {
        LockKey::Actor(id, ActorField::Level) => Some(LockKey::Actor(*id, ActorField::Exp)),
        LockKey::Actor(id, ActorField::Exp) => Some(LockKey::Actor(*id, ActorField::Level)),
        _ => None,
    }
}

/// JavaScript has no integer/float distinction, so 5 and 5.0 are equal here.
fn same(a: &Value, b: &Value) -> bool {
    a == b || matches!((a.as_f64(), b.as_f64()), (Some(a), Some(b)) if a == b)
}

/// A value pinned to the Quick tab. Unity, Unreal and Godot values are keyed by
/// a path such as `Player/PlayerStats.hp`, which the bridge looks up again after
/// a restart. Values in process memory have one if a route to them was found.
/// Of a mere address, which changes every time, only its type and what the user
/// chose are saved.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QuickEntry {
    pub key: LockKey,
    #[serde(default)]
    pub label: String,
    /// Type of a process memory value. Empty for other engines.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub kind: String,
    /// The locked value, held again in the next session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock: Option<Edit>,
    /// Locks the value or lets it go.
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Binding::is_empty"
    )]
    pub lock_binding: Binding,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Binding::is_empty"
    )]
    pub increase_binding: Binding,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Binding::is_empty"
    )]
    pub decrease_binding: Binding,
    /// Sets the value to `set_value`.
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Binding::is_empty"
    )]
    pub set_binding: Binding,
    /// By how much the two count. Chosen by the size of the value at first.
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub step_amount: Option<serde_json::Number>,
    /// As it was typed, since texts and switches can be set as well.
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub set_value: Option<String>,
    /// The ID of the group it is in.
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub group: Option<u32>,
}

/// What a shortcut does with a pinned value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuickAction {
    Lock,
    Increase,
    Decrease,
    Set,
}

impl QuickEntry {
    pub fn new(key: LockKey) -> Self {
        Self {
            key,
            label: String::new(),
            kind: String::new(),
            lock: None,
            lock_binding: Binding::default(),
            increase_binding: Binding::default(),
            decrease_binding: Binding::default(),
            set_binding: Binding::default(),
            step_amount: None,
            set_value: None,
            group: None,
        }
    }

    #[cfg(not(target_os = "android"))]
    pub fn bindings(&self) -> [(QuickAction, &Binding); 4] {
        [
            (QuickAction::Lock, &self.lock_binding),
            (QuickAction::Increase, &self.increase_binding),
            (QuickAction::Decrease, &self.decrease_binding),
            (QuickAction::Set, &self.set_binding),
        ]
    }

    #[cfg(not(target_os = "android"))]
    pub fn binding_mut(&mut self, action: QuickAction) -> &mut Binding {
        match action {
            QuickAction::Lock => &mut self.lock_binding,
            QuickAction::Increase => &mut self.increase_binding,
            QuickAction::Decrease => &mut self.decrease_binding,
            QuickAction::Set => &mut self.set_binding,
        }
    }

    /// Refers to a memory address, which means nothing in another run.
    pub fn is_address(&self) -> bool {
        matches!(&self.key, LockKey::Unity(action, _) if action == MATCH)
    }

    /// Found in process memory, by address or by path.
    pub fn in_memory(&self) -> bool {
        self.is_address() || is_memory_path(&self.key)
    }

    /// Keeps the label, type and shortcuts of an address until the value is found
    /// again.
    pub fn unbind(&mut self) {
        if self.is_address() {
            self.release();
        }
    }

    /// The same for a path which leads to the wrong value.
    pub fn release(&mut self) {
        self.key = LockKey::Unity(MATCH.into(), String::new());
        self.lock = None;
    }

    pub fn is_unbound(&self) -> bool {
        matches!(&self.key, LockKey::Unity(action, id) if action == MATCH && id.is_empty())
    }
}

/// How the next scan compares a value with the one from the previous scan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compare {
    Exact,
    Increased,
    Decreased,
    Changed,
    Unchanged,
}

impl Compare {
    /// With the name used in bridge commands.
    pub const ALL: [(Self, &'static str); 5] = [
        (Self::Exact, "exact"),
        (Self::Increased, "increased"),
        (Self::Decreased, "decreased"),
        (Self::Changed, "changed"),
        (Self::Unchanged, "unchanged"),
    ];

    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(c, _)| *c == self).unwrap().1
    }

    /// `order` is how the current value compares with the previous one.
    pub fn accepts(self, order: Ordering) -> bool {
        match self {
            // Needs a number instead.
            Self::Exact => false,
            Self::Increased => order.is_gt(),
            Self::Decreased => order.is_lt(),
            Self::Changed => order.is_ne(),
            Self::Unchanged => order.is_eq(),
        }
    }
}

/// A number as displayed by a game: 100 finds 99.6 and 25.5 finds 25.52.
#[derive(Clone, Copy)]
pub struct Target {
    value: f64,
    tolerance: f64,
}

impl Target {
    pub fn parse(text: &str) -> Option<Self> {
        let decimals = text.split_once('.').map_or(0, |(_, d)| d.len().min(15));
        Some(Self {
            value: text.parse().ok().filter(|v: &f64| v.is_finite())?,
            tolerance: 0.5 * 0.1f64.powi(decimals as i32),
        })
    }

    pub fn matches(&self, value: f64) -> bool {
        (value - self.value).abs() <= self.tolerance
    }
}

/// Search results of RPG Maker, whose snapshots hold every value, and of Ren'Py
/// apps that were patched before their bridge could search.
/// Other bridges search inside the game, keep the previous values there and
/// send them with the results shown (`UnityRow::previous`).
#[derive(Default)]
pub struct Scan {
    /// The value each result had at the previous scan. Flags count as 0 and 1.
    pub previous: BTreeMap<LockKey, f64>,
    pub undo: Option<BTreeMap<LockKey, f64>>,
    pub started: bool,
}

#[derive(Deserialize, Serialize, Clone)]
pub struct UnityRow {
    pub id: String,
    pub group: String,
    pub owner: String,
    #[serde(rename = "className")]
    pub class_name: String,
    /// Unreal Widget or UserWidget, including Blueprint subclasses.
    #[serde(default)]
    pub widget: bool,
    pub instance: i64,
    pub name: String,
    pub kind: String,
    pub value: String,
    /// Search results only: the value at the previous scan.
    #[serde(default)]
    pub previous: Option<String>,
    /// Search results only: the object is gone, so there is no value any more.
    #[serde(default)]
    pub gone: bool,
    /// Ren'Py only: why it cannot be edited, see `variables::reason`.
    #[serde(default)]
    pub fixed: String,
}

fn yes() -> bool {
    true
}

#[derive(Default, Deserialize, Serialize)]
pub struct UnityState {
    #[serde(default)]
    pub widget_filter: bool,
    /// Pausing periodic snapshots does not suspend background value locks.
    #[serde(default)]
    pub paused: bool,
    /// Bridges for games that always have a speed do not mention it.
    #[serde(default = "yes")]
    pub speed_available: bool,
    pub scale: f32,
    pub rows: Vec<UnityRow>,
    pub message: String,
    /// Results of the value search, of which only the first are in `rows`.
    #[serde(default)]
    pub matches: usize,
    #[serde(default)]
    pub searching: bool,
    #[serde(default)]
    pub can_back: bool,
    /// Unity and Unreal only. Missing if the bridge in the game is too old.
    #[serde(default)]
    pub scan: Option<crate::scan::Report>,
    /// By the ID of a pinned address, or by path if it is outdated.
    #[serde(default)]
    pub routes: BTreeMap<String, RouteState>,
    /// Unreal games on Android only.
    #[serde(default)]
    pub world: Option<World>,
}

/// What an Unreal game consists of right now.
#[derive(Default, Deserialize, Serialize)]
pub struct World {
    pub name: String,
    pub levels: Vec<String>,
    /// All actors, and the ones which the filter leaves.
    pub actors: usize,
    pub matching: usize,
    /// The first of them.
    pub parts: Vec<Part>,
    pub open: Option<Opened>,
    /// How many objects the game has.
    pub objects: usize,
    pub access: Access,
}

/// How changes reach an Unreal game.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    /// Straight into its memory, from outside or at any time.
    #[default]
    Memory,
    /// The place between two frames is being looked for.
    Learning,
    /// Between two frames, on the game's own thread.
    Frames,
    /// The same, and functions can be called.
    Calls,
}

/// An actor or one of its components.
#[derive(Clone, Default, Deserialize, Serialize)]
pub struct Part {
    pub number: i64,
    pub name: String,
    pub class: String,
    pub level: String,
}

/// The object whose values and functions are shown.
#[derive(Default, Deserialize, Serialize)]
pub struct Opened {
    pub part: Part,
    /// The classes it is based on, starting with its own.
    pub bases: Vec<String>,
    /// The object it belongs to.
    pub outer: Option<Part>,
    pub components: Vec<Part>,
    pub functions: Vec<Method>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct Method {
    pub name: String,
    /// The class that has it.
    pub class: String,
    /// Name and type of every single value that it takes.
    pub inputs: Vec<(String, String)>,
    pub outputs: Vec<(String, String)>,
    /// Why it cannot be called, or nothing.
    pub problem: String,
}

#[derive(Default, Deserialize, Serialize)]
pub struct Actor {
    pub name: String,
    pub level: u32,
    pub hp: u32,
    pub mp: u32,
    pub exp: u64,
    /// Plugin skill points, separate from the SP name for MP in XP.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sp: Option<u64>,
    /// What each one means depends on the engine.
    pub stats: Vec<i64>,
}

#[derive(Deserialize, Serialize)]
pub struct Named<T> {
    pub name: String,
    pub value: T,
    /// Shown, but the bridge refuses to change it.
    #[serde(default)]
    pub read_only: bool,
}

/// A Unity, Unreal or Godot value that the game finds by its path, so that it
/// is still known after a scene change, a reconnect or a restart.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Followed {
    /// In the Quick tab. Other values are only followed while they are locked.
    pub pinned: bool,
    /// Group, row and object it was picked from. Only good for this connection.
    pub picked: Option<(String, String, i64)>,
}

/// What the trainer wants the game to keep. Every new connection gets it again,
/// also while the trainer is hidden.
#[derive(Default)]
pub struct Held {
    pub locks: Locks,
    /// By path.
    pub followed: BTreeMap<String, Followed>,
    pub speed: Option<f32>,
    /// Picked in the speed bar, to be saved for this game.
    pub chosen_speed: Option<f32>,
    /// Edits to send once, in small batches.
    pub outbox: VecDeque<Edit>,
    /// The paths of pinned Ren'Py variables.
    pub pinned: BTreeSet<String>,
}

#[derive(Default, Deserialize, Serialize)]
pub struct GameState {
    pub speed: Option<f32>,
    /// Trainer-side only, like all fields that are skipped here. Snapshots from
    /// the game never contain them.
    #[serde(skip)]
    pub held: Held,
    /// Quick labels or WOLF RPG database names on screen, for translation.
    #[serde(skip)]
    pub names: Vec<String>,
    #[serde(skip)]
    pub scan: Scan,
    /// The process memory of a session which searches it.
    #[serde(skip)]
    pub memory: Option<std::sync::Arc<crate::bridges::Handle>>,
    #[serde(default)]
    pub unity: UnityState,
    /// Ren'Py default store variables or discovered RPG Maker MV/MZ plugin numbers.
    #[serde(default)]
    pub store: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    pub plugin_limit: bool,
    /// Its other variables that are pinned or locked, by path.
    #[serde(default)]
    pub deep: BTreeMap<String, serde_json::Value>,
    /// Everything it has. Snapshots only contain it if it is on screen and has
    /// changed.
    #[serde(default)]
    pub tree: Option<Tree>,
    pub gold: u64,
    pub actors: BTreeMap<u32, Actor>,
    pub items: BTreeMap<u32, Named<u32>>,
    pub switches: BTreeMap<u32, Named<bool>>,
    pub variables: BTreeMap<u32, Named<serde_json::Value>>,
}

impl GameState {
    /// Replace the game's values and keep what belongs to the trainer.
    pub fn replace(&mut self, snapshot: Self) {
        *self = Self {
            held: std::mem::take(&mut self.held),
            names: std::mem::take(&mut self.names),
            scan: std::mem::take(&mut self.scan),
            memory: self.memory.take(),
            tree: snapshot.tree.or(self.tree.take()),
            ..snapshot
        };
    }

    /// Locks whose value is present in this snapshot but no longer holds.
    pub fn drifted(&self) -> impl Iterator<Item = &LockKey> {
        // Thousands of rows and locks can meet here several times per second.
        let rows: HashMap<_, _> = if self.held.locks.is_empty() {
            HashMap::new()
        } else {
            let rows = self.unity.rows.iter();
            rows.map(|r| ((&*r.group, &*r.id), &*r.value)).collect()
        };
        self.held
            .locks
            .iter()
            .filter(move |(key, edit)| match (key, edit) {
                (LockKey::Unity(action, id), Edit::Unity { kind, value, .. })
                    if action != "scale" =>
                {
                    rows.get(&(&**action, &**id))
                        .is_some_and(|now| !same_text(kind, now, value))
                }
                _ => self.current(key).is_some_and(|now| !same_value(&now, edit)),
            })
            .map(|(key, _)| key)
    }

    /// The edit that would set a value to what it is now. `None` if the game
    /// has no such value.
    pub fn current(&self, key: &LockKey) -> Option<Edit> {
        Some(match key {
            LockKey::Gold => Edit::Gold { value: self.gold },
            LockKey::Actor(id, field) => {
                let actor = self.actors.get(id)?;
                Edit::Actor {
                    id: *id,
                    field: *field,
                    value: match field {
                        ActorField::Level => actor.level.into(),
                        ActorField::Hp => actor.hp.into(),
                        ActorField::Mp => actor.mp.into(),
                        ActorField::Exp => actor.exp,
                        ActorField::Sp => actor.sp?,
                    },
                }
            }
            LockKey::Stat(id, index) => Edit::Stat {
                id: *id,
                index: *index,
                value: *self.actors.get(id)?.stats.get(*index)?,
            },
            LockKey::Item(id) => Edit::Item {
                id: *id,
                value: self.items.get(id)?.value,
            },
            LockKey::Switch(id) => Edit::Switch {
                id: *id,
                value: self.switches.get(id)?.value,
            },
            LockKey::Variable(id) => Edit::Variable {
                id: *id,
                value: self.variables.get(id)?.value.clone(),
            },
            LockKey::Store(key) => Edit::Store {
                key: key.clone(),
                value: self.store.get(key).or(self.deep.get(key))?.clone(),
            },
            LockKey::Unity(action, id) => {
                let (kind, value) = if action == "scale" {
                    ("Float".into(), self.unity.scale.to_string())
                } else {
                    let row = self.unity.row(action, id)?;
                    (row.kind.clone(), row.value.clone())
                };
                Edit::Unity {
                    action: action.clone(),
                    id: id.clone(),
                    kind,
                    value,
                }
            }
        })
    }

    pub fn read_only(&self, key: &LockKey) -> bool {
        match key {
            LockKey::Item(id) => self.items.get(id).is_some_and(|v| v.read_only),
            LockKey::Variable(id) => self.variables.get(id).is_some_and(|v| v.read_only),
            _ => false,
        }
    }

    /// Every value of an RPG Maker or Ren'Py game.
    fn keys(&self) -> impl Iterator<Item = LockKey> {
        use ActorField::{Exp, Hp, Level, Mp};
        [LockKey::Gold]
            .into_iter()
            .chain(self.actors.iter().flat_map(|(&id, actor)| {
                let fields = [Level, Hp, Mp, Exp].map(|field| LockKey::Actor(id, field));
                let stats = (0..actor.stats.len()).map(move |index| LockKey::Stat(id, index));
                let sp = actor.sp.map(|_| LockKey::Actor(id, ActorField::Sp));
                fields.into_iter().chain(sp).chain(stats)
            }))
            .chain(self.items.keys().copied().map(LockKey::Item))
            .chain(self.switches.keys().copied().map(LockKey::Switch))
            .chain(self.variables.keys().copied().map(LockKey::Variable))
            .chain(self.store.keys().cloned().map(LockKey::Store))
    }

    /// Finds a number, or without one records every number and flag.
    pub fn first_scan(&mut self, target: Option<Target>, editable: impl Fn(&LockKey) -> bool) {
        self.scan = Scan {
            undo: None,
            previous: self
                .keys()
                .filter(editable)
                .filter_map(|key| {
                    let (now, flag) = number(&self.current(&key)?)?;
                    target
                        .is_none_or(|t| !flag && t.matches(now))
                        .then_some((key, now))
                })
                .collect(),
            started: true,
        };
    }

    /// Narrows the results. Their current values become the new previous ones.
    pub fn next_scan(&mut self, compare: Compare, target: Option<Target>) {
        let mut results = self.scan.previous.clone();
        results.retain(|key, previous| {
            let Some((now, flag)) = self.current(key).as_ref().and_then(number) else {
                return false;
            };
            let kept = match target {
                Some(target) if compare == Compare::Exact => !flag && target.matches(now),
                _ => now
                    .partial_cmp(previous)
                    .is_some_and(|order| compare.accepts(order)),
            };
            *previous = now;
            kept
        });
        self.scan.undo = Some(std::mem::replace(&mut self.scan.previous, results));
    }

    pub fn back_scan(&mut self) {
        if let Some(previous) = self.scan.undo.take() {
            self.scan.previous = previous;
        }
    }

    /// Only label text crosses the translation boundary, never game values or IDs.
    pub fn labels(&self) -> impl Iterator<Item = &str> {
        self.actors
            .values()
            .map(|a| a.name.as_str())
            .chain(self.items.values().map(|v| v.name.as_str()))
            .chain(self.switches.values().map(|v| v.name.as_str()))
            .chain(self.variables.values().map(|v| v.name.as_str()))
            .chain(self.store.keys().map(String::as_str))
            .chain(self.names.iter().map(String::as_str))
            .chain(self.tree.iter().flat_map(|tree| {
                let found = tree.found.iter().flat_map(|found| &found.rows);
                let rows = tree.open.iter().flat_map(|branch| &branch.rows);
                rows.chain(found).map(|row| row.name.as_str())
            }))
            .chain(self.unity.rows.iter().flat_map(|row| {
                [
                    row.name.as_str(),
                    row.owner.as_str(),
                    row.class_name.as_str(),
                ]
            }))
            .map(str::trim)
            .filter(|name| !name.is_empty())
    }
}

impl UnityState {
    pub fn row(&self, group: &str, id: &str) -> Option<&UnityRow> {
        self.rows.iter().find(|r| r.id == id && r.group == group)
    }
}

/// A numeric value, and whether it is a flag.
fn number(edit: &Edit) -> Option<(f64, bool)> {
    Some(match edit {
        Edit::Gold { value } | Edit::Actor { value, .. } => (*value as f64, false),
        Edit::Stat { value, .. } => (*value as f64, false),
        Edit::Item { value, .. } => (f64::from(*value), false),
        Edit::Switch { value, .. } => (f64::from(*value), true),
        Edit::Variable { value, .. } | Edit::Store { value, .. } => match value.as_bool() {
            Some(flag) => (f64::from(flag), true),
            None => (value.as_f64()?, false),
        },
        Edit::Unity { .. } => return None,
    })
}

/// Whether two edits of the same value set it to the same amount.
pub fn same_value(a: &Edit, b: &Edit) -> bool {
    match (a, b) {
        (Edit::Variable { value: a, .. }, Edit::Variable { value: b, .. })
        | (Edit::Store { value: a, .. }, Edit::Store { value: b, .. }) => same(a, b),
        (Edit::Unity { value: a, .. }, Edit::Unity { kind, value: b, .. }) => same_text(kind, a, b),
        _ => a == b,
    }
}

/// The same for values that bridges send as text.
fn same_text(kind: &str, a: &str, b: &str) -> bool {
    fn equal<T: std::str::FromStr + PartialEq>(a: &str, b: &str) -> bool {
        a.parse::<T>()
            .is_ok_and(|a| b.parse::<T>().is_ok_and(|b| a == b))
    }
    match kind {
        "Float" => equal::<f32>(a, b),
        "Double" => equal::<f64>(a, b),
        "Bool" => a.eq_ignore_ascii_case(b),
        _ => a == b,
    }
}

#[test]
fn locks_survive_snapshots_and_report_drift() {
    let mut state = GameState::default();
    let edits = [
        Edit::Gold { value: 500 },
        Edit::Item { id: 9, value: 1 },
        Edit::Store {
            key: "money".into(),
            value: 5.into(),
        },
        Edit::Unity {
            action: "scale".into(),
            id: String::new(),
            kind: "Float".into(),
            value: "1.2".into(),
        },
    ];
    for edit in edits {
        toggle_lock(&mut state.held.locks, edit);
    }
    let mut snapshot = GameState {
        gold: 499,
        ..Default::default()
    };
    snapshot.store.insert("money".into(), 5.0.into());
    // UE4SS widens the engine's 32-bit float.
    snapshot.unity.scale = 1.2000000476837_f64 as f32;
    state.replace(snapshot);
    // Item 9 is missing from the game, so there is nothing to restore.
    assert_eq!(state.drifted().collect::<Vec<_>>(), [&LockKey::Gold]);
    toggle_lock(&mut state.held.locks, Edit::Gold { value: 1 });
    assert_eq!(state.held.locks.len(), 3);
}

#[test]
fn level_and_exp_locks_are_exclusive() {
    let mut locks = Locks::new();
    for field in [ActorField::Exp, ActorField::Level, ActorField::Hp] {
        toggle_lock(
            &mut locks,
            Edit::Actor {
                id: 1,
                field,
                value: 3,
            },
        );
    }
    assert!(!locks.contains_key(&LockKey::Actor(1, ActorField::Exp)));
    assert_eq!(locks.len(), 2);
}

#[test]
fn scans_narrow_down_by_change() {
    use serde_json::json;
    fn named<T>(value: T) -> Named<T> {
        Named {
            name: String::new(),
            value,
            read_only: false,
        }
    }
    let mut state = GameState {
        gold: 100,
        ..Default::default()
    };
    state.actors.insert(1, Actor::default());
    state.items.insert(1, named(100));
    state.switches.insert(1, named(false));
    for (id, value) in [json!(100), json!(99.6), json!("100"), json!(true), json!(7)]
        .into_iter()
        .enumerate()
    {
        state.variables.insert(id as u32, named(value));
    }
    let found = |state: &GameState| state.scan.previous.keys().cloned().collect::<Vec<_>>();
    let variable = LockKey::Variable;
    state.first_scan(Target::parse("100"), |_| true);
    assert_eq!(
        found(&state),
        [LockKey::Gold, LockKey::Item(1), variable(0), variable(1)]
    );
    // Snapshots keep the results. A lost value drops out at the next scan.
    let mut snapshot = GameState {
        gold: 90,
        ..Default::default()
    };
    snapshot.items.insert(1, named(110));
    snapshot.variables.insert(0, named(json!(100)));
    state.replace(snapshot);
    assert_eq!(state.scan.previous[&LockKey::Gold], 100.);
    state.next_scan(Compare::Changed, None);
    assert_eq!(found(&state), [LockKey::Gold, LockKey::Item(1)]);
    state.back_scan();
    assert_eq!(found(&state).len(), 4);
    assert_eq!(state.gold, 90);
    assert_eq!(state.scan.previous[&LockKey::Gold], 100.);
    state.next_scan(Compare::Exact, Target::parse("999"));
    assert!(found(&state).is_empty());
    state.back_scan();
    assert!(state.scan.undo.is_none());
    state.next_scan(Compare::Changed, None);
    assert_eq!(found(&state), [LockKey::Gold, LockKey::Item(1)]);
    // The baseline has moved to the current values.
    assert_eq!(state.scan.previous[&LockKey::Gold], 90.);
    state.next_scan(Compare::Unchanged, None);
    assert_eq!(found(&state).len(), 2);
    state.gold = 80;
    state.next_scan(Compare::Decreased, None);
    assert_eq!(found(&state), [LockKey::Gold]);

    // Without a number, flags are searched too.
    state.switches.insert(1, named(false));
    state.first_scan(None, |key| *key != LockKey::Gold);
    assert!(state.scan.undo.is_none());
    assert_eq!(
        found(&state),
        [LockKey::Item(1), LockKey::Switch(1), variable(0)]
    );
    state.switches.insert(1, named(true));
    state.next_scan(Compare::Increased, None);
    assert_eq!(found(&state), [LockKey::Switch(1)]);
    state.next_scan(Compare::Exact, Target::parse("1"));
    assert!(found(&state).is_empty() && state.scan.started);
}
