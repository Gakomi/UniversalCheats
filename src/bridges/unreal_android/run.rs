//! Answers the trainer about one running game, in the same way as the mod for
//! Unreal games on a computer: bridges_src/unreal/Scripts/main.lua.
use super::{
    calls::Calls,
    memory::Hook,
    objects::Object,
    values::{self, Extent, GONE, Game, Leaf, Slot},
    world::{RANKS, Runtime},
};
use crate::{
    bridges::generic_memory::remote::Remote,
    scan::{Goal, Names, Report, Request, Sample, Scope, Step},
    state::{Access, MATCH, Method, Opened, PATH, Part, UnityRow, UnityState, World},
};
use futures_util::{FutureExt, SinkExt, StreamExt};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque, btree_map::Entry},
    ops::Range,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};
use tokio::io::DuplexStream;
use tokio_util::codec::{Framed, LinesCodec};

const TICK: Duration = Duration::from_millis(80);
/// Snapshots with many rows are sent less often.
const SHOW: Duration = Duration::from_millis(320);
const LONG: Duration = Duration::from_millis(1000);
/// How often the list of objects is read, unless that takes long.
const LOOK: Duration = Duration::from_millis(1200);
/// While a game loads, it is looked at this often.
const RETRY: Duration = Duration::from_millis(1500);
const MAX_OBJECTS: usize = 128;
const MAX_ROWS: usize = 4096;
/// Values that a search records, unless the trainer asks for another number.
const RECORDED: usize = 200_000;
const MOST: usize = 500_000;
const SHOWN: usize = 2000;
const MAX_PARTS: usize = 400;
/// References are followed this far from the objects of the player.
const STEPS: usize = 3;
/// Objects per step of a search, and results per step of the next one.
const BATCH: usize = 256;
const VALUES: usize = 20_000;
/// Locks which are written in every frame of the game.
const STANDING: usize = 64;

#[derive(Deserialize)]
pub(super) struct Command {
    #[serde(default)]
    op: Option<String>,
    #[serde(default)]
    cmd: String,
    #[serde(default)]
    action: String,
    #[serde(default)]
    id: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    value: String,
    #[serde(default)]
    speed: f32,
}

/// A value that a search has found. Its object is looked up again for every use.
#[derive(Clone)]
struct Candidate {
    slot: Slot,
    /// What it was at the last scan.
    last: Sample,
    /// Whether it matched. Others belong to an object of which another value did.
    hit: bool,
}

enum Batch {
    /// Objects of the player and how far away from them these are.
    Near(Vec<Object>, usize),
    /// Everything else, which is sorted now.
    Rest,
    Objects(Vec<Object>),
    /// Some of the candidates.
    Found(Range<usize>),
}

/// A running scan. The candidates of the one before stay until it is done.
struct Job {
    queue: VecDeque<Batch>,
    kept: Vec<Candidate>,
    request: Request,
    goal: Goal,
    names: Names,
    limit: usize,
    seen: HashSet<u64>,
    /// Numbers of the objects that stay.
    owners: HashSet<i64>,
    lost: usize,
    done: usize,
    total: usize,
}

/// A pinned value: `[Object/]Class.Property`. " [2]" at the end means the second
/// object of this class.
struct Track {
    owner: Option<String>,
    class: String,
    name: String,
    index: usize,
    slot: Option<Slot>,
}

impl Track {
    fn parse(path: &str) -> Option<Self> {
        let numbered = path.strip_suffix(']').and_then(|p| p.rsplit_once(" ["));
        let numbered = numbered.and_then(|(rest, n)| Some((rest, n.parse().ok()?)));
        let (rest, index) = numbered.unwrap_or((path, 1));
        // A key of a map can contain dots and slashes.
        let (class, name) = rest.split_once('.')?;
        let (owner, class) = match class.rsplit_once('/') {
            Some((owner, class)) => (Some(owner.to_owned()), class),
            None => (None, class),
        };
        (!class.is_empty() && !name.is_empty() && index > 0).then(|| Self {
            owner,
            class: class.into(),
            name: name.into(),
            index,
            slot: None,
        })
    }
}

struct Lock {
    kind: String,
    value: String,
    /// None for the speed, and for a path that leads to nothing yet.
    slot: Option<Slot>,
}

type Key = (String, String);

pub(super) struct Engine {
    pub game: Runtime,
    pub calls: Calls,
    view: String,
    /// An additional class whose objects are listed.
    class: String,
    listed: Vec<Slot>,
    slots: HashMap<Key, Slot>,
    filter: String,
    opened: Option<Object>,
    methods: Vec<(u64, Method)>,
    tracks: BTreeMap<String, Track>,
    locks: BTreeMap<Key, Lock>,
    standing: Vec<u8>,
    found: Vec<Candidate>,
    undo: Option<(Vec<Candidate>, Report)>,
    /// The results which the trainer knows, by ID and in their order.
    shown: HashMap<String, usize>,
    rows: Vec<usize>,
    report: Report,
    job: Option<Job>,
    speed: Option<f32>,
    /// The object whose time was changed, and its own factor.
    original: Option<(Object, f32)>,
    message: String,
}

impl Engine {
    pub fn new(game: Runtime) -> Self {
        Self {
            game,
            calls: Calls::default(),
            view: String::new(),
            class: String::new(),
            listed: Vec::new(),
            slots: HashMap::new(),
            filter: String::new(),
            opened: None,
            methods: Vec::new(),
            tracks: BTreeMap::new(),
            locks: BTreeMap::new(),
            standing: Vec::new(),
            found: Vec::new(),
            undo: None,
            shown: HashMap::new(),
            rows: Vec::new(),
            report: Report {
                engine: "Unreal Engine".into(),
                run: format!("{:x}", since_1970().as_nanos()),
                ..Default::default()
            },
            job: None,
            speed: None,
            original: None,
            message: String::new(),
        }
    }

    /// Lists the values of the open tab again.
    fn scan(&mut self) {
        let mut groups: Vec<(&str, Vec<Object>)> = Vec::new();
        match self.view.as_str() {
            "global" => groups.push(("global", self.game.globals())),
            "field" => {
                let class = self.class.clone();
                let mut list: Vec<Object> = Vec::new();
                for class in [&class, "PlayerController", "PlayerState", "Pawn"] {
                    if !class.is_empty() {
                        list.extend(self.game.instances(class));
                    }
                }
                groups.push(("field", list));
            }
            "world" => groups.push(("world", self.opened.into_iter().collect())),
            _ => (),
        }
        self.listed.clear();
        self.slots.clear();
        for (group, mut list) in groups {
            let mut seen = HashSet::new();
            list.retain(|object| seen.insert(object.address));
            if list.len() > MAX_OBJECTS {
                list.truncate(MAX_OBJECTS);
                self.message = "Showing the first 128 objects. Try a more specific class.".into();
            }
            let owners: Vec<_> = list.iter().map(|o| self.game.owner(o)).collect();
            let all = group == "world";
            let mut found = Vec::new();
            let (plans, mut game) = self.game.parts();
            let extent = if all { Extent::All } else { Extent::Game };
            plans.walk(&mut game, &owners, extent, None, |slot, _| {
                // References are only of use where they can be followed.
                if all || !matches!(slot.leaf.kind(), "Object" | "Reference") {
                    found.push(slot);
                }
                found.len() < MAX_ROWS
            });
            // All values of an object behind each other, also those of its lists.
            let order: HashMap<i64, usize> = owners
                .iter()
                .enumerate()
                .map(|(i, o)| (o.number, i))
                .collect();
            found.sort_by_key(|slot| order[&slot.owner.number]);
            for slot in &found {
                self.slots.insert((group.into(), slot.id()), slot.clone());
            }
            self.listed = found;
        }
    }

    fn open(&mut self, object: Option<Object>) {
        self.opened = object;
        self.methods = match object {
            Some(object) => self.calls.methods(&mut self.game, object.class),
            None => Vec::new(),
        };
        if self.view == "world" {
            self.scan();
        }
    }

    fn slot(&mut self, action: &str, id: &str) -> Result<Slot, String> {
        let key = (action.to_owned(), id.to_owned());
        let slot = match action {
            PATH => self.tracks.get(id).and_then(|track| track.slot.as_ref()),
            MATCH => {
                let found = self.shown.get(id).and_then(|i| self.found.get(*i));
                found.map(|candidate| &candidate.slot)
            }
            _ => self.slots.get(&key),
        };
        let held = || self.locks.get(&key).and_then(|lock| lock.slot.as_ref());
        slot.or_else(held).cloned().ok_or(GONE.into())
    }

    fn edit(&mut self, slot: &Slot, value: &str) -> Result<(), String> {
        let alive = self.game.alive(&Some(slot.owner.object));
        let place = values::place(&self.game.memory, &self.game.objects, slot);
        let (at, guards) = place.filter(|_| alive).ok_or(GONE)?;
        let writes = values::change(&mut self.game.game(), slot, at, value)?;
        let object = &slot.owner.object;
        let ready = self.calls.ready();
        let game = &self.game;
        values::write(&game.memory, &game.objects, object, &guards, &writes, ready)
    }

    fn set_scale(&mut self, factor: f32) -> Result<(), String> {
        let missing = "This game has no world whose speed can be changed right now.";
        let (object, at, now) = self.game.dilation().ok_or(missing)?;
        if now == factor {
            return Ok(());
        }
        let known = self.original.as_ref();
        if known.is_none_or(|(known, _)| !super::world::same(known, &object)) {
            self.original = Some((object, now));
        }
        let writes = vec![(at, factor.to_le_bytes().to_vec())];
        let guards = self.game.objects.guards(&self.game.memory, &object);
        let ready = self.calls.ready();
        let game = &self.game;
        values::write(
            &game.memory,
            &game.objects,
            &object,
            &guards,
            &writes,
            ready,
        )
    }

    /// Leaves the game at its own speed.
    pub fn restore(&mut self) {
        if let Some((object, own)) = self.original.take()
            && let Some((now, at, _)) = self.game.dilation()
            && super::world::same(&now, &object)
        {
            // Directly, as the game may be paused by now.
            self.game.memory.source.write(at, &own.to_le_bytes());
        }
        self.game.memory.source.unhook();
    }

    pub fn apply(&mut self, command: Command) -> Result<(), String> {
        if command.cmd == "set_speed" {
            if !(0.25..=10.).contains(&command.speed) {
                return Err("Invalid speed.".into());
            }
            self.speed = Some(command.speed).filter(|speed| *speed != 1.);
            return self.set_scale(command.speed);
        }
        let Command {
            op,
            action,
            id,
            kind,
            value,
            ..
        } = command;
        let key = (action.clone(), id.clone());
        if let Some(op) = op {
            if op == "unlock" {
                self.locks.remove(&key);
                return Ok(());
            }
            let slot = match action.as_str() {
                "scale" => {
                    scale(&value)?;
                    None
                }
                // A saved lock can come before its object exists.
                PATH => {
                    if let Entry::Vacant(free) = self.tracks.entry(id) {
                        let track = Track::parse(free.key()).ok_or("This path cannot be read.")?;
                        free.insert(track);
                    }
                    None
                }
                _ => Some(self.slot(&action, &id)?),
            };
            self.locks.insert(key, Lock { kind, value, slot });
            return Ok(());
        }
        match action.as_str() {
            "view" => {
                if self.view != id {
                    self.view = id;
                    self.scan();
                }
                return Ok(());
            }
            "track" => {
                let mut track =
                    Track::parse(&id).ok_or("Enter a path such as BP_Hero_C.Health.")?;
                // Pinned from a list: this very object, until it is gone.
                track.slot = self.slot(&kind, &value).ok().filter(|_| !value.is_empty());
                self.tracks.insert(id, track);
                return Ok(());
            }
            "untrack" => {
                self.tracks.remove(&id);
                return Ok(());
            }
            _ => self.message.clear(),
        }
        match action.as_str() {
            "scan" => {
                self.game.refresh(true);
                self.scan();
            }
            "lookup" => {
                self.class = id;
                self.scan();
                if self.game.instances(&self.class).is_empty() {
                    return Err(format!(
                        "The game has no object of the class {} now.",
                        self.class
                    ));
                }
            }
            "scale" => {
                self.speed = None;
                return self.set_scale(scale(&value)?);
            }
            "actors" => self.filter = id.trim().to_lowercase(),
            "open" => {
                let object = id
                    .parse()
                    .ok()
                    .and_then(|number| self.game.numbered(number));
                self.open(object);
                if object.is_none() && !id.is_empty() {
                    return Err("This object no longer exists.".into());
                }
            }
            // The object that a value refers to.
            "follow" => {
                let slot = self.slot("world", &id)?;
                if !matches!(slot.leaf, Leaf::Object(_) | Leaf::Class(_)) {
                    return Err("This is not an object.".into());
                }
                let bytes = values::read(&self.game.game(), &[&slot])
                    .remove(0)
                    .ok_or(GONE)?;
                let at = self.game.memory.bytes(&bytes).pointer(0);
                let object = self.game.objects.get(at).copied();
                self.open(Some(object.ok_or("It refers to nothing.")?));
            }
            "call" => {
                let object = self.opened.ok_or("Choose an object first.")?;
                let arguments: Vec<String> =
                    serde_json::from_str(&value).map_err(|_| "Invalid command.")?;
                let function = self.methods.iter().find(|(_, method)| method.name == id);
                let function = function.ok_or("This function no longer exists.")?.0;
                self.message = self
                    .calls
                    .call(&mut self.game, &object, function, &arguments)?;
            }
            _ => {
                let slot = self.slot(&action, &id)?;
                self.edit(&slot, &value)?;
            }
        }
        Ok(())
    }

    /// Replaces the candidates.
    fn keep(&mut self, found: Vec<Candidate>) {
        let hits = found.iter().enumerate().filter(|(_, c)| c.hit);
        self.rows = hits.take(SHOWN).map(|(i, _)| i).collect();
        let ids = self.rows.iter().map(|i| (found[*i].slot.id(), *i));
        self.shown = ids.collect();
        let owners: HashSet<i64> = found.iter().map(|c| c.slot.owner.number).collect();
        self.report.objects = owners.len();
        self.found = found;
    }

    /// Forgets the candidates and everything about them.
    fn forget(&mut self) {
        self.job = None;
        self.undo = None;
        self.keep(Vec::new());
        self.report = Report {
            engine: std::mem::take(&mut self.report.engine),
            run: std::mem::take(&mut self.report.run),
            ..Default::default()
        };
    }

    pub fn search(&mut self, request: Request) -> Result<(), String> {
        self.message.clear();
        match request.step {
            Step::New => {
                self.forget();
                return Ok(());
            }
            Step::Stop => {
                // A first scan that did not end is nothing to go on with.
                if self.report.generation == 0 {
                    self.forget();
                }
                self.job = None;
                return Ok(());
            }
            Step::Back | Step::Next if self.job.is_some() => {
                return Err("The previous scan is still running.".into());
            }
            Step::Back => {
                if let Some((found, report)) = self.undo.take() {
                    self.report = report;
                    self.keep(found);
                }
                return Ok(());
            }
            Step::Next if self.report.generation == 0 => {
                return Err("Start with First Scan.".into());
            }
            Step::First | Step::Next => (),
        }
        let goal = Goal::new(&request)?;
        let (queue, total) = if request.step == Step::First {
            self.forget();
            self.game.refresh(false);
            let near = Batch::Near(self.game.globals(), 0);
            ([near, Batch::Rest].into(), self.game.objects.len())
        } else {
            let all = self.found.len();
            let parts = (0..all).step_by(VALUES);
            let parts = parts.map(|start| Batch::Found(start..all.min(start + VALUES)));
            (parts.collect(), all)
        };
        self.job = Some(Job {
            queue,
            kept: Vec::new(),
            goal,
            names: Names::new(&request),
            limit: match request.limit {
                0 => RECORDED,
                limit => limit.min(MOST),
            },
            request,
            seen: HashSet::new(),
            owners: HashSet::new(),
            lost: 0,
            done: 0,
            total,
        });
        Ok(())
    }

    pub fn searching(&self) -> bool {
        self.job.is_some()
    }

    /// One part of a search. Returns whether it is done now.
    pub fn work(&mut self) -> bool {
        let Some(mut job) = self.job.take() else {
            return false;
        };
        let first = job.request.step == Step::First;
        let cut = first && job.kept.len() >= job.limit;
        if cut {
            job.queue.clear();
            job.kept.truncate(job.limit);
        }
        match job.queue.pop_front() {
            None => {
                if job.request.scope == Scope::Object {
                    let owners = &job.owners;
                    job.kept.retain(|c| owners.contains(&c.slot.owner.number));
                }
                if job.request.step == Step::Next {
                    self.undo = Some((std::mem::take(&mut self.found), self.report.clone()));
                }
                self.keep(job.kept);
                let Request { scope, mode, .. } = job.request;
                self.report = Report {
                    generation: self.report.generation + 1,
                    time: since_1970().as_secs(),
                    scope,
                    mode,
                    lost: job.lost,
                    cut,
                    done: 0,
                    total: 0,
                    ..std::mem::take(&mut self.report)
                };
                return true;
            }
            Some(Batch::Near(objects, step)) => {
                self.inspect(&mut job, &objects);
                if step < STEPS {
                    let (plans, mut game) = self.game.parts();
                    let links = plans.links(&mut game, &objects);
                    let mut next = Vec::new();
                    for at in links.into_iter().flatten().collect::<HashSet<_>>() {
                        let Some(object) = self.game.objects.get(at).copied() else {
                            continue;
                        };
                        let wanted = self.game.class(object.class).rank.is_some();
                        if wanted && !object.template() && !job.seen.contains(&at) {
                            next.push(object);
                        }
                    }
                    next.sort_by_key(|object| object.index);
                    job.queue.push_front(Batch::Near(next, step + 1));
                }
            }
            Some(Batch::Rest) => {
                let mut ranked = vec![Vec::new(); RANKS];
                let all: Vec<Object> = self.game.objects.iter().copied().collect();
                for object in all {
                    if !object.template()
                        && !object.dying()
                        && !job.seen.contains(&object.address)
                        && let Some(rank) = self.game.class(object.class).rank
                    {
                        ranked[rank].push(object);
                    }
                }
                job.total = job.done + ranked.iter().map(Vec::len).sum::<usize>();
                for list in ranked {
                    job.queue
                        .extend(list.chunks(BATCH).map(|part| Batch::Objects(part.to_vec())));
                }
            }
            Some(Batch::Objects(objects)) => self.inspect(&mut job, &objects),
            Some(Batch::Found(range)) => {
                let part = &self.found[range];
                job.done += part.len();
                let slots: Vec<_> = part.iter().map(|c| &c.slot).collect();
                let bytes = values::read(&self.game.game(), &slots);
                let known = part.iter().zip(bytes).filter_map(|(old, bytes)| {
                    let read = bytes.map(|bytes| (old.slot.clone(), Some(&old.last), bytes));
                    job.lost += usize::from(read.is_none());
                    read
                });
                let known = known.collect();
                judge(&mut self.game.game(), &mut job, known);
            }
        }
        self.job = Some(job);
        false
    }

    fn inspect(&mut self, job: &mut Job, objects: &[Object]) {
        job.done += objects.len();
        let new = objects
            .iter()
            .filter(|o| job.seen.insert(o.address))
            .copied();
        let new: Vec<Object> = new.collect();
        let owners = new.iter().map(|o| self.game.owner(o));
        let owners: Vec<_> = owners
            .filter(|owner| job.names.object(&owner.name, &owner.class))
            .collect();
        let named = !job.names.any();
        let extent = if named { Extent::Named } else { Extent::Search };
        let whole = job.request.scope == Scope::Object;
        let room = job.limit.saturating_sub(job.kept.len());
        let mut read = Vec::new();
        let (plans, mut game) = self.game.parts();
        plans.walk(&mut game, &owners, extent, None, |slot, bytes| {
            let leaf = slot.leaf;
            // Positions and timers of the engine change all the time.
            let noise = job.goal.any() && slot.item.engine && !named;
            // The values of an object which stays are all kept, but no texts
            // unless they are looked for.
            let covered = job.goal.covers(leaf.kind()) || whole && !leaf.is_text();
            let fits = |sample| job.goal.keeps(leaf.kind(), &sample, None, || None);
            // Most values end here.
            let wrong = !whole
                && !matches!(leaf, Leaf::Enum(..))
                && leaf.sample(bytes).is_some_and(|sample| !fits(sample));
            if covered && !noise && !wrong && !matches!(leaf.kind(), "Object" | "Reference") {
                read.push((slot, None, bytes.to_vec()));
            }
            read.len() < room
        });
        judge(&mut game, job, read);
        if whole {
            let owners = &job.owners;
            job.kept.retain(|c| owners.contains(&c.slot.owner.number));
        }
    }

    /// Looks for the pinned values that are not found yet. Returns whether there
    /// are any left.
    pub fn bind(&mut self) -> bool {
        let objects: Vec<_> = self
            .tracks
            .values()
            .filter_map(|t| t.slot.as_ref())
            .collect();
        let objects: Vec<Object> = objects.iter().map(|slot| slot.owner.object).collect();
        let alive = self.game.objects.alive(&self.game.memory, &objects);
        let with_slot = self
            .tracks
            .values_mut()
            .filter(|track| track.slot.is_some());
        for (track, alive) in with_slot.zip(alive) {
            if !alive {
                track.slot = None;
            }
        }
        let missing = self.tracks.iter().filter(|(_, track)| track.slot.is_none());
        let missing: Vec<_> = missing
            .map(|(path, track)| (path.clone(), track.class.clone()))
            .collect();
        let mut classes: HashMap<String, Vec<Object>> = HashMap::new();
        let mut open = false;
        for (path, class) in missing {
            let objects = classes
                .entry(class)
                .or_insert_with_key(|class| self.game.instances(class))
                .clone();
            let track = &self.tracks[&path];
            let named = |object: &Object| {
                let owner = track.owner.as_ref();
                owner.is_none_or(|owner| self.game.name(object).eq_ignore_ascii_case(owner))
            };
            let objects: Vec<Object> = objects.into_iter().filter(named).collect();
            let owners: Vec<_> = objects.iter().map(|o| self.game.owner(o)).collect();
            let (name, index) = (track.name.clone(), track.index);
            let mut found: Vec<Slot> = Vec::new();
            let (plans, mut game) = self.game.parts();
            plans.walk(&mut game, &owners, Extent::All, Some(&name), |slot, _| {
                if slot.name().eq_ignore_ascii_case(&name) {
                    found.push(slot);
                }
                true
            });
            // Values in lists come later than others.
            let order: HashMap<i64, usize> = owners
                .iter()
                .enumerate()
                .map(|(i, o)| (o.number, i))
                .collect();
            found.sort_by_key(|slot| order[&slot.owner.number]);
            let slot = found.into_iter().nth(index - 1);
            open |= slot.is_none();
            self.tracks.get_mut(&path).unwrap().slot = slot;
        }
        open
    }

    /// Puts locked values back.
    pub fn hold(&mut self) {
        if let Some(speed) = self.speed {
            let _ = self.set_scale(speed);
        }
        let factor = self.locks.iter().find(|((action, _), _)| action == "scale");
        if let Some(factor) = factor.and_then(|(_, lock)| scale(&lock.value).ok()) {
            let _ = self.set_scale(factor);
        }
        let mut held: Vec<(Slot, String)> = Vec::new();
        for ((action, id), lock) in &self.locks {
            let slot = match action.as_str() {
                PATH => self.tracks.get(id).and_then(|track| track.slot.clone()),
                _ => lock.slot.clone(),
            };
            if let Some(slot) = slot.filter(|slot| lock.kind == slot.leaf.kind()) {
                held.push((slot, lock.value.clone()));
            }
        }
        if held.is_empty() && self.standing.is_empty() {
            return;
        }
        let bytes = values::read(
            &self.game.game(),
            &held.iter().map(|h| &h.0).collect::<Vec<_>>(),
        );
        for ((slot, wanted), now) in held.iter().zip(bytes) {
            let Some(now) = now else { continue };
            let same = match slot.leaf {
                Leaf::Bool(mask) => (now[0] & mask != 0) == wanted.eq_ignore_ascii_case("true"),
                Leaf::Str => {
                    values::show(&mut self.game.game(), &[(slot.leaf, &now)])[0] == *wanted
                }
                leaf => values::encode(&mut self.game.game(), leaf, wanted)
                    .is_ok_and(|wanted| wanted == now),
            };
            if !same {
                let _ = self.edit(slot, wanted);
            }
        }
        if self.calls.ready() {
            self.stand(&held);
        }
    }

    /// Lets the bridge repeat these writes in every frame of the game, so that a
    /// lock does not depend on how fast the trainer is.
    fn stand(&mut self, held: &[(Slot, String)]) {
        let mut list = Vec::new();
        let mut count = 0u32;
        for (slot, wanted) in held {
            // Flags can share their byte with others, and texts can move.
            let whole = !matches!(slot.leaf, Leaf::Str | Leaf::Bool(..=0xfe));
            if count as usize >= STANDING || !whole {
                continue;
            }
            let Some((at, guards)) = values::place(&self.game.memory, &self.game.objects, slot)
            else {
                continue;
            };
            if let Ok(writes) = values::change(&mut self.game.game(), slot, at, wanted) {
                list.extend(values::encode_writes(&guards, &writes));
                count += 1;
            }
        }
        if count > 0 {
            list.splice(0..0, count.to_le_bytes());
        }
        if list != self.standing {
            let sent = if list.is_empty() {
                vec![0; 4]
            } else {
                list.clone()
            };
            self.game.memory.source.keep(&sent);
            self.standing = list;
        }
    }

    fn part(&mut self, object: &Object, level: &str) -> Part {
        Part {
            number: self.game.number(object),
            name: self.game.name(object).to_string(),
            class: self.game.name_at(object.class).to_string(),
            level: level.into(),
        }
    }

    /// What the world consists of. Only counted while its tab is closed.
    fn world(&mut self) -> World {
        let access = match self.calls.hook {
            Hook::Ready if self.calls.callable() => Access::Calls,
            Hook::Ready => Access::Frames,
            Hook::Learning => Access::Learning,
            _ => Access::Memory,
        };
        let mut world = World {
            objects: self.game.objects.len(),
            access,
            ..Default::default()
        };
        if let Some(object) = self.game.world {
            world.name = self.game.name(&object).to_string();
        }
        if self.view != "world" {
            return world;
        }
        let levels: Vec<Object> = self.game.levels.clone();
        for level in levels {
            let name = self.game.level_name(&level);
            for actor in self.game.actors(&level) {
                world.actors += 1;
                let fits = self.filter.is_empty()
                    || [
                        &self.game.name(&actor),
                        &self.game.name_at(actor.class),
                        &Arc::from(&*name),
                    ]
                    .iter()
                    .any(|text| text.to_lowercase().contains(&self.filter));
                if fits {
                    world.matching += 1;
                    if world.parts.len() < MAX_PARTS {
                        world.parts.push(self.part(&actor, &name));
                    }
                }
            }
            world.levels.push(name);
        }
        let opened = self.opened.filter(|_| self.game.alive(&self.opened));
        world.open = opened.map(|object| {
            let level = "";
            let outer = self.game.objects.get(object.outer).copied();
            let components = self.game.components(&object);
            Opened {
                part: self.part(&object, level),
                bases: self
                    .game
                    .bases(object.class)
                    .map(|name| name.to_string())
                    .collect(),
                outer: outer.map(|outer| self.part(&outer, level)),
                components: components.iter().map(|c| self.part(c, level)).collect(),
                functions: self
                    .methods
                    .iter()
                    .map(|(_, method)| method.clone())
                    .collect(),
            }
        });
        world
    }

    pub fn snapshot(&mut self) -> (String, usize) {
        let mut wanted: Vec<(String, String, Slot)> = Vec::new();
        let mut sent: HashSet<Key> = HashSet::new();
        let mut add = |group: &str, id: String, slot: &Slot| {
            if wanted.len() < MAX_ROWS && sent.insert((group.into(), id.clone())) {
                wanted.push((group.into(), id, slot.clone()));
            }
        };
        for (path, track) in &self.tracks {
            if let Some(slot) = &track.slot {
                add(PATH, path.clone(), slot);
            }
        }
        for ((action, id), lock) in &self.locks {
            if let Some(slot) = &lock.slot {
                add(action, id.clone(), slot);
            }
        }
        if self.view == MATCH {
            for i in &self.rows {
                let slot = &self.found[*i].slot;
                add(MATCH, slot.id(), slot);
            }
        }
        for slot in &self.listed {
            add(&self.view, slot.id(), slot);
        }
        if self.listed.len() >= MAX_ROWS {
            self.message = "Snapshot limited to 4096 properties.".into();
        }
        let mut game = self.game.game();
        let bytes = values::read(&game, &wanted.iter().map(|w| &w.2).collect::<Vec<_>>());
        let known: Vec<_> = wanted
            .iter()
            .zip(&bytes)
            .filter_map(|((_, _, slot), bytes)| Some((slot.leaf, &bytes.as_ref()?[..])))
            .collect();
        let mut texts = values::show(&mut game, &known).into_iter();
        let mut rows = Vec::new();
        for ((group, id, slot), bytes) in wanted.into_iter().zip(&bytes) {
            let found = self.shown.get(&id).filter(|_| group == MATCH);
            let gone = bytes.is_none();
            if gone && found.is_none() {
                continue;
            }
            let previous = found.map(|i| slot.leaf.text(&mut game, &self.found[*i].last));
            let value = if gone { None } else { texts.next() };
            rows.push(UnityRow {
                id,
                owner: slot.owner.name.to_string(),
                class_name: slot.owner.class.to_string(),
                instance: slot.owner.number,
                name: slot.name(),
                kind: slot.leaf.kind().into(),
                value: value.unwrap_or_default(),
                previous,
                gone,
                fixed: String::new(),
                group,
            });
        }
        let count = rows.len();
        let factor = self.game.dilation().map(|(_, _, factor)| factor);
        let state = UnityState {
            speed_available: factor.is_some(),
            scale: factor.unwrap_or(1.),
            rows,
            message: self.message.clone(),
            matches: self.found.len(),
            searching: self.searching(),
            can_back: self.undo.is_some(),
            scan: Some(Report {
                done: self.job.as_ref().map_or(0, |job| job.done),
                total: self.job.as_ref().map_or(0, |job| job.total),
                ..self.report.clone()
            }),
            world: Some(self.world()),
            ..Default::default()
        };
        let state = serde_json::to_value(&state).unwrap_or_default();
        let message = serde_json::json!({"type": "unreal", "unreal": state});
        (message.to_string(), count)
    }
}

/// Compares values with what the scan looks for.
fn judge(game: &mut Game, job: &mut Job, read: Vec<(Slot, Option<&Sample>, Vec<u8>)>) {
    let texts = read.iter().filter(|(slot, ..)| slot.leaf.is_text());
    let texts: Vec<_> = texts
        .map(|(slot, _, bytes)| (slot.leaf, &bytes[..]))
        .collect();
    let mut texts = values::show(game, &texts).into_iter();
    let whole = job.request.scope == Scope::Object;
    for (slot, last, bytes) in &read {
        let leaf = slot.leaf;
        let now = if leaf.is_text() {
            texts.next().map(|text| Sample::Text(text.into()))
        } else {
            leaf.sample(bytes)
        };
        let Some(now) = now else { continue };
        let hit = job.names.object(&slot.owner.name, &slot.owner.class)
            && job.goal.keeps(leaf.kind(), &now, *last, || match &now {
                Sample::Whole(value) => leaf.choice(game, *value),
                _ => None,
            })
            && job.names.field(|| slot.name());
        if hit {
            job.owners.insert(slot.owner.number);
        }
        if hit || whole {
            job.kept.push(Candidate {
                slot: slot.clone(),
                last: now,
                hit,
            });
        }
    }
}

fn since_1970() -> Duration {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    now.unwrap_or_default()
}

fn scale(text: &str) -> Result<f32, String> {
    let factor = text.parse().ok().filter(|f| (0.05..=10.).contains(f));
    factor.ok_or("Enter a speed between 0.05 and 10.".into())
}

/// Works on a game until it ends or the trainer disconnects.
pub(in crate::bridges) async fn run(process: Remote, stream: DuplexStream) {
    let mut lines = Framed::new(stream, LinesCodec::new());
    let process = Arc::new(process);
    let start = Instant::now();
    let game = loop {
        match Runtime::new(Box::new(process.clone())) {
            Ok(game) if game.world.is_some() || start.elapsed().as_secs() > 30 => break game,
            result => {
                use crate::bridges::generic_memory::Access;
                if !process.alive() {
                    return;
                }
                let reason = result.err().filter(|_| start.elapsed().as_secs() > 15);
                let message = match reason {
                    Some(reason) => serde_json::json!({"type": "error", "message": reason}),
                    None => serde_json::json!({"type": "waiting"}),
                };
                if lines.send(message.to_string()).await.is_err() {
                    return;
                }
            }
        }
        // The trainer only sends something once it has seen values.
        if let Ok(None) = tokio::time::timeout(RETRY, lines.next()).await {
            return;
        }
    };
    let mut engine = Engine::new(game);
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let now = Instant::now();
    let (mut look, mut show, mut bind) = (now, now, now);
    let mut looks = 0u32;
    loop {
        let mut due = false;
        tokio::select! {
            line = lines.next() => {
                let mut next = Some(line);
                // One answer is enough for everything that has arrived.
                while let Some(line) = next {
                    let Some(Ok(line)) = line else {
                        engine.restore();
                        return;
                    };
                    if let Ok(command) = serde_json::from_str::<Command>(&line) {
                        if command.cmd == "scan" {
                            let request = serde_json::from_str(&line);
                            let request = request.map_err(|_| "Invalid command.".to_owned());
                            if let Err(problem) = request.and_then(|r| engine.search(r)) {
                                engine.message = problem;
                            }
                            due = true;
                            next = lines.next().now_or_never();
                            continue;
                        }
                        // Locks do not need an answer right away. Edits do.
                        due |= command.op.is_none();
                        if matches!(command.action.as_str(), "track" | PATH) {
                            bind = Instant::now();
                        }
                        if let Err(problem) = engine.apply(command) {
                            engine.message = problem;
                        }
                    }
                    next = lines.next().now_or_never();
                }
            }
            _ = tick.tick() => {
                if !engine.game.memory.source.alive() {
                    return;
                }
                if Instant::now() >= look {
                    let start = Instant::now();
                    looks += 1;
                    let another = engine.game.refresh(looks.is_multiple_of(8));
                    engine.calls.update(&engine.game);
                    if another {
                        bind = Instant::now();
                    }
                    if another || looks.is_multiple_of(3) && !engine.searching() {
                        engine.scan();
                    }
                    if !engine.game.alive(&engine.opened) {
                        engine.open(None);
                    }
                    look = Instant::now() + LOOK.max(start.elapsed() * 12);
                }
                if Instant::now() >= bind {
                    let start = Instant::now();
                    let pause = if engine.bind() { 6 } else { 3 };
                    bind = Instant::now() + Duration::from_secs(pause).max(start.elapsed() * 12);
                }
                engine.hold();
                due = Instant::now() >= show;
            }
            _ = tokio::task::yield_now(), if engine.searching() => {
                due = engine.work();
            }
        }
        if due {
            let (message, rows) = engine.snapshot();
            if lines.send(message).await.is_err() {
                engine.restore();
                return;
            }
            show = Instant::now() + if rows > 500 { LONG } else { SHOW };
        }
    }
}

#[test]
fn paths_are_read() {
    let track = |path| Track::parse(path).map(|t| (t.owner, t.class, t.name, t.index));
    let some = |owner: Option<&str>, class: &str, name: &str, index| {
        Some((
            owner.map(str::to_owned),
            class.to_owned(),
            name.to_owned(),
            index,
        ))
    };
    assert_eq!(
        track("BP_Hero_C.Health"),
        some(None, "BP_Hero_C", "Health", 1)
    );
    assert_eq!(
        track("BP_Hero_C.Health [2]"),
        some(None, "BP_Hero_C", "Health", 2)
    );
    assert_eq!(
        track(r#"Hero_1/BP_Hero_C.Items["a.b/c"].Count"#),
        some(Some("Hero_1"), "BP_Hero_C", r#"Items["a.b/c"].Count"#, 1)
    );
    assert_eq!(
        track("BP_Hero_C.Items[3]"),
        some(None, "BP_Hero_C", "Items[3]", 1)
    );
    assert_eq!(track("Health"), None);
    assert_eq!(track("BP_Hero_C.Health [0]"), None);
}
