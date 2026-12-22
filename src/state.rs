use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

pub type SharedState = Arc<Mutex<GameState>>;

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
            .map(str::trim)
            .filter(|name| !name.is_empty())
    }
}
