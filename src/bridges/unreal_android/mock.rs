//! A made-up game whose memory looks like that of Unreal, in the layouts of several
//! versions. So everything but the bridge itself is tested without a phone.
use super::{
    memory::{Hook, Outcome, Source},
    run::{Command, Engine},
    world::Runtime,
};
use crate::{
    scan::{Mode, Request, Step},
    state::{Access, UnityState},
};
use serde_json::Value as Json;
use std::{
    collections::HashMap,
    io,
    sync::{Arc, Mutex},
};

/// Where a version keeps things. The code under test does not know any of this.
#[derive(Clone, Copy)]
struct Version {
    wide: bool,
    /// Names in blocks and not in lists of addresses.
    pool: bool,
    /// Objects in chunks. Size of an entry, and where the object is in it.
    chunked: bool,
    stride: usize,
    object: usize,
    /// The numbers of the list are behind one address and in another order.
    turned: bool,
    /// Properties are no objects.
    fields: bool,
    parent: usize,
    children: usize,
    first: usize,
    size: usize,
    /// Name, next, dimension, offset and the special part of a property.
    property: [usize; 5],
    /// The name in the description of a property's type.
    title: u64,
    /// A flag in front of the type of a list.
    list: usize,
    values: usize,
    split: bool,
    flags: usize,
    /// Vectors have large numbers since Unreal Engine 5.
    large: bool,
}

/// 32 bits, before Unreal Engine 4.23.
const OLD: Version = Version {
    wide: false,
    pool: false,
    chunked: false,
    stride: 16,
    object: 0,
    turned: false,
    fields: false,
    parent: 0x24,
    children: 0x28,
    first: 0x28,
    size: 0x2c,
    property: [16, 0x1c, 0x20, 0x34, 0x4c],
    title: 0,
    list: 0,
    values: 0x2c,
    split: false,
    flags: 0x60,
    large: false,
};
/// Unreal Engine 4.27.
const LATE: Version = Version {
    wide: true,
    pool: true,
    chunked: true,
    stride: 24,
    object: 0,
    turned: false,
    fields: true,
    parent: 0x40,
    children: 0x48,
    first: 0x50,
    size: 0x58,
    property: [0x28, 0x20, 0x38, 0x4c, 0x78],
    title: 0,
    list: 0,
    values: 0x40,
    split: false,
    flags: 0xb0,
    large: false,
};
/// Unreal Engine 5.7.
const NEW: Version = Version {
    stride: 24,
    object: 8,
    property: [0x20, 0x18, 0x30, 0x44, 0x70],
    list: 8,
    split: true,
    large: true,
    ..LATE
};
/// Unreal Engine 5.9.
const NEXT: Version = Version {
    turned: true,
    title: 8,
    property: [0x20, 0x18, 0x2c, 0x44, 0x70],
    ..NEW
};

const LIBRARY: u64 = 0x7100_0000;
const DATA: u64 = LIBRARY + 0x120_0000;
const HEAP: u64 = 0x5000_0000;

type Regions = Arc<Mutex<Vec<(u64, Vec<u8>)>>>;

#[derive(Clone)]
enum Kind {
    Int,
    Byte,
    Float,
    Double,
    Bool(u8, u8),
    Name,
    Str,
    Text,
    Object(&'static str),
    Weak,
    Enum,
    Struct(&'static str),
    List(Box<Kind>),
    Set(Box<Kind>),
    Map(Box<Kind>, Box<Kind>),
}
use Kind::{
    Bool, Byte, Double, Enum, Float, Int, List, Map, Name, Object, Set, Str, Struct, Text, Weak,
};

struct Mock {
    version: Version,
    regions: Regions,
    names: HashMap<String, u32>,
    /// Where the next name goes.
    pool: u64,
    pool_start: u64,
    /// The first free byte.
    free: u64,
    list: Vec<u64>,
    objects: HashMap<String, u64>,
    sizes: HashMap<&'static str, u32>,
    offsets: HashMap<String, u64>,
}

impl Mock {
    fn new(version: Version) -> Self {
        let mut mock = Self {
            version,
            regions: Arc::new(Mutex::new(vec![
                (HEAP, vec![0; 4 << 20]),
                (LIBRARY, vec![0; 0x1000]),
                (DATA, vec![0; 0x1000]),
            ])),
            names: HashMap::new(),
            pool: 0,
            pool_start: 0,
            free: HEAP + 0x100,
            list: Vec::new(),
            objects: HashMap::new(),
            sizes: HashMap::new(),
            offsets: HashMap::new(),
        };
        mock.library();
        // The names begin with these two.
        mock.pool_start = mock.room(0x2_0000);
        mock.pool = mock.pool_start;
        if version.pool {
            mock.word(DATA + 0x140, mock.pool_start);
        } else {
            let chunks = mock.room(0x100);
            mock.word(DATA + 0x140, chunks);
            mock.word(chunks, mock.pool_start);
            mock.pool += 0x1_0000;
        }
        mock.name("None");
        mock.name("ByteProperty");
        mock.world();
        mock.finish();
        mock
    }

    fn put(&self, at: u64, bytes: &[u8]) {
        for (start, data) in self.regions.lock().unwrap().iter_mut() {
            if at >= *start && at - *start < data.len() as u64 {
                let from = (at - *start) as usize;
                return data[from..from + bytes.len()].copy_from_slice(bytes);
            }
        }
        panic!("nothing at {at:x}");
    }

    fn get<const N: usize>(&self, at: u64) -> [u8; N] {
        let (data, done) = self.source().gather(&[(at, N)]);
        assert!(done[0]);
        data.try_into().unwrap()
    }

    fn number(&self, at: u64, number: u32) {
        self.put(at, &number.to_le_bytes());
    }

    fn word(&self, at: u64, address: u64) {
        // Android can mark the addresses of a 64-bit game.
        let marked = if address > 0 && address < LIBRARY {
            address | 0xb4 << 56
        } else {
            address
        };
        self.put(at, &marked.to_le_bytes()[..self.width()]);
        if !self.version.wide {
            assert!(address < 1 << 32);
        }
    }

    fn width(&self) -> usize {
        if self.version.wide { 8 } else { 4 }
    }

    fn room(&mut self, size: usize) -> u64 {
        let at = self.free;
        self.free = (at + size as u64).next_multiple_of(16);
        at
    }

    fn library(&self) {
        let wide = self.version.wide;
        self.put(LIBRARY, &[0x7f, b'E', b'L', b'F', if wide { 2 } else { 1 }]);
        let parts = [
            (1u32, 5u32, 0u64, 0x110_0000u64),
            (1, 6, DATA - LIBRARY, 0x1000),
        ];
        let half = |at: u64, n: u16| self.put(LIBRARY + at, &n.to_le_bytes());
        if wide {
            self.put(LIBRARY + 32, &64u64.to_le_bytes());
            half(54, 56);
            half(56, 2);
        } else {
            self.number(LIBRARY + 28, 64);
            half(42, 32);
            half(44, 2);
        }
        for (i, (kind, flags, at, size)) in parts.into_iter().enumerate() {
            let entry = LIBRARY + 64 + i as u64 * if wide { 56 } else { 32 };
            self.number(entry, kind);
            if wide {
                self.number(entry + 4, flags);
                self.put(entry + 16, &at.to_le_bytes());
                self.put(entry + 40, &size.to_le_bytes());
            } else {
                self.number(entry + 8, at as u32);
                self.number(entry + 20, size as u32);
                self.number(entry + 24, flags);
            }
        }
    }

    fn name(&mut self, name: &str) -> u32 {
        if let Some(id) = self.names.get(name) {
            return *id;
        }
        let id = if self.version.pool {
            let id = (self.pool - self.pool_start) / 2;
            self.put(self.pool, &((name.len() as u16) << 6).to_le_bytes());
            self.put(self.pool + 2, name.as_bytes());
            self.pool = (self.pool + 2 + name.len() as u64).next_multiple_of(2);
            id as u32
        } else {
            let id = self.names.len() as u32;
            self.word(self.pool_start + u64::from(id) * 4, self.pool);
            self.number(self.pool, id << 1);
            self.put(self.pool + 8, name.as_bytes());
            self.pool = (self.pool + 9 + name.len() as u64).next_multiple_of(4);
            id
        };
        self.names.insert(name.into(), id);
        id
    }

    /// A name such as Hero_0 has a number of its own.
    fn put_name(&mut self, at: u64, name: &str) {
        let (start, number) = match name.rsplit_once('_') {
            Some((start, end)) if end.parse::<u32>().is_ok() => {
                (start, end.parse::<u32>().unwrap() + 1)
            }
            _ => (name, 0),
        };
        let id = self.name(start);
        self.number(at, id);
        self.number(at + 4, number);
    }

    fn at(&self, name: &str) -> u64 {
        *self
            .objects
            .get(name)
            .unwrap_or_else(|| panic!("no {name}"))
    }

    fn object(&mut self, class: &str, name: &str, outer: u64) -> u64 {
        let at = self.room(0x400);
        let class = if class == name { at } else { self.at(class) };
        let [flags, index, class_at, name_at, outer_at] = if self.version.wide {
            [8, 12, 16, 24, 32]
        } else {
            [4, 8, 12, 16, 24]
        };
        self.word(at, LIBRARY + 0x1000);
        self.number(at + flags, 1);
        self.number(at + index, self.list.len() as u32);
        self.word(at + class_at, class);
        self.put_name(at + name_at, name);
        self.word(at + outer_at, outer);
        self.list.push(at);
        self.objects.insert(name.into(), at);
        at
    }

    /// Size and distance of a value.
    fn size(&self, kind: &Kind) -> (u32, u32) {
        let word = self.width() as u32;
        match kind {
            Byte | Bool(..) | Enum => (1, 1),
            Int | Float => (4, 4),
            Name | Weak => (8, 4),
            Double => (8, 8),
            Object(_) => (word, word),
            Str | List(_) => (word + 8, word),
            Text => (word + 16, word),
            Set(_) | Map(..) => (if word == 8 { 80 } else { 60 }, word),
            Struct(of) => (
                self.sizes[of],
                if self.sizes[of].is_multiple_of(8) {
                    8
                } else {
                    1
                },
            ),
        }
    }

    fn property(&mut self, kind: &Kind, name: &str, offset: u32, flags: u64, outer: u64) -> u64 {
        let title = match kind {
            Int => "IntProperty",
            Byte => "ByteProperty",
            Float => "FloatProperty",
            Double => "DoubleProperty",
            Bool(..) => "BoolProperty",
            Name => "NameProperty",
            Str => "StrProperty",
            Text => "TextProperty",
            Object(_) => "ObjectProperty",
            Weak => "WeakObjectProperty",
            Enum if self.version.fields => "EnumProperty",
            Enum => "ByteProperty",
            Struct(_) => "StructProperty",
            List(_) => "ArrayProperty",
            Set(_) => "SetProperty",
            Map(..) => "MapProperty",
        };
        let [name_at, _, dim, offset_at, special] = self.version.property;
        let at = if self.version.fields {
            let at = self.room(0x180);
            let key = format!("type {title}");
            if !self.objects.contains_key(&key) {
                let class = self.room(0x20);
                self.put_name(class + self.version.title, title);
                self.objects.insert(key.clone(), class);
            }
            self.word(at, LIBRARY + 0x1000);
            self.word(at + 8, self.at(&key));
            self.put_name(at + name_at as u64, name);
            at
        } else {
            if !self.objects.contains_key(title) {
                self.object("Class", title, self.at("/Script/CoreUObject"));
            }
            let known = self.objects.get(name).copied();
            let at = self.object(title, name, outer);
            // Only types are looked up by name here.
            known.map(|known| self.objects.insert(name.into(), known));
            at
        };
        let size = self.size(kind).0;
        self.number(at + dim as u64, 1);
        self.number(at + dim as u64 + 4, size);
        self.put(
            at + (dim as u64 + 8).next_multiple_of(8),
            &flags.to_le_bytes(),
        );
        self.number(at + offset_at as u64, offset);
        let (special, word) = (at + special as u64, self.width() as u64);
        match kind {
            Bool(byte, mask) => self.put(special, &[1, *byte, *mask, *mask]),
            Object(of) | Struct(of) => self.word(special, self.at(of)),
            Weak => self.word(special, self.at("Object")),
            Enum if self.version.fields => {
                let inner = self.property(&Byte, "UnderlyingType", 0, 0, at);
                self.word(special, inner);
                self.word(special + word, self.at("ENetRole"));
            }
            Enum => self.word(special, self.at("ENetRole")),
            List(of) | Set(of) => {
                let inner = self.property(of, name, 0, 0, at);
                let list = if matches!(kind, List(_)) {
                    self.version.list
                } else {
                    0
                };
                self.word(special + list as u64, inner);
            }
            Map(key, value) => {
                let key = self.property(key, "Key", 0, 0, at);
                let value = self.property(value, "Value", 0, 0, at);
                self.word(special, key);
                self.word(special + word, value);
            }
            _ => (),
        }
        at
    }

    fn chain(&self, first: u64, next: usize, parts: &[u64]) {
        let mut at = first;
        for part in parts {
            self.word(at, *part);
            at = part + next as u64;
        }
    }

    /// A class or struct with its functions: name, flags and what they take.
    fn class(
        &mut self,
        meta: &str,
        name: &'static str,
        parent: &'static str,
        package: &str,
        properties: &[(&str, Kind)],
        functions: &[(&'static str, u32)],
    ) {
        let outer = self.at(package);
        let known = self.objects.get(name).copied();
        let at = known.unwrap_or_else(|| self.object(meta, name, outer));
        let mut size = match self.sizes.get(parent) {
            Some(size) => *size,
            None if meta == "Class" => {
                if self.version.wide {
                    0x40
                } else {
                    0x30
                }
            }
            None => 0,
        };
        if !parent.is_empty() {
            self.word(at + self.version.parent as u64, self.at(parent));
        }
        let mut parts = Vec::new();
        for (field, kind) in properties {
            let (length, align) = self.size(kind);
            let offset = size.next_multiple_of(align);
            // Several flags are in the same byte.
            let offset = match kind {
                Bool(byte @ 1.., _) => offset - 1 - u32::from(*byte),
                _ => offset,
            };
            size = size.max(offset + length);
            self.offsets
                .insert(format!("{name}.{field}"), offset.into());
            parts.push(self.property(kind, field, offset, 5, at));
        }
        self.sizes.insert(name, size);
        self.number(at + self.version.size as u64, size);
        self.number(
            at + self.version.size as u64 + 4,
            if size.is_multiple_of(8) { 8 } else { 4 },
        );
        let mut list = Vec::new();
        for (function, flags) in functions {
            let function = self.object("Function", function, at);
            self.number(function + self.version.flags as u64, *flags);
            let input = self.property(&Float, "Amount", 0, 0x80, function);
            let output = self.property(&Bool(0, 0xff), "ReturnValue", 4, 0x580, function);
            self.put(
                function + self.version.flags as u64 + 6,
                &8u16.to_le_bytes(),
            );
            let next = self.version.property[1];
            self.chain(function + self.version.first as u64, next, &[input, output]);
            list.push(function);
        }
        let word = self.width() as u64;
        let next_child = if self.version.wide {
            5 * word
        } else {
            7 * word
        } as usize;
        if self.version.fields {
            self.chain(
                at + self.version.first as u64,
                self.version.property[1],
                &parts,
            );
            self.chain(at + self.version.children as u64, next_child, &list);
        } else {
            parts.extend(list);
            self.chain(at + self.version.children as u64, next_child, &parts);
        }
    }

    /// Where a value of an object is.
    fn value(&self, object: &str, field: &str) -> u64 {
        self.at(object) + self.offsets[field]
    }

    fn list(&mut self, at: u64, bytes: &[u8], count: u32) -> u64 {
        let start = self.room(bytes.len().max(1));
        self.put(start, bytes);
        self.word(at, start);
        self.number(at + self.width() as u64, count);
        self.number(at + self.width() as u64 + 4, count);
        start
    }

    fn text(&mut self, at: u64, text: &str) {
        let bytes: Vec<u8> = text
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        self.list(at, &bytes, bytes.len() as u32 / 2);
    }

    fn links(&mut self, at: u64, objects: &[&str]) {
        let width = self.width();
        let bytes: Vec<u8> = objects
            .iter()
            .flat_map(|o| self.at(o).to_le_bytes()[..width].to_vec())
            .collect();
        self.list(at, &bytes, objects.len() as u32);
    }

    /// Everything that the engine and the game consist of.
    fn world(&mut self) {
        let (core, engine, game) = ("/Script/CoreUObject", "/Script/Engine", "/Script/Adventure");
        self.object("Class", "Class", 0);
        for class in ["Package", "ScriptStruct", "Enum", "Function"] {
            self.object("Class", class, 0);
        }
        for package in [core, engine, game, "/Game/Maps/Town", "/Game/Maps/Cave"] {
            self.object("Package", package, 0);
        }
        let core_at = self.at(core);
        // The first part of an entry is a name.
        let roles = self.object("Enum", "ENetRole", core_at);
        let choices = ["ROLE_None", "ROLE_Walking", "ROLE_Flying"];
        let (mut names, mut both) = (Vec::new(), Vec::new());
        for (i, choice) in choices.iter().enumerate() {
            let id = u64::from(self.name(&format!("ENetRole::{choice}")));
            names.extend(id.to_le_bytes());
            both.extend([id, 2 * i as u64].map(u64::to_le_bytes).concat());
        }
        let (values, word) = (roles + self.version.values as u64, self.width() as u64);
        if self.version.split {
            let names = self.list(values, &names, 0);
            let numbers: Vec<u8> = (0..3u64).flat_map(|i| (2 * i).to_le_bytes()).collect();
            let numbers = self.list(values + word, &numbers, 0);
            // These lists belong to the enum, which the lowest bit tells.
            self.word(values, names | 1);
            self.word(values + word, numbers | 1);
            self.number(values + 2 * word, 3);
        } else {
            self.list(values, &both, 3);
        }

        let real = if self.version.large { Double } else { Float };
        let part = |names: &[&'static str], kind: Kind| -> Vec<(&'static str, Kind)> {
            names.iter().map(|name| (*name, kind.clone())).collect()
        };
        let own = "ScriptStruct";
        self.class(
            own,
            "Guid",
            "",
            core,
            &part(&["A", "B", "C", "D"], Int),
            &[],
        );
        self.class(
            own,
            "Color",
            "",
            core,
            &part(&["B", "G", "R", "A"], Byte),
            &[],
        );
        self.class(
            own,
            "Vector",
            "",
            core,
            &part(&["X", "Y", "Z"], real.clone()),
            &[],
        );
        self.class(
            own,
            "Quat",
            "",
            core,
            &part(&["X", "Y", "Z", "W"], real),
            &[],
        );
        let turn = [
            ("Rotation", Struct("Quat")),
            ("Translation", Struct("Vector")),
            ("Scale3D", Struct("Vector")),
        ];
        self.class(own, "Transform", "", core, &turn, &[]);

        self.class("Class", "Object", "", core, &[], &[]);
        for (name, parent) in [
            ("World", "Object"),
            ("GameViewportClient", "Object"),
            ("PlayerController", ""),
            ("Actor", "Object"),
            ("GameInstance", "Object"),
            ("Texture", "Object"),
        ] {
            let _ = parent;
            let at = self.at(engine);
            self.object("Class", name, at);
        }
        let place = [("Location", Struct("Vector")), ("Tags", List(Name.into()))];
        let functions = [
            ("K2_GetActorLocation", 0x5402_0400),
            ("K2_DestroyActor", 0x0402_0402),
            ("ReceiveTick", 0x0802_0800),
        ];
        self.class("Class", "Actor", "Object", engine, &place, &functions);
        self.class("Class", "ActorComponent", "Object", engine, &[], &[]);
        self.class(
            "Class",
            "Pawn",
            "Actor",
            engine,
            &[("Controller", Object("Actor"))],
            &[],
        );
        self.class("Class", "Character", "Pawn", engine, &[], &[]);
        self.class(
            "Class",
            "WorldSettings",
            "Actor",
            engine,
            &[("TimeDilation", Float)],
            &[],
        );
        self.class("Class", "Level", "Object", engine, &[], &[]);
        let players = [("PlayerController", Object("PlayerController"))];
        self.class("Class", "LocalPlayer", "Object", engine, &players, &[]);
        let players = [("LocalPlayers", List(Object("LocalPlayer").into()))];
        self.class("Class", "GameInstance", "Object", engine, &players, &[]);
        self.class(
            "Class",
            "PlayerController",
            "Actor",
            engine,
            &[("Pawn", Object("Pawn"))],
            &[],
        );
        let parts = [
            ("PersistentLevel", Object("Level")),
            ("OwningGameInstance", Object("GameInstance")),
            ("Levels", List(Object("Level").into())),
        ];
        self.class("Class", "World", "Object", engine, &parts, &[]);
        let view = [
            ("World", Object("World")),
            ("GameInstance", Object("GameInstance")),
        ];
        self.class("Class", "GameViewportClient", "Object", engine, &view, &[]);
        let view = [("GameViewport", Object("GameViewportClient"))];
        self.class("Class", "GameEngine", "Object", engine, &view, &[]);

        self.class(
            own,
            "Price",
            "",
            game,
            &[("Coins", Int), ("Gems", Int)],
            &[],
        );
        let hero = [
            ("Health", Float),
            ("Gold", Int),
            ("Alive", Bool(0, 0x01)),
            ("Hidden", Bool(1, 0x02)),
            ("Luck", Double),
            ("Title", Str),
            ("Note", Text),
            ("Nick", Name),
            ("Mode", Enum),
            ("Bag", List(Int.into())),
            ("Shop", Map(Name.into(), Struct("Price").into())),
            ("Rooms", Set(Int.into())),
            ("Friend", Object("Character")),
            ("Rival", Weak),
            ("Spawn", Struct("Vector")),
        ];
        self.class(
            "Class",
            "Hero",
            "Character",
            game,
            &hero,
            &[("Heal", 0x0402_0400)],
        );
        self.class(
            "Class",
            "Stamina",
            "ActorComponent",
            game,
            &[("Points", Int)],
            &[],
        );

        let town = self.at("/Game/Maps/Town");
        let world = self.object("World", "Town", town);
        let cave = self.at("/Game/Maps/Cave");
        self.object("Level", "PersistentLevel", world);
        self.object("Level", "CaveLevel", cave);
        self.object("GameEngine", "GameEngine_0", 0);
        self.object("GameViewportClient", "GameViewportClient_0", 0);
        self.object("GameInstance", "GameInstance_0", 0);
        self.object("LocalPlayer", "LocalPlayer_0", 0);
        let level = self.at("PersistentLevel");
        self.object("WorldSettings", "Settings_0", level);
        self.object("PlayerController", "PlayerController_0", level);
        self.object("Hero", "Hero_0", level);
        let hero = self.at("Hero_0");
        self.object("Stamina", "Stamina_0", hero);
        let below = self.at("CaveLevel");
        self.object("Hero", "Hero_1", below);
        for (object, field, to) in [
            (
                "GameEngine_0",
                "GameEngine.GameViewport",
                "GameViewportClient_0",
            ),
            ("GameViewportClient_0", "GameViewportClient.World", "Town"),
            (
                "GameViewportClient_0",
                "GameViewportClient.GameInstance",
                "GameInstance_0",
            ),
            ("Town", "World.PersistentLevel", "PersistentLevel"),
            ("Town", "World.OwningGameInstance", "GameInstance_0"),
            (
                "LocalPlayer_0",
                "LocalPlayer.PlayerController",
                "PlayerController_0",
            ),
            ("PlayerController_0", "PlayerController.Pawn", "Hero_0"),
            ("Hero_0", "Pawn.Controller", "PlayerController_0"),
            ("Hero_0", "Hero.Friend", "Hero_1"),
        ] {
            self.word(self.value(object, field), self.at(to));
        }
        self.links(
            self.value("Town", "World.Levels"),
            &["PersistentLevel", "CaveLevel"],
        );
        self.links(
            self.value("GameInstance_0", "GameInstance.LocalPlayers"),
            &["LocalPlayer_0"],
        );
        self.put(
            self.value("Settings_0", "WorldSettings.TimeDilation"),
            &1f32.to_le_bytes(),
        );
        self.put(
            self.value("Stamina_0", "Stamina.Points"),
            &7i32.to_le_bytes(),
        );
        for hero in ["Hero_0", "Hero_1"] {
            self.hero(hero);
        }
    }

    fn hero(&mut self, hero: &str) {
        let at = |mock: &Self, field: &str| mock.value(hero, &format!("Hero.{field}"));
        self.put(at(self, "Health"), &86.5f32.to_le_bytes());
        self.put(at(self, "Gold"), &4_250i32.to_le_bytes());
        // One byte with three flags. The first one has no name.
        self.put(at(self, "Alive"), &[0b101]);
        self.put(at(self, "Luck"), &0.25f64.to_le_bytes());
        self.text(at(self, "Title"), "Knight");
        self.put_name(at(self, "Nick"), "Reid");
        self.put(at(self, "Mode"), &[2]);
        let bag: Vec<u8> = [3i32, 1, 9].iter().flat_map(|n| n.to_le_bytes()).collect();
        self.list(at(self, "Bag"), &bag, 3);
        let word = self.width() as u64;
        // Text for the player is behind an address.
        let note = self.room(0x80);
        self.text(note + 3 * word, "A long way");
        self.word(at(self, "Note"), note);
        // Name, two numbers, and two of the hash table. The second place is free.
        let shop = self.room(3 * 24);
        for (i, (name, coins, gems)) in [("Potion", 30, 0), ("", 0, 0), ("Sword", 900, 2)]
            .into_iter()
            .enumerate()
        {
            let entry = shop + 24 * i as u64;
            if !name.is_empty() {
                self.put_name(entry, name);
            }
            self.number(entry + 8, coins);
            self.number(entry + 12, gems);
        }
        let table = at(self, "Shop");
        self.word(table, shop);
        self.number(table + word, 3);
        self.number(table + word + 4, 3);
        self.number(table + word + 8, 0b101);
        // The used places of the set are written elsewhere, as for large ones.
        let rooms = self.room(2 * 12);
        self.number(rooms, 11);
        self.number(rooms + 12, 12);
        let table = at(self, "Rooms");
        self.word(table, rooms);
        self.number(table + word, 2);
        self.number(table + word + 4, 2);
        let bits = self.room(16);
        self.number(bits, 0b10);
        self.word(table + word + 24, bits);
        let rival = at(self, "Rival");
        let index = self
            .list
            .iter()
            .position(|o| *o == self.at("Hero_1"))
            .unwrap();
        self.number(rival, index as u32);
        self.number(rival + 4, 77);
    }

    /// Writes the list of all objects, which real games have thousands of.
    fn finish(&mut self) {
        while self.list.len() < 400 {
            self.object("Texture", &format!("Texture_{}", self.list.len()), 0);
        }
        self.write_list();
    }

    fn write_list(&mut self) {
        let Version {
            stride,
            object,
            chunked,
            turned,
            ..
        } = self.version;
        let entries = self.room(self.list.len() * stride);
        for (i, at) in self.list.iter().enumerate() {
            self.word(entries + (i * stride + object) as u64, *at);
        }
        let (at, word, count) = (DATA + 0x400, self.width() as u64, self.list.len() as u32);
        if chunked {
            let chunks = self.room(64);
            self.word(chunks, entries);
            self.word(at, chunks);
            let (start, numbers) = if turned {
                (at + word, [count, 3 * 65536, 1, 3])
            } else {
                (at + 2 * word, [33 * 65536 + 2048, count, 33, 1])
            };
            for (i, n) in numbers.into_iter().enumerate() {
                self.number(start + 4 * i as u64, n);
            }
        } else {
            self.word(at, entries);
            self.number(at + word, 100_000);
            self.number(at + word + 4, count);
        }
    }

    /// Frees the memory of an object, and its place for another one.
    fn destroy(&mut self, name: &str) {
        let at = self.at(name);
        self.put(at, &[0xdd; 0x400]);
        let index = self.list.iter().position(|o| *o == at).unwrap();
        self.list[index] = 0;
        self.write_list();
    }

    fn source(&self) -> Game {
        Game {
            regions: self.regions.clone(),
            hooked: false,
        }
    }

    fn engine(&self) -> Engine {
        Engine::new(Runtime::new(Box::new(self.source())).unwrap())
    }
}

/// The game as the bridge would show it.
struct Game {
    regions: Regions,
    hooked: bool,
}

impl Source for Game {
    fn maps(&self) -> io::Result<String> {
        let mut text = String::new();
        for (start, data) in self.regions.lock().unwrap().iter() {
            let (access, path) = match *start {
                HEAP => ("rw-p", "[anon:libc_malloc]"),
                LIBRARY => ("r-xp", "/data/app/x/lib/libUnreal.so"),
                _ => ("rw-p", "/data/app/x/lib/libUnreal.so"),
            };
            let end = start + data.len() as u64;
            text += &format!("{start:x}-{end:x} {access} 00000000 00:00 0 {path}\n");
        }
        Ok(text)
    }

    fn gather(&self, parts: &[(u64, usize)]) -> (Vec<u8>, Vec<bool>) {
        let regions = self.regions.lock().unwrap();
        let (mut all, mut done) = (Vec::new(), Vec::new());
        for (at, size) in parts {
            let part = regions.iter().find_map(|(start, data)| {
                let from = usize::try_from(at.checked_sub(*start)?).ok()?;
                data.get(from..from + size)
            });
            done.push(part.is_some());
            match part {
                Some(part) => all.extend(part),
                None => all.resize(all.len() + size, 0),
            }
        }
        (all, done)
    }

    fn write(&self, address: u64, bytes: &[u8]) -> bool {
        for (start, data) in self.regions.lock().unwrap().iter_mut() {
            if address >= *start && address + bytes.len() as u64 <= *start + data.len() as u64 {
                let from = (address - *start) as usize;
                data[from..from + bytes.len()].copy_from_slice(bytes);
                return true;
            }
        }
        false
    }

    fn alive(&self) -> bool {
        true
    }

    fn inside(&self) -> bool {
        self.hooked
    }

    fn hook(&self, _engine: u64, _slot: Option<u32>) -> bool {
        self.hooked
    }

    fn hooked(&self) -> Hook {
        if self.hooked { Hook::Ready } else { Hook::Off }
    }

    /// Checks and writes, as hook.cpp does between two frames.
    fn job(&self, job: &[u8]) -> Outcome {
        fn take<const N: usize>(job: &mut &[u8]) -> [u8; N] {
            let (now, later) = job.split_at(N);
            *job = later;
            now.try_into().unwrap()
        }
        let mut job = job;
        assert_eq!(take::<1>(&mut job), [1]);
        for _ in 0..u32::from_le_bytes(take(&mut job)) {
            let (at, value) = (u64::from_le_bytes(take(&mut job)), take::<8>(&mut job));
            let size = u32::from_le_bytes(take(&mut job)) as usize;
            let (now, done) = self.gather(&[(at, size)]);
            if !done[0] || now != value[..size] {
                return Outcome::Changed;
            }
        }
        for _ in 0..u32::from_le_bytes(take(&mut job)) {
            let at = u64::from_le_bytes(take(&mut job));
            let size = u32::from_le_bytes(take(&mut job)) as usize;
            let (now, later) = job.split_at(size);
            job = later;
            assert!(self.write(at, now));
        }
        assert!(job.is_empty());
        Outcome::Done(Vec::new())
    }
}

fn send(engine: &mut Engine, action: &str, id: &str, value: &str) -> Result<(), String> {
    let command = serde_json::json!({"cmd": "edit", "action": action, "id": id, "value": value});
    engine.apply(serde_json::from_value::<Command>(command).unwrap())
}

fn look(engine: &mut Engine) -> UnityState {
    let message: serde_json::Value = serde_json::from_str(&engine.snapshot().0).unwrap();
    serde_json::from_value(message["unreal"].clone()).unwrap()
}

/// Opens an actor in the "World" tab.
fn open(engine: &mut Engine, name: &str) -> UnityState {
    send(engine, "view", "world", "").unwrap();
    let world = look(engine).world.unwrap();
    let part = world.parts.iter().find(|part| part.name == name).unwrap();
    send(engine, "open", &part.number.to_string(), "").unwrap();
    look(engine)
}

fn row<'a>(state: &'a UnityState, name: &str) -> &'a crate::state::UnityRow {
    let found = state
        .rows
        .iter()
        .find(|row| row.group == "world" && row.name == name);
    found.unwrap_or_else(|| {
        let names: Vec<_> = state.rows.iter().map(|row| &row.name).collect();
        panic!("no {name} in {names:?}")
    })
}

fn set(engine: &mut Engine, name: &str, value: &str) -> Result<String, String> {
    let id = row(&look(engine), name).id.clone();
    send(engine, "world", &id, value)?;
    Ok(row(&look(engine), name).value.clone())
}

const VERSIONS: [(&str, Version); 4] = [("4.22", OLD), ("4.27", LATE), ("5.7", NEW), ("5.9", NEXT)];

#[test]
fn worlds_are_read_in_every_layout() {
    for (version, layout) in VERSIONS {
        let mock = Mock::new(layout);
        let mut engine = mock.engine();
        let state = open(&mut engine, "Hero_0");
        let world = state.world.as_ref().unwrap();
        assert_eq!(
            (&*world.name, world.actors, world.matching),
            ("Town", 4, 4),
            "{version}"
        );
        assert_eq!(world.levels, ["Town", "Cave"], "{version}");
        assert_eq!(world.objects, 400);
        assert_eq!(world.access, Access::Memory);
        let hero = world.open.as_ref().unwrap();
        assert_eq!(hero.bases, ["Hero", "Character", "Pawn", "Actor", "Object"]);
        assert_eq!(hero.outer.as_ref().unwrap().name, "PersistentLevel");
        assert_eq!(hero.components.len(), 1);
        assert_eq!(hero.components[0].class, "Stamina");
        let names: Vec<_> = hero
            .functions
            .iter()
            .map(|f| (&*f.class, &*f.name))
            .collect();
        assert!(names.contains(&("Hero", "Heal")), "{version}: {names:?}");
        assert!(names.contains(&("Actor", "K2_DestroyActor")));
        let heal = hero.functions.iter().find(|f| f.name == "Heal").unwrap();
        assert_eq!(heal.inputs, [("Amount".to_owned(), "Float".to_owned())]);
        assert_eq!(
            heal.outputs,
            [("ReturnValue".to_owned(), "Bool".to_owned())]
        );
        let real = if layout.large { "Double" } else { "Float" };
        for (name, kind, value) in [
            ("Health", "Float", "86.5"),
            ("Gold", "Int", "4250"),
            ("Alive", "Bool", "true"),
            ("Hidden", "Bool", "false"),
            ("Luck", "Double", "0.25"),
            ("Title", "String", "Knight"),
            ("Note", "Text", "A long way"),
            ("Nick", "Name", "Reid"),
            ("Mode", "Enum", "ROLE_Walking"),
            ("Bag[2]", "Int", "9"),
            ("Shop[\"Potion\"].Coins", "Int", "30"),
            ("Shop[\"Sword\"].Gems", "Int", "2"),
            ("Rooms{0}", "Int", "12"),
            ("Friend", "Object", "Hero_1"),
            ("Rival", "Reference", "Hero_1"),
            ("Controller", "Object", "PlayerController_0"),
            ("Location.Z", real, "0"),
        ] {
            let row = row(&state, name);
            assert_eq!(
                (&*row.kind, &*row.value),
                (kind, value),
                "{version}: {name}"
            );
        }
        assert!(
            !state
                .rows
                .iter()
                .any(|row| row.name.contains("None") || row.name == "Rooms{1}")
        );

        send(&mut engine, "actors", "cave", "").unwrap();
        let world = look(&mut engine).world.unwrap();
        assert_eq!(
            (world.actors, world.matching, &*world.parts[0].name),
            (4, 1, "Hero_1")
        );
        // From one object to the next.
        let friend = row(&state, "Friend").id.clone();
        send(&mut engine, "follow", &friend, "").unwrap();
        assert_eq!(
            look(&mut engine).world.unwrap().open.unwrap().part.name,
            "Hero_1"
        );
        let gold = row(&look(&mut engine), "Gold").id.clone();
        assert!(send(&mut engine, "follow", &gold, "").is_err());
        send(&mut engine, "open", "", "").unwrap();
        assert!(look(&mut engine).world.unwrap().open.is_none());
        assert!(send(&mut engine, "open", "999", "").is_err());
    }
}

#[test]
fn edits_fit_their_types() {
    for (version, layout) in VERSIONS {
        let mock = Mock::new(layout);
        for hooked in [false, true] {
            let source = Game {
                hooked,
                ..mock.source()
            };
            let mut engine = Engine::new(Runtime::new(Box::new(source)).unwrap());
            engine.calls.update(&engine.game);
            open(&mut engine, "Hero_0");
            let gold = if hooked { "77" } else { "50" };
            for (name, value, shown) in [
                ("Health", "12.5", "12.5"),
                ("Gold", gold, gold),
                ("Luck", "2", "2"),
                ("Hidden", "true", "true"),
                ("Alive", "false", "false"),
                ("Title", "King", "King"),
                ("Title", "", ""),
                ("Nick", "potion", "Potion"),
                ("Mode", "role_flying", "ROLE_Flying"),
                ("Mode", "2", "ROLE_Walking"),
                ("Bag[1]", "-5", "-5"),
                ("Shop[\"Sword\"].Coins", "1", "1"),
                ("Friend", "None", "None"),
                ("Friend", "Hero_0", "Hero_0"),
                ("Location.X", "3.5", "3.5"),
            ] {
                assert_eq!(
                    set(&mut engine, name, value).unwrap(),
                    shown,
                    "{version}: {name}"
                );
            }
            // The flag without a name in the same byte is still there.
            assert_eq!(mock.get::<1>(mock.value("Hero_0", "Hero.Alive")), [0b110]);
            assert_eq!(
                mock.get::<4>(mock.value("Hero_0", "Hero.Gold"))[0].to_string(),
                gold
            );
            for (name, value) in [
                ("Gold", "1.5"),
                ("Gold", "5000000000"),
                ("Health", "NaN"),
                ("Alive", "maybe"),
                ("Title", "Longer than before"),
                ("Note", "New"),
                ("Nick", "Unheard Of"),
                ("Mode", "ROLE_Swimming"),
                ("Mode", "3"),
                ("Friend", "Town"),
                ("Friend", "Nobody"),
                ("Rival", "Hero_0"),
            ] {
                assert!(set(&mut engine, name, value).is_err(), "{version}: {name}");
            }
            // As before for the next round.
            set(&mut engine, "Alive", "true").unwrap();
            set(&mut engine, "Hidden", "false").unwrap();
        }
    }
}

/// An address can belong to another object a moment later.
#[test]
fn destroyed_objects_are_not_touched() {
    for (version, layout) in VERSIONS {
        let mut mock = Mock::new(layout);
        let mut engine = mock.engine();
        let state = open(&mut engine, "Hero_0");
        let (gold, coins) = (
            row(&state, "Gold").id.clone(),
            row(&state, "Shop[\"Sword\"].Coins").id.clone(),
        );
        // The entry of the table is another one now.
        let shop = u64::from_le_bytes({
            let mut head = [0; 8];
            let width = mock.width();
            head[..width]
                .copy_from_slice(&mock.get::<8>(mock.value("Hero_0", "Hero.Shop"))[..width]);
            head
        }) & u64::MAX >> 8;
        mock.put_name(shop + 48, "Shield");
        assert!(
            send(&mut engine, "world", &coins, "5").is_err(),
            "{version}"
        );
        assert!(!look(&mut engine).rows.iter().any(|row| row.id == coins));
        mock.destroy("Hero_0");
        assert!(send(&mut engine, "world", &gold, "5").is_err());
        assert_eq!(
            mock.get::<4>(mock.value("Hero_0", "Hero.Gold")),
            [0xdd; 4],
            "{version}"
        );
        let state = look(&mut engine);
        assert!(state.rows.is_empty() && state.world.unwrap().open.is_none());
        engine.game.refresh(false);
        assert_eq!(look(&mut engine).world.unwrap().actors, 3);
        assert!(open(&mut engine, "Hero_1").world.unwrap().open.is_some());
    }
}

#[test]
fn locks_and_pins_find_their_values_again() {
    let mut mock = Mock::new(LATE);
    let mut engine = mock.engine();
    let state = open(&mut engine, "Hero_0");
    let gold = row(&state, "Gold").id.clone();
    let lock = |engine: &mut Engine, action: &str, id: &str, value: &str| {
        let command = serde_json::json!({
            "op": "lock", "action": action, "id": id, "kind": "Int", "value": value,
        });
        engine
            .apply(serde_json::from_value::<Command>(command).unwrap())
            .unwrap();
    };
    let count =
        |mock: &Mock, hero: &str| i32::from_le_bytes(mock.get(mock.value(hero, "Hero.Gold")));
    lock(&mut engine, "world", &gold, "900");
    engine.hold();
    assert_eq!(count(&mock, "Hero_0"), 900);
    // A path is found again in a new object.
    send(&mut engine, "track", "Hero.Shop[\"Potion\"].Coins", "").unwrap();
    lock(&mut engine, "path", "Hero.Gold", "800");
    engine
        .apply(
            serde_json::from_value(
                serde_json::json!({"op": "unlock", "action": "world", "id": gold}),
            )
            .unwrap(),
        )
        .unwrap();
    assert!(!engine.bind());
    engine.hold();
    assert_eq!(
        (count(&mock, "Hero_0"), count(&mock, "Hero_1")),
        (800, 4_250)
    );
    let price = |engine: &mut Engine| {
        let rows = look(engine).rows;
        let found = rows
            .into_iter()
            .find(|row| row.id == "Hero.Shop[\"Potion\"].Coins");
        found.map(|row| (row.group, row.value))
    };
    assert_eq!(price(&mut engine), Some(("path".into(), "30".into())));
    mock.destroy("Hero_0");
    engine.hold();
    engine.game.refresh(false);
    assert!(!engine.bind());
    engine.hold();
    assert_eq!(count(&mock, "Hero_1"), 800);
    assert!(price(&mut engine).is_some());
    mock.destroy("Hero_1");
    engine.game.refresh(false);
    assert!(engine.bind());
    assert_eq!(price(&mut engine), None);
}

/// Scans to the end and returns the rows of the results, as object.name.
fn scan(engine: &mut Engine, step: &str, mode: &str, value: &str, more: Json) -> Vec<String> {
    let mut request = serde_json::json!({"step": step, "mode": mode, "value": value});
    let all = request.as_object_mut().unwrap();
    all.extend(more.as_object().cloned().unwrap_or_default());
    engine
        .search(serde_json::from_value(request).unwrap())
        .unwrap();
    while engine.searching() {
        engine.work();
    }
    let rows = look(engine).rows.into_iter();
    rows.filter(|row| row.group == "match" && !row.gone)
        .map(|row| format!("{}.{}", row.owner, row.name))
        .collect()
}

#[test]
fn values_are_searched_and_narrowed() {
    let none = || Json::Null;
    for (version, layout) in VERSIONS {
        let mock = Mock::new(layout);
        let mut engine = mock.engine();
        send(&mut engine, "view", "match", "").unwrap();
        let gold = |hero: &str, value: i32| {
            mock.put(mock.value(hero, "Hero.Gold"), &value.to_le_bytes());
        };
        let report = |engine: &mut Engine| look(engine).scan.unwrap();
        let first = Request::default();
        let next = Request {
            step: Step::Next,
            value: "1".into(),
            ..Default::default()
        };
        assert!(engine.search(next.clone()).is_err() && engine.search(first).is_err());
        assert_eq!(report(&mut engine).generation, 0);

        // 100, 85, 70 and a new scan. The hero of the player comes first.
        gold("Hero_0", 100);
        gold("Hero_1", 100);
        let found = scan(&mut engine, "first", "exact", "100", none());
        assert_eq!(found, ["Hero_0.Gold", "Hero_1.Gold"], "{version}");
        let run = report(&mut engine).run;
        gold("Hero_0", 85);
        let found = scan(&mut engine, "next", "exact", "85", none());
        assert_eq!(found, ["Hero_0.Gold"]);
        // Values which were dropped do not come back.
        gold("Hero_0", 70);
        gold("Hero_1", 70);
        assert_eq!(look(&mut engine).rows[0].previous.as_deref(), Some("85"));
        let found = scan(&mut engine, "next", "exact", "70", none());
        assert_eq!(found, ["Hero_0.Gold"]);
        let state = report(&mut engine);
        assert_eq!((state.generation, state.objects, state.lost), (3, 1, 0));
        assert!(state.run == run && state.time > 1_700_000_000);
        assert!(scan(&mut engine, "new", "exact", "", none()).is_empty());
        assert_eq!(report(&mut engine).generation, 0);
        assert!(engine.search(next).is_err());

        // Every other mode, one after the other.
        let all = scan(&mut engine, "first", "unknown", "", none());
        for name in [
            "Hero_0.Health",
            "Hero_1.Shop[\"Sword\"].Coins",
            "Hero_0.Spawn.X",
            "Stamina_0.Points",
        ] {
            assert!(all.iter().any(|found| found == name), "{version}: {name}");
        }
        assert!(!all.iter().any(|found| found.contains("Location")));
        let gold_of = |found: &[String]| found.iter().any(|f| f == "Hero_0.Gold");
        for (value, mode, by, kept) in [
            (90, "changed", "", true),
            (90, "unchanged", "", true),
            (95, "increased", "", true),
            (90, "decreased", "", true),
            (105, "increased_by", "15", true),
            (100, "decreased_by", "5", true),
            (100, "greater", "99", true),
            (100, "less", "101", true),
            (100, "unknown", "", true),
            (100, "changed", "", false),
        ] {
            gold("Hero_0", value);
            let found = scan(&mut engine, "next", mode, by, none());
            assert_eq!(gold_of(&found), kept, "{version} {mode} {found:?}");
        }
        assert_eq!(report(&mut engine).generation, 11);
    }
}

#[test]
fn scans_take_names_types_and_objects() {
    use serde_json::json;
    let mock = Mock::new(NEW);
    let mut engine = mock.engine();
    send(&mut engine, "view", "match", "").unwrap();
    let scan = |engine: &mut Engine, step: &str, mode: &str, value: &str, more: Json| {
        scan(engine, step, mode, value, more)
    };
    let first = |engine: &mut Engine, value: &str, kind: &str| {
        scan(engine, "first", "exact", value, json!({"kind": kind}))
    };
    let heroes = |name: &str| ["Hero_0", "Hero_1"].map(|hero| format!("{hero}.{name}"));
    // Every type
    assert_eq!(first(&mut engine, "role_walking", ""), heroes("Mode"));
    assert_eq!(first(&mut engine, "2", "Enum"), heroes("Mode"));
    assert_eq!(first(&mut engine, "knight", ""), heroes("Title"));
    assert_eq!(first(&mut engine, "Reid", "Name"), heroes("Nick"));
    assert_eq!(first(&mut engine, "A long way", "Text"), heroes("Note"));
    assert_eq!(first(&mut engine, "86.5", "Float"), heroes("Health"));
    assert_eq!(first(&mut engine, "0.25", "Double"), heroes("Luck"));
    let flags = first(&mut engine, "true", "");
    assert!(flags.contains(&heroes("Alive")[0]) && !flags.contains(&heroes("Gold")[0]));
    let spawn = mock.value("Hero_0", "Hero.Spawn");
    mock.put(spawn + 8, &1234.5f64.to_le_bytes());
    assert_eq!(first(&mut engine, "1234.5", ""), ["Hero_0.Spawn.Y"]);
    // The tolerance is what was asked for.
    let near = |by: &str| json!({"tolerance": by, "kind": "Float", "field": "health"});
    assert!(scan(&mut engine, "first", "exact", "87", near("0")).is_empty());
    assert_eq!(
        scan(&mut engine, "first", "exact", "88", near("1.5")),
        heroes("Health")
    );
    // Names, also of what belongs to the engine.
    let place = json!({"object": "hero_1", "class": "HERO", "field": "location"});
    assert_eq!(
        scan(&mut engine, "first", "unknown", "", place),
        ["X", "Y", "Z"].map(|part| format!("Hero_1.Location.{part}"))
    );
    let found = scan(
        &mut engine,
        "next",
        "unknown",
        "",
        json!({"field": "location.z"}),
    );
    assert_eq!(found, ["Hero_1.Location.Z"]);
    // Nothing is looked for outside of the candidates.
    assert!(
        scan(
            &mut engine,
            "next",
            "unknown",
            "",
            json!({"object": "hero_0"})
        )
        .is_empty()
    );

    // An object stays with everything it has as long as one value matches.
    let object = |field: &str| json!({"scope": "object", "class": "hero", "field": field});
    let whole = |name: &str| object(name);
    assert_eq!(
        scan(&mut engine, "first", "unknown", "", whole("gold")),
        heroes("Gold")
    );
    let state = look(&mut engine);
    assert_eq!(state.scan.as_ref().unwrap().objects, 2);
    assert!(state.matches > 20);
    mock.put(mock.value("Hero_1", "Hero.Gold"), &5i32.to_le_bytes());
    assert_eq!(
        scan(&mut engine, "next", "less", "10", whole("gold")),
        ["Hero_1.Gold"]
    );
    // Another value of the same object, which no scan has asked for yet.
    mock.put(mock.value("Hero_1", "Hero.Health"), &20f32.to_le_bytes());
    let found = scan(&mut engine, "next", "decreased", "", whole("health"));
    assert_eq!(found, ["Hero_1.Health"]);
    assert_eq!(look(&mut engine).scan.unwrap().objects, 1);
    // Single values from here on, as the user asked for.
    let found = scan(
        &mut engine,
        "next",
        "exact",
        "20",
        json!({"scope": "field"}),
    );
    assert_eq!(found, ["Hero_1.Health"]);
    assert_eq!(look(&mut engine).matches, 1);

    // Older clients may still send a limit. It must not discard candidates.
    scan(&mut engine, "first", "unknown", "", json!({"limit": 10}));
    let state = look(&mut engine);
    assert!(state.matches > 10 && !state.scan.unwrap().cut);
}

#[test]
fn scans_survive_what_the_game_does() {
    let mut mock = Mock::new(LATE);
    let mut engine = mock.engine();
    send(&mut engine, "view", "match", "").unwrap();
    let request = |step, mode| Request {
        step,
        mode,
        ..Default::default()
    };
    scan(&mut engine, "first", "exact", "4250", Json::Null);
    // The object is gone, and something else is in its place.
    mock.destroy("Hero_0");
    let state = look(&mut engine);
    let rows: Vec<_> = state
        .rows
        .iter()
        .map(|row| (&*row.owner, row.gone))
        .collect();
    assert_eq!(rows, [("Hero_0", true), ("Hero_1", false)]);
    assert_eq!(state.rows[0].previous.as_deref(), Some("4250"));
    assert!(send(&mut engine, "match", &state.rows[0].id, "1").is_err());
    let found = scan(&mut engine, "next", "unchanged", "", Json::Null);
    assert_eq!(found, ["Hero_1.Gold"]);
    assert_eq!(look(&mut engine).scan.unwrap().lost, 1);

    // A scan that is stopped changes nothing.
    mock.put(mock.value("Hero_1", "Hero.Gold"), &1i32.to_le_bytes());
    engine.search(request(Step::Next, Mode::Changed)).unwrap();
    engine.work();
    assert!(engine.search(request(Step::Next, Mode::Changed)).is_err());
    engine.search(request(Step::Stop, Mode::Exact)).unwrap();
    let state = look(&mut engine);
    assert!(!state.searching && state.matches == 1);
    assert_eq!(state.rows[0].previous.as_deref(), Some("4250"));
    let found = scan(&mut engine, "next", "changed", "", Json::Null);
    assert_eq!(found, ["Hero_1.Gold"]);
    assert!(look(&mut engine).can_back);
    engine.search(request(Step::Back, Mode::Exact)).unwrap();
    let restored = look(&mut engine);
    assert!(!restored.can_back);
    assert_eq!(restored.scan.unwrap().generation, 2);
    assert_eq!(restored.rows[0].previous.as_deref(), Some("4250"));
    // Nor is an unfinished first scan something to go on with.
    engine.search(request(Step::First, Mode::Unknown)).unwrap();
    engine.work();
    engine.search(request(Step::Stop, Mode::Exact)).unwrap();
    let state = look(&mut engine);
    assert_eq!((state.matches, state.scan.unwrap().generation), (0, 0));

    // An empty result ends the search, but it is still one.
    assert!(scan(&mut engine, "first", "exact", "123456", Json::Null).is_empty());
    assert!(scan(&mut engine, "next", "unknown", "", Json::Null).is_empty());
    assert_eq!(look(&mut engine).scan.unwrap().generation, 2);
}

#[test]
fn the_speed_is_put_back() {
    for (version, layout) in VERSIONS {
        let mock = Mock::new(layout);
        let mut engine = mock.engine();
        let factor =
            || f32::from_le_bytes(mock.get(mock.value("Settings_0", "WorldSettings.TimeDilation")));
        let speed = |engine: &mut Engine, speed: f32| {
            let command = serde_json::json!({"cmd": "set_speed", "speed": speed});
            engine.apply(serde_json::from_value::<Command>(command).unwrap())
        };
        speed(&mut engine, 3.).unwrap();
        assert_eq!(factor(), 3., "{version}");
        // The game changes it, and gets it back.
        mock.put(
            mock.value("Settings_0", "WorldSettings.TimeDilation"),
            &1f32.to_le_bytes(),
        );
        engine.hold();
        let state = look(&mut engine);
        assert_eq!(
            (factor(), state.scale, state.speed_available),
            (3., 3., true)
        );
        assert!(speed(&mut engine, 50.).is_err());
        engine.restore();
        assert_eq!(factor(), 1.);
    }
}

/// A game that is still loading, or something else entirely.
#[test]
fn unknown_memory_is_an_error() {
    let mock = Mock::new(LATE);
    mock.put(DATA + 0x140, &[0; 8]);
    assert!(Runtime::new(Box::new(mock.source())).is_err());
    let mock = Mock::new(LATE);
    mock.put(DATA + 0x400, &[0xff; 64]);
    assert!(Runtime::new(Box::new(mock.source())).is_err());
    let mock = Mock::new(LATE);
    mock.put(mock.at("Guid") + LATE.first as u64, &[0; 8]);
    let error = Runtime::new(Box::new(mock.source())).err().unwrap();
    assert!(error.contains("not known"), "{error}");
    let mock = Mock::new(LATE);
    mock.put(LIBRARY, &[0; 64]);
    assert!(Runtime::new(Box::new(mock.source())).is_err());
}
