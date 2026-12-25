//! Work on the game's own thread: the hook of the bridge inside the game, and
//! functions which Unreal lets its scripts call.
use super::{
    memory::{Hook, Memory, Outcome},
    objects::Object,
    types::{Function, OUT, Property, RETURN},
    values::{Item, Leaf, encode, encode_guards, parameter, show},
    world::Runtime,
};
use crate::state::Method;
use std::sync::Arc;

const NETWORK: u32 = 0x40 | 0x20_0000 | 0x100_0000;
const DELEGATE: u32 = 0x10_0000;
/// Blueprints or the console may call it.
const CALLABLE: u32 = 0x0400_0000 | 0x200;
/// Taken from the caller although the function can change it.
const REFERENCE: u64 = 0x0800_0000;
/// How many virtual functions of an object are looked at.
const SLOTS: usize = 1024;

const TICK: &str = "_ZN11UGameEngine4TickEfb";
const EVENT: &str = "_ZN7UObject12ProcessEventEP9UFunctionPv";

/// Whether the caller sets this parameter.
fn input(property: &Property) -> bool {
    property.flags & RETURN == 0 && (property.flags & OUT == 0 || property.flags & REFERENCE != 0)
}

fn output(property: &Property) -> bool {
    property.flags & (RETURN | OUT) != 0
}

/// Why this function is not called, or nothing.
fn problem(function: &Function) -> &'static str {
    let latent = |p: &Property| {
        // It would continue in an object that does not exist.
        &*p.name == "LatentInfo"
    };
    if function.flags & NETWORK != 0 {
        "It is sent to other players or the server."
    } else if function.flags & DELEGATE != 0 || function.flags & CALLABLE == 0 {
        "Only the game itself calls it."
    } else if function.parameters.iter().any(latent) {
        "It takes several frames."
    } else {
        ""
    }
}

/// The virtual functions of an object.
pub(super) fn table(memory: &Memory, object: &Object) -> Vec<u64> {
    let word = memory.pointer_size();
    let table = memory.pointer(object.address);
    let (data, _) = memory.source.gather(&[(table, SLOTS * word)]);
    let functions = data
        .chunks_exact(word)
        .map(|part| memory.bytes(part).pointer(0));
    functions
        .take_while(|at| memory.library.code.iter().any(|code| code.contains(at)))
        .collect()
}

/// Whether the instructions of an ARM64 function look at both flags of a script
/// function that `ProcessEvent` has to know: native, and with results.
fn tests_flags(code: &[u8], flags: usize) -> bool {
    let mut seen = [false; 2];
    // Which register holds the flags, from which bit on.
    let mut holds = [None; 32];
    for word in code.as_chunks::<4>().0 {
        let word = u32::from_le_bytes(*word);
        let (to, from) = ((word & 31) as usize, word >> 5 & 31);
        let offset = (word >> 10 & 0xfff) as usize;
        let loaded = match word & 0xffc0_0000 {
            0xb940_0000 if offset * 4 == flags => Some(0),
            0x7940_0000 if offset * 2 == flags => Some(0),
            0x7940_0000 if offset * 2 == flags + 2 => Some(16),
            0x3940_0000 if (flags..flags + 4).contains(&offset) => Some(8 * (offset - flags)),
            _ => None,
        };
        let is_load = matches!(
            word & 0xffc0_0000,
            0xb940_0000 | 0x7940_0000 | 0x3940_0000 | 0xf940_0000
        );
        if is_load && to < 31 {
            holds[to] = loaded.filter(|_| from != 31);
            continue;
        }
        let mut test = |register: usize, bit: usize| {
            if let Some(first) = holds[register] {
                match first + bit {
                    10 => seen[0] = true,
                    22 => seen[1] = true,
                    _ => (),
                }
            }
        };
        if word & 0x7e00_0000 == 0x3600_0000 {
            // Branch if one bit is or is not set
            test(to, (word >> 31 << 5 | (word >> 19 & 31)) as usize);
        } else if word & 0xffc0_001f == 0x7200_001f && word >> 10 & 63 == 0 {
            // Compare with one bit
            test(from as usize, ((32 - (word >> 16 & 63)) % 32) as usize);
        }
    }
    seen == [true; 2]
}

/// The position of `ProcessEvent` between the virtual functions of all objects.
pub(super) fn event_slot(memory: &Memory, object: &Object, flags: usize) -> Option<u32> {
    let functions = table(memory, object);
    if let Some(event) = memory.symbols(&[EVENT]).get(EVENT) {
        return functions
            .iter()
            .position(|at| at == event)
            .map(|i| i as u32);
    }
    by_code(memory, &functions, flags)
}

/// The only function that behaves like it, if the game does not name it.
pub(super) fn by_code(memory: &Memory, functions: &[u64], flags: usize) -> Option<u32> {
    if !memory.wide || !cfg!(any(target_arch = "aarch64", not(target_os = "android"))) {
        return None;
    }
    const SIZE: usize = 0x800;
    // It is among the first ones, as every object has it.
    let first = &functions[..functions.len().min(160)];
    let (code, _) = memory.each(first, SIZE);
    let mut sorted = first.to_vec();
    sorted.sort_unstable();
    let found: Vec<_> = first
        .iter()
        .zip(code.chunks(SIZE))
        .enumerate()
        .filter(|(_, (start, code))| {
            // Not the function behind it.
            let next = sorted.partition_point(|at| at <= start);
            let size = sorted
                .get(next)
                .map_or(SIZE, |next| (next - **start) as usize);
            tests_flags(&code[..size.min(SIZE)], flags)
        })
        .map(|(i, _)| i as u32)
        .collect();
    match found[..] {
        [one] => Some(one),
        _ => None,
    }
}

/// How the trainer can work inside the game.
#[derive(Default)]
pub(super) struct Calls {
    pub hook: Hook,
    tried: bool,
    /// The position of `ProcessEvent`, once it was looked for.
    event: Option<Option<u32>>,
}

impl Calls {
    /// Looks after the hook. Does nothing if the bridge is not in the game.
    pub fn update(&mut self, runtime: &Runtime) {
        let memory = &runtime.memory;
        let Some(engine) = runtime.engine.filter(|_| memory.source.inside()) else {
            return;
        };
        if !std::mem::replace(&mut self.tried, true) {
            let tick = memory.symbols(&[TICK]).get(TICK).copied();
            let functions = table(memory, &engine);
            let slot = tick.and_then(|tick| functions.iter().position(|at| *at == tick));
            self.hook = if memory.source.hook(engine.address, slot.map(|i| i as u32)) {
                Hook::Learning
            } else {
                Hook::Failed
            };
        }
        if self.hook != Hook::Failed {
            self.hook = memory.source.hooked();
        }
        if self.hook == Hook::Ready && self.event.is_none() {
            // This object keeps its own table, unlike the engine object.
            let object = runtime.world.or(runtime.instance);
            let slot = object.filter(|_| runtime.types.callable());
            self.event = Some(slot.and_then(|o| event_slot(memory, &o, runtime.types.flags_at())));
        }
    }

    pub fn ready(&self) -> bool {
        self.hook == Hook::Ready
    }

    pub fn callable(&self) -> bool {
        self.ready() && self.event.flatten().is_some()
    }

    /// Calls a function of an object. Every single value is given as text, and
    /// empty ones stay zero.
    pub fn call(
        &self,
        runtime: &mut Runtime,
        object: &Object,
        function: u64,
        arguments: &[String],
    ) -> Result<String, String> {
        let slot = self.event.flatten().filter(|_| self.ready());
        let slot = slot.ok_or("Functions of this game cannot be called with this connection.")?;
        let gone = "This function no longer exists.";
        let itself = runtime.objects.get(function).copied().ok_or(gone)?;
        let described = runtime.types.function(function).cloned().ok_or(gone)?;
        let reason = problem(&described);
        if !reason.is_empty() {
            return Err(format!("This function is not called. {reason}"));
        }
        let mut data = vec![0u8; described.size as usize];
        let mut arguments = arguments.iter();
        for property in described.parameters.iter().filter(|p| input(p)) {
            for item in parameter(&runtime.memory, &runtime.types, property) {
                let text = arguments.next().map_or("", |text| text.as_str());
                if text.is_empty() {
                    continue;
                }
                let Some((leaf, at)) = item.leaf() else {
                    return Err(format!("{} has to stay empty.", item.name));
                };
                let bytes = encode(&mut runtime.game(), leaf, text)
                    .map_err(|e| format!("{}: {e}", item.name))?;
                let place = data.get_mut(at..at + bytes.len()).ok_or(gone)?;
                if let Leaf::Bool(mask) = leaf {
                    place[0] = if bytes[0] != 0 {
                        place[0] | mask
                    } else {
                        place[0] & !mask
                    };
                } else {
                    place.copy_from_slice(&bytes);
                }
            }
        }
        let mut guards = runtime.objects.guards(&runtime.memory, object);
        guards.extend(runtime.objects.guards(&runtime.memory, &itself));
        let mut job = vec![2];
        job.extend(encode_guards(&guards));
        job.extend(object.address.to_le_bytes());
        job.extend(function.to_le_bytes());
        job.extend(slot.to_le_bytes());
        job.extend((data.len() as u32).to_le_bytes());
        job.extend(data);
        let out = match runtime.memory.source.job(&job) {
            Outcome::Done(out) => out,
            Outcome::Changed => return Err("This object no longer exists.".into()),
            Outcome::Late => {
                return Err("The game did not answer. Switch to it and try again.".into());
            }
        };
        let mut results = Vec::new();
        for property in described
            .parameters
            .iter()
            .filter(|p| output(p) && !input(p))
        {
            for item in parameter(&runtime.memory, &runtime.types, property) {
                if let Some((leaf, at)) = item.leaf()
                    && let Some(bytes) = out.get(at..at + leaf.size(runtime.memory.pointer_size()))
                {
                    let text = show(&mut runtime.game(), &[(leaf, bytes)]).remove(0);
                    results.push(format!("{} = {text}", item.name));
                }
            }
        }
        // A hit result alone has dozens of values.
        let more = results.len().saturating_sub(8);
        results.truncate(8);
        let mut text = format!("{} was called.", described.name);
        if !results.is_empty() {
            text += &format!(" {}", results.join(", "));
        }
        if more > 0 {
            text += &format!(" and {more} more");
        }
        Ok(text)
    }

    /// What the functions of a class take and return, its own ones first.
    pub fn methods(&self, runtime: &mut Runtime, class: u64) -> Vec<(u64, Method)> {
        let (_, game) = runtime.parts();
        game.types
            .load(game.memory, game.names, game.objects, &[class]);
        let chain: Vec<_> = game.types.chain(class).cloned().collect();
        let all: Vec<u64> = chain.iter().flat_map(|c| c.functions.clone()).collect();
        game.types
            .load_functions(game.memory, game.names, game.objects, &all);
        let mut seen = std::collections::HashSet::new();
        let mut methods = Vec::new();
        for class in &chain {
            for at in &class.functions {
                let Some(function) = game.types.function(*at) else {
                    continue;
                };
                // A class can replace a function of the one it is based on.
                if !seen.insert(function.name.clone()) {
                    continue;
                }
                let values = |wanted: fn(&Property) -> bool| {
                    let chosen = function.parameters.iter().filter(|p| wanted(p));
                    let items = chosen.flat_map(|p| parameter(game.memory, game.types, p));
                    let named = |item: Arc<Item>| {
                        let kind = item.leaf().map_or("List", |(leaf, _)| leaf.kind());
                        (item.name.to_string(), kind.to_owned())
                    };
                    items.map(named).collect::<Vec<_>>()
                };
                methods.push((
                    *at,
                    Method {
                        name: function.name.to_string(),
                        class: class.name.to_string(),
                        inputs: values(input),
                        outputs: values(|p| output(p) && !input(p)),
                        problem: problem(function).into(),
                    },
                ));
            }
        }
        // First what can be called, then the rest, each in the game's order.
        methods.sort_by_key(|(_, method)| !method.problem.is_empty());
        methods
    }
}

#[test]
fn flags_are_recognized_in_code() {
    let code = |words: &[u32]| {
        words
            .iter()
            .flat_map(|w| w.to_le_bytes())
            .collect::<Vec<_>>()
    };
    // ldr w8, [x1, #0xb0]; tbnz w8, #10; ldrb w9, [x1, #0xb2]; tbz w9, #6
    let right = [0xb940_b028, 0x3750_0048, 0x3942_c829, 0x3630_0069];
    assert!(tests_flags(&code(&right), 0xb0));
    assert!(!tests_flags(&code(&right), 0x98));
    assert!(!tests_flags(&code(&right[..2]), 0xb0));
    // Another register, and one that got another value.
    assert!(!tests_flags(
        &code(&[right[0], right[1], right[2], 0x3630_006a]),
        0xb0
    ));
    let lost = [right[0], right[1], right[2], 0xf940_0029, right[3]];
    assert!(!tests_flags(&code(&lost), 0xb0));
    // ldr w8, [x1, #0xb0]; tst w8, #0x400; tst w8, #0x400000
    assert!(tests_flags(
        &code(&[right[0], 0x7216_011f, 0x720a_011f]),
        0xb0
    ));
}
