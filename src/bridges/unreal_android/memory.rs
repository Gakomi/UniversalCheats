//! The memory of an Unreal game and the library with the engine in it.
//!
//! Reading takes one round trip, no matter how many places are read at once. So
//! everything here works on many places at a time.
use super::super::generic_memory::{mapping, remote::Remote};
use std::{collections::HashMap, io, ops::Range};

/// What a bridge offers beyond memory. Only one inside the game has it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Hook {
    #[default]
    Off,
    Learning,
    Ready,
    Failed,
}

/// How a job on the game's own thread ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Done(Vec<u8>),
    /// The object was replaced or destroyed in the meantime.
    Changed,
    /// The game did not draw a frame, for example because it is paused.
    Late,
}

/// Something that has to be the same when a job runs: address, value and size.
pub(super) type Guard = (u64, u64, u32);

/// The connection to a game.
pub(super) trait Source: Send {
    /// The text of `/proc/<pid>/maps`.
    fn maps(&self) -> io::Result<String>;
    /// Copies all parts behind each other and tells which ones are complete.
    fn gather(&self, parts: &[(u64, usize)]) -> (Vec<u8>, Vec<bool>);
    fn write(&self, address: u64, bytes: &[u8]) -> bool;
    fn alive(&self) -> bool;
    /// Whether the bridge is inside the game.
    fn inside(&self) -> bool {
        false
    }
    fn hook(&self, _engine: u64, _slot: Option<u32>) -> bool {
        false
    }
    fn hooked(&self) -> Hook {
        Hook::Off
    }
    fn unhook(&self) {}
    fn job(&self, _job: &[u8]) -> Outcome {
        Outcome::Late
    }
    fn keep(&self, _list: &[u8]) -> bool {
        false
    }
}

impl Source for std::sync::Arc<Remote> {
    fn maps(&self) -> io::Result<String> {
        self.text()
    }
    fn gather(&self, parts: &[(u64, usize)]) -> (Vec<u8>, Vec<bool>) {
        Remote::gather(self, parts)
    }
    fn write(&self, address: u64, bytes: &[u8]) -> bool {
        use super::super::generic_memory::Access;
        // The bridge takes a few bytes at once.
        let mut at = address;
        bytes.chunks(64).all(|part| {
            let done = Access::write(&**self, at, part);
            at += part.len() as u64;
            done
        })
    }
    fn alive(&self) -> bool {
        super::super::generic_memory::Access::alive(&**self)
    }
    fn inside(&self) -> bool {
        self.hook
    }
    fn hook(&self, engine: u64, slot: Option<u32>) -> bool {
        let slot = slot.unwrap_or(u32::MAX).to_le_bytes();
        self.confirm(&[b"h", &engine.to_le_bytes()[..], &slot].concat())
    }
    fn hooked(&self) -> Hook {
        match self.numbers::<3>(b"q").map(|[state, ..]| state) {
            Some(1) => Hook::Learning,
            Some(2) => Hook::Ready,
            Some(3) => Hook::Failed,
            _ => Hook::Off,
        }
    }
    fn unhook(&self) {
        self.confirm(b"u");
    }
    fn job(&self, job: &[u8]) -> Outcome {
        match self.exchange(b'g', job) {
            Some((1, out)) => Outcome::Done(out),
            Some((2, _)) => Outcome::Changed,
            _ => Outcome::Late,
        }
    }
    fn keep(&self, list: &[u8]) -> bool {
        self.confirm(&[b"l", &(list.len() as u32).to_le_bytes()[..], list].concat())
    }
}

/// Bytes of one place, read as numbers of the game.
#[derive(Clone, Copy)]
pub(super) struct Bytes<'a> {
    pub data: &'a [u8],
    pub wide: bool,
}

impl Bytes<'_> {
    fn part<const N: usize>(&self, at: usize) -> [u8; N] {
        let part = self.data.get(at..at + N);
        part.map_or([0; N], |part| part.try_into().unwrap())
    }
    pub fn u16(&self, at: usize) -> u16 {
        u16::from_le_bytes(self.part(at))
    }
    pub fn u32(&self, at: usize) -> u32 {
        u32::from_le_bytes(self.part(at))
    }
    pub fn i32(&self, at: usize) -> i32 {
        i32::from_le_bytes(self.part(at))
    }
    pub fn u64(&self, at: usize) -> u64 {
        u64::from_le_bytes(self.part(at))
    }
    /// An address, without the mark that Android can put into its first byte.
    pub fn pointer(&self, at: usize) -> u64 {
        if self.wide {
            self.u64(at) & u64::MAX >> 8
        } else {
            self.u32(at).into()
        }
    }
}

/// The library with the engine, as it is loaded.
#[derive(Clone, Debug, Default)]
pub(super) struct Library {
    pub base: u64,
    pub end: u64,
    /// Where its variables are.
    pub data: Vec<Range<u64>>,
    pub code: Vec<Range<u64>>,
    /// Distance between the addresses in the file and in memory.
    bias: u64,
    dynamic: u64,
}

pub(super) struct Memory {
    pub source: Box<dyn Source>,
    pub wide: bool,
    /// Everything that can be read, in order, and whether it can be changed.
    regions: Vec<(Range<u64>, bool)>,
    pub library: Library,
}

const LIBRARIES: [&str; 2] = ["libUnreal.so", "libUE4.so"];
/// The patcher gives this name to the game's own library.
const RENAMED: &str = "libuniversalcheats_main.so";
/// The engine alone is larger than this.
const SMALLEST: u64 = 16 << 20;
/// How much is read in one request.
const PART: usize = 4 << 20;

impl Memory {
    pub fn new(source: Box<dyn Source>) -> Result<Self, String> {
        let mut memory = Self {
            source,
            wide: true,
            regions: Vec::new(),
            library: Library::default(),
        };
        let maps = memory.refresh()?;
        let mut files: Vec<(u64, String)> = Vec::new();
        for (range, _, path) in maps.lines().filter_map(mapping) {
            let name = path.rsplit('/').next().unwrap_or_default();
            // Android can load libraries straight from the APK.
            if path.starts_with('/') && (name.ends_with(".so") || name.ends_with(".apk")) {
                files.push((range.start, name.into()));
            }
        }
        // The largest one, as a patched copy has a small one with the old name.
        let parts: Vec<_> = files.iter().map(|(start, _)| (*start, 64)).collect();
        let (heads, _) = memory.source.gather(&parts);
        let mut best = None;
        for ((start, name), head) in files.iter().zip(heads.chunks(64)) {
            let known = LIBRARIES.contains(&&**name) || name == RENAMED || name.ends_with(".apk");
            if !known || !head.starts_with(b"\x7fELF") {
                continue;
            }
            memory.wide = head[4] == 2;
            if let Some(library) = memory.load(*start, head)
                && library.end - library.base >= SMALLEST
                && best.as_ref().is_none_or(|(b, _): &(Library, bool)| {
                    b.end - b.base < library.end - library.base
                })
            {
                best = Some((library, memory.wide));
            }
        }
        let (library, wide) = best.ok_or("The Unreal library of this game is not loaded yet.")?;
        (memory.library, memory.wide) = (library, wide);
        Ok(memory)
    }

    /// Looks again at which memory exists.
    pub fn refresh(&mut self) -> Result<String, String> {
        let maps = self.source.maps().map_err(|e| e.to_string())?;
        self.regions.clear();
        for (range, access, _) in maps.lines().filter_map(mapping) {
            if access.starts_with('r') {
                self.regions.push((range, access.as_bytes()[1] == b'w'));
            }
        }
        Ok(maps)
    }

    fn load(&self, base: u64, head: &[u8]) -> Option<Library> {
        let head = self.bytes(head);
        let (table, size, count) = if self.wide {
            (head.u64(32), head.u16(54), head.u16(56))
        } else {
            (head.u32(28).into(), head.u16(42), head.u16(44))
        };
        let size = usize::from(size);
        let table = self.read(base + table, size * usize::from(count).min(64))?;
        let mut library = Library::default();
        let mut loads = Vec::new();
        for entry in table.chunks_exact(size) {
            let entry = self.bytes(entry);
            let (kind, flags, address, length) = if self.wide {
                (entry.u32(0), entry.u32(4), entry.u64(16), entry.u64(40))
            } else {
                let (address, length) = (entry.u32(8).into(), entry.u32(20).into());
                (entry.u32(0), entry.u32(24), address, length)
            };
            match kind {
                1 => loads.push((address, length, flags)),
                2 => library.dynamic = address,
                _ => (),
            }
        }
        let first = loads.iter().map(|(address, ..)| *address).min()? & !0xfff;
        library.bias = base.checked_sub(first)?;
        library.base = base;
        for (address, length, flags) in loads {
            let range = library.bias + address..library.bias + address + length;
            library.end = library.end.max(range.end);
            if flags & 1 != 0 {
                library.code.push(range);
            } else if flags & 2 != 0 {
                library.data.push(range);
            }
        }
        library.dynamic += library.bias;
        Some(library)
    }

    pub fn bytes<'a>(&self, data: &'a [u8]) -> Bytes<'a> {
        Bytes {
            data,
            wide: self.wide,
        }
    }

    pub fn pointer_size(&self) -> usize {
        if self.wide { 8 } else { 4 }
    }

    /// Whether something can be read at an address.
    pub fn mapped(&self, address: u64) -> bool {
        self.region(address).is_some()
    }

    pub fn writable(&self, address: u64) -> bool {
        self.region(address).is_some_and(|(_, writable)| *writable)
    }

    fn region(&self, address: u64) -> Option<&(Range<u64>, bool)> {
        let next = self.regions.partition_point(|(r, _)| r.start <= address);
        self.regions[..next]
            .last()
            .filter(|(range, _)| address < range.end)
    }

    pub fn read(&self, address: u64, size: usize) -> Option<Vec<u8>> {
        let (data, done) = self.source.gather(&[(address, size)]);
        done[0].then_some(data)
    }

    /// The same number of bytes from every address. Missing ones are zero.
    pub fn each(&self, addresses: &[u64], size: usize) -> (Vec<u8>, Vec<bool>) {
        let (mut data, mut done) = (Vec::new(), Vec::new());
        let step = (PART / size.max(1)).max(1);
        for addresses in addresses.chunks(step) {
            // Addresses in no known region would only cost time.
            let parts: Vec<_> = addresses.iter().map(|at| (*at, size)).collect();
            let (more, complete) = self.source.gather(&parts);
            if data.is_empty() {
                (data, done) = (more, complete);
            } else {
                data.extend(more);
                done.extend(complete);
            }
        }
        (data, done)
    }

    pub fn pointers(&self, addresses: &[u64]) -> Vec<u64> {
        let size = self.pointer_size();
        let (data, _) = self.each(addresses, size);
        let parts = data.chunks_exact(size);
        parts.map(|part| self.bytes(part).pointer(0)).collect()
    }

    pub fn pointer(&self, address: u64) -> u64 {
        self.pointers(&[address])[0]
    }

    /// The addresses of names which the library exports.
    pub fn symbols<'a>(&self, names: &[&'a str]) -> HashMap<&'a str, u64> {
        self.lookup(names).unwrap_or_default()
    }

    fn lookup<'a>(&self, names: &[&'a str]) -> Option<HashMap<&'a str, u64>> {
        let word = self.pointer_size();
        let dynamic = self.read(self.library.dynamic, 128 * 2 * word)?;
        let mut entries = HashMap::new();
        for entry in dynamic.chunks_exact(2 * word) {
            let entry = self.bytes(entry);
            let tag = if self.wide {
                entry.u64(0)
            } else {
                entry.u32(0).into()
            };
            if tag == 0 {
                break;
            }
            let value = if self.wide {
                entry.u64(8)
            } else {
                entry.u32(4).into()
            };
            entries.insert(tag, self.library.bias + value);
        }
        let (strings, symbols) = (*entries.get(&5)?, *entries.get(&6)?);
        let size = if self.wide { 24 } else { 16 };
        let named = |index: u32, name: &str| {
            let symbol = self.read(symbols + size * u64::from(index), size as usize)?;
            let symbol = self.bytes(&symbol);
            let text = self.read(strings + u64::from(symbol.u32(0)), name.len() + 1)?;
            let value = if self.wide {
                symbol.u64(8)
            } else {
                symbol.u32(4).into()
            };
            let right = text.ends_with(&[0]) && text.starts_with(name.as_bytes()) && value != 0;
            right.then_some(self.library.bias + value)
        };
        let number = |at: u64| Some(self.bytes(&self.read(at, 4)?).u32(0));
        let mut found = HashMap::new();
        let Some(table) = entries.get(&0x6fff_fef5) else {
            // Before Android 6, every library had this older table instead.
            let table = *entries.get(&4)?;
            let buckets = number(table)?.max(1);
            for name in names {
                let hash = name.bytes().fold(0u32, |hash, b| {
                    let hash = (hash << 4).wrapping_add(b.into());
                    let high = hash & 0xf000_0000;
                    (hash ^ high >> 24) & !high
                });
                let mut index = number(table + 8 + 4 * u64::from(hash % buckets))?;
                for _ in 0..4096 {
                    if index == 0 {
                        break;
                    }
                    if let Some(address) = named(index, name) {
                        found.insert(*name, address);
                        break;
                    }
                    index = number(table + 8 + 4 * (u64::from(buckets) + u64::from(index)))?;
                }
            }
            return Some(found);
        };
        let head = self.read(*table, 16)?;
        let head = self.bytes(&head);
        let (buckets, first, bloom) = (head.u32(0), head.u32(4), u64::from(head.u32(8)));
        let buckets_at = table + 16 + bloom * word as u64;
        let chains_at = buckets_at + 4 * u64::from(buckets);
        for name in names {
            let hash = name
                .bytes()
                .fold(5381u32, |h, b| h.wrapping_mul(33).wrapping_add(b.into()));
            let start = number(buckets_at + 4 * u64::from(hash % buckets.max(1)))?;
            if start < first {
                continue;
            }
            for index in (start..).take(4096) {
                let chain = number(chains_at + 4 * u64::from(index - first))?;
                if chain | 1 == hash | 1
                    && let Some(address) = named(index, name)
                {
                    found.insert(*name, address);
                    break;
                }
                if chain & 1 != 0 {
                    break;
                }
            }
        }
        Some(found)
    }
}
