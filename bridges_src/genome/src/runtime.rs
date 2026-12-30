//! Risen 2, Risen 3, ELEX and ELEX II, whose engine describes its classes with
//! bCRuntimeClass and bCRuntimeProperty.
//!
//! Nothing here depends on the address of a function or value in one version of
//! a game. The classes differ a little between the games, so their layout is
//! found out from what is known about the player: it is an eCEntity with a
//! component gCSkillsPlayer_PS, based on gCSkillsBase_PS.
//!
//! - an entity has a list of its components and their number after it;
//! - one of the first virtual functions of an object returns its class;
//! - a class has a name, a parent and a first property, and each property has a
//!   name and the next one. "abi" has their places for 64 and 32 bits;
//! - three virtual functions of a property set it, get it and tell where it is.
//!
//! All of it is read with checks, so another layout finds nothing.
use crate::{
    bridge::{Field, Kind, Place, Value, World},
    find::{find_player, skill_getter, skill_setter},
    memory::{Image, WORD, bytes, copy, number, places, pointer, text},
};
use std::{
    collections::HashSet,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
    },
};

const SKILLS_CLASS: &str = "gCSkillsPlayer_PS";
const SKILLS_BASE: &str = "gCSkillsBase_PS";
/// More components than any entity has.
const MOST: i32 = 256;

const LOADING: &str = "Load a save or start a game to see your character.";
const SEVERAL: &str = "The game has more than one player character. Please report it.";
const LAYOUT: &str = "The engine of this game is laid out in an unknown way. Please report it.";

/// The points to spend are no properties, only entries of the engine's list
/// of skills.
const SKILLS: [&str; 2] = ["LearnPoints", "AttributePoints"];

/// Risen 3, ELEX and ELEX II.
#[cfg(target_pointer_width = "64")]
mod abi {
    use super::{Image, Kind, bytes, pointer, text};
    use crate::find::target;

    pub const NAME: usize = 0x18;
    pub const PARENT: usize = 0x40;
    pub const FIRST: usize = 0x68;
    pub const NEXT: usize = 0x28;
    /// How much later the parts of a class can be. In ELEX it is 8.
    pub const SHIFTS: [usize; 2] = [0, 8];
    /// A property with functions has its getter here.
    pub const GETTER: usize = 0x68;
    /// The second place if the getter needs a part of the object.
    pub const SETTERS: [usize; 2] = [0x70, 0x78];

    pub type SkillGet = unsafe extern "system" fn(usize, i32) -> i32;
    pub type SkillSet = unsafe extern "system" fn(usize, i32, i32);
    pub type Get = unsafe extern "system" fn(usize, *mut u64, usize);
    pub type Set = unsafe extern "system" fn(usize, usize, *const u64);

    /// lea rax, [class]; ret
    pub fn constant(method: usize) -> Option<usize> {
        let code: [u8; 8] = bytes(method)?;
        (code[..3] == [0x48, 0x8d, 0x05] && code[7] == 0xc3)
            .then(|| target(&code, 3).wrapping_add(method))
    }

    /// The place in the object, added to its address.
    pub fn member(code: &[u8; 24]) -> bool {
        code.starts_with(&[0x48, 0x63, 0x41, 0x60, 0x48, 0x03, 0xc2, 0xc3])
    }

    /// Asks whether the function returns a value or its address, or says that
    /// there is no address.
    pub fn functions(code: &[u8; 24]) -> bool {
        code.starts_with(&[0x83, 0x79, 0x60, 0x01]) || code.starts_with(&[0x33, 0xc0, 0xc3])
    }

    /// The type of a property has a name.
    pub fn kind(_: &Image, property: usize, shift: usize) -> Option<Kind> {
        Kind::named(&text(pointer(pointer(property + 0x38)? + shift + 8)?)?)
    }
}

/// Risen 2.
#[cfg(target_pointer_width = "32")]
mod abi {
    use super::{Image, Kind, bytes, pointer, text};

    pub const NAME: usize = 0x10;
    pub const PARENT: usize = 0x24;
    pub const FIRST: usize = 0x38;
    pub const NEXT: usize = 0x2c;
    pub const SHIFTS: [usize; 1] = [0];
    pub const GETTER: usize = 0x50;
    pub const SETTERS: [usize; 1] = [0x60];

    pub type SkillGet = unsafe extern "thiscall" fn(usize, i32) -> i32;
    pub type SkillSet = unsafe extern "thiscall" fn(usize, i32, i32);
    pub type Get = unsafe extern "thiscall" fn(usize, *mut u64, usize);
    pub type Set = unsafe extern "thiscall" fn(usize, usize, *const u64);

    /// mov eax, class; ret
    pub fn constant(method: usize) -> Option<usize> {
        let code: [u8; 6] = bytes(method)?;
        (code[0] == 0xb8 && code[5] == 0xc3)
            .then(|| u32::from_le_bytes([code[1], code[2], code[3], code[4]]) as usize)
    }

    /// The place in a base of the object, added to the address of that base.
    pub fn member(code: &[u8; 24]) -> bool {
        *code
            == [
                0x8b, 0x44, 0x24, 0x04, 0x8b, 0x51, 0x54, 0x56, 0x8b, 0x70, 0x04, 0x8b, 0x14, 0x32,
                0x03, 0x51, 0x50, 0x5e, 0x8d, 0x44, 0x02, 0x04, 0xc2, 0x04,
            ]
    }

    /// Says that there is no address.
    pub fn functions(code: &[u8; 24]) -> bool {
        code.starts_with(&[0x33, 0xc0, 0xc2, 0x04, 0x00])
    }

    /// The name of a property's type lacks "unsigned", but the type is also the
    /// last argument of the property's own class.
    pub fn kind(image: &Image, property: usize, _: usize) -> Option<Kind> {
        let table = pointer(property).filter(|t| image.constants.contains(t))?;
        let class = pointer(pointer(table - 4)? + 12)?;
        let name = text(class + 8)?;
        let (_, kind) = name.strip_suffix("@@")?.rsplit_once("@@")?;
        Kind::named(match kind {
            "_N" => "bool",
            "D" | "C" => "char",
            "E" => "unsigned char",
            "F" => "short",
            "G" => "unsigned short",
            "H" | "J" => "int",
            "I" | "K" => "unsigned int",
            "_J" => "__int64",
            "M" => "float",
            "N" => "double",
            _ => return None,
        })
    }
}

/// Finds the player where no function returns it, on our own thread.
pub struct Hunt {
    image: Image,
    table: usize,
    /// The class of characters in the world, as opposed to their templates.
    dynamic: usize,
    player: Option<usize>,
    wanted: AtomicBool,
    /// The skills of the player.
    found: AtomicUsize,
    several: AtomicBool,
}

impl Hunt {
    pub fn new(image: Image) -> Option<Self> {
        image.table("bCRuntimeProperty")?;
        let code = copy(&image.code);
        Some(Self {
            table: image.table(SKILLS_CLASS)?,
            dynamic: image.table("eCDynamicEntity")?,
            player: find_player(&code).map(|at| image.code.start + at),
            image,
            wanted: AtomicBool::new(false),
            found: AtomicUsize::new(0),
            several: AtomicBool::new(false),
        })
    }

    pub fn wanted(&self) -> bool {
        self.wanted.load(SeqCst)
    }

    pub fn search(&self) {
        let mut all = places(self.table);
        // Templates of the player are there even without a game.
        all.retain(|skills| {
            self.owner(*skills)
                .is_some_and(|(entity, _)| pointer(entity) == Some(self.dynamic))
        });
        self.several.store(all.len() > 1, SeqCst);
        self.found.store(
            match all[..] {
                [one] => one,
                _ => 0,
            },
            SeqCst,
        );
        self.wanted.store(false, SeqCst);
    }

    /// The entity with this component, and where it has its list. The engine
    /// changes the table of an object that is gone, so it does not count.
    fn owner(&self, skills: usize) -> Option<(usize, usize)> {
        if pointer(skills)? != self.table {
            return None;
        }
        (WORD..0x40).step_by(WORD).find_map(|at| {
            let entity = pointer(skills + at)?;
            pointer(entity).filter(|t| self.image.constants.contains(t))?;
            let list = |at: &usize| components(entity, *at).is_some_and(|l| l.contains(&skills));
            Some((entity, (4 * WORD..0x100).step_by(WORD).find(list)?))
        })
    }
}

fn components(entity: usize, at: usize) -> Option<Vec<usize>> {
    let count = number(entity + at + WORD).filter(|n| (1..=MOST).contains(n))?;
    let start = pointer(entity + at)?;
    (0..count as usize)
        .map(|i| pointer(start + i * WORD))
        .collect()
}

/// What differs between the games.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Layout {
    /// Virtual function of every object which returns its class.
    class_of: usize,
    /// How much later the parts of a class are than in ELEX II.
    shift: usize,
    /// Virtual function of a property that tells where it is. The ones before
    /// it get and set.
    address: usize,
}

/// The short name of a class.
fn class_name(class: usize, shift: usize) -> Option<String> {
    text(pointer(class + shift + abi::NAME)?)
}

fn parent(class: usize, shift: usize) -> Option<usize> {
    pointer(class + shift + abi::PARENT)
}

/// The function only returns a constant, so there is no need to call it.
fn class_of(image: &Image, object: usize, index: usize) -> Option<usize> {
    abi::constant(image.method(object, index)?).filter(|c| image.whole.contains(c))
}

/// A class and the ones it is based on.
fn family(image: &Image, class: usize, shift: usize) -> Vec<usize> {
    let mut all = Vec::new();
    let mut next = Some(class);
    while let Some(class) = next.filter(|c| image.whole.contains(c) && all.len() < 32) {
        all.push(class);
        next = parent(class, shift);
    }
    all
}

/// The properties of a class itself.
fn own(class: usize, shift: usize) -> Vec<usize> {
    let mut all = Vec::new();
    let mut next = pointer(class + shift + abi::FIRST).unwrap_or(0);
    while next != 0 && all.len() < 4096 {
        all.push(next);
        next = pointer(next + abi::NEXT).unwrap_or(0);
    }
    all
}

impl Layout {
    fn find(image: &Image, skills: usize, others: &[usize]) -> Option<Self> {
        let (index, class, shift) = (0..16).find_map(|i| {
            let class = class_of(image, skills, i)?;
            let shift = abi::SHIFTS.into_iter().find(|shift| {
                class_name(class, *shift).as_deref() == Some(SKILLS_CLASS)
                    && parent(class, *shift)
                        .filter(|c| image.whole.contains(c))
                        .and_then(|c| class_name(c, *shift))
                        .as_deref()
                        == Some(SKILLS_BASE)
            })?;
            Some((i, class, shift))
        })?;
        let named = |p: &usize| pointer(p + WORD).and_then(text).is_some();
        if !own(class, shift).first().is_some_and(named) {
            return None;
        }
        // Any property that is a plain member tells it.
        let address = others.iter().find_map(|object| {
            let class = class_of(image, *object, index)?;
            let mut all = family(image, class, shift)
                .into_iter()
                .flat_map(|c| own(c, shift));
            all.find_map(|property| {
                (4..16).find(|i| {
                    let code = image.method(property, *i).and_then(bytes);
                    code.is_some_and(|c| abi::member(&c))
                })
            })
        })?;
        Some(Self {
            class_of: index,
            shift,
            address,
        })
    }
}

/// The number of a skill, from the engine's list of their names:
/// name, its length, short name, its length, number.
fn skill(image: &Image, name: &str) -> Option<i32> {
    let long = format!("gESkill_{name}");
    let wanted = format!("\0{long}\0");
    let constants = copy(&image.constants);
    let mut labels = constants.windows(wanted.len());
    let label = image.constants.start + labels.position(|t| t == wanted.as_bytes())? + 1;
    let variables = copy(&image.variables);
    let (entries, _) = variables.as_chunks();
    entries
        .iter()
        .enumerate()
        .filter(|(_, e)| **e == label.to_le_bytes())
        .find_map(|(index, _)| {
            let entry = image.variables.start + index * WORD;
            let length = pointer(entry + WORD)?;
            let short = text(pointer(entry + 2 * WORD)?)?;
            (length == long.len() && (short == name || short == long))
                .then(|| number(entry + 4 * WORD))?
        })
}

/// How a property is stored. Others are left out.
enum Access {
    Member,
    /// With functions of the class, of which either can be missing.
    Functions {
        get: bool,
    },
}

pub struct Runtime {
    hunt: Arc<Hunt>,
    layout: Option<Layout>,
    /// The player and its components at the last look.
    known: Vec<usize>,
    /// Numbers of the skills without a property, once they were looked up.
    skills: Vec<(&'static str, i32)>,
    /// The virtual functions that get and set a skill.
    functions: Option<(usize, usize)>,
}

impl Runtime {
    pub fn new(hunt: Arc<Hunt>) -> Self {
        Self {
            hunt,
            layout: None,
            known: Vec::new(),
            skills: Vec::new(),
            functions: None,
        }
    }

    /// The player's skills, and the player with all of its components.
    fn player(&self) -> Option<(usize, Vec<usize>)> {
        let hunt = &self.hunt;
        let skills = match hunt.player {
            Some(player) => {
                // SAFETY: found by its code. It has no arguments and this is the
                // thread on which the game calls it.
                let player = unsafe {
                    std::mem::transmute::<usize, unsafe extern "system" fn() -> usize>(player)()
                };
                let lists = (4 * WORD..0x100)
                    .step_by(WORD)
                    .filter_map(|at| components(player, at));
                lists
                    .flatten()
                    .find(|c| pointer(*c) == Some(hunt.table))
                    .filter(|s| hunt.owner(*s).is_some_and(|(owner, _)| owner == player))?
            }
            None => hunt.found.load(SeqCst),
        };
        let Some((entity, at)) = hunt.owner(skills) else {
            hunt.wanted.store(true, SeqCst);
            return None;
        };
        let mut list = vec![entity];
        list.extend(components(entity, at)?);
        Some((skills, list))
    }

    fn access(&self, property: usize) -> Option<Access> {
        let place = self.hunt.image.method(property, self.layout?.address)?;
        let code = bytes(place)?;
        if abi::member(&code) {
            return Some(Access::Member);
        }
        abi::functions(&code).then(|| Access::Functions {
            get: pointer(property + abi::GETTER)
                .is_some_and(|get| self.hunt.image.code.contains(&get)),
        })
    }

    fn properties(&self, layout: Layout, object: usize, out: &mut Vec<Field>) {
        let image = &self.hunt.image;
        let Some(class) = class_of(image, object, layout.class_of) else {
            return;
        };
        let Some(name) = class_name(class, layout.shift) else {
            return;
        };
        let start = out.len();
        for class in family(image, class, layout.shift) {
            for property in own(class, layout.shift) {
                let kind = abi::kind(image, property, layout.shift);
                let (Some(kind), Some(label)) = (kind, pointer(property + WORD).and_then(text))
                else {
                    continue;
                };
                let readable = match self.access(property) {
                    Some(Access::Member) => true,
                    Some(Access::Functions { get }) => get,
                    None => false,
                };
                if readable
                    && image.method(property, layout.address - 1).is_some()
                    && !out[start..].iter().any(|f| f.name == label)
                {
                    out.push(Field {
                        class: name.clone(),
                        name: label,
                        kind,
                        object,
                        place: Place::Property(property),
                    });
                }
            }
        }
        // "StrengthModify" adds to "Strength" and is no value of its own.
        let names: HashSet<_> = out[start..].iter().map(|f| f.name.clone()).collect();
        let mut at = 0;
        out.retain(|f| {
            at += 1;
            at <= start
                || !f
                    .name
                    .strip_suffix("Modify")
                    .is_some_and(|n| names.contains(n))
        });
    }

    /// Taken from the experience, which has a property and is a skill as well.
    fn skill_functions(&self, fields: &[Field]) -> Option<(usize, usize)> {
        let field = fields.iter().find(|f| f.name == "XP")?;
        let Place::Property(property) = field.place else {
            return None;
        };
        let code =
            |at: usize| bytes::<24>(pointer(at).filter(|f| self.hunt.image.code.contains(f))?);
        let (number, get) = skill_getter(&code(property + abi::GETTER)?)?;
        let (same, set) = skill_setter(&code(property + abi::SETTERS[0])?)?;
        // The list of names must agree, or the other numbers are wrong as well.
        (number == same && skill(&self.hunt.image, "XP") == Some(number))
            .then_some((get / WORD, set / WORD))
    }

    /// Adds the points to spend, right after the experience.
    fn points(&mut self, object: usize, start: usize, out: &mut Vec<Field>) {
        self.functions = self.skill_functions(&out[start..]);
        if self.functions.is_none() {
            return;
        }
        if self.skills.is_empty() {
            let number = |name| Some((name, skill(&self.hunt.image, name)?));
            self.skills = SKILLS.into_iter().filter_map(number).collect();
        }
        for (name, number) in &self.skills {
            if out[start..].iter().any(|f| f.name == *name) {
                continue;
            }
            let after = out[start..].iter().position(|f| f.name == "XP");
            let field = Field {
                class: SKILLS_CLASS.into(),
                name: (*name).into(),
                kind: Kind::Int,
                object,
                place: Place::Skill(*number),
            };
            out.insert(after.map_or(start, |i| start + i + 1), field);
        }
    }
}

impl World for Runtime {
    fn fields(&mut self) -> Result<Option<Vec<Field>>, &'static str> {
        let Some((skills, list)) = self.player() else {
            self.known.clear();
            return Err(match self.hunt.several.load(SeqCst) {
                true => SEVERAL,
                false => LOADING,
            });
        };
        if list == self.known {
            return Ok(None);
        }
        if self.layout.is_none() {
            self.layout = Layout::find(&self.hunt.image, skills, &list[1..]);
        }
        let layout = self.layout.ok_or(LAYOUT)?;
        let mut fields = Vec::new();
        for component in &list[1..] {
            let start = fields.len();
            self.properties(layout, *component, &mut fields);
            if *component == skills {
                self.points(*component, start, &mut fields);
            }
        }
        self.known = list;
        Ok(Some(fields))
    }

    fn read(&self, field: &Field) -> Option<Value> {
        self.hunt
            .image
            .method(field.object, self.layout?.class_of)?;
        let property = match field.place {
            Place::Property(property) => property,
            Place::Skill(number) => {
                let get = self.hunt.image.method(field.object, self.functions?.0)?;
                // SAFETY: the function the game itself uses for its skills.
                let value = unsafe {
                    std::mem::transmute::<usize, abi::SkillGet>(get)(field.object, number)
                };
                return Some(Value::Whole(value.into()));
            }
        };
        let get = self.hunt.image.method(property, self.layout?.address - 1)?;
        let mut out = [0u64; 4];
        // SAFETY: the engine's own way to copy a value, here of eight bytes at
        // most. "fields" has just seen that the object still belongs to the player.
        unsafe {
            std::mem::transmute::<usize, abi::Get>(get)(property, out.as_mut_ptr(), field.object);
        }
        Some(field.kind.decode(out[0].to_le_bytes()))
    }

    fn write(&self, field: &Field, value: Value) -> bool {
        let Some(layout) = self.layout else {
            return false;
        };
        let image = &self.hunt.image;
        if image.method(field.object, layout.class_of).is_none() {
            return false;
        }
        let property = match (field.place, value) {
            (Place::Property(property), _) => property,
            (Place::Skill(number), Value::Whole(value)) => {
                let set = self.functions.map(|(_, set)| set);
                let set = set.and_then(|set| self.hunt.image.method(field.object, set));
                let (Some(set), Ok(value)) = (set, i32::try_from(value)) else {
                    return false;
                };
                // SAFETY: as in "read".
                unsafe {
                    std::mem::transmute::<usize, abi::SkillSet>(set)(field.object, number, value);
                }
                return true;
            }
            _ => return false,
        };
        if let Some(Access::Functions { .. }) | None = self.access(property)
            && !abi::SETTERS
                .iter()
                .any(|at| pointer(property + at).is_some_and(|f| image.code.contains(&f)))
        {
            return false;
        }
        let Some(set) = image.method(property, layout.address - 2) else {
            return false;
        };
        let value = [u64::from_le_bytes(value.encode()), 0];
        // SAFETY: as in "read". The setter copies the value.
        unsafe {
            std::mem::transmute::<usize, abi::Set>(set)(property, field.object, value.as_ptr());
        }
        true
    }
}
