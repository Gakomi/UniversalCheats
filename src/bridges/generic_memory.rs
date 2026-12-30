//! Shared, non-stopping scanner for games with no script bridge.
#[cfg(not(target_os = "android"))]
use super::{Bridge, LaunchOptions, Session, session};
use crate::state::{Compare, MEMORY, PATH, RouteState, Target, UnityRow};
#[cfg(not(target_os = "android"))]
use crate::{detector::Game, state::SharedState};
use futures_util::{FutureExt, SinkExt, StreamExt};
use serde::Deserialize;
#[cfg(not(target_os = "android"))]
use std::path::Path;
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    io,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
        mpsc,
    },
    time::{Duration, Instant},
};
#[cfg(not(target_os = "android"))]
use sysinfo::System;
use tokio::io::DuplexStream;
use tokio_util::codec::{Framed, LinesCodec};

pub mod handle;
#[cfg(target_os = "linux")]
#[path = "wolfrpg/linux.rs"]
mod memory;
#[cfg(target_os = "windows")]
#[path = "wolfrpg/windows.rs"]
mod memory;
pub mod pointer;
pub(super) mod remote;
mod route;

use handle::{Answer, Found, Handle, Job, Request};
#[cfg(not(target_os = "android"))]
pub(super) use memory::Process;
#[cfg(target_os = "linux")]
pub(super) use memory::adopt_descendants;
#[cfg(target_os = "linux")]
pub(super) use memory::configure_speed;
use pointer::{Module, PointerPath, Target as PointerTarget};

#[cfg(not(target_os = "android"))]
pub(super) struct GenericMemory;

#[cfg(not(target_os = "android"))]
impl Bridge for GenericMemory {
    fn connect(
        &self,
        game: &Game,
        state: SharedState,
        options: &LaunchOptions,
    ) -> io::Result<Session> {
        #[cfg(target_os = "linux")]
        if options.steam_id.is_some() {
            return Err(io::Error::other(
                "Use Launch & Connect or the Steam launch option --wrap %command% for process memory access.",
            ));
        }
        if game.engine.memory_only()
            && let Some(exe) = &game.executable
            && find(&mut System::new(), exe, Scope::Attach)?.is_some()
        {
            return Err(io::Error::other(
                "This game is running. Use Attach to Running Process or close it before launching.",
            ));
        }
        session::launch_and_connect(game, state, options, session::Mode::Memory)
    }
}

/// Running copies of the game which are out of our reach, with the reason.
#[cfg(target_os = "linux")]
pub fn strays(game: &Game) -> Vec<(u32, io::Error)> {
    if game.engine != crate::detector::EngineKind::WolfRpg {
        return Vec::new();
    }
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

/// Between two checks of the locked values, even with live refresh paused.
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
const MAX_COPY: u64 = if cfg!(test) {
    // Tests search their own process, in which all the others run as well.
    8192
} else if cfg!(target_os = "android") {
    512
} else {
    1024
} * 1024
    * 1024;

/// Which processes count as the game. A generic attach requires the exact
/// image; a new Linux launch can also hand off to a tagged game child.
#[cfg(not(target_os = "android"))]
#[derive(Clone, Copy)]
pub(super) enum Scope<'a> {
    /// As found by its executable, also in Wine.
    Game,
    Attach,
    Launch(&'a str),
}

/// What the memory belongs to.
#[cfg_attr(target_os = "android", allow(dead_code))] // Only an app is possible.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Role {
    Wolf,
    Generic,
    /// A game that has a bridge as well, which decides when the session ends.
    Beside,
    /// An Android app with a bridge that only passes its memory on.
    App,
}

/// What the engine asks of a game.
pub(super) trait Access: route::Memory + Send + 'static {
    /// Results which are this close are read together with what is between them.
    const GAP: u64 = 256;

    /// Whether all bytes were written.
    fn write(&self, address: u64, bytes: &[u8]) -> bool;
    /// False once the game has ended.
    fn alive(&self) -> bool;
    /// Where the program is, if it was found.
    fn image(&self) -> Option<route::Image>;

    /// All writable data, also that of libraries.
    fn data_regions(&self) -> io::Result<Vec<Range<u64>>> {
        self.regions()
    }
    /// Loaded program files and libraries, the program itself first.
    fn modules(&self) -> Vec<Module> {
        self.image()
            .map(|image| Module {
                name: "program".into(),
                range: image.range,
                stamp: image.stamp,
            })
            .into_iter()
            .collect()
    }
    /// Writes only where the game itself can write.
    fn write_data(&self, address: u64, bytes: &[u8]) -> bool {
        let end = address.saturating_add(bytes.len() as u64);
        let inside = |r: &Range<u64>| r.start <= address && end <= r.end;
        self.data_regions().is_ok_and(|all| all.iter().any(inside)) && self.write(address, bytes)
    }

    /// Whether the game has a window, if that can be known.
    fn has_window(&self) -> Option<bool> {
        None
    }
    fn kill(&self) -> io::Result<()> {
        Ok(())
    }

    /// Whether `set_speed` works, which can take a while to find out.
    fn has_speed(&self) -> bool {
        false
    }
    fn set_speed(&self, _: f32) -> bool {
        false
    }
}

impl<P: Access> PointerTarget for P {
    fn read(&self, address: u64, buffer: &mut [u8]) -> usize {
        route::Memory::read(self, address, buffer)
    }

    fn write(&self, address: u64, bytes: &[u8]) -> bool {
        self.write_data(address, bytes)
    }

    fn regions(&self) -> io::Result<Vec<Range<u64>>> {
        self.data_regions()
    }

    fn modules(&self) -> Vec<Module> {
        Access::modules(self)
    }

    fn width(&self) -> u8 {
        if self.image().is_none_or(|image| image.wide) {
            8
        } else {
            4
        }
    }

    fn strip(&self, pointer: u64) -> u64 {
        match self.image() {
            Some(image) if image.android && image.wide => pointer & u64::MAX >> 8,
            _ => pointer,
        }
    }

    fn alive(&self) -> bool {
        Access::alive(self)
    }
}

/// What tells versions of a loaded Windows program or library apart. Its header
/// in memory holds the address it was loaded to, so only some fields count.
#[cfg(not(target_os = "android"))]
fn module_stamp(read: impl Fn(u64, &mut [u8]) -> usize, base: u64) -> u32 {
    let mut head = [0; 4096];
    let length = read(base, &mut head);
    let head = &head[..length];
    if !head.starts_with(b"MZ") {
        return stamp(head);
    }
    let word = |at: usize| head.get(at..at + 4);
    let Some(nt) = word(0x3c).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize) else {
        return 0;
    };
    // Time of the build, size in memory and checksum.
    let parts = [
        nt.checked_add(8),
        nt.checked_add(0x50),
        nt.checked_add(0x58),
    ];
    let bytes: Vec<u8> = parts
        .into_iter()
        .filter_map(|at| word(at?.min(head.len())))
        .flatten()
        .copied()
        .collect();
    stamp(&bytes)
}

#[cfg(target_os = "linux")]
fn game_image(pid: u32, exe: &Path, launch: Option<&str>) -> Option<std::path::PathBuf> {
    let root = exe.parent()?;
    let proc = Path::new("/proc").join(pid.to_string());
    let image = std::fs::read_link(proc.join("exe")).ok()?;
    let wine = image.file_name()?.to_str()?.starts_with("wine");
    if image != exe && !image.starts_with(root) && !wine {
        return None;
    }
    if let Some(token) = launch {
        let tag = format!("UNIVERSALCHEATS_GAME={token}");
        let env = std::fs::read(proc.join("environ")).ok()?;
        if !env.split(|b| *b == 0).any(|s| s == tag.as_bytes()) {
            return None;
        }
    }
    if image == exe {
        return Some(image);
    }
    if wine {
        // Verify a mapped PE image rather than trusting a process title.
        let maps = std::fs::read_to_string(proc.join("maps")).ok()?;
        let mut files = maps.lines().filter_map(|line| {
            let file = Path::new(&line[line.find('/')?..]);
            (file.starts_with(root) && file.extension()?.eq_ignore_ascii_case("exe"))
                .then_some(file)
        });
        if files.clone().any(|p| p == exe) {
            return Some(exe.into());
        }
        return launch.and_then(|_| files.next().map(Path::to_owned));
    }
    launch.map(|_| image)
}

/// The running game, once it exists. Several processes can match, for example
/// a launcher stub. The game is the one using the most memory.
#[cfg(not(target_os = "android"))]
pub(super) fn find(sys: &mut System, exe: &Path, scope: Scope<'_>) -> io::Result<Option<Process>> {
    if matches!(scope, Scope::Launch("")) {
        return Err(io::Error::other("Missing game launch token."));
    }
    let mut best: Option<(u64, Process)> = None;
    let mut error = None;
    let candidates = crate::steam::processes(sys, exe);
    #[cfg(target_os = "linux")]
    let candidates = if matches!(scope, Scope::Launch(_)) {
        sys.processes().keys().map(|p| p.as_u32()).collect()
    } else {
        candidates
    };
    for pid in candidates {
        if pid == std::process::id() {
            continue;
        }
        let image = match scope {
            Scope::Game => exe.to_owned(),
            Scope::Attach | Scope::Launch(_) => {
                #[cfg(target_os = "linux")]
                {
                    let launch = match scope {
                        Scope::Launch(tag) => Some(tag),
                        _ => None,
                    };
                    let Some(path) = game_image(pid, exe, launch) else {
                        continue;
                    };
                    if path != exe
                        && !crate::detector::detect(&path)
                            .is_ok_and(|g| !g.has_anticheat && g.engine.memory_only())
                    {
                        continue;
                    }
                    path
                }
                #[cfg(target_os = "windows")]
                {
                    let actual = sys
                        .process(sysinfo::Pid::from_u32(pid))
                        .and_then(|p| p.exe())
                        .and_then(|p| p.canonicalize().ok());
                    if actual.as_deref() != Some(exe) {
                        continue;
                    }
                    exe.to_owned()
                }
            }
        };
        match Process::open(pid, &image).and_then(|p| Ok((p.regions()?, p))) {
            Ok((regions, process)) => {
                let size = regions.iter().map(|r| r.end - r.start).sum();
                if matches!(scope, Scope::Attach) && best.is_some() {
                    return Err(io::Error::other(
                        "Multiple copies are running. Close the other copies before attaching.",
                    ));
                }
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

/// What the program file of a game tells about its memory.
#[cfg(not(target_os = "android"))]
struct Header {
    /// The end of the addresses it can use. WOLF RPG games are 32-bit programs
    /// so far, and Wine keeps its own 64-bit data above their addresses.
    limit: u64,
    /// Whether pointers have eight bytes.
    wide: bool,
    /// Tells versions of the game apart.
    stamp: u32,
}

#[cfg(not(target_os = "android"))]
impl Header {
    fn read(exe: &Path) -> Self {
        use std::io::Read;
        let mut bytes = Vec::new();
        if let Ok(file) = std::fs::File::open(exe) {
            let _ = file.take(4096).read_to_end(&mut bytes);
        }
        let word = |at: usize| {
            let word = bytes.get(at..at + 4)?;
            Some(u32::from_le_bytes(word.try_into().unwrap()))
        };
        // The machine follows the signature.
        let machine = word(0x3c)
            .map(|at| at as usize)
            .filter(|at| word(*at) == Some(0x4550))
            .and_then(|at| word(at + 4));
        let windows = machine.is_some_and(|m| m as u16 == 0x014c);
        let linux = bytes.starts_with(b"\x7fELF\x01");
        Self {
            limit: if windows { 1 << 32 } else { u64::MAX },
            wide: !windows && !linux,
            stamp: stamp(&bytes),
        }
    }

    /// The size of a loaded Windows program, from its header in memory.
    fn size(read: impl Fn(u64, &mut [u8]) -> usize, base: u64) -> Option<u64> {
        let word = |at: u64| {
            let mut bytes = [0; 4];
            (read(base + at, &mut bytes) == 4).then(|| u64::from(u32::from_le_bytes(bytes)))
        };
        if word(0)? as u16 != u16::from_le_bytes(*b"MZ") {
            return None;
        }
        word(word(0x3c)? + 0x50)
    }
}

fn stamp(header: &[u8]) -> u32 {
    header.iter().fold(0x811c_9dc5, |hash, byte| {
        (hash ^ u32::from(*byte)).wrapping_mul(0x0100_0193)
    })
}

/// Addresses, access and file of one line of `/proc/<pid>/maps`.
pub(super) fn mapping(line: &str) -> Option<(Range<u64>, &str, &str)> {
    let mut fields = line.splitn(6, ' ');
    let (start, end) = fields.next()?.split_once('-')?;
    let access = fields.next()?;
    let path = fields.nth(3).unwrap_or_default().trim();
    let range = u64::from_str_radix(start, 16).ok()?..u64::from_str_radix(end, 16).ok()?;
    Some((range, access, path))
}

/// Fills `buffer` with what can be read, and tells which parts that are. The
/// game may have released some of the memory since it was listed.
fn read_parts(
    read: impl Fn(u64, &mut [u8]) -> usize,
    start: u64,
    buffer: &mut [u8],
) -> Vec<Range<usize>> {
    const PAGE: u64 = 4096;
    let mut parts = Vec::new();
    let mut at = 0;
    while at < buffer.len() {
        let count = read(start + at as u64, &mut buffer[at..]);
        if count > 0 {
            parts.push(at..at + count);
            at += count;
        }
        if at < buffer.len() {
            // The next page can still be there.
            at = ((start + at as u64 + 1).next_multiple_of(PAGE) - start) as usize;
        }
    }
    parts
}

#[cfg(not(target_os = "android"))]
impl route::Memory for Process {
    fn regions(&self) -> io::Result<Vec<Range<u64>>> {
        Process::regions(self)
    }

    fn read(&self, address: u64, buffer: &mut [u8]) -> usize {
        Process::read(self, address, buffer)
    }
}

#[cfg(not(target_os = "android"))]
impl Access for Process {
    fn write(&self, address: u64, bytes: &[u8]) -> bool {
        Process::write(self, address, bytes)
    }

    fn alive(&self) -> bool {
        Process::alive(self)
    }

    fn image(&self) -> Option<route::Image> {
        Process::image(self)
    }

    fn data_regions(&self) -> io::Result<Vec<Range<u64>>> {
        Process::data_regions(self)
    }

    fn modules(&self) -> Vec<Module> {
        Process::modules(self)
    }

    fn write_data(&self, address: u64, bytes: &[u8]) -> bool {
        Process::write_data(self, address, bytes)
    }

    fn has_window(&self) -> Option<bool> {
        Process::has_window(self)
    }

    fn kill(&self) -> io::Result<()> {
        Process::kill(self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Kind {
    Int,
    Long,
    Float,
    Double,
    Short,
    Byte,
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
    const ALL: [(Self, &'static str); 7] = [
        (Self::Int, "Int"),
        (Self::Long, "Long"),
        (Self::Float, "Float"),
        (Self::Double, "Double"),
        (Self::Tagged, "Tagged"),
        (Self::Short, "Short"),
        (Self::Byte, "Byte"),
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
            Self::Short => 2,
            Self::Byte => 1,
            _ => 4,
        }
    }

    fn encode(self, text: &str) -> Option<[u8; 8]> {
        let mut bytes = [0; 8];
        match self {
            Self::Short => bytes[..2].copy_from_slice(&text.parse::<i16>().ok()?.to_le_bytes()),
            Self::Byte => bytes[0] = text.parse::<u8>().ok()?,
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
            Self::Short => i16::from_le_bytes(bytes[..2].try_into().unwrap()).to_string(),
            Self::Byte => bytes[0].to_string(),
            Self::Int => small().to_string(),
            Self::Tagged if small() & 1 == 1 => (small() >> 1).to_string(),
            Self::Tagged => return None,
            Self::Long => i64::from_le_bytes(bytes[..8].try_into().unwrap()).to_string(),
            Self::Float => f32::from_le_bytes(bytes[..4].try_into().unwrap()).to_string(),
            Self::Double => self.float(bytes).to_string(),
        })
    }

    fn target(self, text: &str, rounded: bool) -> Option<Test> {
        let exact = self.encode(text)?;
        Some(match self {
            Self::Float | Self::Double if rounded => Test::Near(Target::parse(text)?),
            _ => Test::Bytes(exact),
        })
    }

    fn compare(self, now: &[u8], previous: &[u8]) -> Option<Ordering> {
        let small = |b: &[u8]| i32::from_le_bytes(b[..4].try_into().unwrap());
        let large = |b: &[u8]| i64::from_le_bytes(b[..8].try_into().unwrap());
        let short = |b: &[u8]| i16::from_le_bytes(b[..2].try_into().unwrap());
        match self {
            Self::Short => Some(short(now).cmp(&short(previous))),
            Self::Byte => Some(now[0].cmp(&previous[0])),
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
    /// One bit per aligned candidate, including byte and short searches.
    kept: Vec<u64>,
}

impl Block {
    /// Offsets of the results.
    fn offsets(&self, stride: usize) -> impl Iterator<Item = usize> {
        self.kept.iter().enumerate().flat_map(move |(word, &bits)| {
            let mut bits = bits;
            std::iter::from_fn(move || {
                let bit = (bits != 0).then(|| bits.trailing_zeros() as usize)?;
                bits &= bits - 1;
                Some((word * 64 + bit) * stride)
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
    List(Arc<List>, usize),
    /// Next scan while the results are still a copy, in reverse order.
    Blocks(Vec<Arc<Block>>),
}

struct Scan {
    test: Test,
    source: Source,
    found: List,
    blocks: Vec<Arc<Block>>,
}

#[derive(Deserialize)]
struct Command {
    op: Option<String>,
    action: String,
    id: String,
    kind: String,
    value: String,
}

/// How a value is found again.
enum Way {
    /// Routes which were searched for a pinned address.
    Routes(route::Routes, route::Hints),
    /// One path which the user chose from a pointer scan.
    Pointer(PointerPath),
}

/// A value that is found by its routes instead of its address.
struct Tracked {
    kind: Kind,
    way: Way,
    /// Where it is now, if the game has it.
    slot: Option<Slot>,
    lock: Option<[u8; 8]>,
    /// Checks to leave out, as the value was not there.
    rest: u32,
}

impl Tracked {
    fn parse(path: &str) -> Option<Self> {
        let (kind, routes) = path.strip_prefix(MEMORY)?.split_once(':')?;
        let way = match PointerPath::decode(routes) {
            Some(path) => Way::Pointer(path),
            None => Way::Routes(routes.parse().ok()?, Default::default()),
        };
        Some(Self {
            kind: Kind::named(kind)?,
            way,
            slot: None,
            lock: None,
            rest: 0,
        })
    }
}

/// A search for routes to one address, in threads of its own.
struct Finder {
    slot: Slot,
    progress: Arc<AtomicU32>,
    cancel: Arc<AtomicBool>,
    result: mpsc::Receiver<Option<route::Routes>>,
}

impl Finder {
    fn start(slot: Slot, process: Arc<impl Access>, image: route::Image) -> Self {
        let progress = Arc::new(AtomicU32::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (send, result) = mpsc::channel();
        let (counter, stop) = (progress.clone(), cancel.clone());
        std::thread::spawn(move || {
            let found = route::find(&*process, &image, slot.address, &counter, &stop);
            let _ = send.send(found.ok().flatten());
        });
        Self {
            slot,
            progress,
            cancel,
            result,
        }
    }
}

impl Drop for Finder {
    fn drop(&mut self) {
        self.cancel.store(true, Relaxed);
    }
}

struct Engine<P> {
    rounded: bool,
    speed: f32,
    speed_available: bool,
    process: Arc<P>,
    /// None if the program file was not found in memory.
    image: Option<route::Image>,
    /// By path.
    tracked: BTreeMap<String, Tracked>,
    /// Pinned addresses, and what is known about routes to them.
    routes: BTreeMap<Slot, RouteState>,
    finder: Option<Finder>,
    buffer: Vec<u8>,
    searches: Vec<Search>,
    undo: Option<Vec<Search>>,
    live: bool,
    pins: BTreeSet<Slot>,
    locks: HashMap<Slot, [u8; 8]>,
    message: String,
}

impl<P: Access> Engine<P> {
    fn new(process: P, rounded: bool) -> Self {
        Self {
            rounded,
            speed: 1.,
            speed_available: false,
            image: process.image(),
            process: Arc::new(process),
            tracked: BTreeMap::new(),
            routes: BTreeMap::new(),
            finder: None,
            buffer: vec![0; CHUNK + 8],
            searches: Vec::new(),
            undo: None,
            live: true,
            pins: BTreeSet::new(),
            locks: HashMap::new(),
            message: String::new(),
        }
    }

    /// The bytes of every value that can still be read.
    fn peek(&self, slots: &[Slot]) -> Vec<Option<[u8; 8]>> {
        let parts: Vec<_> = slots.iter().map(|s| (s.address, s.kind.size())).collect();
        self.process.peek(&parts)
    }

    /// Writes only inside memory which the game itself can write to now.
    /// `regions` is that memory, looked up once for several writes in a row.
    fn write(&self, slot: Slot, value: [u8; 8], regions: &mut Option<Vec<Range<u64>>>) -> bool {
        regions
            .get_or_insert_with(|| self.process.regions().unwrap_or_default())
            .iter()
            .any(|r| r.start <= slot.address && slot.end() <= r.end)
            && self.process.write(slot.address, &value[..slot.kind.size()])
    }

    /// Finds a number, or without one copies the memory to compare it later.
    fn first(&mut self, name: &str, text: &str) -> io::Result<()> {
        let tests: Vec<_> = Kind::ALL
            .into_iter()
            .filter(|(k, n)| {
                name == *n
                    || name == "All"
                        && matches!(k, Kind::Int | Kind::Long | Kind::Float | Kind::Double)
            })
            .filter_map(|(kind, _)| {
                Some((
                    kind,
                    if text.is_empty() {
                        Test::Any
                    } else {
                        kind.target(text, self.rounded)?
                    },
                ))
            })
            .collect();
        if tests.is_empty() {
            self.message = "This number does not fit the selected type.".into();
            return Ok(());
        };
        // Freed before the scan, as a common number can fill 60 MB.
        self.undo = None;
        self.searches.clear();
        let mut regions = self.process.regions()?;
        let size: u64 = regions.iter().map(|r| r.end - r.start).sum();
        if text.is_empty() && size > MAX_COPY / tests.len() as u64 {
            self.message = format!(
                "Unknown scan exceeds the {} MiB snapshot budget. Choose a single type or enter an exact number.",
                MAX_COPY >> 20
            );
            return Ok(());
        }
        regions.reverse();
        self.searches = tests
            .into_iter()
            .map(|(kind, test)| Search {
                kind,
                matches: Arc::default(),
                blocks: Vec::new(),
                scan: Some(Scan {
                    test,
                    source: Source::Regions(regions.clone()),
                    found: List::default(),
                    blocks: Vec::new(),
                }),
            })
            .collect();
        Ok(())
    }

    fn next(&mut self, compare: &str, text: &str) {
        let Some(&(compare, _)) = Compare::ALL.iter().find(|(_, name)| *name == compare) else {
            return;
        };
        if compare == Compare::Exact
            && !self
                .searches
                .iter()
                .any(|s| s.kind.target(text, self.rounded).is_some())
        {
            self.message = "This number does not fit the type of the first scan.".into();
            return;
        }
        // Share the old buffers with the running scan. Unchanged blocks can
        // also be shared by both completed scans, even for an unknown value.
        let old = std::mem::take(&mut self.searches);
        self.searches = old
            .iter()
            .filter_map(|s| {
                let test = if compare == Compare::Exact {
                    s.kind.target(text, self.rounded)?
                } else {
                    Test::Against(compare)
                };
                let source = if s.blocks.is_empty() {
                    Source::List(s.matches.clone(), 0)
                } else {
                    Source::Blocks(s.blocks.iter().rev().cloned().collect())
                };
                Some(Search {
                    kind: s.kind,
                    matches: Arc::default(),
                    blocks: vec![],
                    scan: Some(Scan {
                        test,
                        source,
                        found: List::default(),
                        blocks: Vec::new(),
                    }),
                })
            })
            .collect();
        self.undo = (!old.is_empty()).then_some(old);
    }

    fn searching(&self) -> bool {
        self.searches.iter().any(|s| s.scan.is_some())
    }

    fn step(&mut self) {
        if let Some(search) = self.searches.iter_mut().find(|s| s.scan.is_some()) {
            search.step(&*self.process, &mut self.buffer, &mut self.message);
        }
    }

    fn command(
        &mut self,
        command: Command,
        regions: &mut Option<Vec<Range<u64>>>,
    ) -> io::Result<()> {
        self.message.clear();
        match command.action.as_str() {
            "find" => self.first(&command.kind, command.value.trim())?,
            "filter" if !self.searching() => self.next(&command.kind, command.value.trim()),
            "back" if !self.searching() => {
                if let Some(old) = self.undo.take() {
                    self.searches = old;
                }
            }
            "clear" => {
                self.undo = None;
                self.searches.clear();
            }
            "live" => self.live = command.value == "true",
            "pin" => {
                if let Some(slot) = Slot::parse(&command.id) {
                    if command.value == "true" {
                        self.pins.insert(slot);
                        self.routes.entry(slot).or_insert(RouteState::Searching(0));
                    } else {
                        self.pins.remove(&slot);
                        self.routes.remove(&slot);
                        self.finder.take_if(|finder| finder.slot == slot);
                    }
                }
            }
            "route" => {
                if let Some(slot) = Slot::parse(&command.id) {
                    self.routes.insert(slot, RouteState::Searching(0));
                }
            }
            "track" => {
                self.track(&command.id);
            }
            "untrack" => {
                self.tracked.remove(&command.id);
            }
            PATH => {
                let op = command.op.as_deref();
                if self.track(&command.id).is_none() {
                    return Ok(());
                }
                // Never write through a path as it was some time ago.
                if let (Some(image), Some(value)) = (&self.image, self.tracked.get_mut(&command.id))
                    && matches!(value.way, Way::Pointer(_))
                {
                    let modules = Access::modules(&*self.process);
                    Self::locate(&self.process, image, &modules, value);
                }
                let Some(value) = self.tracked.get_mut(&command.id) else {
                    return Ok(());
                };
                if op == Some("unlock") {
                    value.lock = None;
                    return Ok(());
                }
                let (Some(new), slot) = (value.kind.encode(&command.value), value.slot) else {
                    self.message = "This number does not fit the value's type.".into();
                    return Ok(());
                };
                if op == Some("lock") {
                    value.lock = Some(new);
                }
                if let Some(slot) = slot
                    && !self.write(slot, new, regions)
                {
                    self.message = "The game has released this memory.".into();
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
                if !self.write(slot, value, regions) {
                    self.message = "The game has released this memory. Scan again.".into();
                } else if command.op.as_deref() == Some("lock") {
                    self.locks.insert(slot, value);
                }
            }
            _ => (),
        }
        Ok(())
    }
}

struct Search {
    kind: Kind,
    matches: Arc<List>,
    blocks: Vec<Arc<Block>>,
    scan: Option<Scan>,
}

impl Search {
    /// Continues a single type for one time slice.
    fn step<P: Access>(&mut self, process: &P, scratch: &mut [u8], message: &mut String) {
        let Some(scan) = &mut self.scan else { return };
        let kind = self.kind;
        let size = kind.size();
        let stride = size.min(4);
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
                    let extra = (region.end - region.start - length).min((size - stride) as u64);
                    let buffer = &mut scratch[..(length + extra) as usize];
                    let read = |at: u64, part: &mut [u8]| process.read(at, part);
                    let parts = read_parts(read, region.start, buffer);
                    let any = matches!(scan.test, Test::Any);
                    let mut kept = vec![
                        0u64;
                        if any {
                            (length as usize).div_ceil(64 * stride)
                        } else {
                            0
                        }
                    ];
                    let starts = parts.iter().flat_map(|part| {
                        let end = (part.end + 1).saturating_sub(size);
                        (part.start..end.min(length as usize)).step_by(stride)
                    });
                    for at in starts {
                        let now = &buffer[at..at + size];
                        if !kind.passes(now, &[], &scan.test) {
                            continue;
                        }
                        if any {
                            kept[at / stride / 64] |= 1 << (at / stride % 64);
                        } else {
                            scan.found.push(region.start + at as u64, now);
                        }
                    }
                    if any && let Some(last) = parts.last() {
                        scan.blocks.push(Arc::new(Block {
                            start: region.start,
                            bytes: buffer[..last.end].to_vec(),
                            kept,
                        }));
                    }
                    region.start += length;
                    if region.start >= region.end {
                        regions.pop();
                    }
                    if scan.found.addresses.len() >= MAX_MATCHES {
                        scan.found.addresses.truncate(MAX_MATCHES);
                        scan.found.bytes.truncate(MAX_MATCHES * size);
                        *message = format!(
                            "Stopped after {MAX_MATCHES} matches, so the right one may be missing. Scan again when the game shows a less common number."
                        );
                        done = true;
                    }
                }
                Source::Blocks(blocks) => {
                    let Some(block) = blocks.pop() else {
                        done = true;
                        break;
                    };
                    let buffer = &mut scratch[..block.bytes.len()];
                    let read = |at: u64, part: &mut [u8]| process.read(at, part);
                    let parts = read_parts(read, block.start, buffer);
                    // Most of a game's memory never changes.
                    let whole = parts.first().is_some_and(|part| part.len() == buffer.len());
                    let same = whole && *buffer == *block.bytes;
                    if same && let Test::Against(compare) = scan.test {
                        if compare.accepts(Ordering::Equal) {
                            scan.blocks.push(block);
                        }
                        continue;
                    }
                    let mut kept = vec![0u64; block.kept.len()];
                    for at in block.offsets(stride) {
                        let inside =
                            |part: &Range<usize>| part.start <= at && at + size <= part.end;
                        if !parts.iter().any(inside) {
                            continue;
                        }
                        let previous = &block.bytes[at..at + size];
                        if kind.passes(&buffer[at..at + size], previous, &scan.test) {
                            kept[at / stride / 64] |= 1 << (at / stride % 64);
                        }
                    }
                    if kept.iter().any(|bits| *bits != 0) {
                        scan.blocks.push(Arc::new(Block {
                            start: block.start,
                            bytes: buffer.to_vec(),
                            kept,
                        }));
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
                            w[1] - w[0] <= P::GAP && w[1] - start + size as u64 <= CHUNK as u64
                        })
                        .count()
                        + 1;
                    let length = (rest[count - 1] - start) as usize + size;
                    let mut read = process.read(start, &mut scratch[..length]);
                    let previous = list.bytes[*checked * size..].chunks_exact(size);
                    for (&address, previous) in rest[..count].iter().zip(previous) {
                        let at = (address - start) as usize;
                        if at + size > read {
                            // Part of the block was released. Try this one alone.
                            let part = &mut scratch[at..at + size];
                            if process.read(address, part) != size {
                                continue;
                            }
                            read = read.max(at + size);
                        }
                        let now = &scratch[at..at + size];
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
            let mut matches = scan.found;
            self.blocks = scan.blocks;
            let left: usize = self.blocks.iter().map(|b| b.count()).sum();
            if left <= MAX_MATCHES {
                for block in std::mem::take(&mut self.blocks) {
                    for at in block.offsets(stride) {
                        let value = &block.bytes[at..at + size];
                        matches.push(block.start + at as u64, value);
                    }
                }
            }
            self.matches = Arc::new(matches);
            // Regions were scanned from the lowest address, chunk by chunk.
            debug_assert!(self.matches.addresses.is_sorted());
        }
    }
}

impl<P: Access> Engine<P> {
    /// The value with this path, which is looked up when it is new.
    fn track(&mut self, path: &str) -> Option<&mut Tracked> {
        if !self.tracked.contains_key(path) {
            let mut value = Tracked::parse(path)?;
            let modules = match value.way {
                Way::Pointer(_) => Access::modules(&*self.process),
                Way::Routes(..) => Vec::new(),
            };
            Self::locate(&self.process, self.image.as_ref()?, &modules, &mut value);
            self.tracked.insert(path.into(), value);
        }
        self.tracked.get_mut(path)
    }

    fn locate(process: &P, image: &route::Image, modules: &[Module], value: &mut Tracked) {
        /// Checks between two attempts to find a value which is not there.
        const REST: u32 = 8;
        let address = match &mut value.way {
            Way::Routes(routes, hints) => routes.resolve(process, image, hints),
            Way::Pointer(path) => path.resolve(process, modules, true).ok(),
        };
        value.slot = address.map(|address| Slot {
            address,
            kind: value.kind,
        });
        value.rest = if address.is_none() { REST } else { 0 };
    }

    /// Follows the values with a path to where they are now.
    fn follow(&mut self) {
        let Some(image) = &self.image else { return };
        // Listed once for all pointer paths that are due.
        let due = |v: &Tracked| v.rest == 0 && matches!(v.way, Way::Pointer(_));
        let modules = if self.tracked.values().any(due) {
            Access::modules(&*self.process)
        } else {
            Vec::new()
        };
        for value in self.tracked.values_mut() {
            if value.rest > 0 {
                value.rest -= 1;
            } else {
                Self::locate(&self.process, image, &modules, value);
            }
        }
    }

    /// Looks for routes to the pinned addresses, one after the other. Returns
    /// whether one search has ended.
    fn search_routes(&mut self) -> bool {
        let mut ended = false;
        if let Some(finder) = &self.finder {
            let state = match finder.result.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {
                    RouteState::Searching(finder.progress.load(Relaxed))
                }
                Ok(Some(routes)) => {
                    let kind = finder.slot.kind.name();
                    RouteState::Found(format!("{MEMORY}{kind}:{routes}"))
                }
                _ => RouteState::Missing,
            };
            let slot = finder.slot;
            ended = !matches!(state, RouteState::Searching(_));
            if ended {
                self.finder = None;
            }
            self.routes.insert(slot, state);
        }
        // A scan reads the same memory and is what the user waits for.
        if self.finder.is_some() || self.searching() {
            return ended;
        }
        let waiting = |state: &RouteState| matches!(state, RouteState::Searching(_));
        if let Some((&slot, _)) = self.routes.iter().find(|(_, state)| waiting(state)) {
            match &self.image {
                Some(image) => {
                    let image = image.clone();
                    self.finder = Some(Finder::start(slot, self.process.clone(), image));
                }
                None => {
                    self.routes.insert(slot, RouteState::Missing);
                }
            }
        }
        ended
    }

    /// Puts locked values back. While nothing changed, this only reads them.
    fn hold(&self) {
        let mut regions = None;
        let tracked = self
            .tracked
            .values()
            .filter_map(|v| Some((v.slot?, v.lock?)));
        let locks = self.locks.iter().map(|(s, v)| (*s, *v)).chain(tracked);
        let (slots, values): (Vec<_>, Vec<_>) = locks.unzip();
        for ((slot, value), now) in slots.iter().zip(values).zip(self.peek(&slots)) {
            let size = slot.kind.size();
            if now.is_some_and(|now| now[..size] != value[..size]) {
                self.write(*slot, value, &mut regions);
            }
        }
    }

    fn snapshot(&self) -> String {
        // Interleave types so a common integer never hides all the floats.
        let matches: Vec<_> = (0..SHOWN)
            .flat_map(|index| {
                self.searches.iter().filter_map(move |s| {
                    let address = *s.matches.addresses.get(index)?;
                    let size = s.kind.size();
                    Some((
                        Slot {
                            address,
                            kind: s.kind,
                        },
                        &s.matches.bytes[index * size..][..size],
                    ))
                })
            })
            .take(SHOWN)
            .collect();
        let shown: HashSet<_> = matches.iter().map(|(slot, _)| *slot).collect();
        let others: BTreeSet<_> = self
            .pins
            .iter()
            .chain(self.locks.keys())
            .filter(|slot| !shown.contains(slot))
            .collect();
        let listed: Vec<_> = matches
            .iter()
            .map(|(slot, previous)| (*slot, Some(*previous)))
            .chain(others.into_iter().map(|slot| (*slot, None)))
            .collect();
        let tracked: Vec<_> = self
            .tracked
            .iter()
            .filter_map(|(path, value)| Some((path, value.slot?)))
            .collect();
        let slots: Vec<_> = listed
            .iter()
            .map(|(slot, _)| *slot)
            .chain(tracked.iter().map(|(_, slot)| *slot))
            .collect();
        let mut now = self.peek(&slots).into_iter();
        let mut rows: Vec<_> = listed
            .iter()
            .zip(now.by_ref())
            .filter_map(|((slot, previous), now)| {
                Some(UnityRow {
                    // Tells results from values that are only pinned or locked.
                    owner: previous.map_or("", |_| "match").into(),
                    previous: previous.and_then(|bytes| slot.kind.show(bytes)),
                    ..row(*slot, now?)?
                })
            })
            .collect();
        rows.extend(tracked.iter().zip(now).filter_map(|((path, slot), now)| {
            Some(UnityRow {
                id: (*path).clone(),
                group: PATH.into(),
                ..row(*slot, now?)?
            })
        }));
        let mut routes: BTreeMap<String, RouteState> = self
            .routes
            .iter()
            .map(|(slot, state)| (slot.id(), state.clone()))
            .collect();
        for (path, value) in &self.tracked {
            let outdated = |image: &route::Image| match &value.way {
                Way::Routes(routes, _) => !routes.fit(image),
                Way::Pointer(pointer) => {
                    value.slot.is_none()
                        && pointer.module.as_deref().is_some_and(|name| {
                            pointer::module(&Access::modules(&*self.process), name).is_some_and(
                                |m| pointer.module_stamp != 0 && m.stamp != pointer.module_stamp,
                            )
                        })
                }
            };
            if self.image.as_ref().is_some_and(outdated) {
                routes.insert(path.clone(), RouteState::Outdated);
            }
        }
        let count: usize = self
            .searches
            .iter()
            .map(|s| s.matches.addresses.len() + s.blocks.iter().map(|b| b.count()).sum::<usize>())
            .sum();
        serde_json::json!({"type": "unity", "unity": {
            "scale": self.speed, "speed_available": self.speed_available,
            "rows": rows,
            "message": self.message,
            "matches": count,
            "searching": self.searching(), "can_back": self.undo.is_some(),
            "paused": !self.live,
            "routes": routes,
        }})
        .to_string()
    }
}

/// None if its bytes cannot be such a value.
fn row(slot: Slot, now: [u8; 8]) -> Option<UnityRow> {
    Some(UnityRow {
        id: slot.id(),
        group: "match".into(),
        owner: String::new(),
        class_name: String::new(),
        instance: slot.address as i64,
        name: format!("{:08X}", slot.address),
        kind: slot.kind.name().into(),
        value: slot.kind.show(&now)?,
        previous: None,
        gone: false,
        fixed: String::new(),
        widget: false,
    })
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

/// Closes the handle when the session ends in any way.
struct Shared(Option<(crate::state::SharedState, Arc<Handle>)>);

impl Drop for Shared {
    fn drop(&mut self) {
        if let Some((state, handle)) = self.0.take() {
            handle.close();
            if let Ok(mut state) = state.lock()
                && state
                    .memory
                    .as_ref()
                    .is_some_and(|h| Arc::ptr_eq(h, &handle))
            {
                state.memory = None;
            }
        }
    }
}

/// A script's request which waits for a scan to end.
type Waiting = Option<std::sync::mpsc::Sender<Result<Answer, String>>>;

impl<P: Access> Engine<P> {
    fn answer(&self, limit: usize) -> Answer {
        let count = self
            .searches
            .iter()
            .map(|s| s.matches.addresses.len() + s.blocks.iter().map(|b| b.count()).sum::<usize>())
            .sum();
        let found = self
            .searches
            .iter()
            .flat_map(|s| {
                let size = s.kind.size();
                let values = s.matches.bytes.chunks_exact(size);
                s.matches
                    .addresses
                    .iter()
                    .zip(values)
                    .take(limit)
                    .filter_map(move |(&address, bytes)| {
                        Some(Found {
                            address,
                            kind: s.kind.name(),
                            value: s.kind.show(bytes)?,
                        })
                    })
            })
            .take(limit)
            .collect();
        Answer { count, found }
    }

    /// Starts what a script asks for, with the scanner of this session.
    fn job(&mut self, job: Job, waiting: &mut Waiting) {
        if self.searching() {
            let _ = job.reply.send(Err("A scan is running already.".into()));
            return;
        }
        self.message.clear();
        match job.request {
            Request::Results { limit } => {
                let _ = job.reply.send(Ok(self.answer(limit.min(100_000))));
                return;
            }
            Request::Scan { kind, text } => {
                if Kind::named(&kind).is_none() && kind != "All" {
                    let _ = job.reply.send(Err(format!("Unknown value type {kind}.")));
                    return;
                }
                if let Err(e) = self.first(&kind, text.trim()) {
                    let _ = job.reply.send(Err(e.to_string()));
                    return;
                }
            }
            Request::Next { compare, text } => {
                if self.searches.is_empty() {
                    let _ = job.reply.send(Err("Scan for a value first.".into()));
                    return;
                }
                if !Compare::ALL.iter().any(|(_, name)| *name == compare) {
                    let _ = job
                        .reply
                        .send(Err(format!("Unknown comparison {compare}.")));
                    return;
                }
                self.next(&compare, text.trim());
            }
        }
        if self.searching() {
            *waiting = Some(job.reply);
        } else if self.message.is_empty() {
            let _ = job.reply.send(Ok(self.answer(0)));
        } else {
            let _ = job.reply.send(Err(self.message.clone()));
        }
    }
}

/// Serves one game process until it ends or the trainer disconnects.
#[cfg(test)]
pub(super) async fn run(process: impl Access, stream: DuplexStream, token: &str, role: Role) {
    serve(process, stream, token, role, None).await;
}

/// The same, with a handle in `state` for pointer scans and scripts.
pub(super) async fn serve(
    process: impl Access,
    stream: DuplexStream,
    _token: &str,
    role: Role,
    state: Option<crate::state::SharedState>,
) {
    let mut lines = Framed::new(stream, LinesCodec::new());
    // Generic scans use exact bytes. The others match what a game displays.
    let mut engine = Engine::new(process, role != Role::Generic);
    #[cfg(target_os = "linux")]
    let mut runner: Option<memory::SpeedRunner> = None;
    let mut closing = Closing::default();
    let mut tick = tokio::time::interval(FREEZE);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut ticks = 0u32;
    let (handle, mut jobs) = Handle::new(engine.process.clone());
    let _shared = Shared(state.map(|state| {
        state.lock().unwrap().memory = Some(handle.clone());
        (state, handle.clone())
    }));
    let mut waiting: Waiting = None;
    loop {
        let mut show = false;
        tokio::select! {
            Some(job) = jobs.recv() => {
                engine.job(job, &mut waiting);
                show = true;
            }
            line = lines.next() => {
                let mut regions = None;
                let mut next = Some(line);
                // One answer is enough for everything that has arrived.
                while let Some(line) = next {
                    let Some(Ok(line)) = line else { return };
                    if let Ok(command) = serde_json::from_str::<Command>(&line) {
                        if ["find", "filter", "back", "clear"].contains(&command.action.as_str())
                            && let Some(reply) = waiting.take()
                        {
                            let _ = reply.send(Err("The scan was replaced from the window.".into()));
                        }
                        if engine.command(command, &mut regions).is_err() { return; }
                    } else if let Ok(value) = serde_json::from_str::<serde_json::Value>(&line)
                        && value["cmd"] == "set_speed"
                        && let Some(speed) = value["speed"].as_f64()
                        && (0.25..=10.).contains(&speed)
                    {
                        let speed = speed as f32;
                        #[cfg(target_os = "linux")]
                        if let Some(runner) = runner.as_mut() {
                            match runner.set(speed).await {
                                Ok(speed) => { engine.speed = speed; engine.message.clear(); }
                                Err(e) => engine.message = format!("Proton-SpeedHack: {e}"),
                            }
                        }
                        if engine.process.set_speed(speed) {
                            engine.speed = speed;
                        }
                    }
                    next = lines.next().now_or_never();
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
                if !engine.speed_available && ticks.is_multiple_of(LOOK) {
                    engine.speed_available = engine.process.has_speed();
                }
                if role == Role::Wolf && ticks.is_multiple_of(LOOK)
                    && closing.hung(engine.process.has_window(), Instant::now())
                {
                    eprintln!("The game closed its window but did not exit. Ending its process.");
                    if let Err(e) = engine.process.kill() {
                        eprintln!("Could not end the game: {e}");
                    }
                    return;
                }
                engine.follow();
                engine.hold();
                // Also while live refresh is off, as this comes only once.
                show = engine.search_routes() || engine.live;
                ticks = ticks.wrapping_add(1);
            }
            _ = tokio::task::yield_now(), if engine.searching() => {
                engine.step();
                if !engine.searching() {
                    show = true;
                    if let Some(reply) = waiting.take() {
                        let _ = reply.send(Ok(engine.answer(0)));
                    }
                }
            }
        }
        if show && lines.send(engine.snapshot()).await.is_err() {
            return;
        }
    }
}

#[cfg(test)]
#[path = "wolfrpg/tests.rs"]
mod tests;
