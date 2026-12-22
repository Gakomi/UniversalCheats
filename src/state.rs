use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

pub type SharedState = Arc<Mutex<GameState>>;

#[derive(Deserialize, Serialize, Clone)]
pub struct UnityRow {
    pub id: String,
    pub group: String,
    pub owner: String,
    #[serde(rename = "className")]
    pub class_name: String,
    pub instance: i32,
    pub name: String,
    pub kind: String,
    pub value: String,
}

#[derive(Default, Deserialize, Serialize)]
pub struct UnityState {
    pub scale: f32,
    pub rows: Vec<UnityRow>,
    pub message: String,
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
    /// Only label text crosses the translation boundary, never game values or IDs.
    pub fn labels(&self) -> impl Iterator<Item = &str> {
        self.actors
            .values()
            .map(|a| a.name.as_str())
            .chain(self.items.values().map(|v| v.name.as_str()))
            .chain(self.switches.values().map(|v| v.name.as_str()))
            .chain(self.variables.values().map(|v| v.name.as_str()))
            .chain(self.store.keys().map(String::as_str))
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
