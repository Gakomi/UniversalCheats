//! Classes, structs, enums and functions, as Unreal's reflection describes them.
//!
//! Where a description keeps what differs between versions and builds. Nothing
//! here is a table of known versions: the places are found with types that every
//! game has, such as `Guid` with its four numbers, and then checked.
use super::{memory::Memory, names::Names, objects::Objects};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::Arc,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Number {
    I8,
    I16,
    I32,
    I64,
    U8,
    U16,
    U32,
    U64,
    F32,
    F64,
}

impl Number {
    pub fn size(self) -> usize {
        match self {
            Self::I8 | Self::U8 => 1,
            Self::I16 | Self::U16 => 2,
            Self::I32 | Self::U32 | Self::F32 => 4,
            Self::I64 | Self::U64 | Self::F64 => 8,
        }
    }
    pub fn float(self) -> bool {
        matches!(self, Self::F32 | Self::F64)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Type {
    /// Flags can share a byte. This one has the bits of the mask.
    Bool {
        byte: u8,
        mask: u8,
    },
    Number(Number),
    Enum {
        of: u64,
        number: Number,
    },
    Name,
    Str,
    Text,
    /// A reference to an object of this class, or to the class itself.
    Object(u64),
    Class(u64),
    Weak(u64),
    Soft(u64),
    Struct(u64),
    Array(Box<Property>),
    Set(Box<Property>),
    Map(Box<Property>, Box<Property>),
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Property {
    pub name: Arc<str>,
    pub kind: Type,
    /// The name of its type in Unreal, such as IntProperty.
    pub title: Arc<str>,
    pub offset: u32,
    pub size: u32,
    pub align: u32,
    pub dim: u32,
    pub flags: u64,
}

pub(super) const PARAMETER: u64 = 0x80;
pub(super) const OUT: u64 = 0x100;
pub(super) const RETURN: u64 = 0x400;

#[derive(Debug, Default)]
pub(super) struct Struct {
    pub address: u64,
    pub name: Arc<str>,
    /// The package it is defined in, such as /Script/Engine.
    pub package: Arc<str>,
    pub parent: u64,
    pub size: u32,
    pub align: u32,
    /// Its own ones, without those it inherits.
    pub properties: Vec<Property>,
    /// Addresses of its functions.
    pub functions: Vec<u64>,
}

#[derive(Clone, Debug)]
pub(super) struct Function {
    pub name: Arc<str>,
    pub flags: u32,
    pub size: u32,
    /// Including the value it returns.
    pub parameters: Vec<Property>,
}

#[derive(Debug, Default)]
pub(super) struct Enum {
    pub values: Vec<(Arc<str>, i64)>,
}

/// Where the parts of a description are.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Layout {
    // In a class or struct
    pub parent: usize,
    /// First function, and before Unreal Engine 4.25 also the first property.
    children: usize,
    /// First property since then.
    fields: Option<usize>,
    size: usize,
    /// From one function to the next.
    next_child: usize,
    // In a property
    field_class: usize,
    /// The name of a type inside its description. Unreal Engine 5.9 has virtual
    /// functions in front of it.
    title: usize,
    field_name: usize,
    field_next: usize,
    dim: usize,
    offset: usize,
    /// What only some kinds of properties have.
    special: usize,
    /// The same for the type of a list's entries.
    inner: usize,
    // In an enum and a function
    values: usize,
    /// Unreal Engine 5.7 has one list with names and another one with numbers.
    split: bool,
    flags: usize,
}

const BODY: usize = 0x180;
const LONGEST: usize = 4096;

pub(super) struct Types {
    pub layout: Layout,
    structs: HashMap<u64, Arc<Struct>>,
    functions: HashMap<u64, Arc<Function>>,
    enums: HashMap<u64, Arc<Enum>>,
    /// The type names of properties.
    titles: HashMap<u64, Arc<str>>,
    /// Structs which cannot be read.
    broken: HashSet<u64>,
}

/// What was read of a property.
struct Field {
    name: (u32, u32),
    title: Arc<str>,
    dim: i32,
    size: i32,
    offset: i32,
    flags: u64,
    /// The words at the start of the special part.
    special: [u64; 4],
}

/// One type of the game by the name of its class and its own name.
type Index = HashMap<(Arc<str>, Arc<str>), u64>;

fn index(names: &Names, objects: &Objects) -> Index {
    let mut index = HashMap::new();
    for object in objects.iter() {
        let Some(class) = objects.get(object.class) else {
            continue;
        };
        let class = names.get(class.name.0);
        if ["Class", "ScriptStruct", "Enum", "Function"].contains(&&*class) {
            // The engine's own types come first.
            let name = names.full(object.name.0, object.name.1);
            index.entry((class, name)).or_insert(object.address);
        }
    }
    index
}

impl Layout {
    pub fn find(memory: &Memory, names: &mut Names, objects: &Objects) -> Result<Self, String> {
        let missing = |what: &str| format!("This version of Unreal is not known: no {what}.");
        let index = index(names, objects);
        let word = memory.pointer_size();
        let start = objects.header.size;
        let get = |class: &str, name: &str| {
            let key = (Arc::from(class), Arc::from(name));
            index.get(&key).copied().ok_or_else(|| missing(name))
        };
        let read = |address: u64| {
            // The end of the last object can be behind the last page.
            let size = [BODY, 0x100, 0xc0, 0x80];
            size.iter()
                .find_map(|size| memory.read(address, *size))
                .map(|mut data| {
                    data.resize(BODY, 0);
                    data
                })
                .ok_or_else(|| missing("description"))
        };
        let mut layout = Self::default();

        // Every class knows the one it is based on.
        let chain = ["Object", "Actor", "Pawn", "Character"].map(|name| get("Class", name));
        let [object, actor, pawn, character] = chain;
        let (object, actor, pawn) = (object?, actor?, pawn?);
        let (a, p, c) = (read(actor)?, read(pawn)?, read(character?)?);
        let words = |from: usize, to: usize| (from.next_multiple_of(word)..to - word).step_by(word);
        let pointer = |data: &[u8], at: usize| memory.bytes(data).pointer(at);
        layout.parent = words(start, BODY)
            .find(|at| {
                pointer(&a, *at) == object && pointer(&p, *at) == actor && pointer(&c, *at) == pawn
            })
            .ok_or_else(|| missing("base class"))?;

        // The four numbers of a Guid are a list of properties.
        let guid = get("ScriptStruct", "Guid")?;
        let body = read(guid)?;
        let letters: Vec<u32> = ["A", "B", "C", "D"]
            .iter()
            .filter_map(|name| names.number(memory, name).map(|(id, _)| id))
            .collect();
        let named = |data: &[u8], letter: usize, at: usize| {
            letters.len() == 4
                && memory.bytes(data).u32(at) == letters[letter]
                && memory.bytes(data).u32(at + 4) == 0
        };
        let mut chain = Vec::new();
        'search: for at in words(layout.parent + word, BODY) {
            let first = pointer(&body, at);
            if !memory.mapped(first) || first == guid {
                continue;
            }
            let Ok(data) = read(first) else { continue };
            for name in (word..0x60).step_by(4).filter(|at| named(&data, 0, *at)) {
                for next in words(word, 0x60) {
                    let mut all = vec![(first, data.clone())];
                    for letter in 1..4 {
                        let address = pointer(&all[letter - 1].1, next);
                        if !memory.mapped(address) {
                            break;
                        }
                        let Ok(data) = read(address) else { break };
                        if !named(&data, letter, name) {
                            break;
                        }
                        all.push((address, data));
                    }
                    if all.len() == 4 {
                        (layout.field_name, layout.field_next) = (name, next);
                        // Since Unreal Engine 4.25, properties are no objects.
                        if objects.get(first).is_some() {
                            (layout.children, layout.next_child) = (at, next);
                            layout.field_class = objects.header.class;
                        } else {
                            layout.fields = Some(at);
                        }
                        chain = all;
                        break 'search;
                    }
                }
            }
        }
        if chain.is_empty() {
            return Err(missing("property"));
        }
        let function = |address: u64| {
            let object = objects.get(address)?;
            let class = names.get(objects.get(object.class)?.name.0);
            (&*class == "Function" && object.outer == actor).then_some(())
        };
        if layout.fields.is_some() {
            layout.children = words(layout.parent + word, BODY)
                .find(|at| function(pointer(&a, *at)).is_some())
                .ok_or_else(|| missing("function"))?;
            let first = read(pointer(&a, layout.children))?;
            layout.next_child = words(start, start + 0x20)
                .find(|at| function(pointer(&first, *at)).is_some())
                .ok_or_else(|| missing("function"))?;
            let mut places = words(word, 0x40).flat_map(|at| [(at, 0), (at, word)]);
            let kinds = places.find(|(at, title)| {
                let class = pointer(&chain[0].1, *at);
                memory.read(class + *title as u64, 4).is_some_and(|name| {
                    let id = memory.bytes(&name).u32(0);
                    names.load(memory, [id]);
                    ["IntProperty", "UInt32Property"].contains(&&*names.get(id))
                })
            });
            (layout.field_class, layout.title) =
                kinds.ok_or_else(|| missing("type of a property"))?;
        }

        // Its size is that of its four numbers.
        let int = |data: &[u8], at: usize| memory.bytes(data).i32(at);
        let ints = |from: usize| (from..0xc0).step_by(4);
        let after = layout
            .field_name
            .max(layout.field_next)
            .max(objects.header.outer * usize::from(layout.fields.is_none()))
            + word;
        layout.dim = ints(after)
            .find(|at| {
                chain
                    .iter()
                    .all(|(_, d)| int(d, *at) == 1 && int(d, *at + 4) == 4)
            })
            .ok_or_else(|| missing("size of a property"))?;
        layout.offset = ints(layout.dim + 8)
            .find(|at| (0..4).all(|i| int(&chain[i].1, *at) == 4 * i as i32))
            .ok_or_else(|| missing("offset of a property"))?;
        let color = read(get("ScriptStruct", "Color")?)?;
        layout.size = ints(layout.parent + word)
            .filter(|at| *at + 8 <= 0xc0)
            .find(|at| int(&body, *at) == 16 && int(&color, *at) == 4)
            .ok_or_else(|| missing("size of a struct"))?;

        // The turn and the place of a transform are structs of other types.
        let transform = read(get("ScriptStruct", "Transform")?)?;
        let first = layout.fields.unwrap_or(layout.children);
        let turn = read(pointer(&transform, first))?;
        let place = read(pointer(&turn, layout.field_next))?;
        let (quat, vector) = (get("ScriptStruct", "Quat")?, get("ScriptStruct", "Vector")?);
        layout.special = words(layout.offset + 4, BODY)
            .find(|at| pointer(&turn, *at) == quat && pointer(&place, *at) == vector)
            .ok_or_else(|| missing("type of a struct"))?;
        layout.inner = layout.special;

        let known = [
            ("Actor", "K2_GetActorLocation"),
            ("Actor", "K2_DestroyActor"),
            ("Actor", "ReceiveTick"),
        ]
        .map(|(_, name)| get("Function", name).and_then(read));
        if let [Ok(ask), Ok(act), Ok(event)] = known {
            let masks = [
                (&ask, 0x1400_0400, 0x1400_0400),
                (&act, 0x1400_0400, 0x0400_0400),
                (&event, 0x0800_0c00, 0x0800_0800),
            ];
            layout.flags = ints(layout.size + 8)
                .chain((0xc0..BODY - 4).step_by(4))
                .find(|at| {
                    masks
                        .iter()
                        .all(|(data, mask, wanted)| int(data, *at) & mask == *wanted)
                })
                .unwrap_or(0);
        }
        if let Ok(roles) = get("Enum", "ENetRole").or_else(|_| get("Enum", "ECollisionChannel")) {
            let data = read(roles)?;
            let mut named = |at: usize| {
                // The lowest bit of the address is a mark.
                let name = memory.read(pointer(&data, at) & !1, 4);
                name.is_some_and(|name| {
                    let id = memory.bytes(&name).u32(0);
                    names.load(memory, [id]);
                    let name = names.get(id);
                    name.contains("ROLE_") || name.contains("ECC_")
                })
            };
            let count = |at: usize| (3..256).contains(&int(&data, at));
            let places: Vec<_> = words(start, 0x80)
                .filter(|at| memory.mapped(pointer(&data, *at)))
                .filter_map(|at| {
                    let pair =
                        count(at + word) && int(&data, at + word + 4) >= int(&data, at + word);
                    let split =
                        !pair && count(at + 2 * word) && memory.mapped(pointer(&data, at + word));
                    (pair || split).then_some((at, split))
                })
                .collect();
            let found = places.into_iter().find(|(at, _)| named(*at));
            (layout.values, layout.split) = found.unwrap_or_default();
        }
        Ok(layout)
    }
}

impl Types {
    pub fn new(memory: &Memory, names: &mut Names, objects: &Objects) -> Result<Self, String> {
        let layout = Layout::find(memory, names, objects)?;
        let mut types = Self {
            layout,
            structs: HashMap::new(),
            functions: HashMap::new(),
            enums: HashMap::new(),
            titles: HashMap::new(),
            broken: HashSet::new(),
        };
        // Some versions keep a flag in front of the type of a list's entries. The
        // labels of an actor are a list of names.
        let index = index(names, objects);
        let actor = index[&("Class".into(), "Actor".into())];
        let word = memory.pointer_size();
        for inner in [layout.special, layout.special + word] {
            types.layout.inner = inner;
            types.structs.clear();
            types.load(memory, names, objects, &[actor]);
            let right = types.get(actor).is_some_and(|actor| {
                let list = actor.properties.iter().find(|p| &*p.name == "Tags");
                list.is_some_and(|p| matches!(&p.kind, Type::Array(of) if of.kind == Type::Name))
            });
            if right {
                return Ok(types);
            }
        }
        Err("This version of Unreal is not known: no type of a list.".into())
    }

    /// Whether functions can be described.
    pub fn callable(&self) -> bool {
        self.layout.flags != 0
    }

    pub fn flags_at(&self) -> usize {
        self.layout.flags
    }

    pub fn get(&self, address: u64) -> Option<&Arc<Struct>> {
        self.structs.get(&address)
    }

    /// A class or struct and everything it is based on, starting with itself.
    pub fn chain(&self, address: u64) -> impl Iterator<Item = &Arc<Struct>> {
        let mut at = address;
        let mut left = 64;
        std::iter::from_fn(move || {
            let found = self.structs.get(&at).filter(|_| left > 0)?;
            (at, left) = (found.parent, left - 1);
            Some(found)
        })
    }

    pub fn based_on(&self, class: u64, other: u64) -> bool {
        self.chain(class).any(|class| class.address == other)
    }

    pub fn property(&self, class: u64, name: &str) -> Option<&Property> {
        self.chain(class)
            .flat_map(|class| &class.properties)
            .find(|p| &*p.name == name)
    }

    /// What each of these classes is based on.
    pub fn parents(&self, memory: &Memory, classes: &[u64]) -> Vec<u64> {
        let places: Vec<_> = classes
            .iter()
            .map(|at| at + self.layout.parent as u64)
            .collect();
        memory.pointers(&places)
    }

    pub fn enumeration(&self, address: u64) -> Option<&Arc<Enum>> {
        self.enums.get(&address)
    }

    pub fn function(&self, address: u64) -> Option<&Arc<Function>> {
        self.functions.get(&address)
    }

    /// Objects moved or went away, so descriptions of theirs may be wrong now.
    pub fn retain(&mut self, objects: &Objects) {
        self.structs
            .retain(|address, _| objects.get(*address).is_some());
        self.functions
            .retain(|address, _| objects.get(*address).is_some());
        self.enums
            .retain(|address, _| objects.get(*address).is_some());
        self.broken.clear();
    }

    /// Reads these classes or structs with everything they are made of.
    pub fn load(&mut self, memory: &Memory, names: &mut Names, objects: &Objects, wanted: &[u64]) {
        let mut queue: VecDeque<u64> = wanted.iter().copied().collect();
        while !queue.is_empty() {
            let mut now: Vec<u64> = queue.drain(..).collect();
            now.sort_unstable();
            now.dedup();
            now.retain(|at| {
                *at != 0 && !self.structs.contains_key(at) && !self.broken.contains(at)
            });
            if now.is_empty() {
                break;
            }
            let size = self
                .layout
                .size
                .max(self.layout.children)
                .max(self.layout.parent)
                + 8;
            let (bodies, done) = memory.each(&now, size);
            let mut chains = Vec::new();
            let mut parts = Vec::new();
            for ((address, body), done) in now.iter().zip(bodies.chunks(size)).zip(done) {
                if !done || objects.get(*address).is_none() {
                    self.broken.insert(*address);
                    continue;
                }
                let body = memory.bytes(body);
                let part = Struct {
                    address: *address,
                    parent: body.pointer(self.layout.parent),
                    size: body.u32(self.layout.size),
                    align: body.u32(self.layout.size + 4).clamp(1, 16),
                    ..Default::default()
                };
                chains.push(body.pointer(self.layout.fields.unwrap_or(self.layout.children)));
                parts.push(part);
            }
            let lists = self.fields(memory, names, &chains, objects);
            let children: Vec<u64> = if self.layout.fields.is_some() {
                let places: Vec<_> = parts
                    .iter()
                    .map(|p| p.address + self.layout.children as u64)
                    .collect();
                memory.pointers(&places)
            } else {
                chains
            };
            let functions = self.children(memory, objects, names, &children);
            let ids: Vec<_> = parts
                .iter()
                .filter_map(|p| Some(objects.get(p.address)?.name))
                .collect();
            let titles = names.all(memory, &ids);
            for (((mut part, list), functions), name) in
                parts.into_iter().zip(lists).zip(functions).zip(titles)
            {
                part.name = name;
                part.package = package(objects, names, part.address);
                part.functions = functions;
                part.properties = list;
                queue.push_back(part.parent);
                for property in &part.properties {
                    needs(&property.kind, &mut queue);
                }
                self.structs.insert(part.address, Arc::new(part));
            }
        }
    }

    fn children(
        &self,
        memory: &Memory,
        objects: &Objects,
        names: &Names,
        first: &[u64],
    ) -> Vec<Vec<u64>> {
        let mut lists = vec![Vec::new(); first.len()];
        let mut at: Vec<(usize, u64)> = first.iter().copied().enumerate().collect();
        for _ in 0..LONGEST {
            at.retain(|(_, address)| objects.get(*address).is_some());
            if at.is_empty() {
                break;
            }
            for (list, address) in &at {
                let class = objects.get(*address).and_then(|o| objects.get(o.class));
                if class.is_some_and(|class| &*names.get(class.name.0) == "Function") {
                    lists[*list].push(*address);
                }
            }
            let places: Vec<_> = at
                .iter()
                .map(|(_, address)| address + self.layout.next_child as u64)
                .collect();
            for ((_, address), next) in at.iter_mut().zip(memory.pointers(&places)) {
                *address = next;
            }
        }
        lists
    }

    /// Follows many lists of properties at once and reads all of them.
    fn fields(
        &mut self,
        memory: &Memory,
        names: &mut Names,
        first: &[u64],
        objects: &Objects,
    ) -> Vec<Vec<Property>> {
        let layout = self.layout;
        let size = layout.special + 4 * memory.pointer_size();
        let mut known: HashMap<u64, Field> = HashMap::new();
        let mut lists = vec![Vec::new(); first.len()];
        let mut at: Vec<(Option<usize>, u64)> = first
            .iter()
            .enumerate()
            .map(|(i, a)| (Some(i), *a))
            .collect();
        for _ in 0..LONGEST {
            at.retain(|(_, address)| *address != 0 && !known.contains_key(address));
            if at.is_empty() {
                break;
            }
            let addresses: Vec<_> = at.iter().map(|(_, address)| *address).collect();
            let (data, done) = memory.each(&addresses, size);
            let bodies: Vec<_> = data.chunks(size).collect();
            self.titles(memory, names, objects, &bodies);
            let mut next = Vec::new();
            for (((list, address), body), done) in at.iter().zip(&bodies).zip(done) {
                let bytes = memory.bytes(body);
                let class = bytes.pointer(layout.field_class);
                let title = self.titles.get(&class).cloned().unwrap_or_default();
                if !done {
                    continue;
                }
                if let Some(list) = list {
                    next.push((Some(*list), bytes.pointer(layout.field_next)));
                }
                // Before Unreal Engine 4.25 functions are in the same list.
                if !title.ends_with("Property") {
                    continue;
                }
                let word = memory.pointer_size();
                let special = std::array::from_fn(|i| bytes.pointer(layout.special + i * word));
                match &*title {
                    "ArrayProperty" => {
                        next.push((None, bytes.pointer(layout.inner)));
                    }
                    "SetProperty" | "EnumProperty" => next.push((None, special[0])),
                    "MapProperty" => next.extend([(None, special[0]), (None, special[1])]),
                    _ => (),
                }
                if let Some(list) = list {
                    lists[*list].push(*address);
                }
                known.insert(
                    *address,
                    Field {
                        name: (
                            bytes.u32(layout.field_name),
                            bytes.u32(layout.field_name + 4),
                        ),
                        title,
                        dim: bytes.i32(layout.dim),
                        size: bytes.i32(layout.dim + 4),
                        flags: bytes.u64((layout.dim + 8).next_multiple_of(8)),
                        offset: bytes.i32(layout.offset),
                        special: match &*self.titles.get(&class).cloned().unwrap_or_default() {
                            "ArrayProperty" => [bytes.pointer(layout.inner), 0, 0, 0],
                            // Four single bytes.
                            "BoolProperty" => [bytes.u32(layout.special).into(), 0, 0, 0],
                            _ => special,
                        },
                    },
                );
            }
            at = next;
        }
        names.load(memory, known.values().map(|f| f.name.0).collect::<Vec<_>>());
        self.load_enums(memory, names, &known, objects);
        let lists: Vec<Vec<Property>> = lists
            .iter()
            .map(|list| {
                let list = list
                    .iter()
                    .filter_map(|at| self.build(names, &known, objects, *at, 0));
                list.collect()
            })
            .collect();
        lists
    }

    fn titles(&mut self, memory: &Memory, names: &mut Names, objects: &Objects, bodies: &[&[u8]]) {
        let mut classes: Vec<_> = bodies
            .iter()
            .map(|body| memory.bytes(body).pointer(self.layout.field_class))
            .filter(|class| !self.titles.contains_key(class))
            .collect();
        classes.sort_unstable();
        classes.dedup();
        if classes.is_empty() {
            return;
        }
        if self.layout.fields.is_none() {
            for class in classes {
                let name = objects.get(class).map(|c| names.get(c.name.0));
                self.titles.insert(class, name.unwrap_or_default());
            }
            return;
        }
        let places: Vec<_> = classes
            .iter()
            .map(|at| at + self.layout.title as u64)
            .collect();
        let (data, _) = memory.each(&places, 4);
        let ids: Vec<_> = data
            .chunks(4)
            .map(|id| (memory.bytes(id).u32(0), 0))
            .collect();
        for (class, name) in classes.iter().zip(names.all(memory, &ids)) {
            self.titles.insert(*class, name);
        }
    }

    fn load_enums(
        &mut self,
        memory: &Memory,
        names: &mut Names,
        fields: &HashMap<u64, Field>,
        objects: &Objects,
    ) {
        if self.layout.values == 0 {
            return;
        }
        let mut wanted: Vec<u64> = fields
            .values()
            .filter_map(|field| match &*field.title {
                "ByteProperty" => Some(field.special[0]),
                "EnumProperty" => Some(field.special[1]),
                _ => None,
            })
            .filter(|at| objects.get(*at).is_some() && !self.enums.contains_key(at))
            .collect();
        wanted.sort_unstable();
        wanted.dedup();
        let word = memory.pointer_size();
        let places: Vec<_> = wanted
            .iter()
            .map(|at| at + self.layout.values as u64)
            .collect();
        let size = 2 * word + 8;
        let (lists, _) = memory.each(&places, size);
        // Names of eight bytes and numbers of eight bytes, in one list or two.
        let parts: Vec<_> = lists
            .chunks(size)
            .flat_map(|list| {
                let list = memory.bytes(list);
                let first = list.pointer(0) & !1;
                if self.layout.split {
                    let count = list.u32(2 * word).min(LONGEST as u32) as usize;
                    [(first, count * 8), (list.pointer(word) & !1, count * 8)]
                } else {
                    let count = list.u32(word).min(LONGEST as u32) as usize;
                    [(first, count * 16), (first, 0)]
                }
            })
            .collect();
        let (values, _) = memory.source.gather(&parts);
        let mut at = 0;
        let mut found = Vec::new();
        for (address, parts) in wanted.iter().zip(parts.chunks(2)) {
            let (first, second) = (parts[0].1, parts[1].1);
            let list = &values[at..at + first + second];
            at += first + second;
            let words: Vec<u64> = list
                .as_chunks()
                .0
                .iter()
                .map(|part| u64::from_le_bytes(*part))
                .collect();
            let pairs: Vec<(u64, u64)> = if self.layout.split {
                let (names, numbers) = words.split_at(words.len() / 2);
                names.iter().copied().zip(numbers.iter().copied()).collect()
            } else {
                words.as_chunks().0.iter().map(|[a, b]| (*a, *b)).collect()
            };
            found.push((*address, pairs));
        }
        names.load(
            memory,
            found
                .iter()
                .flat_map(|(_, list)| list)
                .map(|(name, _)| *name as u32),
        );
        for (address, list) in found {
            let values = list.iter().map(|(name, value)| {
                let name = names.full(*name as u32, (name >> 32) as u32);
                let short = name.rsplit("::").next().unwrap_or_default();
                (Arc::from(short), *value as i64)
            });
            let values = values.collect();
            self.enums.insert(address, Arc::new(Enum { values }));
        }
    }

    fn build(
        &self,
        names: &Names,
        fields: &HashMap<u64, Field>,
        objects: &Objects,
        address: u64,
        depth: usize,
    ) -> Option<Property> {
        let field = fields.get(&address).filter(|_| depth < 4)?;
        if !(1..=65536).contains(&field.dim) || field.size < 0 || field.offset < 0 {
            return None;
        }
        let inner = |at: usize| {
            self.build(names, fields, objects, field.special[at], depth + 1)
                .map(Box::new)
        };
        let number = match &*field.title {
            "Int8Property" => Some(Number::I8),
            "Int16Property" => Some(Number::I16),
            "IntProperty" => Some(Number::I32),
            "Int64Property" => Some(Number::I64),
            "ByteProperty" => Some(Number::U8),
            "UInt16Property" => Some(Number::U16),
            "UInt32Property" => Some(Number::U32),
            "UInt64Property" => Some(Number::U64),
            "FloatProperty" => Some(Number::F32),
            "DoubleProperty" => Some(Number::F64),
            _ => None,
        };
        let object = field.special[0];
        let kind = match &*field.title {
            "ByteProperty" if objects.get(object).is_some() => Type::Enum {
                of: object,
                number: Number::U8,
            },
            _ if number.is_some() => Type::Number(number?),
            "BoolProperty" => {
                let [_, byte, _, mask] = (object as u32).to_le_bytes();
                Type::Bool { byte, mask }
            }
            "EnumProperty" => match inner(0).map(|p| p.kind) {
                Some(Type::Number(number)) => Type::Enum {
                    of: field.special[1],
                    number,
                },
                _ => Type::Other,
            },
            "NameProperty" => Type::Name,
            "StrProperty" => Type::Str,
            "TextProperty" => Type::Text,
            // Also what Unreal Engine 5 calls ObjectPtrProperty.
            "ObjectProperty" | "ObjectPtrProperty" => Type::Object(object),
            "ClassProperty" | "ClassPtrProperty" => Type::Class(object),
            "WeakObjectProperty" => Type::Weak(object),
            "SoftObjectProperty" | "SoftClassProperty" | "AssetObjectProperty" => {
                Type::Soft(object)
            }
            "StructProperty" => Type::Struct(object),
            "ArrayProperty" => inner(0).map_or(Type::Other, Type::Array),
            "SetProperty" => inner(0).map_or(Type::Other, Type::Set),
            "MapProperty" => match (inner(0), inner(1)) {
                (Some(key), Some(value)) => Type::Map(key, value),
                _ => Type::Other,
            },
            _ => Type::Other,
        };
        // A pointer is as large as the only thing in an object reference.
        let align = match &kind {
            Type::Bool { .. } => 1,
            Type::Number(n) | Type::Enum { number: n, .. } => n.size() as u32,
            Type::Name | Type::Weak(_) => 4,
            _ => 0,
        };
        Some(Property {
            name: names.full(field.name.0, field.name.1),
            kind,
            title: field.title.clone(),
            offset: field.offset as u32,
            size: field.size as u32,
            align,
            dim: field.dim as u32,
            flags: field.flags,
        })
    }

    /// The distance at which the entries of a list, set or map begin.
    pub fn align(&self, memory: &Memory, property: &Property) -> u32 {
        match property.kind {
            Type::Struct(of) => self.get(of).map_or(1, |of| of.align),
            _ if property.align > 0 => property.align,
            _ => memory.pointer_size() as u32,
        }
    }

    /// Reads what these functions take and return.
    pub fn load_functions(
        &mut self,
        memory: &Memory,
        names: &mut Names,
        objects: &Objects,
        wanted: &[u64],
    ) {
        if !self.callable() {
            return;
        }
        let wanted: Vec<u64> = wanted
            .iter()
            .copied()
            .filter(|at| !self.functions.contains_key(at) && objects.get(*at).is_some())
            .collect();
        if wanted.is_empty() {
            return;
        }
        let size = self.layout.flags + 8;
        let (bodies, done) = memory.each(&wanted, size);
        let first: Vec<_> = bodies
            .chunks(size)
            .map(|body| {
                memory
                    .bytes(body)
                    .pointer(self.layout.fields.unwrap_or(self.layout.children))
            })
            .collect();
        let lists = self.fields(memory, names, &first, objects);
        let mut queue = VecDeque::new();
        for (((address, body), done), list) in
            wanted.iter().zip(bodies.chunks(size)).zip(done).zip(lists)
        {
            let Some(object) = objects.get(*address).filter(|_| done) else {
                continue;
            };
            let body = memory.bytes(body);
            names.load(memory, [object.name.0]);
            for property in &list {
                needs(&property.kind, &mut queue);
            }
            let function = Function {
                name: names.full(object.name.0, object.name.1),
                flags: body.u32(self.layout.flags),
                size: body.u16(self.layout.flags + 6).into(),
                parameters: list
                    .into_iter()
                    .filter(|p| p.flags & PARAMETER != 0)
                    .collect(),
            };
            self.functions.insert(*address, Arc::new(function));
        }
        let queue: Vec<_> = queue.into_iter().collect();
        self.load(memory, names, objects, &queue);
    }
}

/// The structs that are needed to read a value.
fn needs(kind: &Type, queue: &mut VecDeque<u64>) {
    match kind {
        Type::Struct(of) => queue.push_back(*of),
        Type::Array(of) | Type::Set(of) => needs(&of.kind, queue),
        Type::Map(key, value) => {
            needs(&key.kind, queue);
            needs(&value.kind, queue);
        }
        _ => (),
    }
}

/// The name of the outermost object that this one belongs to.
pub(super) fn package(objects: &Objects, names: &Names, address: u64) -> Arc<str> {
    let mut at = address;
    for _ in 0..32 {
        match objects.get(at) {
            Some(object) if object.outer != 0 => at = object.outer,
            Some(object) => return names.get(object.name.0),
            None => break,
        }
    }
    "".into()
}
