//! The table with all names of the game. Everything else refers to them by number.
use super::memory::Memory;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

/// Names are never longer, so one request can read a whole entry.
const HEAD: usize = 66;
const LONGEST: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// Blocks of entries behind each other, since Unreal Engine 4.23.
    Pool { blocks: u64 },
    /// Lists of addresses of entries before that.
    Table { chunks: u64, text: usize },
}

pub(super) struct Names {
    kind: Kind,
    known: HashMap<u32, Arc<str>>,
}

impl Names {
    /// The first two names of every version are None and ByteProperty.
    pub fn find(memory: &Memory) -> Option<Self> {
        let mut places = Vec::new();
        for range in &memory.library.data {
            // Larger parts than one request are read behind each other.
            let word = memory.pointer_size();
            let mut start = range.start.next_multiple_of(word as u64);
            while start < range.end {
                let size = (range.end - start).min(1 << 20) as usize / word * word;
                if size == 0 {
                    break;
                }
                // The end of the variables can be missing if they were never used.
                let (data, _) = memory.source.gather(&[(start, size)]);
                for (i, part) in data.chunks_exact(word).enumerate() {
                    let to = memory.bytes(part).pointer(0);
                    if to > 0xffff && to.is_multiple_of(8) && memory.writable(to) {
                        places.push((start + (i * word) as u64, to));
                    }
                }
                start += size as u64;
            }
        }
        let mut seen = HashSet::new();
        let targets: Vec<u64> = places
            .iter()
            .filter_map(|(_, to)| seen.insert(*to).then_some(*to))
            .collect();
        let (heads, _) = memory.each(&targets, 32);
        let first = b"\x00None\x00ByteProperty";
        let pool = targets.iter().zip(heads.chunks(32)).find(|(_, head)| {
            // The first byte also holds a part of a hash.
            head[2..6] == first[1..5] && head[1] == 1 && head[7] == 3 && head[8..20] == first[6..]
        });
        if let Some((target, _)) = pool {
            let (blocks, _) = places.iter().find(|(_, to)| to == target)?;
            return Some(Self::new(Kind::Pool { blocks: *blocks }));
        }
        let chunks = memory.pointers(&targets);
        let entries = memory.pointers(&chunks);
        let (heads, _) = memory.each(&entries, 32);
        for ((target, chunk), head) in targets.iter().zip(&chunks).zip(heads.chunks(32)) {
            let Some(text) = head.windows(5).position(|part| part == b"None\0") else {
                continue;
            };
            let kind = Kind::Table {
                chunks: *target,
                text,
            };
            let second = memory.pointer(chunk + memory.pointer_size() as u64);
            let word = memory.read(second + text as u64, 13);
            if word.is_some_and(|word| word == b"ByteProperty\0") {
                return Some(Self::new(kind));
            }
        }
        None
    }

    fn new(kind: Kind) -> Self {
        Self {
            kind,
            known: HashMap::new(),
        }
    }

    /// Reads all of these names which are not known yet.
    pub fn load(&mut self, memory: &Memory, ids: impl IntoIterator<Item = u32>) {
        let ids: HashSet<u32> = ids
            .into_iter()
            .filter(|id| !self.known.contains_key(id))
            .collect();
        if ids.is_empty() {
            return;
        }
        let ids: Vec<u32> = ids.into_iter().collect();
        let word = memory.pointer_size() as u64;
        let (entries, text) = match self.kind {
            Kind::Pool { blocks } => {
                let mut parts: Vec<_> = ids.iter().map(|id| id >> 16).collect();
                parts.sort_unstable();
                parts.dedup();
                let places: Vec<_> = parts
                    .iter()
                    .map(|b| blocks + u64::from(*b) * word)
                    .collect();
                let starts: HashMap<_, _> = parts
                    .iter()
                    .copied()
                    .zip(memory.pointers(&places))
                    .collect();
                let entry = |id: &u32| match starts[&(id >> 16)] {
                    0 => 0,
                    start => start + u64::from(id & 0xffff) * 2,
                };
                (ids.iter().map(entry).collect::<Vec<_>>(), 2)
            }
            Kind::Table { chunks, text } => {
                let lists: Vec<_> = ids
                    .iter()
                    .map(|id| chunks + u64::from(id >> 14) * word)
                    .collect();
                let mut unique = lists.clone();
                unique.sort_unstable();
                unique.dedup();
                let starts: HashMap<_, _> = unique
                    .iter()
                    .copied()
                    .zip(memory.pointers(&unique))
                    .collect();
                let places: Vec<_> = lists
                    .iter()
                    .zip(&ids)
                    .map(|(list, id)| starts[list] + u64::from(id & 0x3fff) * word)
                    .collect();
                (memory.pointers(&places), text)
            }
        };
        let (heads, done) = memory.each(&entries, text + HEAD);
        for (((id, entry), head), done) in ids
            .iter()
            .zip(&entries)
            .zip(heads.chunks(text + HEAD))
            .zip(done)
        {
            let mut name = self.text(memory, head, text);
            if name.is_none() || !done {
                // A long name, or one at the very end of its block.
                let size = match self.kind {
                    Kind::Pool { .. } => {
                        let head = memory.read(*entry, 2).unwrap_or(vec![0; 2]);
                        let head = memory.bytes(&head).u16(0);
                        2 + usize::from(head >> 6) * (1 + usize::from(head & 1))
                    }
                    Kind::Table { .. } => text + LONGEST,
                };
                name = memory
                    .read(*entry, size)
                    .and_then(|all| self.text(memory, &all, text));
            }
            // Unknown names must not be asked for again and again.
            self.known.insert(*id, name.unwrap_or_default().into());
        }
    }

    /// None if the entry is longer than what was read of it.
    fn text(&self, memory: &Memory, entry: &[u8], text: usize) -> Option<String> {
        let body = entry.get(text..)?;
        if let Kind::Pool { .. } = self.kind {
            let head = memory.bytes(entry).u16(0);
            let length = usize::from(head >> 6);
            return if head & 1 == 0 {
                body.get(..length)
                    .map(|part| part.iter().map(|b| char::from(*b)).collect())
            } else {
                body.get(..2 * length).map(wide)
            };
        }
        // The lowest bit of its number tells whether the text is wide. The number
        // is at the start of an entry, or right before the text.
        let index = |at: usize| memory.bytes(entry).u32(at);
        let flag = if index(0) >> 1 < 1 << 24 && index(4) == 0 || text == 8 {
            index(0)
        } else {
            index(text - 4)
        };
        if flag & 1 != 0 {
            let end = body.as_chunks::<2>().0.iter().position(|c| *c == [0, 0])?;
            return Some(wide(&body[..2 * end]));
        }
        let end = body.iter().position(|b| *b == 0)?;
        Some(body[..end].iter().map(|b| char::from(*b)).collect())
    }

    /// A name which was loaded before.
    pub fn get(&self, id: u32) -> Arc<str> {
        self.known.get(&id).cloned().unwrap_or_default()
    }

    /// A name with its number, as the game shows it.
    pub fn full(&self, id: u32, number: u32) -> Arc<str> {
        let name = self.get(id);
        if number == 0 || name.is_empty() {
            name
        } else {
            format!("{name}_{}", number - 1).into()
        }
    }

    /// Loads names and gives them back in the same order.
    pub fn all(&mut self, memory: &Memory, ids: &[(u32, u32)]) -> Vec<Arc<str>> {
        self.load(memory, ids.iter().map(|(id, _)| *id));
        ids.iter().map(|(id, n)| self.full(*id, *n)).collect()
    }

    /// Number of a name that the game already has, and the number behind it.
    pub fn number(&mut self, memory: &Memory, name: &str) -> Option<(u32, u32)> {
        let find = |known: &HashMap<u32, Arc<str>>, name: &str| {
            let same =
                |(id, text): (&u32, &Arc<str>)| text.eq_ignore_ascii_case(name).then_some(*id);
            known.iter().filter_map(same).min()
        };
        let split = name.rsplit_once('_').and_then(|(start, end)| {
            let number: u32 = end.parse().ok()?;
            // Only numbers without leading zeros are split off.
            (number.to_string() == end).then_some((start, number.checked_add(1)?))
        });
        for all in [false, true] {
            if all {
                self.load_all(memory);
            }
            if let Some((start, number)) = split
                && let Some(id) = find(&self.known, start)
            {
                return Some((id, number));
            }
            if let Some(id) = find(&self.known, name) {
                return Some((id, 0));
            }
        }
        None
    }

    fn load_all(&mut self, memory: &Memory) {
        let word = memory.pointer_size();
        let mut ids = Vec::new();
        match self.kind {
            Kind::Pool { blocks } => {
                for block in 0..8192u32 {
                    let start = memory.pointer(blocks + u64::from(block) * word as u64);
                    if start == 0 || !memory.mapped(start) {
                        break;
                    }
                    let Some(data) = memory.read(start, 1 << 17) else {
                        break;
                    };
                    let mut at = 0;
                    while at + 2 <= data.len() {
                        let head = memory.bytes(&data).u16(at);
                        let length = usize::from(head >> 6) * (1 + usize::from(head & 1));
                        if length == 0 || at + 2 + length > data.len() {
                            break;
                        }
                        ids.push(block << 16 | (at / 2) as u32);
                        at = (at + 2 + length).next_multiple_of(2);
                    }
                }
            }
            Kind::Table { chunks, .. } => {
                for chunk in 0..256u32 {
                    let start = memory.pointer(chunks + u64::from(chunk) * word as u64);
                    if start == 0 || !memory.mapped(start) {
                        break;
                    }
                    let Some(list) = memory.read(start, word << 14) else {
                        break;
                    };
                    let entries = list.chunks_exact(word).enumerate();
                    ids.extend(
                        entries
                            .filter(|(_, entry)| memory.bytes(entry).pointer(0) != 0)
                            .map(|(i, _)| chunk << 14 | i as u32),
                    );
                }
            }
        }
        self.load(memory, ids);
    }
}

pub(super) fn wide(bytes: &[u8]) -> String {
    let units = bytes.as_chunks().0.iter().map(|c| u16::from_le_bytes(*c));
    char::decode_utf16(units)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}
