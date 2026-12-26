//! Pointer scanning: ways from the data of a loaded program file to an address,
//! which the user can inspect, filter after a restart and save.
//!
//! A path is followed like this:
//!
//! ```text
//! address = start of module + base
//! for offset in offsets:
//!     address = pointer stored at address + offset
//! ```
//!
//! The final address holds the value. Without offsets the value is a variable of
//! the module itself. Without a module, `base` is an absolute address, which
//! rarely survives a restart.
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fmt, fs, io,
    io::Read,
    ops::Range,
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed},
    },
};

/// The process whose memory is scanned.
pub trait Target: Send + Sync {
    /// Bytes read from the start of `buffer`.
    fn read(&self, address: u64, buffer: &mut [u8]) -> usize;
    /// Writes only to data which the program itself can write to.
    fn write(&self, address: u64, bytes: &[u8]) -> bool;
    /// All writable data, also that of libraries. Guard pages are left out.
    fn regions(&self) -> io::Result<Vec<Range<u64>>>;
    /// Loaded program files and libraries, the program itself first.
    fn modules(&self) -> Vec<Module>;
    /// Bytes of a pointer: 4 or 8.
    fn width(&self) -> u8;
    /// Removes marks which Android puts into pointers.
    fn strip(&self, pointer: u64) -> u64 {
        pointer
    }
    fn alive(&self) -> bool;
}

/// A loaded program file or library.
#[derive(Clone, Debug, PartialEq)]
pub struct Module {
    pub name: String,
    pub range: Range<u64>,
    /// Another version of the file has another one. Zero if unknown.
    pub stamp: u32,
}

/// The limits of the file formats and of paths from outside.
pub const MAX_DEPTH: usize = 7;
const MAX_OFFSETS: usize = 16;
pub const MAX_OFFSET: u64 = 0x10_0000;
pub const MAX_RESULTS: usize = 100_000;
const MAX_FILE: u64 = 64 * 1024 * 1024;
const MAX_NAME: usize = 260;
const CHUNK: usize = 1024 * 1024;
/// Pointers to one place that are kept.
const EDGES: usize = 32;
/// Paths which one root may contribute, so that others are listed as well.
const PER_ROOT: usize = 64;

/// The value types of the memory search.
pub const KINDS: [&str; 7] = ["Int", "Long", "Float", "Double", "Short", "Byte", "Tagged"];

pub fn kind_size(kind: &str) -> usize {
    match kind {
        "Long" | "Double" => 8,
        "Short" => 2,
        "Byte" => 1,
        _ => 4,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PointerPath {
    /// Bytes of each pointer on the way.
    pub width: u8,
    /// None: `base` is an absolute address.
    pub module: Option<String>,
    #[serde(default)]
    pub module_stamp: u32,
    pub base: u64,
    #[serde(default)]
    pub offsets: Vec<i64>,
}

/// Why a path leads nowhere. Steps count the pointers from one.
#[derive(Clone, Debug, PartialEq)]
pub enum ResolveError {
    /// The path was made for pointers of another size.
    Width {
        path: u8,
        process: u8,
    },
    ModuleMissing(String),
    ModuleChanged(String),
    /// The base lies behind the end of its module.
    Base,
    Null {
        step: usize,
    },
    Unreadable {
        step: usize,
        address: u64,
    },
    Overflow {
        step: usize,
    },
}

impl fmt::Display for ResolveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Width { path, process } => write!(
                f,
                "The path has {}-bit pointers, but the program is {}-bit.",
                u32::from(*path) * 8,
                u32::from(*process) * 8
            ),
            Self::ModuleMissing(name) => write!(f, "{name} is not loaded."),
            Self::ModuleChanged(name) => write!(f, "{name} is another version. Rescan."),
            Self::Base => write!(f, "The base lies outside of its module."),
            Self::Null { step } => write!(f, "Step {step}: the pointer is empty."),
            Self::Unreadable { step, address } => {
                write!(f, "Step {step}: cannot read {address:X}.")
            }
            Self::Overflow { step } => write!(f, "Step {step}: the address is out of range."),
        }
    }
}

impl PointerPath {
    /// Checks a path which did not come from a scan.
    pub fn validate(&self) -> Result<(), String> {
        if ![4, 8].contains(&self.width) {
            return Err("A pointer has 4 or 8 bytes.".into());
        }
        if self.offsets.len() > MAX_OFFSETS {
            return Err(format!("A path has at most {MAX_OFFSETS} offsets."));
        }
        if self.offsets.iter().any(|o| o.unsigned_abs() > MAX_OFFSET) {
            return Err(format!("An offset can be at most {MAX_OFFSET:#x}."));
        }
        if let Some(name) = &self.module
            && (name.is_empty() || name.len() > MAX_NAME || name.chars().any(char::is_control))
        {
            return Err("This is not the name of a module.".into());
        }
        let limit = if self.width == 4 {
            u64::from(u32::MAX)
        } else {
            u64::MAX
        };
        if self.base > limit {
            return Err("The base is out of range.".into());
        }
        Ok(())
    }

    /// Survives a restart in principle.
    pub fn stable(&self) -> bool {
        self.module.is_some()
    }

    /// Follows the path. `modules` are the loaded ones. With `same_version`,
    /// a path of another version of its module is refused.
    pub fn resolve(
        &self,
        target: &dyn Target,
        modules: &[Module],
        same_version: bool,
    ) -> Result<u64, ResolveError> {
        if self.width != target.width() {
            return Err(ResolveError::Width {
                path: self.width,
                process: target.width(),
            });
        }
        let mut address = match &self.module {
            Some(name) => {
                let module = module(modules, name)
                    .ok_or_else(|| ResolveError::ModuleMissing(name.clone()))?;
                if same_version && self.module_stamp != 0 && module.stamp != self.module_stamp {
                    return Err(ResolveError::ModuleChanged(name.clone()));
                }
                if self.base >= module.range.end - module.range.start {
                    return Err(ResolveError::Base);
                }
                module.range.start + self.base
            }
            None => self.base,
        };
        let width = usize::from(self.width);
        for (index, offset) in self.offsets.iter().enumerate() {
            let step = index + 1;
            let mut bytes = [0; 8];
            if target.read(address, &mut bytes[..width]) != width {
                return Err(ResolveError::Unreadable { step, address });
            }
            let pointer = target.strip(u64::from_le_bytes(bytes));
            if pointer == 0 {
                return Err(ResolveError::Null { step });
            }
            address = pointer
                .checked_add_signed(*offset)
                .filter(|a| width == 8 || *a <= u64::from(u32::MAX))
                .ok_or(ResolveError::Overflow { step })?;
        }
        if target.read(address, &mut [0]) != 1 {
            return Err(ResolveError::Unreadable {
                step: self.offsets.len() + 1,
                address,
            });
        }
        Ok(address)
    }

    /// `game.exe+1A0 → +10 → -8`
    pub fn describe(&self) -> String {
        let mut text = match &self.module {
            Some(name) => format!("{name}+{:X}", self.base),
            None => format!("{:X} (absolute)", self.base),
        };
        for offset in &self.offsets {
            let sign = if *offset < 0 { '-' } else { '+' };
            text += &format!(" → {sign}{:X}", offset.unsigned_abs());
        }
        text
    }

    /// A form without spaces, for the saved lists:
    /// `ptr1;width;module;stamp;base;offsets`
    pub fn encode(&self) -> String {
        let module = self.module.as_deref().map_or("-".into(), escape);
        let offsets: Vec<_> = self
            .offsets
            .iter()
            .map(|o| {
                let sign = if *o < 0 { "-" } else { "" };
                format!("{sign}{:x}", o.unsigned_abs())
            })
            .collect();
        format!(
            "ptr1;{};{module};{:x};{:x};{}",
            self.width,
            self.module_stamp,
            self.base,
            offsets.join(",")
        )
    }

    pub fn decode(text: &str) -> Option<Self> {
        if text.len() > 4000 {
            return None;
        }
        let mut fields = text.strip_prefix("ptr1;")?.split(';');
        let width = fields.next()?.parse().ok()?;
        let module = match fields.next()? {
            "-" => None,
            name => Some(unescape(name)?),
        };
        let module_stamp = u32::from_str_radix(fields.next()?, 16).ok()?;
        let base = u64::from_str_radix(fields.next()?, 16).ok()?;
        let offsets = fields
            .next()?
            .split(',')
            .filter(|o| !o.is_empty())
            .take(MAX_OFFSETS + 1)
            .map(|o| i64::from_str_radix(o, 16).ok())
            .collect::<Option<_>>()?;
        let path = Self {
            width,
            module,
            module_stamp,
            base,
            offsets,
        };
        (fields.next().is_none() && path.validate().is_ok()).then_some(path)
    }
}

fn escape(name: &str) -> String {
    if name == "-" {
        return "%2D".into();
    }
    name.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"._-".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn unescape(text: &str) -> Option<String> {
    let mut bytes = Vec::new();
    let mut rest = text.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        if first == b'%' {
            let hex = std::str::from_utf8(after.get(..2)?).ok()?;
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
            rest = &after[2..];
        } else {
            bytes.push(first);
            rest = after;
        }
    }
    String::from_utf8(bytes).ok()
}

pub fn module<'a>(modules: &'a [Module], name: &str) -> Option<&'a Module> {
    modules.iter().find(|m| m.name.eq_ignore_ascii_case(name))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Most pointers on the way.
    pub depth: usize,
    /// How far behind the place a pointer leads to the next one can be.
    pub max_offset: u64,
    /// How far before it.
    pub max_negative: u64,
    /// Pointers are only looked for at multiples of this.
    pub alignment: u64,
    pub max_results: usize,
    /// For the list of all pointers, in MiB.
    pub memory_mb: usize,
    /// Places which are followed back.
    pub max_nodes: usize,
    /// Only paths which start in these modules. Empty: any.
    pub modules: Vec<String>,
    /// Also list paths which start at an absolute address.
    pub unstable: bool,
    /// Only look for pointers in this range of addresses.
    pub from: u64,
    pub to: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            depth: 4,
            max_offset: 0x800,
            max_negative: 0,
            alignment: 4,
            max_results: 5000,
            memory_mb: if cfg!(target_os = "android") {
                128
            } else {
                512
            },
            max_nodes: 1_000_000,
            modules: Vec::new(),
            unstable: false,
            from: 0,
            to: u64::MAX,
        }
    }
}

impl Settings {
    pub fn check(&self) -> Result<(), String> {
        let fail = |text: &str| Err(text.to_owned());
        if !(1..=MAX_DEPTH).contains(&self.depth) {
            return fail("The depth must be between 1 and 7.");
        }
        if self.max_offset > MAX_OFFSET || self.max_negative > MAX_OFFSET {
            return fail("An offset can be at most 0x100000.");
        }
        if ![1, 2, 4, 8].contains(&self.alignment) {
            return fail("The alignment must be 1, 2, 4 or 8.");
        }
        if !(1..=MAX_RESULTS).contains(&self.max_results) {
            return fail("The number of results must be between 1 and 100000.");
        }
        if !(1..=4096).contains(&self.memory_mb) {
            return fail("The memory budget must be between 1 and 4096 MiB.");
        }
        if self.max_nodes == 0 || self.max_nodes > 10_000_000 {
            return fail("The number of places must be between 1 and 10000000.");
        }
        if self.from >= self.to {
            return fail("The address range is empty.");
        }
        Ok(())
    }
}

/// Shared with the thread which scans.
#[derive(Default)]
pub struct Control {
    /// From 0 to 100.
    pub progress: AtomicU32,
    pub cancel: AtomicBool,
}

impl Control {
    fn at(&self, percent: u32) {
        self.progress.fetch_max(percent.min(100), Relaxed);
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Relaxed)
    }
}

#[derive(Debug, Default)]
pub struct Outcome {
    pub paths: Vec<PointerPath>,
    /// Why paths may be missing.
    pub warnings: Vec<String>,
}

struct Node {
    address: u64,
    level: usize,
    /// Offset from what is stored here, and the place it leads to.
    edges: Vec<(i64, usize)>,
    /// Module and offset in it.
    root: Option<(usize, u64)>,
}

/// Every pointer: what it holds and where it is, sorted.
fn index(
    target: &dyn Target,
    settings: &Settings,
    control: &Control,
    warnings: &mut Vec<String>,
) -> io::Result<Vec<(u64, u64)>> {
    let regions = target.regions()?;
    let width = u64::from(target.width());
    let align = settings.alignment;
    let valid: Vec<Range<u64>> = regions.clone();
    let (Some(first), Some(last)) = (valid.first(), valid.last()) else {
        return Ok(Vec::new());
    };
    // A pointer can lead a little before or behind a region.
    let lowest = first.start.saturating_sub(settings.max_offset).max(1);
    let highest = last.end.saturating_add(settings.max_negative);
    let near = |value: u64| {
        let next = valid.partition_point(|r| r.end.saturating_add(settings.max_negative) <= value);
        valid
            .get(next)
            .is_some_and(|r| value >= r.start.saturating_sub(settings.max_offset))
    };
    let chunks: Vec<(Range<u64>, u64)> = regions
        .iter()
        .flat_map(|r| {
            let start = r.start.max(settings.from);
            let end = r.end.min(settings.to);
            let start = start.checked_next_multiple_of(align).unwrap_or(u64::MAX);
            (start..end)
                .step_by(CHUNK)
                .map(move |at| (at..end.min(at.saturating_add(CHUNK as u64)), end))
        })
        .collect();
    let limit = settings.memory_mb * 1024 * 1024 / size_of::<(u64, u64)>();
    let next = AtomicUsize::new(0);
    let total = AtomicUsize::new(0);
    let unread = AtomicUsize::new(0);
    let found = Mutex::new(Vec::new());
    let work = || {
        // The last pointer of a chunk can reach into the next one.
        let mut buffer = vec![0; CHUNK + 8];
        while !control.cancelled() && total.load(Relaxed) < limit {
            let index = next.fetch_add(1, Relaxed);
            let Some((chunk, end)) = chunks.get(index) else {
                break;
            };
            control.at((index * 70 / chunks.len()) as u32);
            let length = (chunk.end - chunk.start) as usize;
            let extra = (end - chunk.end).min(width - 1) as usize;
            let part = &mut buffer[..length + extra];
            let read = |at: u64, part: &mut [u8]| target.read(at, part);
            let mut own = Vec::new();
            let parts = super::read_parts(read, chunk.start, part);
            let got: usize = parts.iter().map(Range::len).sum();
            unread.fetch_add(part.len() - got, Relaxed);
            for range in parts {
                let from = (chunk.start + range.start as u64)
                    .checked_next_multiple_of(align)
                    .map_or(range.end, |a| (a - chunk.start) as usize);
                let mut at = from;
                while at < length && at + width as usize <= range.end {
                    let mut bytes = [0; 8];
                    bytes[..width as usize].copy_from_slice(&part[at..at + width as usize]);
                    let value = target.strip(u64::from_le_bytes(bytes));
                    if (lowest..highest).contains(&value) && near(value) {
                        own.push((value, chunk.start + at as u64));
                    }
                    at += align as usize;
                }
            }
            total.fetch_add(own.len(), Relaxed);
            found.lock().unwrap().append(&mut own);
        }
    };
    // The game needs processors too.
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get() / 2);
    std::thread::scope(|scope| {
        for _ in 0..threads.clamp(1, 8) {
            scope.spawn(work);
        }
    });
    let mut found = found.into_inner().unwrap();
    if found.len() >= limit {
        found.truncate(limit);
        warnings.push(format!(
            "The memory budget of {} MiB was reached. Paths are missing.",
            settings.memory_mb
        ));
    }
    let unread = unread.into_inner();
    if unread > 0 {
        warnings.push(format!(
            "{} KiB could not be read and were skipped.",
            unread.div_ceil(1024)
        ));
    }
    found.sort_unstable();
    Ok(found)
}

/// Looks for paths to `address`. After a cancellation the outcome holds what
/// was found until then.
pub fn scan(
    target: &dyn Target,
    address: u64,
    settings: &Settings,
    control: &Control,
) -> Result<Outcome, String> {
    settings.check()?;
    if target.read(address, &mut [0]) != 1 {
        return Err(format!("Nothing can be read at {address:X}."));
    }
    let width = target.width();
    let modules = target.modules();
    let allowed = |name: &str| {
        settings.modules.is_empty()
            || settings
                .modules
                .iter()
                .any(|m| m.eq_ignore_ascii_case(name))
    };
    let inside = |address: u64| {
        modules
            .iter()
            .position(|m| m.range.contains(&address))
            .map(|i| (i, address - modules[i].range.start))
    };
    let mut warnings = Vec::new();
    if modules.is_empty() {
        warnings.push("No module was found, so no path can start in one.".into());
    }
    let pointers = index(target, settings, control, &mut warnings).map_err(|e| e.to_string())?;
    let mut nodes = vec![Node {
        address,
        level: 0,
        edges: Vec::new(),
        root: inside(address),
    }];
    let mut known = HashMap::from([(address, 0)]);
    let mut front = vec![0];
    let mut full = false;
    for level in 1..=settings.depth {
        let mut next = Vec::new();
        for (done, &child) in front.iter().enumerate() {
            if done % 256 == 0 {
                if control.cancelled() {
                    break;
                }
                let part = (level - 1) as f32 + done as f32 / front.len() as f32;
                control.at(70 + (part * 25. / settings.depth as f32) as u32);
            }
            let Node { address, root, .. } = nodes[child];
            // A path starts at the data of a module. No need to go on there.
            if root.is_some() {
                continue;
            }
            let low = address.saturating_sub(settings.max_offset);
            let high = address.saturating_add(settings.max_negative);
            let start = pointers.partition_point(|p| p.0 < low);
            for &(value, place) in pointers[start..].iter().take_while(|p| p.0 <= high) {
                let offset = address.wrapping_sub(value) as i64;
                let index = match known.get(&place) {
                    Some(&index) => index,
                    None if nodes.len() >= settings.max_nodes => {
                        full = true;
                        continue;
                    }
                    None => {
                        let index = nodes.len();
                        nodes.push(Node {
                            address: place,
                            level,
                            edges: Vec::new(),
                            root: inside(place),
                        });
                        known.insert(place, index);
                        next.push(index);
                        index
                    }
                };
                // Only towards the target, which rules out loops.
                let node = &mut nodes[index];
                if node.level == level {
                    node.edges.push((offset, child));
                    if node.edges.len() > 2 * EDGES {
                        node.edges.sort_unstable_by_key(|e| e.0.unsigned_abs());
                        node.edges.truncate(EDGES);
                    }
                }
            }
        }
        front = next;
        if front.is_empty() || control.cancelled() {
            break;
        }
    }
    if full {
        warnings.push(format!(
            "More than {} places lead to the target. Paths are missing.",
            settings.max_nodes
        ));
    }
    for node in &mut nodes {
        node.edges.sort_unstable_by_key(|e| e.0.unsigned_abs());
        node.edges.truncate(EDGES);
    }
    // Short paths and the program itself first.
    let mut roots: Vec<usize> = (0..nodes.len())
        .filter(|&i| {
            nodes[i]
                .root
                .is_some_and(|(m, _)| allowed(&modules[m].name))
        })
        .collect();
    roots.sort_unstable_by_key(|&i| (nodes[i].level, nodes[i].root));
    let deepest = nodes.iter().map(|n| n.level).max().unwrap_or(0);
    if settings.unstable {
        roots.extend(
            (0..nodes.len())
                .filter(|&i| nodes[i].root.is_none() && nodes[i].level == deepest && deepest > 0),
        );
    }
    let mut paths = Vec::new();
    let mut more = false;
    for root in roots {
        if paths.len() >= settings.max_results {
            more = true;
            break;
        }
        let (module, base) = match nodes[root].root {
            Some((m, base)) => (Some(&modules[m]), base),
            None => (None, nodes[root].address),
        };
        let first = paths.len();
        let mut offsets = Vec::new();
        // Each entry: a node and which of its edges comes next.
        let mut stack = vec![(root, 0)];
        while let Some((node, edge)) = stack.pop() {
            if nodes[node].level == 0 {
                if paths.len() - first >= PER_ROOT || paths.len() >= settings.max_results {
                    more = true;
                    break;
                }
                paths.push(PointerPath {
                    width,
                    module: module.map(|m| m.name.clone()),
                    module_stamp: module.map_or(0, |m| m.stamp),
                    base,
                    offsets: offsets.clone(),
                });
                offsets.pop();
            } else if let Some(&(offset, child)) = nodes[node].edges.get(edge) {
                stack.push((node, edge + 1));
                stack.push((child, 0));
                offsets.push(offset);
            } else {
                offsets.pop();
            }
        }
    }
    if more {
        warnings.push("There are more paths than are listed.".into());
    }
    // The game went on meanwhile.
    let found = paths.len();
    let loaded = target.modules();
    paths.retain(|p| p.resolve(target, &loaded, true) == Ok(address));
    if paths.len() < found {
        warnings.push(format!(
            "{} paths changed during the scan and were left out.",
            found - paths.len()
        ));
    }
    rank(&mut paths, loaded.first().map(|m| m.name.as_str()));
    if control.cancelled() {
        warnings.push("The scan was cancelled. The results are incomplete.".into());
    } else if !target.alive() {
        warnings.push("The game ended during the scan.".into());
    }
    control.at(100);
    Ok(Outcome { paths, warnings })
}

/// The most promising paths first: stable, short, of the program itself, with
/// small offsets.
fn rank(paths: &mut Vec<PointerPath>, program: Option<&str>) {
    paths.sort_by_cached_key(|p| {
        (
            !p.stable(),
            p.offsets.len(),
            p.module.as_deref() != program,
            p.offsets.iter().filter(|o| **o < 0).count(),
            p.offsets.iter().map(|o| o.unsigned_abs()).sum::<u64>(),
            p.module.clone(),
            p.base,
        )
    });
    paths.dedup();
}

/// Keeps the paths which lead to `address` now, for example after a restart.
/// Another version of a module is accepted, and noted in the kept paths. None if
/// cancelled, so that nothing is lost.
pub fn rescan(
    target: &dyn Target,
    paths: &[PointerPath],
    address: u64,
    control: &Control,
) -> Option<Vec<PointerPath>> {
    let modules = target.modules();
    let mut kept = Vec::new();
    for (index, path) in paths.iter().enumerate() {
        if index % 256 == 0 {
            if control.cancelled() {
                return None;
            }
            control.at((index * 100 / paths.len()) as u32);
        }
        if path.resolve(target, &modules, false) == Ok(address) {
            let mut path = path.clone();
            if let Some(found) = path.module.as_deref().and_then(|n| module(&modules, n)) {
                path.module_stamp = found.stamp;
            }
            kept.push(path);
        }
    }
    control.at(100);
    Some(kept)
}

const FORMAT: &str = "universalcheats-pointer-scan";

/// The candidates of a scan, in a file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedScan {
    format: String,
    version: u32,
    /// File name of the program.
    pub program: String,
    pub width: u8,
    pub kind: String,
    #[serde(default)]
    pub label: String,
    pub settings: Settings,
    pub paths: Vec<PointerPath>,
}

impl SavedScan {
    pub fn new(
        program: &str,
        width: u8,
        kind: &str,
        label: &str,
        settings: &Settings,
        paths: &[PointerPath],
    ) -> Self {
        Self {
            format: FORMAT.into(),
            version: 1,
            program: program.into(),
            width,
            kind: kind.into(),
            label: label.into(),
            settings: settings.clone(),
            paths: paths.to_vec(),
        }
    }

    pub fn save(&self, file: &Path) -> io::Result<()> {
        let bytes = serde_json::to_vec(self)?;
        if bytes.len() as u64 > MAX_FILE {
            return Err(io::Error::other("Too many paths to save. Rescan first."));
        }
        let folder = file.parent().ok_or(io::ErrorKind::InvalidInput)?;
        fs::create_dir_all(folder)?;
        let mut temp = tempfile::NamedTempFile::new_in(folder)?;
        io::Write::write_all(&mut temp, &bytes)?;
        temp.persist(file)?;
        Ok(())
    }

    /// Reads a file and checks it for this program.
    pub fn load(file: &Path, program: &str, width: u8) -> Result<Self, String> {
        let mut bytes = Vec::new();
        fs::File::open(file)
            .and_then(|f| f.take(MAX_FILE + 1).read_to_end(&mut bytes))
            .map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_FILE {
            return Err("The file is too large.".into());
        }
        let scan: Self =
            serde_json::from_slice(&bytes).map_err(|e| format!("The file is damaged: {e}"))?;
        if scan.format != FORMAT || scan.version != 1 {
            return Err("This is not a pointer scan of this version.".into());
        }
        if scan.width != width || scan.paths.iter().any(|p| p.width != width) {
            return Err(format!(
                "These paths are of a {}-bit program, and this one is {}-bit.",
                u32::from(scan.width) * 8,
                u32::from(width) * 8
            ));
        }
        if !scan.program.eq_ignore_ascii_case(program) {
            return Err(format!("These paths are of {}.", scan.program));
        }
        if scan.paths.len() > MAX_RESULTS || !KINDS.contains(&scan.kind.as_str()) {
            return Err("The file has invalid content.".into());
        }
        for path in &scan.paths {
            path.validate()?;
        }
        Ok(scan)
    }
}

#[cfg(test)]
#[path = "pointer_tests.rs"]
pub(crate) mod tests;
