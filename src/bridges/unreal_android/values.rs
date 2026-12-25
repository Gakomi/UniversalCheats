//! Reads and changes the values of objects. All of them are found again before
//! every use, as the game moves its lists and destroys its objects.
use super::{
    memory::{Guard, Memory, Outcome},
    names::{Names, wide},
    objects::{Object, Objects},
    types::{Number, Property, Struct, Type, Types},
};
use crate::scan::Sample;
use std::{collections::HashMap, fmt::Write, sync::Arc};

/// A value that is not made of other ones.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Leaf {
    Bool(u8),
    Number(Number),
    Enum(u64, Number),
    Name,
    Str,
    Text,
    Object(u64),
    Class(u64),
    Weak,
    Soft,
}

impl Leaf {
    fn of(kind: &Type) -> Option<Self> {
        Some(match kind {
            Type::Bool { mask, .. } => Self::Bool(*mask),
            Type::Number(number) => Self::Number(*number),
            Type::Enum { of, number } => Self::Enum(*of, *number),
            Type::Name => Self::Name,
            Type::Str => Self::Str,
            Type::Text => Self::Text,
            Type::Object(of) => Self::Object(*of),
            Type::Class(of) => Self::Class(*of),
            Type::Weak(_) => Self::Weak,
            Type::Soft(_) => Self::Soft,
            _ => return None,
        })
    }

    pub fn size(self, word: usize) -> usize {
        match self {
            Self::Bool(_) => 1,
            Self::Number(number) | Self::Enum(_, number) => number.size(),
            Self::Name | Self::Weak => 8,
            Self::Str => word + 8,
            Self::Text | Self::Object(_) | Self::Class(_) => word,
            Self::Soft => 24,
        }
    }

    /// How the trainer calls it.
    pub fn kind(self) -> &'static str {
        match self {
            Self::Bool(_) => "Bool",
            Self::Number(number) => match number {
                Number::I8 => "SByte",
                Number::I16 => "Short",
                Number::I32 => "Int",
                Number::I64 | Number::U64 => "Long",
                Number::U8 => "Byte",
                Number::U16 => "UShort",
                Number::U32 => "UInt",
                Number::F32 => "Float",
                Number::F64 => "Double",
            },
            Self::Enum(..) => "Enum",
            Self::Name => "Name",
            Self::Str => "String",
            Self::Object(_) => "Object",
            // Only shown.
            Self::Text => "Text",
            Self::Class(_) | Self::Weak | Self::Soft => "Reference",
        }
    }

    /// Whether a search reads it with `show`, as its letters are elsewhere.
    pub fn is_text(self) -> bool {
        matches!(self, Self::Name | Self::Str | Self::Text)
    }

    /// The text of what `sample` gave, or `show` for a text.
    pub fn text(self, game: &mut Game, sample: &Sample) -> String {
        match (self, sample) {
            (_, Sample::Text(text)) => text.to_string(),
            (Self::Bool(_), Sample::Whole(n)) => (*n != 0).to_string(),
            (_, Sample::Whole(n)) => self.choice(game, *n).unwrap_or_else(|| n.to_string()),
            (Self::Number(Number::F32), Sample::Real(n)) => (*n as f32).to_string(),
            (_, Sample::Real(n)) => n.to_string(),
        }
    }

    /// The name of an enum's value.
    pub fn choice(self, game: &mut Game, value: i128) -> Option<String> {
        let Self::Enum(of, _) = self else { return None };
        let of = game.types.enumeration(of)?;
        let known = of.values.iter().find(|(_, v)| i128::from(*v) == value);
        known.map(|(name, _)| name.to_string())
    }

    /// What a search compares, unless it is a text or refers to something.
    pub fn sample(self, bytes: &[u8]) -> Option<Sample> {
        let part = |n: usize| {
            let mut all = [0; 8];
            all[..n].copy_from_slice(&bytes[..n]);
            u64::from_le_bytes(all)
        };
        Some(Sample::Whole(match self {
            Self::Bool(mask) => i128::from(bytes[0] & mask != 0),
            Self::Enum(_, number) | Self::Number(number) => match number {
                Number::I8 => (bytes[0] as i8).into(),
                Number::I16 => (part(2) as i16).into(),
                Number::I32 => (part(4) as i32).into(),
                // The trainer shows both as signed numbers.
                Number::I64 | Number::U64 => (part(8) as i64).into(),
                Number::U8 | Number::U16 | Number::U32 => part(number.size()).into(),
                Number::F32 => return Some(Sample::Real(f32::from_bits(part(4) as u32).into())),
                Number::F64 => return Some(Sample::Real(f64::from_bits(part(8)))),
            },
            _ => return None,
        }))
    }
}

/// What a list, set or map holds.
#[derive(Clone, Debug, PartialEq)]
enum Inner {
    Leaf(Leaf),
    Struct(u64),
}

#[derive(Clone, Debug, PartialEq)]
enum Shape {
    Leaf(Leaf),
    List {
        of: Inner,
        stride: u32,
    },
    Set {
        of: Inner,
        stride: u32,
    },
    /// The value lies behind the key.
    Map {
        key: Inner,
        of: Inner,
        at: u32,
        stride: u32,
    },
}

impl Shape {
    fn stride(&self) -> u32 {
        match self {
            Self::Leaf(_) => 0,
            Self::List { stride, .. } | Self::Set { stride, .. } | Self::Map { stride, .. } => {
                *stride
            }
        }
    }
}

/// One value of a class or struct, or a list of values. Structs are opened in
/// place, so that everything of an object is in one list.
#[derive(Debug)]
pub(super) struct Item {
    pub name: Arc<str>,
    /// The name of its type in Unreal.
    pub title: Arc<str>,
    offset: u32,
    shape: Shape,
    /// Defined by the engine and not by the game.
    pub engine: bool,
    /// Inside a struct.
    nested: bool,
    /// The network and input settings that every actor has.
    common: bool,
}

impl Item {
    /// What it is and where, unless it is a list.
    pub fn leaf(&self) -> Option<(Leaf, usize)> {
        match self.shape {
            Shape::Leaf(leaf) => Some((leaf, self.offset as usize)),
            _ => None,
        }
    }
}

/// One entry of a list, set or map.
#[derive(Debug)]
pub(super) struct Entry {
    up: Option<Arc<Entry>>,
    item: Arc<Item>,
    index: u32,
    /// How the entry is shown, such as [3] or ["Gold"].
    label: String,
    /// The key it had, which has to be the same when it is used.
    key: Vec<u8>,
}

/// The object that values belong to.
#[derive(Clone, Debug)]
pub(super) struct Owner {
    pub object: Object,
    pub name: Arc<str>,
    pub class: Arc<str>,
    pub number: i64,
}

#[derive(Clone, Debug)]
pub(super) struct Slot {
    pub owner: Arc<Owner>,
    up: Option<Arc<Entry>>,
    pub item: Arc<Item>,
    pub leaf: Leaf,
}

/// Blueprint structs add a number and an ID to the names of their fields.
fn plain(name: &str) -> &str {
    let mut parts = name.rsplitn(3, '_');
    let (Some(id), Some(number), Some(start)) = (parts.next(), parts.next(), parts.next()) else {
        return name;
    };
    let hex = id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit());
    let digits = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
    if hex && digits { start } else { name }
}

impl Entry {
    fn write(&self, out: &mut String) {
        if let Some(up) = &self.up {
            up.write(out);
            if !self.item.name.is_empty() {
                out.push('.');
            }
        }
        let _ = write!(out, "{}{}", self.item.name, self.label);
    }
}

impl Slot {
    pub fn name(&self) -> String {
        let mut name = String::new();
        if let Some(up) = &self.up {
            up.write(&mut name);
            if !self.item.name.is_empty() {
                name.push('.');
            }
        }
        name + &self.item.name
    }

    pub fn id(&self) -> String {
        format!("{:06}:{}", self.owner.number, self.name())
    }

    #[cfg(test)]
    pub fn in_table(&self) -> bool {
        let table = |entry: &Arc<Entry>| !matches!(entry.item.shape, Shape::List { .. });
        self.up.as_ref().is_some_and(table)
    }
}

/// Structs are opened this many levels deep, and lists in lists as well.
const DEPTH: usize = 6;
/// No list of a game that means something to the player is longer.
const LONGEST: u32 = 100_000;

/// Whether an item is the value with this name, or a list on the way to it.
fn leads(item: &Item, name: &str) -> bool {
    let rest = name
        .get(..item.name.len())
        .filter(|start| start.eq_ignore_ascii_case(&item.name))
        .map(|start| &name[start.len()..]);
    match item.shape {
        Shape::Leaf(_) => rest == Some(""),
        Shape::Set { .. } => rest.is_some_and(|rest| rest.starts_with('{')),
        _ => rest.is_some_and(|rest| rest.starts_with('[')),
    }
}

/// What to read of every class and struct.
#[derive(Default)]
pub(super) struct Plans {
    plans: HashMap<u64, Arc<Vec<Arc<Item>>>>,
}

/// Modules of the engine and its plugins, as name or start of a name.
const ENGINE: &str = " AIModule ActorSequence AdvancedWidgets AssetRegistry AssetTags CableComponent \
    CinematicCamera Constraints ContextualAnimation ControlRig CoreOnline CoreUObject \
    CustomMeshComponent DataRegistry DeveloperSettings Engine EngineCameras EngineMessages \
    EngineSettings EnhancedInput EyeTracker FieldNotification FieldSystemEngine Foliage FullBodyIK \
    GameFeatures GameplayCameras GameplayTags GameplayTasks HeadMountedDisplay ISMPool InputCore \
    InteractiveToolsFramework LevelSequence MRMesh MeshDescription ModularGameplay MotionWarping \
    MoviePlayer NavCorridor NavigationSystem NetCore Overlay PacketHandler Paper2D PhysicsCore \
    PoseSearch ProceduralMeshComponent PropertyPath Renderer Serialization SignificanceManager \
    SmartObjectsModule SoundFields Synthesis TemplateSequence TimeManagement TraceUtilities UMG \
    VectorVM Water WaveTable ";
const FAMILIES: [&str; 39] = [
    "ACL",
    "Android",
    "Anim",
    "Apple",
    "Audio",
    "Chaos",
    "Clothing",
    "Compute",
    "Dataflow",
    "Datasmith",
    "Geometry",
    "Google",
    "Hair",
    "Image",
    "ImgMedia",
    "Interchange",
    "Iris",
    "Json",
    "Landscape",
    "LiveLink",
    "Material",
    "Media",
    "Metasound",
    "MovieRender",
    "MovieScene",
    "NNE",
    "Niagara",
    "OnlineSubsystem",
    "Optimus",
    "RigLogic",
    "RigVM",
    "Skeletal",
    "Slate",
    "StateTree",
    "Streamline",
    "TypedElement",
    "ARKit",
    "OculusXR",
    "WebBrowser",
];

/// Structs of the engine whose parts mean something: places, sizes and angles.
const VECTORS: [&str; 12] = [
    "Vector",
    "Vector2D",
    "Vector4",
    "Rotator",
    "IntPoint",
    "IntVector",
    "Vector3f",
    "Vector2f",
    "Vector4f",
    "Vector3d",
    "Vector4d",
    "Rotator3f",
];

/// Whether a package belongs to the engine or one of its plugins.
pub(super) fn from_engine(package: &str) -> bool {
    let Some(module) = package.strip_prefix("/Script/") else {
        // The engine's own Blueprints.
        return package.starts_with("/Engine/");
    };
    ENGINE.contains(&format!(" {module} "))
        || FAMILIES.iter().any(|family| module.starts_with(family))
}

/// The parts of the game which reading a value needs.
pub(super) struct Game<'a> {
    pub memory: &'a Memory,
    pub names: &'a mut Names,
    pub objects: &'a Objects,
    pub types: &'a mut Types,
}

impl Plans {
    pub fn clear(&mut self) {
        self.plans.clear();
    }

    /// What these objects refer to directly.
    pub fn links(&mut self, game: &mut Game, objects: &[Object]) -> Vec<Vec<u64>> {
        let classes: Vec<_> = objects.iter().map(|o| o.class).collect();
        game.types
            .load(game.memory, game.names, game.objects, &classes);
        let mut places = Vec::new();
        let mut counts = Vec::new();
        for object in objects {
            let plan = self.plan(game.memory, game.types, object.class);
            let start = places.len();
            let links = plan
                .iter()
                .filter(|item| !item.nested && matches!(item.shape, Shape::Leaf(Leaf::Object(_))));
            places.extend(links.map(|item| object.address + u64::from(item.offset)));
            counts.push(places.len() - start);
        }
        let found = game.memory.pointers(&places);
        let mut rest = &found[..];
        counts
            .into_iter()
            .map(|count| {
                let (now, later) = rest.split_at(count);
                rest = later;
                now.iter().copied().filter(|at| *at != 0).collect()
            })
            .collect()
    }

    /// The values of a class or struct, its own ones first.
    fn plan(&mut self, memory: &Memory, types: &Types, of: u64) -> Arc<Vec<Arc<Item>>> {
        if let Some(plan) = self.plans.get(&of) {
            return plan.clone();
        }
        let mut items = Vec::new();
        let chain: Vec<_> = types.chain(of).cloned().collect();
        for part in &chain {
            add(memory, types, part, 0, "", None, DEPTH, &mut items);
        }
        let plan = Arc::new(items);
        self.plans.insert(of, plan.clone());
        plan
    }
}

#[allow(clippy::too_many_arguments)]
fn add(
    memory: &Memory,
    types: &Types,
    part: &Struct,
    base: u32,
    prefix: &str,
    // Whether the class or struct around this one is of the engine.
    inside: Option<bool>,
    left: usize,
    items: &mut Vec<Arc<Item>>,
) {
    let vector = &*part.package == "/Script/CoreUObject" && VECTORS.contains(&&*part.name);
    // The position of something in the game belongs to the game.
    let engine = match inside {
        Some(outer) if vector => outer,
        _ => from_engine(&part.package),
    };
    let common = inside.is_none()
        && &*part.package == "/Script/Engine"
        && ["Actor", "ActorComponent"].contains(&&*part.name);
    for property in &part.properties {
        for i in 0..property.dim.min(64) {
            let mut name = format!("{prefix}{}", plain(&property.name));
            if property.dim > 1 {
                let _ = write!(name, "[{i}]");
            }
            let offset = base + property.offset + i * property.size;
            if let Type::Struct(of) = property.kind {
                if left > 0 {
                    let inner: Vec<_> = types.chain(of).cloned().collect();
                    for part in &inner {
                        let prefix = format!("{name}.");
                        let inside = Some(engine);
                        add(
                            memory,
                            types,
                            part,
                            offset,
                            &prefix,
                            inside,
                            left - 1,
                            items,
                        );
                    }
                }
                continue;
            }
            let Some(shape) = shape(memory, types, property) else {
                continue;
            };
            let byte = match property.kind {
                Type::Bool { byte, .. } => byte.into(),
                _ => 0,
            };
            items.push(Arc::new(Item {
                name: name.into(),
                title: property.title.clone(),
                offset: offset + byte,
                shape,
                engine,
                nested: inside.is_some(),
                common,
            }));
        }
    }
}

/// The single values of one parameter of a function.
pub(super) fn parameter(memory: &Memory, types: &Types, property: &Property) -> Vec<Arc<Item>> {
    let part = Struct {
        properties: vec![property.clone()],
        ..Default::default()
    };
    let mut items = Vec::new();
    add(memory, types, &part, 0, "", None, DEPTH, &mut items);
    items
}

fn shape(memory: &Memory, types: &Types, property: &Property) -> Option<Shape> {
    let inner = |property: &Property| match property.kind {
        Type::Struct(of) => Some(Inner::Struct(of)),
        _ => Leaf::of(&property.kind).map(Inner::Leaf),
    };
    let round = |size: u32, align: u32| size.next_multiple_of(align.max(1));
    Some(match &property.kind {
        Type::Array(of) => Shape::List {
            of: inner(of)?,
            stride: of.size.max(1),
        },
        // Every entry is followed by two numbers of the hash table.
        Type::Set(of) => {
            let align = types.align(memory, of).max(4);
            Shape::Set {
                of: inner(of)?,
                stride: round(round(of.size, 4) + 8, align),
            }
        }
        Type::Map(key, value) => {
            let (first, second) = (types.align(memory, key), types.align(memory, value));
            let align = first.max(second);
            let at = round(key.size, second);
            let pair = round(at + value.size, align);
            Shape::Map {
                key: inner(key).unwrap_or(Inner::Struct(0)),
                of: inner(value)?,
                at,
                stride: round(round(pair, 4) + 8, align.max(4)),
            }
        }
        other => Shape::Leaf(Leaf::of(other)?),
    })
}

/// What to leave out of a walk.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Extent {
    /// The numbers which may mean something to a player.
    Game,
    /// The same, with whole lists, for a search.
    Search,
    /// Also everything of the engine, for a search with names.
    Named,
    /// Everything of an object.
    All,
}

/// Memory that is read next: an object, or the entries of a list.
struct Block {
    owner: Arc<Owner>,
    up: Option<Arc<Entry>>,
    /// The list, if this is one.
    item: Option<Arc<Item>>,
    address: u64,
    size: usize,
    count: u32,
    /// Which places of a set or map are used, or where that is written.
    used: Vec<u32>,
    used_at: u64,
}

impl Plans {
    /// Calls `visit` for the values of these objects. It gets the bytes of every
    /// one and returns whether to go on.
    pub fn walk(
        &mut self,
        game: &mut Game,
        owners: &[Arc<Owner>],
        extent: Extent,
        // Only the value with this name, or the list in front of it.
        only: Option<&str>,
        mut visit: impl FnMut(Slot, &[u8]) -> bool,
    ) {
        let classes: Vec<_> = owners.iter().map(|o| o.object.class).collect();
        game.types
            .load(game.memory, game.names, game.objects, &classes);
        let memory = game.memory;
        let mut blocks: Vec<Block> = owners
            .iter()
            .filter_map(|owner| {
                let class = game.types.get(owner.object.class)?;
                Some(Block {
                    owner: owner.clone(),
                    up: None,
                    item: None,
                    address: owner.object.address,
                    size: (class.size as usize).min(1 << 20),
                    count: 1,
                    used: Vec::new(),
                    used_at: 0,
                })
            })
            .collect();
        for _ in 0..DEPTH {
            if blocks.is_empty() {
                return;
            }
            let mut next = Vec::new();
            // Not all at once, as a game can have large lists.
            let mut rest = &blocks[..];
            while !rest.is_empty() {
                let mut size = 0;
                let count = rest
                    .iter()
                    .take_while(|block| {
                        size += block.size;
                        size <= 8 << 20 || size == block.size
                    })
                    .count();
                let (now, later) = rest.split_at(count);
                rest = later;
                let parts: Vec<_> = now.iter().map(|b| (b.address, b.size)).collect();
                let (data, done) = memory.source.gather(&parts);
                let mut at = 0;
                for (block, done) in now.iter().zip(done) {
                    let bytes = &data[at..at + block.size];
                    at += block.size;
                    if !done {
                        continue;
                    }
                    let Some(list) = &block.item else {
                        let plan = self.plan(memory, game.types, block.owner.object.class);
                        for item in plan
                            .iter()
                            .filter(|item| only.is_none_or(|n| leads(item, n)))
                        {
                            if !self.item(
                                game, block, &None, item, bytes, 0, extent, &mut next, &mut visit,
                            ) {
                                return;
                            }
                        }
                        continue;
                    };
                    let (of, stride, at, key) = match &list.shape {
                        Shape::List { of, stride } | Shape::Set { of, stride } => {
                            (of, *stride, 0, None)
                        }
                        Shape::Map {
                            key,
                            of,
                            at,
                            stride,
                        } => (of, *stride, *at, Some(key)),
                        Shape::Leaf(_) => continue,
                    };
                    let labels = self.labels(game, block, bytes, key, stride);
                    let plan = match of {
                        Inner::Struct(of) => self.plan(memory, game.types, *of),
                        Inner::Leaf(leaf) => Arc::new(vec![Arc::new(Item {
                            name: "".into(),
                            title: list.title.clone(),
                            offset: 0,
                            shape: Shape::Leaf(*leaf),
                            engine: list.engine,
                            nested: true,
                            common: list.common,
                        })]),
                    };
                    for (index, label, key) in labels {
                        let entry = Some(Arc::new(Entry {
                            up: block.up.clone(),
                            item: list.clone(),
                            index,
                            label,
                            key,
                        }));
                        let base = (index * stride + at) as usize;
                        for item in plan.iter() {
                            if !self.item(
                                game, block, &entry, item, bytes, base, extent, &mut next,
                                &mut visit,
                            ) {
                                return;
                            }
                        }
                    }
                }
            }
            // Long tables keep the list of their used places elsewhere.
            let parts: Vec<_> = next
                .iter()
                .map(|block: &Block| {
                    let size = if block.used_at != 0 {
                        block.count.div_ceil(32) as usize * 4
                    } else {
                        0
                    };
                    (block.used_at, size)
                })
                .collect();
            if parts.iter().any(|(_, size)| *size > 0) {
                let (bits, _) = memory.source.gather(&parts);
                let mut at = 0;
                for (block, (_, size)) in next.iter_mut().zip(&parts) {
                    if *size > 0 {
                        let words = bits[at..at + size].as_chunks().0.iter();
                        block.used = words.map(|w| u32::from_le_bytes(*w)).collect();
                    }
                    at += size;
                }
            }
            blocks = next;
        }
    }

    /// One value, or one list for the next round.
    #[allow(clippy::too_many_arguments)]
    fn item(
        &self,
        game: &Game,
        block: &Block,
        up: &Option<Arc<Entry>>,
        item: &Arc<Item>,
        bytes: &[u8],
        base: usize,
        extent: Extent,
        next: &mut Vec<Block>,
        visit: &mut impl FnMut(Slot, &[u8]) -> bool,
    ) -> bool {
        let word = game.memory.pointer_size();
        let at = base + item.offset as usize;
        if matches!(extent, Extent::Game | Extent::Search) {
            // Engine switches would bury the values of the game. Of its lists and
            // structs nothing is of interest.
            let own = !item.engine
                || !item.nested
                    && (!item.common || &*item.name == "CustomTimeDilation")
                    && matches!(item.shape, Shape::Leaf(Leaf::Number(_)));
            if !own {
                return true;
            }
        }
        if let Shape::Leaf(leaf) = item.shape {
            let Some(bytes) = bytes.get(at..at + leaf.size(word)) else {
                return true;
            };
            let slot = Slot {
                owner: block.owner.clone(),
                up: up.clone(),
                item: item.clone(),
                leaf,
            };
            return visit(slot, bytes);
        }
        let Some(head) = bytes.get(at..) else {
            return true;
        };
        let head = game.memory.bytes(head);
        let (address, count, room) = (head.pointer(0), head.i32(word), head.i32(word + 4));
        let most = match extent {
            Extent::Search | Extent::Named => LONGEST,
            Extent::Game => 256,
            Extent::All => 1024,
        };
        if count <= 0 || room < count || address == 0 || !game.memory.mapped(address) {
            return true;
        }
        let count = (count as u32)
            .min(most)
            .min((8 << 20) / item.shape.stride().max(1));
        let (stride, table) = (
            item.shape.stride(),
            !matches!(item.shape, Shape::List { .. }),
        );
        // The bits of a table's used places: four numbers, or an address behind.
        let bits = word + 8;
        next.push(Block {
            owner: block.owner.clone(),
            up: up.clone(),
            item: Some(item.clone()),
            address,
            size: (count * stride) as usize,
            count,
            used: if table {
                (0..4).map(|i| head.u32(bits + 4 * i)).collect()
            } else {
                Vec::new()
            },
            used_at: if table { head.pointer(bits + 16) } else { 0 },
        });
        true
    }

    /// Index, label and key of every used entry.
    fn labels(
        &self,
        game: &mut Game,
        block: &Block,
        bytes: &[u8],
        key: Option<&Inner>,
        stride: u32,
    ) -> Vec<(u32, String, Vec<u8>)> {
        let list = matches!(
            block.item.as_ref().map(|i| &i.shape),
            Some(Shape::List { .. })
        );
        let used = |i: u32| {
            list || block
                .used
                .get(i as usize / 32)
                .is_some_and(|b| b >> (i % 32) & 1 != 0)
        };
        let places: Vec<u32> = (0..block.count).filter(|i| used(*i)).collect();
        let Some(key) = key else {
            let numbered = places.iter().enumerate().map(|(n, i)| {
                let label = if list {
                    format!("[{i}]")
                } else {
                    format!("{{{n}}}")
                };
                (*i, label, Vec::new())
            });
            return numbered.collect();
        };
        // Labels of the game are structs with one name.
        let leaf = match key {
            Inner::Leaf(leaf) => Some(*leaf),
            Inner::Struct(of) => {
                let plan = game.types.get(*of).filter(|of| of.properties.len() == 1);
                plan.and_then(|of| Leaf::of(&of.properties[0].kind))
            }
        };
        let word = game.memory.pointer_size();
        let part = |i: u32, size: usize| {
            let at = (i * stride) as usize;
            bytes.get(at..at + size).unwrap_or_default().to_vec()
        };
        let Some(leaf) = leaf else {
            let numbered = places.iter().map(|i| (*i, format!("[#{i}]"), Vec::new()));
            return numbered.collect();
        };
        let keys: Vec<_> = places.iter().map(|i| part(*i, leaf.size(word))).collect();
        let texts = show(
            game,
            &keys.iter().map(|k| (leaf, &k[..])).collect::<Vec<_>>(),
        );
        places
            .into_iter()
            .zip(texts)
            .zip(keys)
            .map(|((i, text), key)| {
                let plain = matches!(leaf, Leaf::Number(_) | Leaf::Bool(_));
                let label = if plain {
                    format!("[{text}]")
                } else {
                    format!("[\"{text}\"]")
                };
                (i, label, key)
            })
            .collect()
    }
}

/// Where these values are now. None if a list became shorter or an entry changed.
pub(super) fn resolve(memory: &Memory, slots: &[&Slot]) -> Vec<Option<u64>> {
    let word = memory.pointer_size();
    // The entries on the way to every value, the outermost first.
    let ways: Vec<Vec<&Entry>> = slots
        .iter()
        .map(|slot| {
            let mut way = Vec::new();
            let mut at = slot.up.as_deref();
            while let Some(entry) = at {
                way.push(entry);
                at = entry.up.as_deref();
            }
            way.reverse();
            way
        })
        .collect();
    let mut bases: Vec<Option<u64>> = slots.iter().map(|s| Some(s.owner.object.address)).collect();
    for depth in 0..ways.iter().map(Vec::len).max().unwrap_or(0) {
        let now: Vec<_> = (0..slots.len())
            .filter(|i| ways[*i].len() > depth && bases[*i].is_some())
            .collect();
        // Thousands of values can be in the same list.
        let heads: Vec<_> = now
            .iter()
            .map(|i| bases[*i].unwrap() + u64::from(ways[*i][depth].item.offset))
            .collect();
        let mut unique = heads.clone();
        unique.sort_unstable();
        unique.dedup();
        let (data, done) = memory.each(&unique, word + 8);
        let lists: HashMap<u64, (u64, u32)> = unique
            .iter()
            .zip(data.chunks(word + 8))
            .zip(done)
            .filter(|(_, done)| *done)
            .map(|((at, head), _)| {
                let head = memory.bytes(head);
                (*at, (head.pointer(0), head.u32(word)))
            })
            .collect();
        let mut keys = Vec::new();
        for (i, head) in now.iter().zip(&heads) {
            let entry = ways[*i][depth];
            let (stride, at) = match entry.item.shape {
                Shape::List { stride, .. } | Shape::Set { stride, .. } => (stride, 0),
                Shape::Map { stride, at, .. } => (stride, at),
                Shape::Leaf(_) => (0, 0),
            };
            bases[*i] = lists
                .get(head)
                .filter(|(address, count)| *address != 0 && entry.index < *count)
                .map(|(address, _)| {
                    let start = address + u64::from(entry.index) * u64::from(stride);
                    if !entry.key.is_empty() {
                        keys.push((*i, start, &entry.key));
                    }
                    start + u64::from(at)
                });
        }
        if !keys.is_empty() {
            let parts: Vec<_> = keys.iter().map(|(_, at, key)| (*at, key.len())).collect();
            let (data, _) = memory.source.gather(&parts);
            let mut at = 0;
            for (i, _, key) in keys {
                if data[at..at + key.len()] != key[..] {
                    bases[i] = None;
                }
                at += key.len();
            }
        }
    }
    bases
        .into_iter()
        .zip(slots)
        .map(|(base, slot)| Some(base? + u64::from(slot.item.offset)))
        .collect()
}

/// Where one value is, with everything that has to stay the same for it to be
/// there: its object and the lists on the way.
pub(super) fn place(memory: &Memory, objects: &Objects, slot: &Slot) -> Option<(u64, Vec<Guard>)> {
    let word = memory.pointer_size();
    let mut guards = objects.guards(memory, &slot.owner.object);
    let mut way = Vec::new();
    let mut at = slot.up.as_deref();
    while let Some(entry) = at {
        way.push(entry);
        at = entry.up.as_deref();
    }
    let mut base = slot.owner.object.address;
    for entry in way.into_iter().rev() {
        let head = base + u64::from(entry.item.offset);
        let data = memory.read(head, word + 8)?;
        let data = memory.bytes(&data);
        let raw = if memory.wide {
            data.u64(0)
        } else {
            data.u32(0).into()
        };
        guards.push((head, raw, word as u32));
        guards.push((head + word as u64, data.u32(word).into(), 4));
        let start = data.pointer(0) + u64::from(entry.index) * u64::from(entry.item.shape.stride());
        for (i, part) in entry.key.chunks(8).enumerate() {
            let mut value = [0; 8];
            value[..part.len()].copy_from_slice(part);
            guards.push((
                start + 8 * i as u64,
                u64::from_le_bytes(value),
                part.len() as u32,
            ));
        }
        base = match entry.item.shape {
            Shape::Map { at, .. } => start + u64::from(at),
            _ => start,
        };
    }
    // The same way as for reading, which also looks at the length of the lists.
    let at = resolve(memory, &[slot])[0]?;
    (at == base + u64::from(slot.item.offset)).then_some((at, guards))
}

/// The bytes of values, if their objects and places still exist.
pub(super) fn read(game: &Game, slots: &[&Slot]) -> Vec<Option<Vec<u8>>> {
    let word = game.memory.pointer_size();
    let mut owners: Vec<&Object> = slots.iter().map(|s| &s.owner.object).collect();
    owners.sort_unstable_by_key(|o| o.address);
    owners.dedup_by_key(|o| o.address);
    let objects: Vec<Object> = owners.into_iter().copied().collect();
    let alive = game.objects.alive(game.memory, &objects);
    let alive: HashMap<u64, Object> = objects
        .into_iter()
        .zip(alive)
        .filter_map(|(object, alive)| alive.then_some((object.address, object)))
        .collect();
    let places = resolve(game.memory, slots);
    let parts: Vec<_> = slots
        .iter()
        .zip(&places)
        .map(|(slot, at)| (at.unwrap_or(0), slot.leaf.size(word)))
        .collect();
    let (data, done) = game.memory.source.gather(&parts);
    let mut at = 0;
    slots
        .iter()
        .zip(done)
        .zip(parts)
        .map(|((slot, done), (_, size))| {
            let bytes = &data[at..at + size];
            at += size;
            let object = alive.get(&slot.owner.object.address);
            let same = object.is_some_and(|o| {
                o.index == slot.owner.object.index && o.name == slot.owner.object.name
            });
            (done && same).then(|| bytes.to_vec())
        })
        .collect()
}

/// The text of values, whose parts can be elsewhere in memory.
pub(super) fn show(game: &mut Game, values: &[(Leaf, &[u8])]) -> Vec<String> {
    let memory = game.memory;
    let word = memory.pointer_size();
    let ids = values.iter().filter_map(|(leaf, bytes)| match leaf {
        Leaf::Name => Some(memory.bytes(bytes).u32(0)),
        _ => None,
    });
    let ids: Vec<_> = ids.collect();
    game.names.load(memory, ids);
    let texts: Vec<_> = values
        .iter()
        .map(|(leaf, bytes)| match leaf {
            Leaf::Str => {
                let head = memory.bytes(bytes);
                (head.pointer(0), head.i32(word), head.i32(word + 4))
            }
            _ => (0, 0, 0),
        })
        .collect();
    let mut texts = strings(memory, &texts).into_iter();
    let displays: Vec<u64> = values
        .iter()
        .filter(|(leaf, _)| *leaf == Leaf::Text)
        .map(|(_, bytes)| memory.bytes(bytes).pointer(0))
        .collect();
    let mut displays = display(memory, &displays).into_iter();
    values
        .iter()
        .map(|(leaf, bytes)| {
            let own = texts.next().unwrap_or_default();
            let data = memory.bytes(bytes);
            let named = |address: u64| match game.objects.get(address) {
                _ if address == 0 => "None".to_owned(),
                Some(o) => game.names.full(o.name.0, o.name.1).to_string(),
                None => "Gone".to_owned(),
            };
            match leaf {
                Leaf::Bool(mask) => (bytes[0] & mask != 0).to_string(),
                Leaf::Number(number) => match number {
                    Number::I8 => (bytes[0] as i8).to_string(),
                    Number::I16 => (data.u16(0) as i16).to_string(),
                    Number::I32 => data.i32(0).to_string(),
                    Number::I64 | Number::U64 => (data.u64(0) as i64).to_string(),
                    Number::U8 => bytes[0].to_string(),
                    Number::U16 => data.u16(0).to_string(),
                    Number::U32 => data.u32(0).to_string(),
                    Number::F32 => f32::from_bits(data.u32(0)).to_string(),
                    Number::F64 => f64::from_bits(data.u64(0)).to_string(),
                },
                Leaf::Enum(..) => match leaf.sample(bytes) {
                    Some(value) => leaf.text(game, &value),
                    None => String::new(),
                },
                Leaf::Name => game.names.full(data.u32(0), data.u32(4)).to_string(),
                Leaf::Str => own.unwrap_or_default(),
                Leaf::Text => displays.next().flatten().unwrap_or_default(),
                Leaf::Object(_) | Leaf::Class(_) => named(data.pointer(0)),
                Leaf::Weak => {
                    let index = data.i32(0);
                    let object = game.objects.at(index);
                    // Its serial number is only known to the list of objects.
                    if index <= 0 || data.i32(4) == 0 {
                        "None".into()
                    } else {
                        named(object.map_or(u64::MAX, |o| o.address))
                    }
                }
                Leaf::Soft => {
                    // A path of two names since Unreal Engine 5.1, one before.
                    let ids = [(data.u32(8), data.u32(12)), (data.u32(16), data.u32(20))];
                    game.names.load(memory, ids.map(|(id, _)| id));
                    let [first, second] = ids.map(|(id, n)| game.names.full(id, n));
                    if first.starts_with('/') {
                        format!("{first}.{second}")
                    } else {
                        second.to_string()
                    }
                }
            }
        })
        .collect()
}

/// Longer texts are cut off.
const TEXT: i32 = 1024;

/// Texts of the game from their address, length and room.
fn strings(memory: &Memory, heads: &[(u64, i32, i32)]) -> Vec<Option<String>> {
    // Older versions use four bytes for a character.
    let parts: Vec<_> = heads
        .iter()
        .map(|(address, count, room)| {
            let right = *count > 0 && room >= count && memory.mapped(*address);
            (
                *address,
                if right {
                    (*count).min(TEXT) as usize * 2
                } else {
                    0
                },
            )
        })
        .collect();
    let (data, done) = memory.source.gather(&parts);
    let mut at = 0;
    parts
        .iter()
        .zip(heads)
        .zip(done)
        .map(|(((address, size), (_, count, room)), done)| {
            let part = &data[at..at + size];
            at += size;
            if *size == 0 {
                return (*count == 0 && *room >= 0).then(String::new);
            }
            if !done {
                return None;
            }
            let long = part.len() >= 4 && part[0] != 0 && wide_letters(part);
            if long && *count > 2 {
                let data = memory.read(*address, size * 2)?;
                let text = data.as_chunks().0.iter().map(|c| u32::from_le_bytes(*c));
                return Some(
                    text.take_while(|c| *c != 0)
                        .filter_map(char::from_u32)
                        .collect(),
                );
            }
            let end = part.as_chunks::<2>().0.iter().position(|c| *c == [0, 0]);
            Some(wide(&part[..end.map_or(part.len(), |end| 2 * end)]))
        })
        .collect()
}

/// What a text for the player says. Where it is depends on the version and on how
/// the text was made, so this looks for something which can only be a text.
fn display(memory: &Memory, texts: &[u64]) -> Vec<Option<String>> {
    if texts.is_empty() {
        return Vec::new();
    }
    let word = memory.pointer_size();
    const SIZE: usize = 0x60;
    let (data, done) = memory.each(texts, SIZE);
    let head = |bytes: &[u8]| {
        let bytes = memory.bytes(bytes);
        (bytes.pointer(0), bytes.i32(word), bytes.i32(word + 4))
    };
    let likely = |(address, count, room): (u64, i32, i32)| {
        (2..=TEXT).contains(&count)
            && room >= count
            && room < count + 4096
            && address % 2 == 0
            && memory.mapped(address)
    };
    let mut result = Vec::new();
    for (data, done) in data.chunks(SIZE).zip(done) {
        let places = || (word..SIZE - word - 8).step_by(word);
        let mut found = None;
        if done {
            // The text itself, or the address of one that others share.
            let own = places().map(|at| head(&data[at..]));
            let links: Vec<_> = places()
                .map(|at| memory.bytes(&data[at..]).pointer(0))
                .filter(|at| *at % 4 == 0 && memory.writable(*at))
                .collect();
            let (shared, _) = memory.each(&links, word + 8);
            let shared = shared.chunks(word + 8).map(head);
            let heads: Vec<_> = own.chain(shared).filter(|head| likely(*head)).collect();
            let texts = strings(memory, &heads).into_iter().zip(&heads);
            found = texts
                .filter_map(|(text, (_, count, _))| Some((text?, *count)))
                .find(|(text, count)| {
                    text.encode_utf16().count() as i32 == count - 1
                        && text
                            .chars()
                            .all(|c| !c.is_control() || c == '\n' || c == '\t' || c == '\r')
                })
                .map(|(text, _)| text);
        }
        result.push(found);
    }
    result
}

/// Bytes to write, and where: the value itself comes last.
pub(super) type Writes = Vec<(u64, Vec<u8>)>;

/// What has to be written to change a value.
pub(super) fn change(game: &mut Game, slot: &Slot, at: u64, text: &str) -> Result<Writes, String> {
    let bytes = match slot.leaf {
        Leaf::Bool(mask) => {
            let on = match text.to_ascii_lowercase().as_str() {
                "true" => true,
                "false" => false,
                _ => return Err("Enter true or false.".into()),
            };
            let now = game.memory.read(at, 1).ok_or(GONE)?[0];
            vec![if on { now | mask } else { now & !mask }]
        }
        Leaf::Str => return change_text(game, at, text),
        leaf => encode(game, leaf, text)?,
    };
    Ok(vec![(at, bytes)])
}

pub(super) const GONE: &str = "This value disappeared. Scan again.";

/// The bytes of a value that is no flag and no text.
pub(super) fn encode(game: &mut Game, leaf: Leaf, text: &str) -> Result<Vec<u8>, String> {
    let text = text.trim();
    let whole = "Enter a whole number that fits this value.";
    let number = |number: Number| -> Result<Vec<u8>, String> {
        let parsed = match number {
            Number::I8 => text.parse::<i8>().map(|v| v.to_le_bytes().to_vec()).ok(),
            Number::I16 => text.parse::<i16>().map(|v| v.to_le_bytes().to_vec()).ok(),
            Number::I32 => text.parse::<i32>().map(|v| v.to_le_bytes().to_vec()).ok(),
            Number::U8 => text.parse::<u8>().map(|v| v.to_le_bytes().to_vec()).ok(),
            Number::U16 => text.parse::<u16>().map(|v| v.to_le_bytes().to_vec()).ok(),
            Number::U32 => text.parse::<u32>().map(|v| v.to_le_bytes().to_vec()).ok(),
            // The trainer shows both as signed numbers.
            Number::I64 | Number::U64 => text.parse::<i64>().map(|v| v.to_le_bytes().to_vec()).ok(),
            Number::F32 => {
                let value = text.parse::<f32>().ok().filter(|v| v.is_finite());
                return value
                    .map(|v| v.to_le_bytes().to_vec())
                    .ok_or("Enter a number.".into());
            }
            Number::F64 => {
                let value = text.parse::<f64>().ok().filter(|v| v.is_finite());
                return value
                    .map(|v| v.to_le_bytes().to_vec())
                    .ok_or("Enter a number.".into());
            }
        };
        parsed.ok_or_else(|| whole.into())
    };
    Ok(match leaf {
        Leaf::Bool(_) => vec![u8::from(text.eq_ignore_ascii_case("true"))],
        Leaf::Number(kind) => number(kind)?,
        Leaf::Enum(of, kind) => {
            let of = game.types.enumeration(of).cloned();
            let named = of.as_ref().and_then(|of| {
                of.values
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case(text))
                    .map(|(_, v)| *v)
            });
            let value = named.or_else(|| {
                // A number only if the game has a name for it.
                let value = text.parse().ok()?;
                let known = of.is_none_or(|of| of.values.iter().any(|(_, v)| *v == value));
                known.then_some(value)
            });
            let value = value.ok_or("This choice does not exist. Enter one of its names.")?;
            value.to_le_bytes()[..kind.size()].to_vec()
        }
        Leaf::Name => {
            let (id, number) = if text.is_empty() {
                (0, 0)
            } else {
                let known = game.names.number(game.memory, text);
                known.ok_or("The game does not know this name.")?
            };
            [id.to_le_bytes(), number.to_le_bytes()].concat()
        }
        Leaf::Object(class) => {
            let address = if text.is_empty() || text == "None" {
                0
            } else {
                find(game, class, text)?
            };
            address.to_le_bytes()[..game.memory.pointer_size()].to_vec()
        }
        Leaf::Str | Leaf::Text | Leaf::Class(_) | Leaf::Weak | Leaf::Soft => {
            return Err("This kind of value can only be looked at.".into());
        }
    })
}

/// An object of a class by its name.
fn find(game: &mut Game, class: u64, name: &str) -> Result<u64, String> {
    let named: Vec<Object> = game
        .objects
        .iter()
        .filter(|o| {
            !o.dying()
                && game
                    .names
                    .full(o.name.0, o.name.1)
                    .eq_ignore_ascii_case(name)
        })
        .copied()
        .collect();
    let classes: Vec<_> = named.iter().map(|o| o.class).collect();
    game.types
        .load(game.memory, game.names, game.objects, &classes);
    let mut fitting = named.iter().filter(|o| game.types.based_on(o.class, class));
    match (fitting.next(), fitting.next()) {
        (Some(object), None) => Ok(object.address),
        (Some(_), Some(_)) => Err("Several objects have this name.".into()),
        _ if named.is_empty() => Err("No object has this name.".into()),
        _ => Err("This object is of another class.".into()),
    }
}

/// Whether a text has four bytes for each letter, as in old versions on Android.
fn wide_letters(text: &[u8]) -> bool {
    let mut letters = text.as_chunks::<4>().0.iter();
    letters.all(|c| c[2..] == [0, 0])
}

/// Texts can become as long as what the game has reserved for them.
fn change_text(game: &mut Game, at: u64, text: &str) -> Result<Writes, String> {
    let memory = game.memory;
    let word = memory.pointer_size();
    let head = memory.read(at, word + 8).ok_or(GONE)?;
    let head = memory.bytes(&head);
    let (address, count, room) = (head.pointer(0), head.i32(word), head.i32(word + 4));
    if count < 0 || room < count {
        return Err(GONE.into());
    }
    let mut new: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    new.extend([0, 0]);
    let length = (new.len() / 2) as i32;
    if length > room || address == 0 {
        let most = (room - 1).max(0);
        return Err(format!(
            "The game has room for {most} characters in this text."
        ));
    }
    let old = memory
        .read(address, count.max(0) as usize * 2)
        .ok_or(GONE)?;
    if old.len() >= 8 && wide_letters(&old) {
        return Err("Texts of this version of Unreal can only be looked at.".into());
    }
    Ok(vec![
        (address, new),
        (at + word as u64, length.to_le_bytes().to_vec()),
    ])
}

/// Writes in the next frame if there is a hook, and right away otherwise. The
/// object has to be the same one in both cases.
pub(super) fn write(
    memory: &Memory,
    objects: &Objects,
    object: &Object,
    guards: &[Guard],
    writes: &Writes,
    hooked: bool,
) -> Result<(), String> {
    if writes.iter().any(|(at, _)| !memory.writable(*at)) {
        return Err("The game does not change this value itself, so it stays as it is.".into());
    }
    if hooked {
        let mut job = vec![1];
        job.extend(encode_writes(guards, writes));
        match memory.source.job(&job) {
            Outcome::Done(_) => return Ok(()),
            Outcome::Changed => return Err(GONE.into()),
            // The game is paused. Its memory can still be changed.
            Outcome::Late => (),
        }
    }
    if !objects.alive(memory, std::slice::from_ref(object))[0] {
        return Err(GONE.into());
    }
    if writes
        .iter()
        .all(|(at, bytes)| memory.source.write(*at, bytes))
    {
        Ok(())
    } else {
        Err("The game has released this memory. Scan again.".into())
    }
}

/// As hook.cpp reads it.
pub(super) fn encode_guards(guards: &[Guard]) -> Vec<u8> {
    let mut out = (guards.len() as u32).to_le_bytes().to_vec();
    for (address, value, size) in guards {
        out.extend(address.to_le_bytes());
        out.extend(value.to_le_bytes());
        out.extend(size.to_le_bytes());
    }
    out
}

pub(super) fn encode_writes(guards: &[Guard], writes: &Writes) -> Vec<u8> {
    let mut out = encode_guards(guards);
    out.extend((writes.len() as u32).to_le_bytes());
    for (address, bytes) in writes {
        out.extend(address.to_le_bytes());
        out.extend((bytes.len() as u32).to_le_bytes());
        out.extend(bytes);
    }
    out
}

#[test]
fn generated_names_are_shortened() {
    let id = "0123456789ABCDEF0123456789ABCDEF";
    assert_eq!(plain(&format!("Max Health_12_{id}")), "Max Health");
    assert_eq!(plain("Health_12_beef"), "Health_12_beef");
    assert_eq!(plain("Health"), "Health");
    assert!(from_engine("/Script/Engine") && from_engine("/Script/NiagaraCore"));
    assert!(!from_engine("/Script/EngineGame") && !from_engine("/Game/BP_Hero"));
}
