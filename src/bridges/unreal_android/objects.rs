//! The list with all objects of the game, which Unreal's garbage collector uses.
use super::memory::Memory;
use std::collections::HashMap;

/// Every object of every version begins with these fields.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Header {
    pub flags: usize,
    pub index: usize,
    pub class: usize,
    pub name: usize,
    pub outer: usize,
    pub size: usize,
}

impl Header {
    pub fn new(wide: bool) -> Self {
        if wide {
            Self {
                flags: 8,
                index: 12,
                class: 16,
                name: 24,
                outer: 32,
                size: 40,
            }
        } else {
            Self {
                flags: 4,
                index: 8,
                class: 12,
                name: 16,
                outer: 24,
                size: 28,
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Object {
    pub address: u64,
    pub index: u32,
    pub class: u64,
    /// Number of the name and the number behind it.
    pub name: (u32, u32),
    pub outer: u64,
    pub flags: u32,
}

/// Types and templates of objects, which are no part of the running game.
const TEMPLATE: u32 = 0x10 | 0x20;
/// Being destroyed: RF_BeginDestroyed, RF_FinishDestroyed and what used to be
/// RF_PendingKill or RF_MirroredGarbage.
const DYING: u32 = 0x8000 | 0x10000 | 0x4000_0000;

impl Object {
    pub fn template(&self) -> bool {
        self.flags & TEMPLATE != 0
    }
    pub fn dying(&self) -> bool {
        self.flags & DYING != 0
    }
}

/// Where the list is, and what its entries look like.
#[derive(Clone, Copy, Debug, PartialEq)]
struct List {
    /// Address of the pointer to the entries, or to the lists of entries.
    entries: u64,
    count: u64,
    chunked: bool,
    stride: usize,
    /// Where the address of the object is in an entry. Unreal Engine 5.7 has the
    /// flags in front of it.
    object: usize,
}

const CHUNK: usize = 65536;

pub(super) struct Objects {
    list: List,
    pub header: Header,
    /// By position in the list. Empty places have the address zero.
    slots: Vec<Option<Object>>,
    by_address: HashMap<u64, u32>,
    /// Objects by the object they belong to.
    inner: HashMap<u64, Vec<u64>>,
}

impl Objects {
    pub fn find(memory: &Memory) -> Option<Self> {
        let header = Header::new(memory.wide);
        let word = memory.pointer_size();
        // Older versions tell where it is.
        let symbol = memory
            .symbols(&["GUObjectArray"])
            .get("GUObjectArray")
            .copied();
        let ranges = match symbol {
            Some(address) => std::iter::once(address..address + 0x80).collect(),
            None => memory.library.data.clone(),
        };
        // Two pointers and four numbers.
        let size = 2 * word + 16;
        for range in ranges {
            let mut start = range.start.next_multiple_of(word as u64);
            while start + (size as u64) < range.end {
                let length = (range.end - start).min(1 << 20) as usize;
                let (data, _) = memory.source.gather(&[(start, length)]);
                for at in (0..(length - size).max(1)).step_by(word) {
                    if let Some(list) = Self::check(memory, &header, start + at as u64, &data[at..])
                    {
                        return Some(Self {
                            list,
                            header,
                            slots: Vec::new(),
                            by_address: HashMap::new(),
                            inner: HashMap::new(),
                        });
                    }
                }
                // The parts overlap, as the list can lie between two of them.
                start += (length - size) as u64 / word as u64 * word as u64;
                if length < 1 << 20 {
                    break;
                }
            }
        }
        None
    }

    fn check(memory: &Memory, header: &Header, at: u64, data: &[u8]) -> Option<List> {
        let word = memory.pointer_size();
        let bytes = memory.bytes(data);
        let first = bytes.pointer(0);
        if first < 0x1_0000 || !first.is_multiple_of(4) {
            return None;
        }
        let several = |n: i32| n.unsigned_abs().div_ceil(CHUNK as u32) as i32;
        let fits = |most: usize, count: usize, chunks: usize, used: usize| {
            let [most, count, chunks, used] = [most, count, chunks, used].map(|at| bytes.i32(at));
            count > 256
                && count <= most
                && (1..=4096).contains(&chunks)
                // Some versions round the number of chunks down, and others up.
                && (most / CHUNK as i32..=several(most)).contains(&chunks)
                && (several(count)..=chunks).contains(&used)
        };
        // Behind two addresses, or behind one and in another order as in Unreal
        // Engine 5.9.
        let (two, one) = (2 * word, word);
        let chunked = if fits(two, two + 4, two + 8, two + 12) {
            Some(two + 4)
        } else if fits(one + 4, one, one + 12, one + 8) {
            Some(one)
        } else {
            None
        };
        let (most, count) = (bytes.i32(word), bytes.i32(word + 4));
        let fixed = count > 256 && count <= most && most < 1 << 26;
        if !(chunked.is_some() || fixed) || !memory.mapped(first) {
            return None;
        }
        let items = if chunked.is_some() {
            memory.pointer(first)
        } else {
            first
        };
        let count = at + chunked.unwrap_or(word + 4) as u64;
        let chunked = chunked.is_some();
        // Every object knows its place in the list.
        let strides: &[usize] = if memory.wide {
            &[24, 16, 32, 20, 40]
        } else {
            &[16, 12, 20, 24]
        };
        let mut shapes = strides
            .iter()
            .flat_map(|stride| [(*stride, 0), (*stride, 8)]);
        let (stride, object) = shapes.find(|(stride, object)| {
            let places: Vec<_> = (0..64)
                .map(|i| items + (i * stride + object) as u64)
                .collect();
            let objects = memory.pointers(&places);
            let fields: Vec<_> = objects.iter().map(|o| o + header.index as u64).collect();
            let (indexes, done) = memory.each(&fields, 4);
            let mut right = 0;
            for (i, object) in objects.iter().enumerate().filter(|(_, o)| **o != 0) {
                if !done[i] || memory.bytes(&indexes[4 * i..]).u32(0) != i as u32 || object % 4 != 0
                {
                    return false;
                }
                right += 1;
            }
            right > 32
        })?;
        Some(List {
            entries: at,
            count,
            chunked,
            stride,
            object,
        })
    }

    /// Reads the list again. Only objects at new places are looked at, unless
    /// `all` is set. Returns whether there were any.
    pub fn refresh(&mut self, memory: &Memory, all: bool) -> bool {
        let word = memory.pointer_size() as u64;
        let list = self.list;
        let Some(count) = memory.read(list.count, 4) else {
            return false;
        };
        let count = (memory.bytes(&count).u32(0) as usize).min(1 << 24);
        let first = memory.pointer(list.entries);
        let chunks: Vec<u64> = if list.chunked {
            let places: Vec<_> = (0..count.div_ceil(CHUNK) as u64)
                .map(|i| first + i * word)
                .collect();
            memory.pointers(&places)
        } else {
            (0..count.div_ceil(CHUNK))
                .map(|i| first + (i * CHUNK * list.stride) as u64)
                .collect()
        };
        let mut found = vec![0; count];
        for (chunk, found) in chunks.iter().zip(found.chunks_mut(CHUNK)) {
            // The entries of a chunk that were never used may not exist yet.
            let (data, _) = memory.source.gather(&[(*chunk, found.len() * list.stride)]);
            for (object, entry) in found.iter_mut().zip(data.chunks_exact(list.stride)) {
                *object = memory.bytes(entry).pointer(list.object);
            }
        }
        self.slots.resize(count, None);
        let mut changed = false;
        let mut fresh = Vec::new();
        for (i, (slot, address)) in self.slots.iter_mut().zip(&found).enumerate() {
            if slot.map_or(0, |s| s.address) != *address {
                changed = true;
                *slot = None;
            }
            if *address != 0 && (all || slot.is_none()) {
                fresh.push(i);
            }
        }
        let addresses: Vec<_> = fresh.iter().map(|i| found[*i]).collect();
        let (heads, done) = memory.each(&addresses, self.header.size);
        for (((i, address), head), done) in fresh
            .iter()
            .zip(&addresses)
            .zip(heads.chunks(self.header.size))
            .zip(done)
        {
            let object = parse(memory, &self.header, *address, head);
            // A new object is in the list before it is complete.
            let object = object.filter(|o| done && o.index as usize == *i);
            changed |= self.slots[*i] != object;
            self.slots[*i] = object;
        }
        if changed {
            self.by_address.clear();
            self.inner.clear();
            for object in self.slots.iter().flatten() {
                self.by_address.insert(object.address, object.index);
                self.inner
                    .entry(object.outer)
                    .or_default()
                    .push(object.address);
            }
        }
        changed
    }

    pub fn iter(&self) -> impl Iterator<Item = &Object> {
        self.slots.iter().flatten()
    }

    pub fn len(&self) -> usize {
        self.by_address.len()
    }

    pub fn get(&self, address: u64) -> Option<&Object> {
        self.slots[*self.by_address.get(&address)? as usize].as_ref()
    }

    /// The object at this place in the list.
    pub fn at(&self, index: i32) -> Option<&Object> {
        self.slots.get(usize::try_from(index).ok()?)?.as_ref()
    }

    /// Objects which belong to this one.
    pub fn inside(&self, address: u64) -> &[u64] {
        self.inner.get(&address).map_or(&[], Vec::as_slice)
    }

    /// Looks whether these objects are still the ones that were found.
    pub fn alive(&self, memory: &Memory, objects: &[Object]) -> Vec<bool> {
        let addresses: Vec<_> = objects.iter().map(|o| o.address).collect();
        let (heads, done) = memory.each(&addresses, self.header.size);
        objects
            .iter()
            .zip(heads.chunks(self.header.size))
            .zip(done)
            .map(|((object, head), done)| {
                let now = parse(memory, &self.header, object.address, head);
                done && now.is_some_and(|now| {
                    now.class == object.class
                        && now.name == object.name
                        && now.index == object.index
                        && !now.dying()
                })
            })
            .collect()
    }

    /// The memory which shows that an object is still the same one.
    pub fn guards(&self, memory: &Memory, object: &Object) -> Vec<super::memory::Guard> {
        let word = memory.pointer_size() as u32;
        let header = &self.header;
        vec![
            (object.address + header.index as u64, object.index.into(), 4),
            // The mark in the first byte of a pointer is left out of an address,
            // so the game's own bytes are compared.
            (
                object.address + header.class as u64,
                self.raw(memory, object.address + header.class as u64),
                word,
            ),
            (object.address + header.name as u64, object.name.0.into(), 4),
        ]
    }

    fn raw(&self, memory: &Memory, address: u64) -> u64 {
        let data = memory
            .read(address, memory.pointer_size())
            .unwrap_or(vec![0; 8]);
        let bytes = memory.bytes(&data);
        if memory.wide {
            bytes.u64(0)
        } else {
            bytes.u32(0).into()
        }
    }
}

pub(super) fn parse(memory: &Memory, header: &Header, address: u64, data: &[u8]) -> Option<Object> {
    let bytes = memory.bytes(data);
    let class = bytes.pointer(header.class);
    (class != 0).then(|| Object {
        address,
        index: bytes.u32(header.index),
        class,
        name: (bytes.u32(header.name), bytes.u32(header.name + 4)),
        outer: bytes.pointer(header.outer),
        flags: bytes.u32(header.flags),
    })
}
