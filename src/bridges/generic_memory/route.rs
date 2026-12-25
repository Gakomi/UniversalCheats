//! Finds a value in process memory again after a restart.
//!
//! Its address is new at every start, but the way to it is not: a variable of
//! the program itself points to an object, which points to the next one. The
//! search goes backwards from the value until it reaches the program's own data.
//! Entries of maps are remembered by key, as their order may change. Unreal's
//! `TMap` and the `std::map` of Microsoft's compiler are known.
use std::{
    collections::{HashMap, HashSet, hash_map::Entry},
    fmt, io,
    ops::Range,
    str::FromStr,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
    },
};

pub(in crate::bridges) trait Memory: Sync {
    /// Everything the game can write to, in order.
    fn regions(&self) -> io::Result<Vec<Range<u64>>>;
    /// Bytes read from the start of `buffer`.
    fn read(&self, address: u64, buffer: &mut [u8]) -> usize;

    /// Up to eight bytes from each address, if all of them can be read. Asking an
    /// app for many at once takes as long as asking for one.
    fn peek(&self, parts: &[(u64, usize)]) -> Vec<Option<[u8; 8]>> {
        let read = |&(address, size): &(u64, usize)| {
            let mut bytes = [0; 8];
            (self.read(address, &mut bytes[..size]) == size).then_some(bytes)
        };
        parts.iter().map(read).collect()
    }
}

/// The program file of the game, as it is loaded.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::bridges) struct Image {
    pub range: Range<u64>,
    /// Another version of the game has another one.
    pub stamp: u32,
    /// Whether pointers have eight bytes.
    pub wide: bool,
    /// Android can put a mark into the first byte of a pointer. None of its games
    /// has the objects and maps of Unreal or Microsoft's compiler known here.
    pub android: bool,
}

impl Image {
    fn strip(&self, pointer: u64) -> u64 {
        if self.android && self.wide {
            pointer & u64::MAX >> 8
        } else {
            pointer
        }
    }
}

/// From the block a pointer leads to, to the next pointer or the value.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Offset(u64),
    /// The entry of a `TMap` with this key.
    Key {
        key: u64,
        width: u8,
        stride: u32,
        offset: u32,
    },
    /// The node of a `std::map` with this key.
    Node {
        key: u64,
        width: u8,
        /// Where the key is in the node.
        place: u8,
        offset: u32,
    },
}

impl Step {
    fn key(self) -> Option<u64> {
        match self {
            Self::Key { key, .. } | Self::Node { key, .. } => Some(key),
            Self::Offset(_) => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Hop {
    /// Objects begin with a pointer to the functions of their class. Another
    /// class there means that this is not the way anymore.
    class: Option<u64>,
    step: Step,
}

#[derive(Clone, Debug, PartialEq)]
struct Route {
    /// Counted from the start of the program file.
    root: u64,
    hops: Vec<Hop>,
}

/// Several ways to the same value, the best one first.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Routes {
    stamp: u32,
    all: Vec<Route>,
}

/// No system puts anything below this address.
const LOWEST: u64 = 0x1_0000;
/// How far a value or pointer can be from the start of its block.
const REACH: u64 = 0x4000;
/// Pointed addresses to consider before each one, as blocks can be pointed to
/// in the middle.
const NEAR: u32 = 16;
/// The same, for those which look like the start of an object.
const OBJECTS: u32 = 3;
/// Pointers followed at once. The best are kept.
const FRONT: usize = 8000;
const LEVELS: u32 = 10;
const ENOUGH: usize = 4;
const KEPT: usize = 5;
/// The cost of one more pointer. A route that is this much worse than the best
/// one is not kept.
const HOP: u32 = 10;
const WORSE: u32 = 2 * HOP;
const LARGEST_MAP: i32 = 1 << 20;
const LARGEST_TREE: usize = 1 << 16;
const CHUNK: usize = 1024 * 1024;

struct View<'a, M> {
    memory: &'a M,
    image: &'a Image,
}

/// What can be seen of the memory that a pointer leads to.
#[derive(Clone, Copy)]
struct Object {
    /// Its functions, counted from the start of the program file.
    class: Option<u64>,
    /// If it is an Unreal object.
    size: Option<u64>,
    /// Whether it is managed by shared pointers. Nothing comes before that in its
    /// memory.
    shared: bool,
}

/// Links and first content of a node of a `std::map`.
struct Links {
    left: u64,
    parent: u64,
    right: u64,
    /// The one node without content, which every map has.
    end: bool,
    /// From the start of the node.
    bytes: [u8; 0x28],
}

/// Header of an Unreal `TMap`, which starts with the pointer to its entries.
struct Map {
    data: u64,
    count: u32,
    /// Buckets of the hash table, a power of two.
    size: u32,
    /// One bit for each entry in use.
    used: Vec<u8>,
}

impl Map {
    fn entries(&self) -> impl Iterator<Item = u32> {
        (0..self.count).filter(|i| self.has(*i))
    }

    fn has(&self, index: u32) -> bool {
        self.used
            .get(index as usize / 8)
            .is_some_and(|bits| bits >> (index % 8) & 1 == 1)
    }
}

fn number(bytes: &[u8]) -> u64 {
    let mut all = [0; 8];
    all[..bytes.len()].copy_from_slice(bytes);
    u64::from_le_bytes(all)
}

/// Whether an object is followed by how many use and observe it.
fn few(counts: [u8; 8]) -> bool {
    let (users, observers) = counts.split_at(4);
    [users, observers]
        .map(number)
        .iter()
        .all(|n| (1..0x1_0000).contains(n))
}

/// Unreal's hash of a whole number.
fn hash(key: u64, width: u8) -> u32 {
    if width == 8 {
        (key as u32).wrapping_add(((key >> 32) as u32).wrapping_mul(23))
    } else {
        key as u32
    }
}

impl<M: Memory> View<'_, M> {
    fn bytes<const N: usize>(&self, address: u64) -> Option<[u8; N]> {
        let mut bytes = [0; N];
        (self.memory.read(address, &mut bytes) == N).then_some(bytes)
    }

    fn pointer(&self, address: u64) -> Option<u64> {
        if self.image.wide {
            let pointer = self.bytes(address).map(u64::from_le_bytes);
            pointer.map(|pointer| self.image.strip(pointer))
        } else {
            self.bytes(address).map(|b| u32::from_le_bytes(b).into())
        }
    }

    /// The class of an object, counted from the start of the program file.
    fn class(&self, object: u64) -> Option<u64> {
        self.inside(self.pointer(object)?)
    }

    fn inside(&self, class: u64) -> Option<u64> {
        let step = if self.image.wide { 8 } else { 4 };
        (class.is_multiple_of(step) && self.image.range.contains(&class))
            .then(|| class - self.image.range.start)
    }

    /// The size of an Unreal object, as stated by its class.
    fn object_size(&self, object: u64) -> Option<u64> {
        if !self.image.wide || self.image.android {
            return None;
        }
        self.class(object)?;
        let words = |at: u64| -> Option<[u64; 5]> {
            let bytes = self.bytes::<40>(at)?;
            Some(std::array::from_fn(|i| number(&bytes[i * 8..][..8])))
        };
        // Functions, flags and index, class, name, owner.
        let [_, _, class, _, owner] = words(object)?;
        self.class(class)?;
        let [_, _, meta, _, _] = words(class)?;
        self.class(meta)?;
        if self.pointer(meta + 0x10)? != meta || owner != 0 && self.class(owner).is_none() {
            return None;
        }
        // Newer versions of the engine have more fields before it.
        let sizes = self.bytes::<32>(class + 0x40)?;
        [0x18, 0x10, 8, 0].into_iter().find_map(|at| {
            let size = number(&sizes[at..][..4]);
            let align = number(&sizes[at + 4..][..4]);
            ((0x28..0x10_0000).contains(&size) && [8, 16, 32].contains(&align)).then_some(size)
        })
    }

    fn object(&self, at: u64) -> Object {
        let class = self.class(at);
        let counts = class.and_then(|_| self.bytes(at + self.word() as u64));
        Object {
            class,
            size: self.object_size(at),
            shared: counts.is_some_and(few),
        }
    }

    /// The same for many at once.
    fn objects(&self, all: &[u64]) -> HashMap<u64, Object> {
        let word = self.word();
        let heads: Vec<_> = all.iter().map(|at| (*at, word)).collect();
        let heads = self.memory.peek(&heads);
        let mut objects: HashMap<u64, Object> = all
            .iter()
            .zip(heads)
            .map(|(at, head)| {
                let object = Object {
                    class: head.and_then(|b| self.inside(self.image.strip(u64::from_le_bytes(b)))),
                    size: None,
                    shared: false,
                };
                (*at, object)
            })
            .collect();
        let known = |at: &&u64| objects[at].class.is_some();
        let known: Vec<u64> = all.iter().filter(known).copied().collect();
        let counts: Vec<_> = known.iter().map(|at| (at + word as u64, 8)).collect();
        for (at, counts) in known.iter().zip(self.memory.peek(&counts)) {
            objects.get_mut(at).unwrap().shared = counts.is_some_and(few);
        }
        objects
    }

    fn map(&self, at: u64) -> Option<Map> {
        if !self.image.wide || self.image.android {
            return None;
        }
        let head = self.bytes::<0x50>(at)?;
        let int = |at: usize| i32::from_le_bytes(head[at..at + 4].try_into().unwrap());
        let long = |at: usize| number(&head[at..at + 8]);
        let (data, count, most) = (long(0), int(8), int(12));
        let (bits, room, free, size) = (int(0x28), int(0x2c), int(0x34), int(0x48));
        // Small maps keep both tables inside the header.
        let (table, buckets) = (long(0x20), long(0x40));
        let valid = data.is_multiple_of(8)
            && (1..=LARGEST_MAP).contains(&count)
            && count <= most
            && bits == count
            && room >= bits
            && room % 32 == 0
            && (room > 128) == (table != 0)
            && (0..count).contains(&free)
            && size > 0
            && size & (size - 1) == 0
            && (size > 1) == (buckets != 0);
        if !valid {
            return None;
        }
        let used = if table == 0 {
            head[0x10..0x20].to_vec()
        } else {
            let mut used = vec![0; (count as usize).div_ceil(32) * 4];
            (self.memory.read(table, &mut used) == used.len()).then_some(used)?
        };
        Some(Map {
            data,
            count: count as u32,
            size: size as u32,
            used,
        })
    }

    /// Which entry of a map holds what is at `offset` in its data: a pointer, or
    /// the value itself.
    fn keyed(&self, map: &Map, offset: u64, pointer: bool) -> Option<Step> {
        let probe: Vec<u32> = map.entries().take(64).collect();
        let (least, step, size) = if pointer { (24, 8, 8) } else { (12, 4, 1) };
        for stride in (least..=0x1000u32).step_by(step) {
            let index = offset / u64::from(stride);
            let inside = (offset % u64::from(stride)) as u32;
            // An entry ends with the next one of its bucket and the bucket.
            if index >= map.count.into() || !map.has(index as u32) || inside + size > stride - 8 {
                continue;
            }
            let mut entry = vec![0; stride as usize];
            let mut entry = |index: u32| -> Option<(u64, u32, i32)> {
                let at = map.data + u64::from(index) * u64::from(stride);
                if self.memory.read(at, &mut entry) != entry.len() {
                    return None;
                }
                let end = entry.len() - 8;
                let next = number(&entry[end..end + 4]) as u32 as i32;
                Some((number(&entry[..8]), number(&entry[end + 4..]) as u32, next))
            };
            let chained = |(_, bucket, next): (u64, u32, i32)| {
                bucket < map.size && (-1..map.count as i32).contains(&next)
            };
            if !probe.iter().all(|i| entry(*i).is_some_and(chained)) {
                continue;
            }
            let Some(all) = map
                .entries()
                .map(&mut entry)
                .collect::<Option<Vec<(u64, u32, i32)>>>()
            else {
                continue;
            };
            // Every bucket is a chain which visits each of its entries once.
            let mut ends = HashSet::new();
            let mut links = HashSet::new();
            let linked = map.entries().zip(&all).all(|(index, (_, bucket, next))| {
                if *next < 0 {
                    ends.insert(bucket)
                } else {
                    *next as u32 != index && map.has(*next as u32) && links.insert(next)
                }
            });
            if !linked || all.iter().any(|(_, bucket, _)| !ends.contains(bucket)) {
                continue;
            }
            let cut = |key: u64, width: u8| match width {
                8 => key,
                _ => key & ((1 << (8 * width)) - 1),
            };
            let fits = |width: u8| {
                let mut seen = HashSet::new();
                all.iter().all(|&(key, bucket, _)| {
                    let key = cut(key, width);
                    hash(key, width) & (map.size - 1) == bucket && seen.insert(key)
                })
            };
            // What follows a one-byte key in memory was never set.
            let small = |&(key, ..): &(u64, u32, i32)| key & 0xff < 2 * all.len() as u64 + 8;
            let byte = all.len() > 2
                && all.iter().all(small)
                && all.iter().any(|(key, ..)| cut(*key, 4) > 0xff);
            let widths: &[u8] = if byte { &[1, 4, 8] } else { &[4, 8, 1] };
            let width = widths
                .iter()
                .copied()
                .find(|w| inside >= u32::from(*w) && fits(*w));
            if let Some(width) = width {
                return Some(Step::Key {
                    key: cut(entry(index as u32)?.0, width),
                    width,
                    stride,
                    offset: inside,
                });
            }
        }
        None
    }

    fn word(&self) -> usize {
        if self.image.wide { 8 } else { 4 }
    }

    /// None if this cannot be a node.
    fn links(&self, node: u64) -> Option<Links> {
        let word = self.word();
        let mut bytes = [0; 0x28];
        let size = if self.image.wide { 0x28 } else { 0x18 };
        if node < LOWEST || self.memory.read(node, &mut bytes[..size]) != size {
            return None;
        }
        let link = |i: usize| number(&bytes[i * word..][..word]);
        let [color, end] = [bytes[3 * word], bytes[3 * word + 1]];
        let links = [link(0), link(1), link(2)];
        let valid = |link: &u64| *link >= LOWEST && link.is_multiple_of(word as u64);
        (color < 2 && end < 2 && links.iter().all(valid)).then_some(Links {
            left: links[0],
            parent: links[1],
            right: links[2],
            end: end == 1,
            bytes,
        })
    }

    /// The nodes of a `std::map` in order, from its end node.
    fn tree(&self, end: u64) -> Option<Vec<(u64, Links)>> {
        let mut nodes = Vec::new();
        let mut open: Vec<(u64, Links)> = Vec::new();
        let mut next = self.links(end).filter(|links| links.end)?.parent;
        let mut parent = end;
        loop {
            while next != end {
                let links = self.links(next)?;
                if links.end || links.parent != parent || nodes.len() + open.len() == LARGEST_TREE {
                    return None;
                }
                parent = next;
                next = links.left;
                open.push((parent, links));
            }
            let Some(node) = open.pop() else {
                return Some(nodes);
            };
            (parent, next) = (node.0, node.1.right);
            nodes.push(node);
        }
    }

    /// The end node of the `std::map` to which this node belongs.
    fn end(&self, node: u64) -> Option<u64> {
        if self.image.android {
            return None;
        }
        let (mut below, mut links) = (node, self.links(node)?);
        // The depth of a tree that is balanced as these are.
        for _ in 0..2 * LARGEST_TREE.ilog2() + 2 {
            let above = links.parent;
            links = self.links(above)?;
            if links.end {
                return (links.parent == below).then_some(above);
            }
            if ![links.left, links.right].contains(&below) {
                return None;
            }
            below = above;
        }
        None
    }

    /// The `std::map` with this node: its end node, how many others it has, and
    /// the step to `offset` in this one if its key is a number.
    fn branch(&self, node: u64, offset: u64) -> Option<(u64, usize, Option<Step>)> {
        let end = self.end(node)?;
        let nodes = self.tree(end)?;
        Some((end, nodes.len(), self.numbered(&nodes, node, offset)))
    }

    /// Numbers can be told by their order.
    fn numbered(&self, nodes: &[(u64, Links)], node: u64, offset: u64) -> Option<Step> {
        let own = &nodes.iter().find(|(at, _)| *at == node)?.1.bytes;
        let first = 4 * self.word();
        // Content with small alignment starts right behind the flags.
        let places = [first, first - 4];
        for place in &places[..if self.image.wide { 2 } else { 1 }] {
            for width in [4, 8] {
                let keys = || {
                    nodes
                        .iter()
                        .map(|(_, l)| number(&l.bytes[*place..][..width]))
                };
                let rising = |order: fn(u64) -> u64| keys().map(order).is_sorted_by(|a, b| a < b);
                let sorted = if width == 4 {
                    rising(|key| key) || rising(|key| u64::from(key as u32 ^ 1 << 31))
                } else {
                    // The last one is for two numbers in a row.
                    rising(|key| key)
                        || rising(|key| key ^ 1 << 63)
                        || rising(|key| key.rotate_left(32))
                };
                if sorted && offset >= (place + width) as u64 {
                    return Some(Step::Node {
                        key: number(&own[*place..][..width]),
                        width: width as u8,
                        place: *place as u8,
                        offset: u32::try_from(offset).ok()?,
                    });
                }
            }
        }
        None
    }

    /// Where a step leads from the pointer at `at`. `hint` is the last entry of
    /// a map, which is mostly still the right one.
    fn follow(&self, at: u64, hop: &Hop, hint: &mut u64) -> Option<u64> {
        let block = self.pointer(at).filter(|block| *block != 0)?;
        if hop.class.is_some() && self.class(block) != hop.class {
            return None;
        }
        match hop.step {
            Step::Offset(offset) => block.checked_add(offset),
            Step::Key {
                key,
                width,
                stride,
                offset,
            } => {
                let map = self.map(at)?;
                let (stride, width) = (stride as usize, width as usize);
                let place = |index: u32| map.data + u64::from(index) * stride as u64;
                let mut bytes = [0; 8];
                let same = |bytes: &[u8]| number(&bytes[..width]) == key;
                let last = *hint as u32;
                let known = map.has(last)
                    && self.memory.read(place(last), &mut bytes[..width]) == width
                    && same(&bytes);
                if !known {
                    let batch = (CHUNK / stride).max(1) as u32;
                    let mut buffer = vec![0; batch.min(map.count) as usize * stride];
                    *hint = (0..map.count).step_by(batch as usize).find_map(|first| {
                        let count = (map.count - first).min(batch) as usize;
                        let part = &mut buffer[..count * stride];
                        let read = self.memory.read(place(first), part);
                        // An entry that is not in use can still hold the key.
                        (first..)
                            .zip(part[..read].chunks_exact(stride))
                            .find(|(index, entry)| map.has(*index) && same(entry))
                            .map(|(index, _)| index.into())
                    })?;
                }
                Some(place(*hint as u32) + u64::from(offset))
            }
            Step::Node {
                key,
                width,
                place,
                offset,
            } => {
                let same = |links: &Links| {
                    !links.end && number(&links.bytes[place.into()..][..width.into()]) == key
                };
                // One that was removed is not linked anymore.
                let known = self.links(*hint).is_some_and(|links| same(&links))
                    && self.end(*hint) == Some(block);
                if !known {
                    let nodes = self.tree(block)?;
                    *hint = nodes.iter().find(|(_, links)| same(links))?.0;
                }
                Some(*hint + u64::from(offset))
            }
        }
    }

    /// The address of the value, and of the last pointer to it.
    fn resolve(&self, route: &Route, hints: &mut Vec<u64>) -> Option<(u64, u64)> {
        hints.resize(route.hops.len(), 0);
        let mut at = self.image.range.start.checked_add(route.root)?;
        let mut last = at;
        for (hop, hint) in route.hops.iter().zip(hints) {
            last = at;
            at = self.follow(at, hop, hint)?;
        }
        Some((at, last))
    }
}

/// Which entries of maps the routes led to the last time.
#[derive(Default)]
pub(super) struct Hints(Vec<Vec<u64>>);

impl Routes {
    /// Whether they were found in this version of the game.
    pub fn fit(&self, image: &Image) -> bool {
        self.stamp == image.stamp
    }

    /// The address on which most routes agree. Those with the same last pointer
    /// can only be wrong together, so they count once.
    pub fn resolve(&self, memory: &impl Memory, image: &Image, hints: &mut Hints) -> Option<u64> {
        if !self.fit(image) {
            return None;
        }
        let view = View { memory, image };
        hints.0.resize_with(self.all.len(), Vec::new);
        let mut found: Vec<(u64, u64)> = Vec::new();
        for (route, hints) in self.all.iter().zip(&mut hints.0) {
            let way = view.resolve(route, hints);
            found.extend(way.filter(|way| !found.contains(way)));
        }
        let votes = |address: u64| found.iter().filter(|way| way.0 == address).count();
        // Among equals this takes the first, which is the best route.
        let best = found.iter().rev().max_by_key(|way| votes(way.0))?;
        Some(best.0)
    }
}

/// Every pointer into `wanted`, which is sorted: its value, and where it is.
fn pointers(
    memory: &impl Memory,
    image: &Image,
    regions: &[Range<u64>],
    wanted: &[Range<u64>],
    cancel: &AtomicBool,
    done: &(dyn Fn(f32) + Sync),
) -> Vec<(u64, u64)> {
    // Nearly every word of the game is ruled out by one look at this table.
    const BITS: usize = 1 << 26;
    const GRAIN: u32 = 9;
    let place = |value: u64| ((value >> GRAIN) ^ (value >> 35)) as usize & (BITS - 1);
    let mut table = vec![0u64; BITS / 64];
    for range in wanted {
        for grain in range.start >> GRAIN..=(range.end - 1) >> GRAIN {
            let bit = place(grain << GRAIN);
            table[bit / 64] |= 1 << (bit % 64);
        }
    }
    let (Some(first), Some(last)) = (wanted.first(), wanted.last()) else {
        return Vec::new();
    };
    let all = first.start..last.end;
    let wide = image.wide;
    let step = if wide { 8 } else { 4 };
    let chunks: Vec<Range<u64>> = regions
        .iter()
        .flat_map(|r| {
            let start = r.start.next_multiple_of(step);
            (start..r.end)
                .step_by(CHUNK)
                .map(move |at| at..r.end.min(at + CHUNK as u64))
        })
        .collect();
    let next = AtomicUsize::new(0);
    let found = Mutex::new(Vec::new());
    let work = || {
        let mut buffer = vec![0; CHUNK];
        let mut own = Vec::new();
        while !cancel.load(Ordering::Relaxed) {
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(chunk) = chunks.get(index) else {
                break;
            };
            if index.is_multiple_of(256) {
                done(index as f32 / chunks.len() as f32);
            }
            let part = &mut buffer[..(chunk.end - chunk.start) as usize];
            let read = |at: u64, part: &mut [u8]| memory.read(at, part);
            for range in super::read_parts(read, chunk.start, part) {
                let start = chunk.start + range.start as u64;
                for (i, word) in part[range].chunks_exact(step as usize).enumerate() {
                    let value = if wide {
                        image.strip(u64::from_le_bytes(word.try_into().unwrap()))
                    } else {
                        u32::from_le_bytes(word.try_into().unwrap()).into()
                    };
                    if !all.contains(&value) || value % step != 0 {
                        continue;
                    }
                    let bit = place(value);
                    if table[bit / 64] >> (bit % 64) & 1 == 0 {
                        continue;
                    }
                    let range = &wanted[wanted.partition_point(|r| r.end <= value)];
                    if range.contains(&value) {
                        own.push((value, start + i as u64 * step));
                    }
                }
            }
        }
        found.lock().unwrap().append(&mut own);
    };
    // The game needs processors too.
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get() / 2);
    std::thread::scope(|scope| {
        for _ in 0..threads.clamp(1, 8) {
            scope.spawn(work);
        }
    });
    let mut found = found.into_inner().unwrap();
    found.sort_unstable();
    found
}

impl Route {
    /// Whether the value is in the entry of a map, or the object it points to.
    fn is_keyed(&self) -> bool {
        let mut last = self.hops.iter().rev().take(2);
        last.any(|hop| hop.step.key().is_some())
    }
}

/// What is gained by a key instead of an offset.
const KEY: u32 = 8;

fn keyed(step: Step) -> u32 {
    // Most likely a name or an address, which will change.
    let odd = step.key().is_some_and(|key| key >> 40 != 0);
    if odd { KEY + 12 } else { 0 }
}

/// A block before the nearest one is worse than another pointer.
fn skipped(near: u32) -> u32 {
    if near > 0 { HOP - 1 + 2 * near } else { 0 }
}

/// A pointer to follow back.
#[derive(Clone, Copy)]
struct Lead {
    at: u64,
    /// The one it leads to.
    index: usize,
    cost: u32,
    /// In a `std::map`, `at` is its end node, to which the map itself points.
    /// It also has this number of nodes.
    map: Option<(Step, usize)>,
}

/// A pointer from which the value can be reached.
struct Node {
    at: u64,
    cost: u32,
    hop: Hop,
    /// The pointer it leads to, or none for the value itself.
    next: Option<usize>,
}

/// Looks for ways from the program's own data to `target`. This reads the whole
/// memory of the game a few times. `progress` goes from 0 to 100.
pub(super) fn find(
    memory: &impl Memory,
    image: &Image,
    target: u64,
    progress: &AtomicU32,
    cancel: &AtomicBool,
) -> io::Result<Option<Routes>> {
    let view = View { memory, image };
    let routes = |all: Vec<Route>| Routes {
        stamp: image.stamp,
        all,
    };
    if image.range.contains(&target) {
        return Ok(Some(routes(vec![Route {
            root: target - image.range.start,
            hops: Vec::new(),
        }])));
    }
    let mut nodes = vec![Node {
        at: target,
        cost: 0,
        hop: Hop {
            class: None,
            step: Step::Offset(0),
        },
        next: None,
    }];
    let mut front = vec![Lead {
        at: target,
        index: 0,
        cost: 0,
        map: None,
    }];
    let mut seen = HashSet::new();
    let mut roots: Vec<usize> = Vec::new();
    for level in 0..LEVELS {
        let mut order: Vec<Range<u64>> = front
            .iter()
            .filter(|lead| lead.at > LOWEST)
            .map(|lead| match lead.map {
                Some(_) => lead.at..lead.at + 1,
                None => lead.at.saturating_sub(REACH).max(LOWEST)..lead.at + 1,
            })
            .collect();
        order.sort_unstable_by_key(|range| (range.start, range.end));
        let mut wanted: Vec<Range<u64>> = Vec::new();
        for range in order {
            match wanted.last_mut() {
                Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
                _ => wanted.push(range),
            }
        }
        let done = |part: f32| {
            let percent = (level as f32 + part) * 100. / LEVELS as f32;
            progress.fetch_max(percent as u32, Ordering::Relaxed);
        };
        let regions = memory.regions()?;
        let hits = pointers(memory, image, &regions, &wanted, cancel, &done);
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let mut new: HashMap<u64, Node> = HashMap::new();
        let mut maps: HashMap<u64, Option<Map>> = HashMap::new();
        let mut objects = HashMap::new();
        if image.android {
            // All that the loop below can ask for.
            let near = |lead: &Lead| {
                let at = lead.at;
                let end = hits.partition_point(|hit| hit.0 <= at);
                let blocks = hits[..end].chunk_by(|a, b| a.0 == b.0).rev();
                let blocks = blocks.take(NEAR as usize).map(|same| same[0].0);
                blocks.take_while(move |block| at - block <= REACH)
            };
            let mut blocks: Vec<u64> = front.iter().flat_map(near).collect();
            blocks.sort_unstable();
            blocks.dedup();
            objects = view.objects(&blocks);
        }
        let mut trees: HashMap<(u64, u64), Lead> = HashMap::new();
        for &Lead {
            at,
            index,
            cost,
            map,
        } in &front
        {
            let mut end = hits.partition_point(|hit| hit.0 <= at);
            if let Some((step, count)) = map {
                let start = hits.partition_point(|hit| hit.0 < at);
                let word = view.word() as u64;
                for &(_, holder) in &hits[start..end] {
                    // Its nodes point to it as well.
                    if !seen.contains(&holder) && view.pointer(holder + word) == Some(count as u64)
                    {
                        let hop = Hop { class: None, step };
                        let node = Node {
                            at: holder,
                            cost,
                            hop,
                            next: Some(index),
                        };
                        new.entry(holder).or_insert(node);
                    }
                }
                continue;
            }
            let (mut near, mut passed) = (0, 0);
            while end > 0 && near < NEAR && passed < OBJECTS {
                let block = hits[end - 1].0;
                let offset = at - block;
                if offset > REACH {
                    break;
                }
                let start = hits.partition_point(|hit| hit.0 < block);
                let Object {
                    class,
                    size,
                    shared,
                } = *objects.entry(block).or_insert_with(|| view.object(block));
                // Blocks do not overlap, so none before this one can hold it.
                if size.is_some_and(|size| offset >= size) {
                    break;
                }
                if class.is_none()
                    && offset < 0x1000
                    && let Some((map, count, step)) = view.branch(block, offset)
                {
                    // Its neighbors point to it, but they will change.
                    if let Some(step) = step {
                        let cost = cost + HOP + skipped(near) + 15 * passed + keyed(step);
                        let lead = Lead {
                            at: map,
                            index,
                            cost: cost - KEY,
                            map: Some((step, count)),
                        };
                        let known = trees.entry((map, at)).or_insert(lead);
                        if lead.cost < known.cost {
                            *known = lead;
                        }
                    }
                    break;
                }
                let mut certain = size.is_some() || shared;
                for &(_, holder) in &hits[start..end] {
                    if seen.contains(&holder) {
                        continue;
                    }
                    let map = maps.entry(holder).or_insert_with(|| view.map(holder));
                    let step = match map {
                        Some(map) => match view.keyed(map, offset, index != 0) {
                            Some(step) => {
                                certain = true;
                                step
                            }
                            // Behind the end of its entries.
                            None => continue,
                        },
                        None => Step::Offset(offset),
                    };
                    let mut cost = cost + HOP + skipped(near) + 15 * passed;
                    match step {
                        Step::Key { .. } | Step::Node { .. } => cost = cost + keyed(step) - KEY,
                        Step::Offset(_) if size.is_some() => cost -= 6,
                        Step::Offset(_) if class.is_some() => cost -= 2,
                        Step::Offset(offset) if offset > 0x400 => cost += 4,
                        Step::Offset(_) => (),
                    }
                    let node = Node {
                        at: holder,
                        cost,
                        hop: Hop { class, step },
                        next: Some(index),
                    };
                    match new.entry(holder) {
                        Entry::Occupied(mut known) if known.get().cost > cost => {
                            known.insert(node);
                        }
                        Entry::Occupied(_) => (),
                        Entry::Vacant(free) => {
                            free.insert(node);
                        }
                    }
                }
                if certain {
                    break;
                }
                end = start;
                near += 1;
                passed += u32::from(class.is_some());
            }
        }
        front.clear();
        front.extend(trees.into_values());
        let mut new: Vec<Node> = new.into_values().collect();
        new.sort_unstable_by_key(|node| (node.cost, node.at));
        for node in new {
            let root = image.range.contains(&node.at);
            if !root && front.len() == FRONT {
                continue;
            }
            seen.insert(node.at);
            if root {
                roots.push(nodes.len());
            } else {
                front.push(Lead {
                    at: node.at,
                    index: nodes.len(),
                    cost: node.cost,
                    map: None,
                });
            }
            nodes.push(node);
        }
        roots.sort_by_key(|i| nodes[*i].cost);
        let best = roots.first().map_or(u32::MAX - WORSE, |i| nodes[*i].cost);
        roots.retain(|i| nodes[*i].cost <= best + WORSE);
        // Every further pointer makes a route worse.
        front.sort_by_key(|lead| lead.cost);
        let next = front.first().map_or(u32::MAX, |lead| lead.cost);
        if front.is_empty() || roots.len() >= ENOUGH || next > best.saturating_add(WORSE) {
            break;
        }
    }
    let route = |index: &usize| {
        let root = nodes[*index].at - image.range.start;
        let mut hops = Vec::new();
        let mut index = *index;
        while let Some(next) = nodes[index].next {
            hops.push(nodes[index].hop);
            index = next;
        }
        Route { root, hops }
    };
    // The game went on meanwhile.
    let mut all: Vec<_> = roots
        .iter()
        .map(route)
        .filter(|route| {
            let way = view.resolve(route, &mut Vec::new());
            way.is_some_and(|(address, _)| address == target)
        })
        .collect();
    // Such a key names the value itself. Other routes can lead to whatever a window
    // shows by then, and a lock must never write there.
    if all.iter().any(Route::is_keyed) {
        all.retain(Route::is_keyed);
    }
    all.truncate(KEPT);
    Ok((!all.is_empty()).then(|| routes(all)))
}

impl fmt::Display for Routes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:x}", self.stamp)?;
        for route in &self.all {
            write!(f, "|{:x}", route.root)?;
            for hop in &route.hops {
                f.write_str(">")?;
                if let Some(class) = hop.class {
                    write!(f, "{class:x}*")?;
                }
                match hop.step {
                    Step::Offset(offset) => write!(f, "{offset:x}")?,
                    Step::Key {
                        key,
                        width,
                        stride,
                        offset,
                    } => write!(f, "[{key}:{width}/{stride:x}]{offset:x}")?,
                    Step::Node {
                        key,
                        width,
                        place,
                        offset,
                    } => write!(f, "[{key}:{width}@{place:x}]{offset:x}")?,
                }
            }
        }
        Ok(())
    }
}

impl FromStr for Routes {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        fn hex(text: &str) -> Option<u64> {
            u64::from_str_radix(text, 16).ok()
        }
        fn hop(text: &str) -> Option<Hop> {
            let (class, rest) = match text.split_once('*') {
                Some((class, rest)) => (Some(hex(class)?), rest),
                None => (None, text),
            };
            let step = match rest.strip_prefix('[') {
                None => Step::Offset(hex(rest)?),
                Some(rest) => {
                    let (entry, offset) = rest.split_once(']')?;
                    let offset = hex(offset)?.try_into().ok()?;
                    let (key, form) = entry.split_once(':')?;
                    let key = key.parse().ok()?;
                    let (width, at) = form.split_at_checked(1)?;
                    let width = width.parse().ok().filter(|w| [1, 4, 8].contains(w))?;
                    match (at.get(..1)?, hex(&at[1..])?) {
                        ("/", stride @ 12..=0x1000) => Step::Key {
                            key,
                            width,
                            stride: stride as u32,
                            offset,
                        },
                        ("@", place @ 0x10..=0x20) => Step::Node {
                            key,
                            width,
                            place: place as u8,
                            offset,
                        },
                        _ => return None,
                    }
                }
            };
            Some(Hop { class, step })
        }
        fn route(text: &str) -> Option<Route> {
            let mut parts = text.split('>');
            let root = hex(parts.next()?)?;
            Some(Route {
                root,
                hops: parts.map(hop).collect::<Option<_>>()?,
            })
        }
        let mut parts = text.split('|');
        let stamp = parts.next().and_then(|s| u32::from_str_radix(s, 16).ok());
        let all: Option<Vec<_>> = parts.map(route).collect();
        match (stamp, all) {
            (Some(stamp), Some(all)) if !all.is_empty() => Ok(Self { stamp, all }),
            _ => Err(()),
        }
    }
}

#[cfg(test)]
mod tests;
