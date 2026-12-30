//! Risen, whose engine is split into libraries that export every function by
//! name. Its classes are described by bCPropertyObjectTypeBase, and each
//! property turns its value into text and back.
use crate::{
    bridge::{Field, Kind, Place, Value, World},
    find::target,
    memory::{Image, bytes, number, pointer, text},
};
use std::{ffi::CString, mem::transmute, sync::Arc};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};

const SKILLS_CLASS: &str = "gCSkills_PS";
const LOADING: &str = "Load a save or start a game to see your character.";

/// Virtual functions of a property.
const TYPE_NAME: usize = 2;
const FROM_TEXT: usize = 9;
const TO_TEXT: usize = 10;

type Get = unsafe extern "system" fn(usize) -> usize;
type At = unsafe extern "system" fn(usize, i32) -> usize;
type Convert = unsafe extern "system" fn(usize, usize, *const usize);

pub struct Exports {
    /// Classes are spread over these.
    images: Vec<Image>,
    session: unsafe extern "system" fn() -> usize,
    player: Get,
    count: Get,
    component: At,
    skill_count: Get,
    skill_name: unsafe extern "system" fn(i32) -> usize,
    skill_get: unsafe extern "system" fn(usize, i32) -> i32,
    skill_set: unsafe extern "system" fn(usize, i32, i32),
    string_new: unsafe extern "system" fn(*mut usize, *const u8) -> usize,
    string_drop: unsafe extern "system" fn(*mut usize),
}

impl Exports {
    pub fn find() -> Option<Self> {
        let module = |name: &str| {
            let name = CString::new(name).unwrap();
            // SAFETY: a text with a null at its end.
            let module = unsafe { GetModuleHandleA(name.as_ptr().cast()) } as usize;
            (module != 0).then_some(module)
        };
        let (game, engine, base) = (
            module("Game.dll")?,
            module("Engine.dll")?,
            module("SharedBase.dll")?,
        );
        let function = |module: usize, name: &str| {
            let name = CString::new(name).unwrap();
            // SAFETY: a loaded library, and a text with a null at its end.
            unsafe { GetProcAddress(module as *mut _, name.as_ptr().cast()) }.map(|f| f as usize)
        };
        // SAFETY: each name includes the arguments and the result of its
        // function, so another signature has another name.
        unsafe {
            Some(Self {
                session: transmute::<usize, unsafe extern "system" fn() -> usize>(function(
                    game,
                    "?GetInstance@gCSession@@SAAEAV1@XZ",
                )?),
                player: transmute::<usize, Get>(function(
                    game,
                    "?GetPlayer@gCSession@@QEBAPEAVeCDynamicEntity@@XZ",
                )?),
                count: transmute::<usize, Get>(function(
                    engine,
                    "?GetPropertySetCount@eCEntity@@QEBAHXZ",
                )?),
                component: transmute::<usize, At>(function(
                    engine,
                    "?GetPropertySetAt@eCEntity@@QEAAPEAVeCEntityPropertySet@@H@Z",
                )?),
                skill_count: transmute::<usize, Get>(function(
                    game,
                    "?GetNativePropertyCount@gCSkills_PS@@UEBAHXZ",
                )?),
                skill_name: transmute::<usize, unsafe extern "system" fn(i32) -> usize>(function(
                    game,
                    "?GetSkillTag@gCSkills_PS@@SAAEBVbCString@@W4gESkill@@@Z",
                )?),
                skill_get: transmute::<usize, unsafe extern "system" fn(usize, i32) -> i32>(
                    function(game, "?GetSkillBaseValue@gCSkills_PS@@QEBAJW4gESkill@@@Z")?,
                ),
                skill_set: transmute::<usize, unsafe extern "system" fn(usize, i32, i32)>(
                    function(game, "?SetSkillBaseValue@gCSkills_PS@@QEAAXW4gESkill@@J@Z")?,
                ),
                string_new: transmute::<
                    usize,
                    unsafe extern "system" fn(*mut usize, *const u8) -> usize,
                >(function(base, "??0bCString@@QEAA@PEBD@Z")?),
                string_drop: transmute::<usize, unsafe extern "system" fn(*mut usize)>(function(
                    base,
                    "??1bCString@@QEAA@XZ",
                )?),
                images: [
                    Some(game),
                    Some(engine),
                    Some(base),
                    module("Script.dll"),
                    module("Script_Game.dll"),
                ]
                .into_iter()
                .flatten()
                .filter_map(Image::at)
                .collect(),
            })
        }
    }

    fn method(&self, object: usize, index: usize) -> Option<usize> {
        let table = pointer(object).filter(|t| self.known(*t))?;
        pointer(table + index * 8).filter(|f| self.images.iter().any(|i| i.code.contains(f)))
    }

    fn known(&self, address: usize) -> bool {
        self.images.iter().any(|i| i.whole.contains(&address))
    }

    /// The first virtual function only returns a constant.
    fn class_of(&self, object: usize) -> Option<usize> {
        let method = self.method(object, 0)?;
        let code: [u8; 8] = bytes(method)?;
        if code[..3] != [0x48, 0x8d, 0x05] || code[7] != 0xc3 {
            return None;
        }
        Some(target(&code, 3).wrapping_add(method)).filter(|c| self.known(*c))
    }

    /// Calls a function with a text of the engine, and returns what it holds.
    fn with_text(&self, value: &str, call: impl FnOnce(*const usize)) -> Option<String> {
        let value = CString::new(value).ok()?;
        let mut string = 0;
        // SAFETY: a bCString is one pointer. The engine makes and frees it.
        unsafe {
            (self.string_new)(&mut string, value.as_ptr().cast());
            call(&raw const string);
            let out = text(string);
            (self.string_drop)(&mut string);
            out
        }
    }
}

/// The address of an engine string is that of the pointer to its text.
fn string(address: usize) -> Option<String> {
    text(pointer(address)?)
}

pub struct Classic {
    exports: Arc<Exports>,
    /// The player and its components at the last look.
    known: Vec<usize>,
}

impl Classic {
    pub fn new(exports: Arc<Exports>) -> Self {
        Self {
            exports,
            known: Vec::new(),
        }
    }

    fn player(&self) -> Option<Vec<usize>> {
        let it = &self.exports;
        // SAFETY: the engine's own functions on the thread that uses them. They
        // allow an empty player, but not an empty session.
        unsafe {
            let session = (it.session)();
            pointer(session)?;
            let player = (it.player)(session);
            pointer(player)?;
            let count = (it.count)(player) as i32;
            let mut list = vec![player];
            list.extend((0..count.min(256)).map(|i| (it.component)(player, i)));
            Some(list)
        }
    }

    fn properties(&self, object: usize, out: &mut Vec<Field>) {
        let it = &self.exports;
        let mut class = it.class_of(object);
        let Some(name) = class.and_then(|c| text(pointer(c + 0x50)?)) else {
            return;
        };
        let start = out.len();
        let mut add = |label: String, kind, place| {
            if !out[start..].iter().any(|f| f.name == label) {
                out.push(Field {
                    class: name.clone(),
                    name: label,
                    kind,
                    object,
                    place,
                });
            }
        };
        if name == SKILLS_CLASS {
            // SAFETY: as in "player".
            let count = unsafe { (it.skill_count)(object) } as i32;
            for i in 0..count.min(256) {
                // SAFETY: the number is one of the engine's own.
                if let Some(label) = string(unsafe { (it.skill_name)(i) }) {
                    let label = label.strip_prefix("gESkill_").unwrap_or(&label).to_owned();
                    add(label, Kind::Int, Place::Skill(i));
                }
            }
        }
        for _ in 0..32 {
            let Some(now) = class.filter(|c| it.known(*c)) else {
                break;
            };
            let count = number(now + 0x10).unwrap_or(0).clamp(0, 4096) as usize;
            let list = pointer(now + 8).unwrap_or(0);
            for property in (0..count).filter_map(|i| pointer(list + i * 8)) {
                let (Some(read), Some(write)) =
                    (it.method(property, TO_TEXT), it.method(property, FROM_TEXT))
                else {
                    continue;
                };
                // Without a value both are the function that reports an error.
                if read == write {
                    continue;
                }
                let kind = it.method(property, TYPE_NAME).and_then(|f| {
                    // SAFETY: returns a text that stays.
                    Kind::named(&string(unsafe { transmute::<usize, Get>(f)(property) })?)
                });
                if let (Some(kind), Some(label)) = (kind, string(property + 8)) {
                    add(label, kind, Place::Property(property));
                }
            }
            class = pointer(now + 0x18);
        }
    }
}

impl World for Classic {
    fn fields(&mut self) -> Result<Option<Vec<Field>>, &'static str> {
        let Some(list) = self.player() else {
            self.known.clear();
            return Err(LOADING);
        };
        if list == self.known {
            return Ok(None);
        }
        let mut fields = Vec::new();
        for component in &list[1..] {
            self.properties(*component, &mut fields);
        }
        self.known = list;
        Ok(Some(fields))
    }

    fn read(&self, field: &Field) -> Option<Value> {
        let it = &self.exports;
        it.method(field.object, 0)?;
        match field.place {
            // SAFETY: the engine's own function for this component.
            Place::Skill(n) => Some(Value::Whole(
                unsafe { (it.skill_get)(field.object, n) }.into(),
            )),
            Place::Property(property) => {
                let get = it.method(property, TO_TEXT)?;
                // SAFETY: "fields" has just seen that the object still belongs
                // to the player.
                let text = it.with_text("", |out| unsafe {
                    transmute::<usize, Convert>(get)(property, field.object, out);
                })?;
                field.kind.parse(&text)
            }
        }
    }

    fn write(&self, field: &Field, value: Value) -> bool {
        let it = &self.exports;
        if it.method(field.object, 0).is_none() {
            return false;
        }
        match (field.place, value) {
            (Place::Skill(n), Value::Whole(value)) => {
                let Ok(value) = i32::try_from(value) else {
                    return false;
                };
                // SAFETY: as in "read".
                unsafe { (it.skill_set)(field.object, n, value) };
                true
            }
            (Place::Property(property), value) => {
                let Some(set) = it.method(property, FROM_TEXT) else {
                    return false;
                };
                // SAFETY: as in "read".
                it.with_text(&value.text(), |text| unsafe {
                    transmute::<usize, Convert>(set)(property, field.object, text);
                });
                true
            }
            _ => false,
        }
    }
}
