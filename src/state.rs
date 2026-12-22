use crate::bridges::Edit;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
};

pub type SharedState = Arc<Mutex<GameState>>;

/// Identifies one editable value, independent of what it is set to.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum LockKey {
    Gold,
    Actor(u32, &'static str),
    Stat(u32, usize),
    Item(u32),
    Switch(u32),
    Variable(u32),
    Store(String),
    /// Bridge action (scale, pref, field, global) and row ID.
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
    // Level and EXP derive from each other. Holding both could fight forever.
    match key {
        LockKey::Actor(id, "level") => locks.remove(&LockKey::Actor(id, "exp")),
        LockKey::Actor(id, "exp") => locks.remove(&LockKey::Actor(id, "level")),
        _ => None,
    };
    locks.insert(key, edit);
}

/// JavaScript has no integer/float distinction, so 5 and 5.0 are equal here.
fn same(a: &Value, b: &Value) -> bool {
    a == b || matches!((a.as_f64(), b.as_f64()), (Some(a), Some(b)) if a == b)
}

#[derive(Deserialize, Serialize, Clone)]
pub struct UnityRow {
    pub id: String,
    pub group: String,
    pub owner: String,
    #[serde(rename = "className")]
    pub class_name: String,
    pub instance: i64,
    pub name: String,
    pub kind: String,
    pub value: String,
}

#[derive(Default, Deserialize, Serialize)]
pub struct UnityState {
    pub scale: f32,
    pub rows: Vec<UnityRow>,
    pub message: String,
    /// Results of the value search, of which only the first are in `rows`.
    #[serde(default)]
    pub matches: usize,
    #[serde(default)]
    pub searching: bool,
}

#[derive(Default, Deserialize, Serialize)]
pub struct Actor {
    pub name: String,
    pub level: u32,
    pub hp: u32,
    pub mp: u32,
    pub exp: u64,
    pub stats: [i64; 8],
}

#[derive(Deserialize, Serialize)]
pub struct Named<T> {
    pub name: String,
    pub value: T,
}

#[derive(Default, Deserialize, Serialize)]
pub struct GameState {
    /// Trainer-side only. Snapshots from the game never contain locks.
    #[serde(skip)]
    pub locks: Locks,
    /// Database names on screen, for translation. WOLF RPG only.
    #[serde(skip)]
    pub names: Vec<String>,
    #[serde(default)]
    pub unity: UnityState,
    #[serde(default)]
    pub store: BTreeMap<String, serde_json::Value>,
    pub gold: u64,
    pub actors: BTreeMap<u32, Actor>,
    pub items: BTreeMap<u32, Named<u32>>,
    pub switches: BTreeMap<u32, Named<bool>>,
    pub variables: BTreeMap<u32, Named<serde_json::Value>>,
}

impl GameState {
    /// Replace the game's values while keeping the user's locks.
    pub fn replace(&mut self, snapshot: Self) {
        let locks = std::mem::take(&mut self.locks);
        *self = Self { locks, ..snapshot };
    }

    /// Locks whose value is present in this snapshot but no longer holds.
    pub fn drifted(&self) -> impl Iterator<Item = &LockKey> {
        self.locks
            .iter()
            .filter(|(_, edit)| self.holds(edit) == Some(false))
            .map(|(key, _)| key)
    }

    fn holds(&self, edit: &LockedValue) -> Option<bool> {
        Some(match edit {
            Edit::Gold { value } => self.gold == *value,
            Edit::Actor { id, field, value } => {
                let actor = self.actors.get(id)?;
                *value
                    == match *field {
                        "level" => actor.level.into(),
                        "hp" => actor.hp.into(),
                        "mp" => actor.mp.into(),
                        _ => actor.exp,
                    }
            }
            Edit::Stat { id, index, value } => self.actors.get(id)?.stats.get(*index)? == value,
            Edit::Item { id, value } => self.items.get(id)?.value == *value,
            Edit::Switch { id, value } => self.switches.get(id)?.value == *value,
            Edit::Variable { id, value } => same(&self.variables.get(id)?.value, value),
            Edit::Store { key, value } => same(self.store.get(key)?, value),
            Edit::Unity {
                action,
                id,
                kind,
                value,
            } => {
                if action == "scale" {
                    return Some(value.parse() == Ok(self.unity.scale));
                }
                let row = self
                    .unity
                    .rows
                    .iter()
                    .find(|r| r.id == *id && r.group == *action)?;
                match kind.as_str() {
                    "Float" => value.parse::<f32>().ok()? == row.value.parse::<f32>().ok()?,
                    "Double" => value.parse::<f64>().ok()? == row.value.parse::<f64>().ok()?,
                    "Bool" => value.eq_ignore_ascii_case(&row.value),
                    _ => *value == row.value,
                }
            }
        })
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
        toggle_lock(&mut state.locks, edit);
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
    toggle_lock(&mut state.locks, Edit::Gold { value: 1 });
    assert_eq!(state.locks.len(), 3);
}

#[test]
fn level_and_exp_locks_are_exclusive() {
    let mut locks = Locks::new();
    for field in ["exp", "level", "hp"] {
        toggle_lock(
            &mut locks,
            Edit::Actor {
                id: 1,
                field,
                value: 3,
            },
        );
    }
    assert!(!locks.contains_key(&LockKey::Actor(1, "exp")));
    assert_eq!(locks.len(), 2);
}
