//! WOLF RPG Editor games have no script loader, so nothing is installed. The
//! bridge scans and edits the memory of the running game's own process.
use super::{Bridge, LaunchOptions, Session, session};
use crate::{
    detector::Game,
    state::{Compare, SharedState, Target, UnityRow},
};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use std::{
    cmp::Ordering,
    collections::{BTreeSet, HashMap},
    io,
    ops::Range,
    path::Path,
    time::{Duration, Instant},
};
use sysinfo::System;
use tokio::io::DuplexStream;
use tokio_util::codec::{Framed, LinesCodec};

#[cfg(target_os = "linux")]
#[path = "wolfrpg/linux.rs"]
mod memory;
#[cfg(target_os = "windows")]
#[path = "wolfrpg/windows.rs"]
mod memory;
pub(super) use memory::Process;
#[cfg(target_os = "linux")]
pub(super) use memory::adopt_descendants;
#[cfg(target_os = "linux")]
pub(super) use memory::configure_speed;

pub(super) struct WolfRpg;

impl Bridge for WolfRpg {
    fn connect(
        &self,
        game: &Game,
        state: SharedState,
        options: &LaunchOptions,
    ) -> io::Result<Session> {
        #[cfg(target_os = "linux")]
        {
            if options.steam_id.is_some() {
                return Err(io::Error::other(
                    "WOLF RPG Editor games need Launch & Connect or the launch option --wrap %command%. Linux denies access to games which the Steam client starts.",
                ));
            }
            // These games refuse to start twice, so an old copy has to go first.
            if let Some((_, reason)) = strays(game).into_iter().next() {
                return Err(reason);
            }
        }
        session::launch_and_connect(game, state, options, session::Mode::WolfRpg)
    }
}

/// Running copies of the game which are out of our reach, with the reason.
#[cfg(target_os = "linux")]
pub fn strays(game: &Game) -> Vec<(u32, io::Error)> {
    let Some(exe) = &game.executable else {
        return Vec::new();
    };
    crate::steam::processes(&mut System::new(), exe)
        .into_iter()
        .filter_map(|pid| match Process::open(pid, exe) {
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Some((pid, e)),
            _ => None,
        })
        .collect()
}

#[cfg(target_os = "linux")]
pub fn end_strays(game: &Game) -> io::Result<()> {
    for (pid, _) in strays(game) {
        memory::end(pid)?;
    }
    Ok(())
}

/// Between two checks of the locked values. Every check sends a snapshot.
const FREEZE: Duration = Duration::from_millis(250);
/// Checks between two looks at the game's windows.
const LOOK: u32 = 4;
/// Some games close their window but never end, mostly because Wine's sound
/// threads get stuck. Without a window for this long, the game is over.
const HUNG: Duration = Duration::from_secs(5);
/// Longest uninterrupted scan. Locks and disconnecting wait for it.
const SLICE: Duration = Duration::from_millis(15);
const CHUNK: usize = 1024 * 1024;
const SHOWN: usize = 500;
const MAX_MATCHES: usize = 5_000_000;
/// Largest copy of a game's memory made to search for an unknown value.
const MAX_COPY: u64 = 1024 * 1024 * 1024;

/// The running game, once it exists. Several processes can match, for example
/// a launcher stub. The game is the one using the most memory.
pub(super) fn find(sys: &mut System, exe: &Path) -> io::Result<Option<Process>> {
    let mut best: Option<(u64, Process)> = None;
    let mut error = None;
    for pid in crate::steam::processes(sys, exe) {
        match Process::open(pid, exe).and_then(|p| Ok((p.regions()?, p))) {
            Ok((regions, process)) => {
                let size = regions.iter().map(|r| r.end - r.start).sum();
                if size > 0 && best.as_ref().is_none_or(|(most, _)| size > *most) {
                    best = Some((size, process));
                }
            }
            Err(e) => error = Some(e),
        }
    }
    match (best, error) {
        (None, Some(e)) => Err(e),
        (best, _) => Ok(best.map(|(_, process)| process)),
    }
}

/// Whether an executable is a 32-bit program, as all WOLF versions so far.
/// Wine keeps its own 64-bit data above the addresses such a game can use.
fn address_limit(exe: &Path) -> u64 {
    use std::io::{Read, Seek, SeekFrom};
    let machine = || {
        let mut file = std::fs::File::open(exe).ok()?;
        let mut offset = [0; 4];
        file.seek(SeekFrom::Start(0x3c)).ok()?;
        file.read_exact(&mut offset).ok()?;
        let mut header = [0; 6];
        file.seek(SeekFrom::Start(u32::from_le_bytes(offset).into()))
            .ok()?;
        file.read_exact(&mut header).ok()?;
        (header[..4] == *b"PE\0\0").then_some([header[4], header[5]])
    };
    if machine() == Some([0x4c, 0x01]) {
        1 << 32
    } else {
        u64::MAX
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Kind {
    Int,
    Long,
    Float,
    Double,
    /// A 32-bit integer stored as 2n + 1, as in RPG Maker's Ruby.
    Tagged,
}

/// What a scan keeps.
enum Test {
    /// Whatever the type can hold.
    Any,
    Bytes([u8; 8]),
    Near(Target),
    Against(Compare),
}

impl Kind {
    const ALL: [(Self, &'static str); 5] = [
        (Self::Int, "Int"),
        (Self::Long, "Long"),
        (Self::Float, "Float"),
        (Self::Double, "Double"),
        (Self::Tagged, "Tagged"),
    ];

    fn named(name: &str) -> Option<Self> {
        Self::ALL.iter().find(|(_, n)| *n == name).map(|(k, _)| *k)
    }

    fn name(self) -> &'static str {
        Self::ALL.iter().find(|(k, _)| *k == self).unwrap().1
    }

    fn size(self) -> usize {
        match self {
            Self::Long | Self::Double => 8,
            _ => 4,
        }
    }

    fn encode(self, text: &str) -> Option<[u8; 8]> {
        let mut bytes = [0; 8];
        match self {
            Self::Int => bytes[..4].copy_from_slice(&text.parse::<i32>().ok()?.to_le_bytes()),
            Self::Tagged => {
                let raw = text.parse::<i32>().ok()?.checked_mul(2)? + 1;
                bytes[..4].copy_from_slice(&raw.to_le_bytes());
            }
            Self::Long => bytes = text.parse::<i64>().ok()?.to_le_bytes(),
            Self::Float => {
                let value = text.parse::<f32>().ok().filter(|v| v.is_finite())?;
                bytes[..4].copy_from_slice(&value.to_le_bytes());
            }
            Self::Double => {
                let value = text.parse::<f64>().ok().filter(|v| v.is_finite())?;
                bytes = value.to_le_bytes();
            }
        }
        Some(bytes)
    }

    fn float(self, bytes: &[u8]) -> f64 {
        if self == Self::Float {
            f32::from_le_bytes(bytes[..4].try_into().unwrap()).into()
        } else {
            f64::from_le_bytes(bytes[..8].try_into().unwrap())
        }
    }

    /// None if the bytes cannot be such a value.
    fn show(self, bytes: &[u8]) -> Option<String> {
        let small = || i32::from_le_bytes(bytes[..4].try_into().unwrap());
        Some(match self {
            Self::Int => small().to_string(),
            Self::Tagged if small() & 1 == 1 => (small() >> 1).to_string(),
            Self::Tagged => return None,
            Self::Long => i64::from_le_bytes(bytes[..8].try_into().unwrap()).to_string(),
            Self::Float => f32::from_le_bytes(bytes[..4].try_into().unwrap()).to_string(),
            Self::Double => self.float(bytes).to_string(),
        })
    }

    fn target(self, text: &str) -> Option<Test> {
        let exact = self.encode(text)?;
        Some(match self {
            Self::Float | Self::Double => Test::Near(Target::parse(text)?),
            _ => Test::Bytes(exact),
        })
    }

    fn compare(self, now: &[u8], previous: &[u8]) -> Option<Ordering> {
        let small = |b: &[u8]| i32::from_le_bytes(b[..4].try_into().unwrap());
        let large = |b: &[u8]| i64::from_le_bytes(b[..8].try_into().unwrap());
        match self {
            Self::Int => Some(small(now).cmp(&small(previous))),
            Self::Tagged if small(now) & 1 == 0 => None,
            Self::Tagged => Some(small(now).cmp(&small(previous))),
            Self::Long => Some(large(now).cmp(&large(previous))),
            Self::Float | Self::Double => self.float(now).partial_cmp(&self.float(previous)),
        }
    }

    fn passes(self, now: &[u8], previous: &[u8], test: &Test) -> bool {
        match test {
            Test::Any => match self {
                Self::Float | Self::Double => self.float(now).is_finite(),
                Self::Tagged => now[0] & 1 == 1,
                _ => true,
            },
            Test::Bytes(exact) => now[..self.size()] == exact[..self.size()],
            Test::Near(target) => target.matches(self.float(now)),
            Test::Against(compare) => self
                .compare(now, previous)
                .is_some_and(|order| compare.accepts(order)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Slot {
    address: u64,
    kind: Kind,
}

impl Slot {
    fn id(self) -> String {
        format!("{:x} {}", self.address, self.kind.name())
    }

    fn parse(id: &str) -> Option<Self> {
        let (address, kind) = id.split_once(' ')?;
        Some(Self {
            address: u64::from_str_radix(address, 16).ok()?,
            kind: Kind::named(kind)?,
        })
    }

    fn end(self) -> u64 {
        self.address.saturating_add(self.kind.size() as u64)
    }
}

/// Sorted addresses with the bytes they held at the last scan.
#[derive(Default)]
struct List {
    addresses: Vec<u64>,
    bytes: Vec<u8>,
}

impl List {
    fn push(&mut self, address: u64, value: &[u8]) {
        self.addresses.push(address);
        self.bytes.extend_from_slice(value);
    }
}

/// A copy of up to one megabyte of the game's memory. Searching for an unknown
/// value starts with nearly every address, too many for a list.
struct Block {
    start: u64,
    /// Can end with the first half of an eight-byte value.
    bytes: Vec<u8>,
    /// One bit for each multiple of four bytes that is still a result.
    kept: Vec<u64>,
}

impl Block {
    /// Offsets of the results.
    fn offsets(&self) -> impl Iterator<Item = usize> {
        self.kept.iter().enumerate().flat_map(|(word, &bits)| {
            let mut bits = bits;
            std::iter::from_fn(move || {
                let bit = (bits != 0).then(|| bits.trailing_zeros() as usize)?;
                bits &= bits - 1;
                Some((word * 64 + bit) * 4)
            })
        })
    }

    fn count(&self) -> usize {
        self.kept
            .iter()
            .map(|bits| bits.count_ones() as usize)
            .sum()
    }
}

enum Source {
    /// First scan: everything the game can write to.
    Regions(Vec<Range<u64>>),
    /// Next scan, and how many addresses were checked.
    List(List, usize),
    /// Next scan while the results are still a copy, in reverse order.
    Blocks(Vec<Block>),
}

struct Scan {
    test: Test,
    source: Source,
    found: List,
    blocks: Vec<Block>,
}

#[derive(Deserialize)]
struct Command {
    op: Option<String>,
    action: String,
    id: String,
    kind: String,
    value: String,
}

struct Engine {
    speed: f32,
    speed_available: bool,
    process: Process,
    buffer: Vec<u8>,
    kind: Kind,
    matches: List,
    /// Results instead of `matches` while there are too many.
    blocks: Vec<Block>,
    scan: Option<Scan>,
    pins: BTreeSet<Slot>,
    locks: HashMap<Slot, [u8; 8]>,
    message: String,
}

impl Engine {
    fn new(process: Process) -> Self {
        Self {
            speed: 1.,
            speed_available: false,
            process,
            buffer: vec![0; CHUNK + 8],
            kind: Kind::Int,
            matches: List::default(),
            blocks: Vec::new(),
            scan: None,
            pins: BTreeSet::new(),
            locks: HashMap::new(),
            message: String::new(),
        }
    }

    fn read(&self, slot: Slot) -> Option<[u8; 8]> {
        let mut bytes = [0; 8];
        let size = slot.kind.size();
        (self.process.read(slot.address, &mut bytes[..size]) == size).then_some(bytes)
    }

    /// Writes only inside memory which the game itself can write to now.
    fn write(&self, slot: Slot, value: [u8; 8]) -> bool {
        self.process.regions().is_ok_and(|regions| {
            regions
                .iter()
                .any(|r| r.start <= slot.address && slot.end() <= r.end)
        }) && self.process.write(slot.address, &value[..slot.kind.size()])
    }

    /// Finds a number, or without one copies the memory to compare it later.
    fn first(&mut self, kind: Kind, text: &str) -> io::Result<()> {
        let test = if text.is_empty() {
            Test::Any
        } else if let Some(test) = kind.target(text) {
            test
        } else {
            self.message = "This number does not fit the selected type.".into();
            return Ok(());
        };
        // Freed before the scan, as a common number can fill 60 MB.
        self.matches = List::default();
        self.blocks = Vec::new();
        let mut regions = self.process.regions()?;
        let size: u64 = regions.iter().map(|r| r.end - r.start).sum();
        if matches!(test, Test::Any) && size > MAX_COPY {
            self.message = "This game uses too much memory for a search without a number. Enter the number shown in the game.".into();
            return Ok(());
        }
        regions.reverse();
        self.kind = kind;
        self.scan = Some(Scan {
            test,
            source: Source::Regions(regions),
            found: List::default(),
            blocks: Vec::new(),
        });
        Ok(())
    }

    fn next(&mut self, compare: &str, text: &str) {
        let compare = Compare::ALL.iter().find(|(_, name)| *name == compare);
        let test = match compare {
            Some((Compare::Exact, _)) => self.kind.target(text),
            Some((compare, _)) => Some(Test::Against(*compare)),
            None => None,
        };
        let Some(test) = test else {
            self.message = "This number does not fit the type of the first scan.".into();
            return;
        };
        let source = if self.blocks.is_empty() {
            Source::List(std::mem::take(&mut self.matches), 0)
        } else {
            let mut blocks = std::mem::take(&mut self.blocks);
            blocks.reverse();
            Source::Blocks(blocks)
        };
        self.scan = Some(Scan {
            test,
            source,
            found: List::default(),
            blocks: Vec::new(),
        });
    }

    fn command(&mut self, command: Command) -> io::Result<()> {
        self.message.clear();
        match command.action.as_str() {
            "find" => match Kind::named(&command.kind) {
                Some(kind) => self.first(kind, command.value.trim())?,
                None => self.message = "Unknown value type.".into(),
            },
            "filter" if self.scan.is_none() => self.next(&command.kind, command.value.trim()),
            "clear" => {
                self.scan = None;
                self.matches = List::default();
                self.blocks = Vec::new();
            }
            "pin" => {
                if let Some(slot) = Slot::parse(&command.id) {
                    if command.value == "true" {
                        self.pins.insert(slot);
                    } else {
                        self.pins.remove(&slot);
                    }
                }
            }
            "match" => {
                let Some(slot) = Slot::parse(&command.id) else {
                    return Ok(());
                };
                if command.op.as_deref() == Some("unlock") {
                    self.locks.remove(&slot);
                    return Ok(());
                }
                let Some(value) = slot.kind.encode(&command.value) else {
                    self.message = "This number does not fit the value's type.".into();
                    return Ok(());
                };
                if command.op.as_deref() == Some("lock") {
                    self.locks.insert(slot, value);
                }
                if !self.write(slot, value) {
                    self.message = "The game has released this memory. Scan again.".into();
                }
            }
            _ => (),
        }
        Ok(())
    }

    /// Continues the scan for one time slice.
    fn step(&mut self) {
        let Some(scan) = &mut self.scan else { return };
        let kind = self.kind;
        let size = kind.size();
        let deadline = Instant::now() + SLICE;
        let mut done = false;
        while !done && Instant::now() < deadline {
            match &mut scan.source {
                Source::Regions(regions) => {
                    let Some(region) = regions.last_mut() else {
                        done = true;
                        break;
                    };
                    let length = (region.end - region.start).min(CHUNK as u64);
                    // Values may start at any multiple of four bytes, so an
                    // eight-byte value can cross into the next chunk.
                    let extra = (region.end - region.start - length).min(size as u64 - 4);
                    let buffer = &mut self.buffer[..(length + extra) as usize];
                    let read = self.process.read(region.start, buffer);
                    let any = matches!(scan.test, Test::Any);
                    let mut kept = vec![0u64; if any { length as usize / 256 + 1 } else { 0 }];
                    for at in (0..length as usize).step_by(4) {
                        if at + size > read {
                            break;
                        }
                        let now = &buffer[at..at + size];
                        if !kind.passes(now, &[], &scan.test) {
                            continue;
                        }
                        if any {
                            kept[at / 256] |= 1 << (at / 4 % 64);
                        } else {
                            scan.found.push(region.start + at as u64, now);
                        }
                    }
                    if any && read > 0 {
                        scan.blocks.push(Block {
                            start: region.start,
                            bytes: buffer[..read].to_vec(),
                            kept,
                        });
                    }
                    region.start += length;
                    if region.start >= region.end {
                        regions.pop();
                    }
                    if scan.found.addresses.len() >= MAX_MATCHES {
                        scan.found.addresses.truncate(MAX_MATCHES);
                        scan.found.bytes.truncate(MAX_MATCHES * size);
                        self.message = format!(
                            "Stopped after {MAX_MATCHES} matches, so the right one may be missing. Scan again when the game shows a less common number."
                        );
                        done = true;
                    }
                }
                Source::Blocks(blocks) => {
                    let Some(mut block) = blocks.pop() else {
                        done = true;
                        break;
                    };
                    let buffer = &mut self.buffer[..block.bytes.len()];
                    let read = self.process.read(block.start, buffer);
                    // Most of a game's memory never changes.
                    let same = read == buffer.len() && *buffer == *block.bytes;
                    if same && let Test::Against(compare) = scan.test {
                        if compare.accepts(Ordering::Equal) {
                            scan.blocks.push(block);
                        }
                        continue;
                    }
                    let mut kept = vec![0u64; block.kept.len()];
                    for at in block.offsets() {
                        if at + size > read {
                            break;
                        }
                        let previous = &block.bytes[at..at + size];
                        if kind.passes(&buffer[at..at + size], previous, &scan.test) {
                            kept[at / 256] |= 1 << (at / 4 % 64);
                        }
                    }
                    if kept.iter().any(|bits| *bits != 0) {
                        block.bytes[..read].copy_from_slice(&buffer[..read]);
                        block.kept = kept;
                        scan.blocks.push(block);
                    }
                }
                Source::List(list, checked) => {
                    let Some(&start) = list.addresses.get(*checked) else {
                        done = true;
                        break;
                    };
                    // Read neighbors together, but do not cross larger gaps.
                    let rest = &list.addresses[*checked..];
                    let count = rest
                        .windows(2)
                        .take_while(|w| {
                            w[1] - w[0] <= 256 && w[1] - start + size as u64 <= CHUNK as u64
                        })
                        .count()
                        + 1;
                    let length = (rest[count - 1] - start) as usize + size;
                    let mut read = self.process.read(start, &mut self.buffer[..length]);
                    let previous = list.bytes[*checked * size..].chunks_exact(size);
                    for (&address, previous) in rest[..count].iter().zip(previous) {
                        let at = (address - start) as usize;
                        if at + size > read {
                            // Part of the block was released. Try this one alone.
                            let part = &mut self.buffer[at..at + size];
                            if self.process.read(address, part) != size {
                                continue;
                            }
                            read = read.max(at + size);
                        }
                        let now = &self.buffer[at..at + size];
                        if kind.passes(now, previous, &scan.test) {
                            scan.found.push(address, now);
                        }
                    }
                    *checked += count;
                }
            }
        }
        if done {
            let scan = self.scan.take().unwrap();
            self.matches = scan.found;
            self.blocks = scan.blocks;
            let left: usize = self.blocks.iter().map(Block::count).sum();
            if left <= MAX_MATCHES {
                for block in std::mem::take(&mut self.blocks) {
                    for at in block.offsets() {
                        let value = &block.bytes[at..at + size];
                        self.matches.push(block.start + at as u64, value);
                    }
                }
            }
            // Regions were scanned from the lowest address, chunk by chunk.
            debug_assert!(self.matches.addresses.is_sorted());
        }
    }

    /// Puts locked values back. While nothing changed, this only reads them.
    fn hold(&self) {
        for (&slot, &value) in &self.locks {
            let size = slot.kind.size();
            if self
                .read(slot)
                .is_some_and(|now| now[..size] != value[..size])
            {
                self.write(slot, value);
            }
        }
    }

    fn snapshot(&self) -> String {
        let matches: Vec<_> = self
            .matches
            .addresses
            .iter()
            .take(SHOWN)
            .map(|&address| Slot {
                address,
                kind: self.kind,
            })
            .collect();
        let others = self
            .pins
            .iter()
            .chain(self.locks.keys())
            .filter(|slot| !matches.contains(slot))
            .collect::<BTreeSet<_>>();
        let rows: Vec<_> = matches
            .iter()
            .zip(self.matches.bytes.chunks_exact(self.kind.size()))
            .map(|(slot, previous)| (slot, Some(previous)))
            .chain(others.into_iter().map(|slot| (slot, None)))
            .filter_map(|(slot, previous)| {
                Some(UnityRow {
                    id: slot.id(),
                    group: "match".into(),
                    // Tells results from values that are only pinned or locked.
                    owner: previous.map_or("", |_| "match").into(),
                    class_name: String::new(),
                    instance: slot.address as i64,
                    name: format!("{:08X}", slot.address),
                    kind: slot.kind.name().into(),
                    value: slot.kind.show(&self.read(*slot)?)?,
                    previous: previous.and_then(|bytes| slot.kind.show(bytes)),
                })
            })
            .collect();
        let copied: usize = self.blocks.iter().map(Block::count).sum();
        serde_json::json!({"type": "unity", "unity": {
            "scale": self.speed, "speed_available": self.speed_available,
            "rows": rows,
            "message": self.message,
            "matches": self.matches.addresses.len() + copied,
            "searching": self.scan.is_some(),
        }})
        .to_string()
    }
}

/// Notices when a game has closed its last window but keeps running.
#[derive(Default)]
struct Closing {
    seen: bool,
    since: Option<Instant>,
}

impl Closing {
    fn hung(&mut self, window: Option<bool>, now: Instant) -> bool {
        match window {
            Some(true) => {
                self.seen = true;
                self.since = None;
            }
            Some(false) if self.seen => {
                return now.duration_since(*self.since.get_or_insert(now)) >= HUNG;
            }
            // Not opened yet, or unknown.
            _ => (),
        }
        false
    }
}

/// Serves one game process until it ends or the trainer disconnects.
pub(super) async fn run(process: Process, stream: DuplexStream, _token: &str) {
    let mut lines = Framed::new(stream, LinesCodec::new());
    let mut engine = Engine::new(process);
    #[cfg(target_os = "linux")]
    let mut runner: Option<memory::SpeedRunner> = None;
    let mut closing = Closing::default();
    let mut tick = tokio::time::interval(FREEZE);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut ticks = 0u32;
    loop {
        let mut show = false;
        tokio::select! {
            line = lines.next() => {
                let Some(Ok(line)) = line else { return };
                if let Ok(command) = serde_json::from_str(&line) {
                    if engine.command(command).is_err() { return; }
                } else {
                    #[cfg(target_os = "linux")]
                    if let Some(runner) = runner.as_mut()
                        && let Ok(value) = serde_json::from_str::<serde_json::Value>(&line)
                        && value["cmd"] == "set_speed"
                        && let Some(speed) = value["speed"].as_f64()
                        && (0.25..=10.).contains(&speed)
                    {
                        match runner.set(speed as f32).await {
                            Ok(speed) => { engine.speed = speed; engine.message.clear(); }
                            Err(e) => engine.message = format!("Proton-SpeedHack: {e}"),
                        }
                    }
                }
                show = true;
            }
            _ = tick.tick() => {
                if !engine.process.alive() { return; }
                // Proton starts its signal listener alongside the game.
                #[cfg(target_os = "linux")]
                if runner.is_none() && ticks < 5 * LOOK && ticks.is_multiple_of(LOOK) {
                    runner = memory::SpeedRunner::find(_token);
                    engine.speed_available = runner.is_some();
                }
                if ticks.is_multiple_of(LOOK)
                    && closing.hung(engine.process.has_window(), Instant::now())
                {
                    eprintln!("The game closed its window but did not exit. Ending its process.");
                    if let Err(e) = engine.process.kill() {
                        eprintln!("Could not end the game: {e}");
                    }
                    return;
                }
                engine.hold();
                show = true;
                ticks = ticks.wrapping_add(1);
            }
            _ = tokio::task::yield_now(), if engine.scan.is_some() => {
                engine.step();
                show |= engine.scan.is_none();
            }
        }
        if show && lines.send(engine.snapshot()).await.is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests;
