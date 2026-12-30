//! Lists, searches, edits and locks values. Knows nothing about the engine.
#![cfg_attr(not(windows), allow(dead_code))]
use serde_json::{Value as Json, json};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Rows of a search, of which there can be more.
const SHOWN: usize = 500;
/// Rows of the inspector.
const LISTED: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Bool,
    SByte,
    Byte,
    Short,
    UShort,
    Int,
    UInt,
    Long,
    Float,
    Double,
}

impl Kind {
    /// From the engine's own name of a type.
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "bool" => Self::Bool,
            "char" | "signed char" => Self::SByte,
            "unsigned char" => Self::Byte,
            "short" => Self::Short,
            "unsigned short" => Self::UShort,
            "int" | "long" => Self::Int,
            "unsigned int" | "unsigned long" => Self::UInt,
            "__int64" => Self::Long,
            "float" => Self::Float,
            "double" => Self::Double,
            _ => return None,
        })
    }

    fn label(self) -> &'static str {
        match self {
            Self::Bool => "Bool",
            Self::SByte => "SByte",
            Self::Byte => "Byte",
            Self::Short => "Short",
            Self::UShort => "UShort",
            Self::Int => "Int",
            Self::UInt => "UInt",
            Self::Long => "Long",
            Self::Float => "Float",
            Self::Double => "Double",
        }
    }

    pub fn decode(self, bytes: [u8; 8]) -> Value {
        let [a, b, c, d, ..] = bytes;
        match self {
            Self::Bool => Value::Bool(a != 0),
            Self::SByte => Value::Whole((a as i8).into()),
            Self::Byte => Value::Whole(a.into()),
            Self::Short => Value::Whole(i16::from_le_bytes([a, b]).into()),
            Self::UShort => Value::Whole(u16::from_le_bytes([a, b]).into()),
            Self::Int => Value::Whole(i32::from_le_bytes([a, b, c, d]).into()),
            Self::UInt => Value::Whole(u32::from_le_bytes([a, b, c, d]).into()),
            Self::Long => Value::Whole(i64::from_le_bytes(bytes)),
            Self::Float => Value::Float(f32::from_le_bytes([a, b, c, d])),
            Self::Double => Value::Double(f64::from_le_bytes(bytes)),
        }
    }

    /// Only text which this type can hold exactly.
    pub fn parse(self, text: &str) -> Option<Value> {
        let text = text.trim();
        let whole = |low: i64, high: i64| {
            let n: i64 = text.parse().ok()?;
            (low..=high).contains(&n).then_some(Value::Whole(n))
        };
        match self {
            Self::Bool if text.eq_ignore_ascii_case("true") => Some(Value::Bool(true)),
            Self::Bool if text.eq_ignore_ascii_case("false") => Some(Value::Bool(false)),
            Self::Bool => None,
            Self::SByte => whole(i8::MIN.into(), i8::MAX.into()),
            Self::Byte => whole(0, u8::MAX.into()),
            Self::Short => whole(i16::MIN.into(), i16::MAX.into()),
            Self::UShort => whole(0, u16::MAX.into()),
            Self::Int => whole(i32::MIN.into(), i32::MAX.into()),
            Self::UInt => whole(0, u32::MAX.into()),
            Self::Long => whole(i64::MIN, i64::MAX),
            Self::Float => {
                let n = text.parse().ok().filter(|n: &f32| n.is_finite());
                n.map(Value::Float)
            }
            Self::Double => {
                let n = text.parse().ok().filter(|n: &f64| n.is_finite());
                n.map(Value::Double)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    Whole(i64),
    Float(f32),
    Double(f64),
}

impl Value {
    pub fn encode(self) -> [u8; 8] {
        let mut bytes = [0; 8];
        match self {
            Self::Bool(v) => bytes[0] = v.into(),
            // Smaller types are the first bytes of it.
            Self::Whole(v) => bytes = v.to_le_bytes(),
            Self::Float(v) => bytes[..4].copy_from_slice(&v.to_le_bytes()),
            Self::Double(v) => bytes = v.to_le_bytes(),
        }
        bytes
    }

    pub fn text(self) -> String {
        match self {
            Self::Bool(v) => v.to_string(),
            Self::Whole(v) => v.to_string(),
            Self::Float(v) => v.to_string(),
            Self::Double(v) => v.to_string(),
        }
    }

    fn number(self) -> f64 {
        match self {
            Self::Bool(v) => f64::from(u8::from(v)),
            Self::Whole(v) => v as f64,
            Self::Float(v) => v.into(),
            Self::Double(v) => v,
        }
    }
}

/// How the engine is asked for a value.
#[derive(Clone, Copy, Debug)]
pub enum Place {
    Property(usize),
    /// Number of a skill that has no property.
    Skill(i32),
}

/// A value of one component of the player.
#[derive(Clone, Debug)]
pub struct Field {
    pub class: String,
    pub name: String,
    pub kind: Kind,
    pub object: usize,
    pub place: Place,
}

impl Field {
    /// There is one component of each class, so this also is the lasting path.
    fn id(&self) -> String {
        format!("{}.{}", self.class, self.name)
    }

    fn character(&self) -> bool {
        self.class.starts_with("gCSkills")
    }
}

/// The game, at a moment at which it can be asked.
pub trait World {
    /// New fields if the player or one of its components changed.
    fn fields(&mut self) -> Result<Option<Vec<Field>>, &'static str>;
    fn read(&self, field: &Field) -> Option<Value>;
    /// False if the property cannot be set.
    fn write(&self, field: &Field, value: Value) -> bool;
}

struct Lock {
    kind: String,
    text: String,
    /// What the game made of our value, in case it limits it.
    stored: Option<Value>,
}

#[derive(Clone, Default)]
struct Results {
    ids: Vec<(String, Value)>,
}

enum Goal {
    Any,
    Number(f64, f64),
    Changed,
    Unchanged,
    Increased,
    Decreased,
}

impl Goal {
    /// 100 finds 99.6 and 25.5 finds 25.52, as games round what they show.
    fn number(text: &str) -> Option<Self> {
        let number: f64 = text.parse().ok().filter(|n: &f64| n.is_finite())?;
        let digits = text.split_once('.').map_or(0, |(_, rest)| rest.len());
        Some(Self::Number(number, 0.5 * 0.1f64.powi(digits as i32)))
    }

    fn meets(&self, now: Value, last: Option<Value>) -> bool {
        let against = |f: fn(f64, f64) -> bool| last.is_some_and(|l| f(now.number(), l.number()));
        match *self {
            Self::Any => true,
            Self::Number(goal, near) => match now {
                Value::Float(_) | Value::Double(_) => (now.number() - goal).abs() <= near,
                Value::Whole(_) => now.number() == goal,
                Value::Bool(_) => false,
            },
            Self::Changed => against(|a, b| a != b),
            Self::Unchanged => against(|a, b| a == b),
            Self::Increased => against(|a, b| a > b),
            Self::Decreased => against(|a, b| a < b),
        }
    }
}

#[derive(Default)]
pub struct Bridge {
    fields: Vec<Field>,
    index: HashMap<String, usize>,
    view: String,
    filter: String,
    tracks: BTreeMap<String, ()>,
    locks: BTreeMap<(String, String), Lock>,
    found: Results,
    undo: Option<Results>,
    /// Why there are no values, and what went wrong with the last command.
    missing: &'static str,
    message: String,
}

impl Bridge {
    /// Runs commands and holds locks.
    pub fn step(&mut self, world: &mut dyn World, commands: &[String]) {
        match world.fields() {
            Ok(None) => self.missing = "",
            Ok(Some(fields)) => {
                self.missing = "";
                self.index = fields
                    .iter()
                    .enumerate()
                    .map(|(i, f)| (f.id(), i))
                    .collect();
                self.fields = fields;
                for lock in self.locks.values_mut() {
                    lock.stored = None;
                }
            }
            Err(reason) => {
                self.missing = reason;
                self.fields.clear();
                self.index.clear();
            }
        }
        for line in commands {
            if let Ok(command) = serde_json::from_str(line) {
                self.command(world, &command);
            }
        }
        for ((_, id), lock) in &mut self.locks {
            let Some(field) = self.index.get(id).map(|i| &self.fields[*i]) else {
                continue;
            };
            if field.kind.label() != lock.kind {
                continue;
            }
            let (Some(goal), Some(now)) = (field.kind.parse(&lock.text), world.read(field)) else {
                continue;
            };
            if now != goal && Some(now) != lock.stored && world.write(field, goal) {
                lock.stored = world.read(field);
            }
        }
    }

    fn command(&mut self, world: &dyn World, command: &Json) {
        let text = |key: &str| command[key].as_str().unwrap_or_default();
        if command["cmd"] == "set_speed" {
            return;
        }
        if command["type"] != "unity" {
            return;
        }
        let (action, id, kind, value) = (text("action"), text("id"), text("kind"), text("value"));
        match action {
            "view" => return id.clone_into(&mut self.view),
            "track" => {
                self.tracks.insert(id.into(), ());
                return;
            }
            "untrack" => {
                self.tracks.remove(id);
                return;
            }
            _ => (),
        }
        if let Some(op) = command["op"].as_str() {
            let key = (action.to_owned(), id.to_owned());
            if op == "lock" {
                let lock = Lock {
                    kind: kind.into(),
                    text: value.into(),
                    stored: None,
                };
                self.locks.insert(key, lock);
            } else {
                self.locks.remove(&key);
            }
            return;
        }
        self.message.clear();
        match action {
            "scan" => (),
            "class" => id.trim().to_lowercase().clone_into(&mut self.filter),
            "find" => {
                self.undo = None;
                self.found = Results::default();
                let goal = if value.is_empty() {
                    Some(Goal::Any)
                } else {
                    Goal::number(value)
                };
                match goal {
                    Some(goal) => self.found = self.search(world, &goal, None),
                    None => self.message = "Enter a number.".into(),
                }
            }
            "filter" => {
                let goal = match kind {
                    "changed" => Some(Goal::Changed),
                    "unchanged" => Some(Goal::Unchanged),
                    "increased" => Some(Goal::Increased),
                    "decreased" => Some(Goal::Decreased),
                    _ => Goal::number(value),
                };
                match goal {
                    Some(goal) => {
                        let next = self.search(world, &goal, Some(&self.found));
                        self.undo = Some(std::mem::replace(&mut self.found, next));
                    }
                    None => self.message = "Enter a number.".into(),
                }
            }
            "back" => {
                if let Some(old) = self.undo.take() {
                    self.found = old;
                }
            }
            "clear" => {
                self.undo = None;
                self.found = Results::default();
            }
            "scale" => self.message = "The speed of this game cannot be changed.".into(),
            _ => self.message = self.write(world, id, value).err().unwrap_or_default(),
        }
    }

    fn write(&self, world: &dyn World, id: &str, text: &str) -> Result<(), String> {
        let field = self
            .index
            .get(id)
            .map(|i| &self.fields[*i])
            .ok_or("This value is not there right now. Load a save first.")?;
        let value = field
            .kind
            .parse(text)
            .ok_or_else(|| format!("{} cannot hold {text}.", field.name))?;
        let before = world.read(field).ok_or("This value cannot be read.")?;
        if !world.write(field, value) {
            return Err(format!("{} is read-only.", field.name));
        }
        match world.read(field) {
            Some(after) if after == value => Ok(()),
            Some(after) if after != before => Err(format!(
                "The game limited {} to {}.",
                field.name,
                after.text()
            )),
            _ => Err(format!("The game did not accept this {}.", field.name)),
        }
    }

    fn search(&self, world: &dyn World, goal: &Goal, from: Option<&Results>) -> Results {
        let ids = match from {
            None => self
                .fields
                .iter()
                .filter_map(|f| {
                    let now = world.read(f)?;
                    goal.meets(now, None).then(|| (f.id(), now))
                })
                .collect(),
            Some(from) => from
                .ids
                .iter()
                .filter_map(|(id, last)| {
                    let now = world.read(&self.fields[*self.index.get(id)?])?;
                    goal.meets(now, Some(*last)).then(|| (id.clone(), now))
                })
                .collect(),
        };
        Results { ids }
    }

    pub fn snapshot(&self, world: &dyn World) -> String {
        let mut rows = Vec::new();
        let mut seen = HashSet::new();
        let mut add = |group: &str, field: &Field, last: Option<Value>| {
            let id = field.id();
            let Some(value) = world.read(field) else {
                return;
            };
            if !seen.insert((group.to_owned(), id.clone())) {
                return;
            }
            rows.push(json!({
                "id": id, "group": group, "owner": "Player", "className": field.class,
                "instance": 0, "name": field.name, "kind": field.kind.label(),
                "value": value.text(), "previous": last.map(Value::text),
            }));
        };
        let get = |id: &str| self.index.get(id).map(|i| &self.fields[*i]);
        // Pinned and locked values are sent whichever page is open.
        for field in self.tracks.keys().filter_map(|id| get(id)) {
            add("path", field, None);
        }
        for (action, id) in self.locks.keys() {
            if let Some(field) = get(id) {
                add(action, field, None);
            }
        }
        match self.view.as_str() {
            "" | "global" => {
                for field in self.fields.iter().filter(|f| f.character()) {
                    add("global", field, None);
                }
            }
            "field" => {
                let wanted = |f: &&Field| {
                    self.filter.is_empty() || f.id().to_lowercase().contains(&self.filter)
                };
                for field in self.fields.iter().filter(wanted).take(LISTED) {
                    add("field", field, None);
                }
            }
            "match" => {
                for (id, last) in self.found.ids.iter().take(SHOWN) {
                    if let Some(field) = get(id) {
                        add("match", field, Some(*last));
                    }
                }
            }
            _ => (),
        }
        let message = if self.message.is_empty() {
            self.missing
        } else {
            &self.message
        };
        json!({"type": "unity", "unity": {
            "speed_available": false, "scale": 1.0, "matches": self.found.ids.len(),
            "can_back": self.undo.is_some(), "searching": false, "message": message, "rows": rows,
        }})
        .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Two components. Setting more than 100 strength is limited, and "Level"
    /// is read-only.
    struct Fake {
        values: RefCell<Vec<Value>>,
        fresh: bool,
        loaded: bool,
    }

    const FIELDS: [(&str, &str, Kind); 4] = [
        ("gCSkillsPlayer_PS", "Strength", Kind::Int),
        ("gCSkillsPlayer_PS", "Level", Kind::Int),
        ("gCNavigation_PS", "Speed", Kind::Float),
        ("gCNavigation_PS", "Enabled", Kind::Bool),
    ];

    fn slot(field: &Field) -> usize {
        match field.place {
            Place::Property(at) => at,
            Place::Skill(_) => unreachable!(),
        }
    }

    impl World for Fake {
        fn fields(&mut self) -> Result<Option<Vec<Field>>, &'static str> {
            if !self.loaded {
                self.fresh = true;
                return Err("Load a save.");
            }
            if !std::mem::take(&mut self.fresh) {
                return Ok(None);
            }
            let field = |(at, (class, name, kind)): (usize, (&str, &str, Kind))| Field {
                class: class.into(),
                name: name.into(),
                kind,
                object: 0,
                place: Place::Property(at),
            };
            Ok(Some(FIELDS.into_iter().enumerate().map(field).collect()))
        }

        fn read(&self, field: &Field) -> Option<Value> {
            Some(self.values.borrow()[slot(field)])
        }

        fn write(&self, field: &Field, value: Value) -> bool {
            let value = match value {
                Value::Whole(n) if field.name == "Strength" => Value::Whole(n.min(100)),
                other => other,
            };
            if field.name != "Level" {
                self.values.borrow_mut()[slot(field)] = value;
            }
            field.name != "Level"
        }
    }

    fn start() -> (Bridge, Fake) {
        let values = vec![
            Value::Whole(20),
            Value::Whole(20),
            Value::Float(19.6),
            Value::Bool(true),
        ];
        let fake = Fake {
            values: RefCell::new(values),
            fresh: true,
            loaded: true,
        };
        (Bridge::default(), fake)
    }

    fn run(bridge: &mut Bridge, fake: &mut Fake, command: Json) -> Json {
        bridge.step(fake, &[command.to_string()]);
        serde_json::from_str::<Json>(&bridge.snapshot(fake)).unwrap()["unity"].clone()
    }

    fn act(action: &str, id: &str, kind: &str, value: &str) -> Json {
        json!({"type": "unity", "action": action, "id": id, "kind": kind, "value": value})
    }

    fn names(state: &Json) -> Vec<&str> {
        let rows = state["rows"].as_array().unwrap();
        rows.iter().map(|r| r["name"].as_str().unwrap()).collect()
    }

    #[test]
    fn pages_filter_and_edits() {
        let (mut bridge, mut fake) = start();
        let state = run(&mut bridge, &mut fake, act("view", "global", "", ""));
        assert_eq!(names(&state), ["Strength", "Level"]);
        run(&mut bridge, &mut fake, act("view", "field", "", ""));
        let state = run(&mut bridge, &mut fake, act("class", "NAVI", "", ""));
        assert_eq!(names(&state), ["Speed", "Enabled"]);

        let strength = "gCSkillsPlayer_PS.Strength";
        let state = run(&mut bridge, &mut fake, act("global", strength, "Int", "55"));
        assert_eq!(state["message"], "");
        assert_eq!(fake.values.borrow()[0], Value::Whole(55));
        let state = run(&mut bridge, &mut fake, act("path", strength, "Int", "500"));
        assert_eq!(state["message"], "The game limited Strength to 100.");
        let state = run(&mut bridge, &mut fake, act("path", strength, "Int", "1.5"));
        assert_eq!(state["message"], "Strength cannot hold 1.5.");
        let level = act("global", "gCSkillsPlayer_PS.Level", "Int", "3");
        let state = run(&mut bridge, &mut fake, level);
        assert_eq!(state["message"], "Level is read-only.");
    }

    #[test]
    fn searches_narrow_and_go_back() {
        let (mut bridge, mut fake) = start();
        run(&mut bridge, &mut fake, act("view", "match", "", ""));
        let state = run(&mut bridge, &mut fake, act("find", "", "All", "20"));
        assert_eq!(names(&state), ["Strength", "Level", "Speed"]);
        fake.values.borrow_mut()[0] = Value::Whole(25);
        let state = run(&mut bridge, &mut fake, act("filter", "", "increased", ""));
        assert_eq!(names(&state), ["Strength"]);
        assert_eq!(state["can_back"], true);
        let state = run(&mut bridge, &mut fake, act("back", "", "", ""));
        assert_eq!(state["matches"], 3);
        assert_eq!(state["rows"][0]["previous"], "20");
        let state = run(&mut bridge, &mut fake, act("find", "", "", ""));
        assert_eq!(state["matches"], 4);
    }

    #[test]
    fn locks_hold_accept_limits_and_survive_a_load() {
        let (mut bridge, mut fake) = start();
        let id = "gCSkillsPlayer_PS.Strength";
        let mut lock = act("path", id, "Int", "500");
        lock["op"] = "lock".into();
        let state = run(&mut bridge, &mut fake, lock.clone());
        assert_eq!(state["rows"][0]["value"], "100");
        assert_eq!(state["message"], "");
        fake.values.borrow_mut()[0] = Value::Whole(1);
        bridge.step(&mut fake, &[]);
        assert_eq!(fake.values.borrow()[0], Value::Whole(100));

        fake.loaded = false;
        bridge.step(&mut fake, &[]);
        assert!(bridge.snapshot(&fake).contains("Load a save."));
        fake.loaded = true;
        fake.values.borrow_mut()[0] = Value::Whole(2);
        bridge.step(&mut fake, &[]);
        assert_eq!(fake.values.borrow()[0], Value::Whole(100));
        lock["op"] = "unlock".into();
        run(&mut bridge, &mut fake, lock);
        fake.values.borrow_mut()[0] = Value::Whole(2);
        bridge.step(&mut fake, &[]);
        assert_eq!(fake.values.borrow()[0], Value::Whole(2));
    }

    #[test]
    fn types_keep_their_range() {
        assert_eq!(Kind::Byte.parse("256"), None);
        assert_eq!(Kind::Float.parse("inf"), None);
        for (kind, text) in [
            (Kind::SByte, "-5"),
            (Kind::UShort, "65535"),
            (Kind::Int, "-744433"),
            (Kind::UInt, "4294967295"),
            (Kind::Long, "-123456789012"),
            (Kind::Float, "12.5"),
            (Kind::Double, "-0.1"),
            (Kind::Bool, "true"),
        ] {
            let value = kind.parse(text).unwrap();
            assert_eq!(kind.decode(value.encode()).text(), text);
        }
    }
}
