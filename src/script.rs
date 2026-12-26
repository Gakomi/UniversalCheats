//! Lua 5.4 scripts on the memory of the connected game. Each run has a fresh
//! state on a thread of its own, without access to files, the shell, the network
//! or other libraries. This keeps mistakes contained. It is not a security
//! boundary against a script which is written to do harm, so only run scripts
//! you understand.
use crate::bridges::{
    Handle, Request,
    pointer::{self, Control, Outcome, PointerPath, Settings},
};
use mlua::{
    HookTriggers, Lua, LuaOptions, MultiValue, StdLib, Table, UserData, UserDataFields,
    UserDataMethods, Value, VmState,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    io::{self, Read},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    thread,
    time::{Duration, Instant},
};

/// Longest script, in bytes.
pub const MAX_CODE: usize = 256 * 1024;
/// What the Lua state may allocate.
const MEMORY: usize = 128 * 1024 * 1024;
const LINES: usize = 1000;
const LINE: usize = 4096;
/// Most bytes of one read or write.
const BLOCK: usize = 64 * 1024;
/// Pointer scans of one script at the same time.
const TASKS: usize = 4;
const STOPPED: &str = "Stopped.";

/// Value types: the name in scripts and the one of the memory search.
const TYPES: [(&str, &str); 7] = [
    ("i32", "Int"),
    ("i64", "Long"),
    ("f32", "Float"),
    ("f64", "Double"),
    ("i16", "Short"),
    ("u8", "Byte"),
    ("tagged", "Tagged"),
];

/// An address or path for the list of saved values.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    Address(u64),
    Path(PointerPath),
}

#[derive(Debug)]
pub enum ListRequest {
    Add {
        place: Place,
        kind: String,
        label: String,
    },
    Remove {
        id: String,
    },
    List,
    Freeze {
        id: String,
        frozen: bool,
        value: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    pub id: String,
    pub label: String,
    pub kind: String,
    pub value: Option<String>,
    pub frozen: bool,
}

#[derive(Debug, PartialEq)]
pub enum ListReply {
    Added(String),
    Done,
    List(Vec<Listed>),
}

/// The list of saved values, which belongs to the window.
pub trait AddressList: Send + Sync {
    fn request(&self, request: ListRequest, cancel: &dyn Fn() -> bool)
    -> Result<ListReply, String>;
}

/// What a script printed.
#[derive(Default)]
pub struct Console(Mutex<VecDeque<(bool, String)>>);

impl Console {
    pub fn push(&self, error: bool, mut text: String) {
        if text.len() > LINE {
            let end = (0..=LINE).rev().find(|&i| text.is_char_boundary(i));
            text.truncate(end.unwrap_or(0));
            text.push('…');
        }
        let mut lines = self.0.lock().unwrap();
        if lines.len() == LINES {
            lines.pop_front();
        }
        lines.push_back((error, text));
    }

    /// Whether each line is an error, and its text.
    pub fn lines(&self) -> Vec<(bool, String)> {
        self.0.lock().unwrap().iter().cloned().collect()
    }

    pub fn clear(&self) {
        self.0.lock().unwrap().clear();
    }
}

/// A script which was started. Dropping it stops the script.
pub struct Run {
    cancel: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
}

impl Run {
    pub fn stop(&self) {
        self.cancel.store(true, Relaxed);
    }

    pub fn running(&self) -> bool {
        !self.done.load(Relaxed)
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Clone)]
struct Context {
    handle: Arc<Handle>,
    list: Arc<dyn AddressList>,
    console: Arc<Console>,
    cancel: Arc<AtomicBool>,
    deadline: Instant,
    limit: Duration,
    tasks: Arc<AtomicUsize>,
}

impl Context {
    fn stopped(&self) -> bool {
        self.cancel.load(Relaxed) || self.handle.closed() || Instant::now() >= self.deadline
    }

    fn check(&self) -> mlua::Result<()> {
        if self.cancel.load(Relaxed) {
            fail(STOPPED)
        } else if self.handle.closed() {
            fail("Stopped: the game is not connected anymore.")
        } else if Instant::now() >= self.deadline {
            fail(format!(
                "Stopped after the time limit of {} s.",
                self.limit.as_secs()
            ))
        } else {
            Ok(())
        }
    }

    fn read<const N: usize>(&self, address: u64) -> mlua::Result<[u8; N]> {
        let mut bytes = [0; N];
        self.handle.read(address, &mut bytes).map_err(error)?;
        Ok(bytes)
    }

    fn write(&self, address: u64, bytes: &[u8]) -> mlua::Result<()> {
        self.check()?;
        self.handle.write(address, bytes).map_err(error)
    }

    fn resolve(&self, path: &PointerPath) -> Result<u64, String> {
        let target = self.handle.target()?;
        path.resolve(target, &self.handle.modules(), true)
            .map_err(|e| e.to_string())
    }
}

fn error(text: impl ToString) -> mlua::Error {
    mlua::Error::runtime(text.to_string())
}

fn fail<T>(text: impl ToString) -> mlua::Result<T> {
    Err(error(text))
}

fn address(value: i64) -> mlua::Result<u64> {
    u64::try_from(value)
        .ok()
        .filter(|a| *a > 0)
        .ok_or_else(|| error("An address is a positive whole number."))
}

/// The search's name of a type.
fn kind(name: Option<&str>) -> mlua::Result<&'static str> {
    let Some(name) = name else { return Ok("Int") };
    TYPES
        .iter()
        .find(|(short, long)| short.eq_ignore_ascii_case(name) || long.eq_ignore_ascii_case(name))
        .map(|(_, long)| *long)
        .ok_or_else(|| {
            error(format!(
                "Unknown type {name}. Use i32, i64, f32, f64, i16, u8 or tagged."
            ))
        })
}

fn short(kind: &str) -> &str {
    TYPES
        .iter()
        .find(|(_, long)| *long == kind)
        .map_or(kind, |(short, _)| short)
}

fn whole(value: &Value) -> mlua::Result<i64> {
    match value {
        Value::Integer(n) => Ok(*n),
        Value::Number(n) if n.fract() == 0. && n.abs() <= 9_007_199_254_740_992. => Ok(*n as i64),
        other => fail(format!(
            "Expected a whole number, got {}.",
            other.type_name()
        )),
    }
}

fn number(value: &Value) -> mlua::Result<f64> {
    let number = match value {
        Value::Integer(n) => *n as f64,
        Value::Number(n) => *n,
        other => return fail(format!("Expected a number, got {}.", other.type_name())),
    };
    if number.is_finite() {
        Ok(number)
    } else {
        fail("The number must be finite.")
    }
}

/// Integers of any size and signedness. Returns the bytes to write.
fn integer(name: &str, value: &Value) -> mlua::Result<Vec<u8>> {
    let n = whole(value)?;
    let range = |low: i64, high: i64| {
        if (low..=high).contains(&n) {
            Ok(n)
        } else {
            fail(format!("{n} does not fit {name}."))
        }
    };
    Ok(match name {
        "i8" => vec![range(i8::MIN.into(), i8::MAX.into())? as u8],
        "u8" => vec![range(0, u8::MAX.into())? as u8],
        "i16" => (range(i16::MIN.into(), i16::MAX.into())? as i16)
            .to_le_bytes()
            .into(),
        "u16" => (range(0, u16::MAX.into())? as u16).to_le_bytes().into(),
        "i32" => (range(i32::MIN.into(), i32::MAX.into())? as i32)
            .to_le_bytes()
            .into(),
        "u32" => (range(0, u32::MAX.into())? as u32).to_le_bytes().into(),
        "i64" => n.to_le_bytes().into(),
        _ => return fail(format!("Unknown integer type {name}.")),
    })
}

fn integer_size(name: &str) -> mlua::Result<usize> {
    Ok(match name {
        "i8" | "u8" => 1,
        "i16" | "u16" => 2,
        "i32" | "u32" => 4,
        "i64" => 8,
        _ => return fail(format!("Unknown integer type {name}.")),
    })
}

/// A value of one of the search's types.
fn encode(kind: &str, value: &Value) -> mlua::Result<Vec<u8>> {
    match kind {
        "Float" => {
            let f = number(value)? as f32;
            if f.is_finite() {
                Ok(f.to_le_bytes().into())
            } else {
                fail("The number does not fit f32.")
            }
        }
        "Double" => Ok(number(value)?.to_le_bytes().into()),
        "Tagged" => {
            let n = i32::try_from(whole(value)?)
                .ok()
                .and_then(|n| n.checked_mul(2))
                .ok_or_else(|| error("The number does not fit a tagged value."))?;
            Ok((n + 1).to_le_bytes().into())
        }
        other => integer(short(other), value),
    }
}

fn decode(kind: &str, bytes: &[u8]) -> Value {
    let mut all = [0; 8];
    all[..bytes.len()].copy_from_slice(bytes);
    let low = u32::from_le_bytes(all[..4].try_into().unwrap());
    match kind {
        "Float" => Value::Number(f32::from_bits(low).into()),
        "Double" => Value::Number(f64::from_le_bytes(all)),
        "Long" => Value::Integer(i64::from_le_bytes(all)),
        "Int" => Value::Integer((low as i32).into()),
        "Tagged" => Value::Integer((low as i32 >> 1).into()),
        "Short" => Value::Integer((low as u16 as i16).into()),
        _ => Value::Integer(all[0].into()),
    }
}

/// A value of a scan result, as a number.
fn parsed(text: &str) -> Value {
    text.parse::<i64>()
        .map(Value::Integer)
        .or_else(|_| text.parse::<f64>().map(Value::Number))
        .unwrap_or(Value::Nil)
}

/// The text which the memory search understands.
fn text(value: &Value) -> mlua::Result<String> {
    match value {
        Value::Nil => Ok(String::new()),
        Value::Integer(n) => Ok(n.to_string()),
        Value::Number(n) => Ok(n.to_string()),
        other => fail(format!("Expected a number, got {}.", other.type_name())),
    }
}

/// A pointer path in a script.
#[derive(Clone)]
struct LuaPath {
    path: PointerPath,
    kind: &'static str,
    label: String,
    context: Context,
}

impl UserData for LuaPath {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("module", |_, p| Ok(p.path.module.clone()));
        fields.add_field_method_get("base", |_, p| Ok(p.path.base as i64));
        fields.add_field_method_get("offsets", |_, p| Ok(p.path.offsets.clone()));
        fields.add_field_method_get("type", |_, p| Ok(short(p.kind)));
        fields.add_field_method_get("label", |_, p| Ok(p.label.clone()));
        fields.add_field_method_get("stable", |_, p| Ok(p.path.stable()));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method("__tostring", |_, p, ()| Ok(p.path.describe()));
        methods.add_method("validate", |_, p, ()| match p.path.validate() {
            Ok(()) => Ok((true, None)),
            Err(e) => Ok((false, Some(e))),
        });
        methods.add_method("resolve", |_, p, ()| resolved(p));
        methods.add_method("read", |_, p, ()| {
            let address = p.context.resolve(&p.path).map_err(error)?;
            let mut bytes = vec![0; pointer::kind_size(p.kind)];
            p.context.handle.read(address, &mut bytes).map_err(error)?;
            Ok(decode(p.kind, &bytes))
        });
        methods.add_method("write", |_, p, value: Value| {
            let bytes = encode(p.kind, &value)?;
            // Only through a path which leads somewhere right now.
            let address = p.context.resolve(&p.path).map_err(error)?;
            p.context.write(address, &bytes)
        });
    }
}

fn resolved(path: &LuaPath) -> mlua::Result<(Option<i64>, Option<String>)> {
    Ok(match path.context.resolve(&path.path) {
        Ok(address) => (Some(address as i64), None),
        Err(e) => (None, Some(e)),
    })
}

fn make_path(context: &Context, value: Value) -> mlua::Result<LuaPath> {
    let mut label = String::new();
    let mut kind_name = "Int";
    let path = match value {
        Value::String(saved) => PointerPath::decode(&saved.to_str()?)
            .ok_or_else(|| error("This is not a saved pointer path."))?,
        Value::Table(table) => {
            label = table.get::<Option<String>>("label")?.unwrap_or_default();
            kind_name = kind(table.get::<Option<String>>("type")?.as_deref())?;
            let module: Option<String> = table.get("module")?;
            let base = table
                .get::<Option<i64>>("base")?
                .and_then(|b| u64::try_from(b).ok())
                .ok_or_else(|| error("A path needs a base which is not negative."))?;
            let offsets = table
                .get::<Option<Vec<i64>>>("offsets")?
                .unwrap_or_default();
            let modules = context.handle.modules();
            let found = module.as_deref().and_then(|n| pointer::module(&modules, n));
            PointerPath {
                width: context.handle.width(),
                module_stamp: found.map_or(0, |m| m.stamp),
                module,
                base,
                offsets,
            }
        }
        _ => return fail("A path is a table or the text of a saved path."),
    };
    path.validate().map_err(error)?;
    Ok(LuaPath {
        path,
        kind: kind_name,
        label,
        context: context.clone(),
    })
}

/// A pointer scan or rescan on a thread of its own.
struct Task {
    control: Arc<Control>,
    result: Arc<Mutex<Option<Result<Outcome, String>>>>,
    kind: &'static str,
    context: Context,
}

impl Drop for Task {
    fn drop(&mut self) {
        self.control.cancel.store(true, Relaxed);
    }
}

impl Task {
    fn start(
        context: &Context,
        kind: &'static str,
        work: impl FnOnce(&Handle, &Control) -> Result<Outcome, String> + Send + 'static,
    ) -> mlua::Result<Self> {
        if context.tasks.fetch_add(1, Relaxed) >= TASKS {
            context.tasks.fetch_sub(1, Relaxed);
            return fail("Too many scans at once. Wait for one to finish.");
        }
        let control = Arc::new(Control::default());
        let result = Arc::new(Mutex::new(None));
        let (handle, tasks) = (context.handle.clone(), context.tasks.clone());
        let (shared, out) = (control.clone(), result.clone());
        thread::spawn(move || {
            let found = work(&handle, &shared);
            tasks.fetch_sub(1, Relaxed);
            *out.lock().unwrap() = Some(found);
        });
        Ok(Self {
            control,
            result,
            kind,
            context: context.clone(),
        })
    }
}

impl UserData for Task {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("done", |_, t, ()| Ok(t.result.lock().unwrap().is_some()));
        methods.add_method("progress", |_, t, ()| Ok(t.control.progress.load(Relaxed)));
        methods.add_method("cancel", |_, t, ()| {
            t.control.cancel.store(true, Relaxed);
            Ok(())
        });
        // The paths and the warnings.
        methods.add_method("wait", |lua, t, ()| {
            loop {
                if let Some(result) = &*t.result.lock().unwrap() {
                    let outcome = result.as_ref().map_err(error)?;
                    let paths = lua.create_table()?;
                    for path in &outcome.paths {
                        paths.push(LuaPath {
                            path: path.clone(),
                            kind: t.kind,
                            label: String::new(),
                            context: t.context.clone(),
                        })?;
                    }
                    return Ok((paths, outcome.warnings.clone()));
                }
                t.context.check()?;
                thread::sleep(Duration::from_millis(10));
            }
        });
    }
}

fn settings(options: Option<Table>) -> mlua::Result<Settings> {
    let mut settings = Settings::default();
    let Some(options) = options else {
        return Ok(settings);
    };
    for pair in options.pairs::<String, Value>() {
        let (name, value) = pair?;
        let count =
            || usize::try_from(whole(&value)?).map_err(|_| error(format!("{name} is negative.")));
        match name.as_str() {
            "depth" => settings.depth = count()?,
            "maxOffset" => settings.max_offset = count()? as u64,
            "maxNegative" => settings.max_negative = count()? as u64,
            "alignment" => settings.alignment = count()? as u64,
            "maxResults" => settings.max_results = count()?,
            "memoryMB" => settings.memory_mb = count()?,
            "maxNodes" => settings.max_nodes = count()?,
            "unstable" => settings.unstable = matches!(value, Value::Boolean(true)),
            "modules" => match &value {
                Value::Table(list) => {
                    settings.modules = list.sequence_values().collect::<mlua::Result<_>>()?;
                }
                _ => return fail("modules is a list of names."),
            },
            _ => return fail(format!("Unknown option {name}.")),
        }
    }
    settings.check().map_err(error)?;
    Ok(settings)
}

fn listed(lua: &Lua, entry: Listed) -> mlua::Result<Table> {
    let table = lua.create_table()?;
    table.set("id", entry.id)?;
    table.set("label", entry.label)?;
    table.set("type", short(&entry.kind))?;
    table.set("value", entry.value.as_deref().map_or(Value::Nil, parsed))?;
    table.set("frozen", entry.frozen)?;
    Ok(table)
}

/// The `uc` table of a script.
fn api(lua: &Lua, context: &Context) -> mlua::Result<Table> {
    let uc = lua.create_table()?;
    macro_rules! add {
        ($name:literal, |$lua:ident, $context:ident, $args:tt : $type:ty| $body:block) => {{
            let $context = context.clone();
            uc.set($name, lua.create_function(move |$lua, $args: $type| $body)?)?;
        }};
    }

    add!("log", |_lua, c, args: MultiValue| {
        c.check()?;
        let parts: mlua::Result<Vec<String>> = args.iter().map(|v| v.to_string()).collect();
        c.console.push(false, parts?.join("\t"));
        Ok(())
    });
    add!("sleep", |_lua, c, ms: u64| {
        let end = Instant::now() + Duration::from_millis(ms.min(3_600_000));
        loop {
            c.check()?;
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            thread::sleep(left.min(Duration::from_millis(20)));
        }
    });
    add!("getAttachedProcess", |lua, c, _: ()| {
        if !c.handle.open() {
            return Ok(Value::Nil);
        }
        let table = lua.create_table()?;
        table.set("name", c.handle.program())?;
        table.set("pointerSize", c.handle.width())?;
        Ok(Value::Table(table))
    });
    add!("getModules", |lua, c, _: ()| {
        c.check()?;
        let list = lua.create_table()?;
        for module in c.handle.modules().iter() {
            let table = lua.create_table()?;
            table.set("name", module.name.as_str())?;
            table.set("base", module.range.start as i64)?;
            table.set("size", (module.range.end - module.range.start) as i64)?;
            list.push(table)?;
        }
        Ok(list)
    });
    add!(
        "resolveModuleAddress",
        |_lua, c, args: (String, Option<i64>)| {
            let (name, offset) = args;
            let modules = c.handle.modules();
            let module = pointer::module(&modules, &name)
                .ok_or_else(|| error(format!("{name} is not loaded.")))?;
            module
                .range
                .start
                .checked_add_signed(offset.unwrap_or(0))
                .filter(|a| module.range.contains(a))
                .map(|a| a as i64)
                .ok_or_else(|| error(format!("The offset lies outside of {name}.")))
        }
    );
    add!("readInteger", |_lua, c, args: (i64, Option<String>)| {
        let (at, name) = args;
        let name = name.unwrap_or_else(|| "i32".into());
        let size = integer_size(&name)?;
        let mut bytes = [0; 8];
        c.handle
            .read(address(at)?, &mut bytes[..size])
            .map_err(error)?;
        let shift = 64 - 8 * size as u32;
        let raw = u64::from_le_bytes(bytes);
        Ok(if name.starts_with('i') {
            (raw << shift) as i64 >> shift
        } else {
            raw as i64
        })
    });
    add!(
        "writeInteger",
        |_lua, c, args: (i64, Value, Option<String>)| {
            let (at, value, name) = args;
            let bytes = integer(name.as_deref().unwrap_or("i32"), &value)?;
            c.write(address(at)?, &bytes)
        }
    );
    add!("readFloat", |_lua, c, at: i64| {
        Ok(f64::from(f32::from_le_bytes(c.read(address(at)?)?)))
    });
    add!("writeFloat", |_lua, c, args: (i64, Value)| {
        c.write(address(args.0)?, &encode("Float", &args.1)?)
    });
    add!("readDouble", |_lua, c, at: i64| {
        Ok(f64::from_le_bytes(c.read(address(at)?)?))
    });
    add!("writeDouble", |_lua, c, args: (i64, Value)| {
        c.write(address(args.0)?, &encode("Double", &args.1)?)
    });
    add!("readPointer", |_lua, c, at: i64| {
        let width = usize::from(c.handle.width());
        let mut bytes = [0; 8];
        c.handle
            .read(address(at)?, &mut bytes[..width])
            .map_err(error)?;
        let value = c
            .handle
            .target()
            .map_err(error)?
            .strip(u64::from_le_bytes(bytes));
        Ok(value as i64)
    });
    add!("readBytes", |_lua, c, args: (i64, usize)| {
        let (at, count) = args;
        if count > BLOCK {
            return fail("At most 65536 bytes at once.");
        }
        let mut bytes = vec![0; count];
        c.handle.read(address(at)?, &mut bytes).map_err(error)?;
        Ok(bytes)
    });
    add!("writeBytes", |_lua, c, args: (i64, Value)| {
        let (at, value) = args;
        let bytes: Vec<u8> = match value {
            Value::String(text) => text.as_bytes().to_vec(),
            Value::Table(list) if list.raw_len() <= BLOCK => list
                .sequence_values::<Value>()
                .map(|v| Ok(integer("u8", &v?)?[0]))
                .collect::<mlua::Result<_>>()?,
            _ => return fail("Bytes are a string or a list of numbers."),
        };
        if bytes.len() > BLOCK {
            return fail("At most 65536 bytes at once.");
        }
        c.write(address(at)?, &bytes)
    });
    add!("readString", |lua,
                        c,
                        args: (
        i64,
        Option<usize>,
        Option<String>
    )| {
        let (at, max, encoding) = args;
        let max = max.unwrap_or(256);
        if max > BLOCK {
            return fail("At most 65536 bytes at once.");
        }
        let at = address(at)?;
        let mut bytes = vec![0; max];
        // The text can end shortly before memory which cannot be read.
        let read = c.handle.target().map_err(error)?.read(at, &mut bytes);
        if read == 0 && max > 0 {
            return fail(format!("Cannot read at {at:X}."));
        }
        bytes.truncate(read);
        match encoding.as_deref().unwrap_or("utf8") {
            "utf8" => {
                let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
                lua.create_string(&bytes[..end])
            }
            "utf16" => {
                let units: Vec<u16> = bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|b| u16::from_le_bytes(*b))
                    .take_while(|u| *u != 0)
                    .collect();
                lua.create_string(String::from_utf16_lossy(&units))
            }
            other => fail(format!("Unknown encoding {other}. Use utf8 or utf16.")),
        }
    });
    add!("writeString", |_lua,
                         c,
                         args: (
        i64,
        mlua::String,
        Option<String>
    )| {
        let (at, value, encoding) = args;
        let bytes: Vec<u8> = match encoding.as_deref().unwrap_or("utf8") {
            "utf8" => value.as_bytes().iter().copied().chain([0]).collect(),
            "utf16" => value
                .to_str()?
                .encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect(),
            other => return fail(format!("Unknown encoding {other}. Use utf8 or utf16.")),
        };
        if bytes.len() > BLOCK {
            return fail("At most 65536 bytes at once.");
        }
        c.write(address(at)?, &bytes)
    });
    add!("pointerPath", |_lua, c, value: Value| {
        make_path(&c, value)
    });
    add!("resolvePointerPath", |_lua, c, value: Value| {
        match value {
            Value::UserData(path) => resolved(&*path.borrow::<LuaPath>()?),
            other => resolved(&make_path(&c, other)?),
        }
    });
    add!("scanPointers", |_lua, c, args: (i64, Option<Table>)| {
        c.check()?;
        let at = address(args.0)?;
        let kind_name = match &args.1 {
            Some(options) => kind(options.get::<Option<String>>("type")?.as_deref())?,
            None => "Int",
        };
        if let Some(options) = &args.1 {
            options.set("type", Value::Nil)?;
        }
        let settings = settings(args.1)?;
        Task::start(&c, kind_name, move |handle, control| {
            pointer::scan(handle.target()?, at, &settings, control)
        })
    });
    add!(
        "rescanPointers",
        |_lua, c, args: (Vec<mlua::AnyUserData>, i64)| {
            c.check()?;
            let at = address(args.1)?;
            let mut kind_name = "Int";
            let mut paths = Vec::new();
            for value in &args.0 {
                let path = value.borrow::<LuaPath>()?;
                kind_name = path.kind;
                paths.push(path.path.clone());
            }
            Task::start(&c, kind_name, move |handle, control| {
                let paths = pointer::rescan(handle.target()?, &paths, at, control)
                    .ok_or_else(|| STOPPED.to_owned())?;
                Ok(Outcome {
                    paths,
                    warnings: Vec::new(),
                })
            })
        }
    );
    add!("scanValue", |_lua, c, args: (Value, Option<String>)| {
        c.check()?;
        let (value, type_name) = args;
        let kind = match type_name.as_deref() {
            Some("all") => "All",
            other => kind(other)?,
        };
        let request = Request::Scan {
            kind: kind.into(),
            text: text(&value)?,
        };
        let answer = c.handle.scan(request, &|| c.stopped()).map_err(error)?;
        Ok(answer.count)
    });
    add!("nextScan", |_lua, c, args: (Option<String>, Value)| {
        c.check()?;
        let request = Request::Next {
            compare: args.0.unwrap_or_else(|| "exact".into()),
            text: text(&args.1)?,
        };
        let answer = c.handle.scan(request, &|| c.stopped()).map_err(error)?;
        Ok(answer.count)
    });
    add!("getScanResults", |lua, c, limit: Option<usize>| {
        c.check()?;
        let request = Request::Results {
            limit: limit.unwrap_or(100).min(10_000),
        };
        let answer = c.handle.scan(request, &|| c.stopped()).map_err(error)?;
        let list = lua.create_table()?;
        for found in answer.found {
            let table = lua.create_table()?;
            table.set("address", found.address as i64)?;
            table.set("type", short(found.kind))?;
            table.set("value", parsed(&found.value))?;
            list.push(table)?;
        }
        Ok(list)
    });
    add!("addAddress", |_lua, c, table: Table| {
        c.check()?;
        let mut label = table.get::<Option<String>>("label")?.unwrap_or_default();
        let mut kind_name = table
            .get::<Option<String>>("type")?
            .map(|t| kind(Some(&t)))
            .transpose()?;
        let place = if let Some(path) = table.get::<Option<mlua::AnyUserData>>("path")? {
            let path = path.borrow::<LuaPath>()?;
            kind_name = kind_name.or(Some(path.kind));
            if label.is_empty() {
                label.clone_from(&path.label);
            }
            Place::Path(path.path.clone())
        } else {
            Place::Address(address(table.get::<Option<i64>>("address")?.unwrap_or(0))?)
        };
        if label.len() > 64 {
            return fail("A label has at most 64 bytes.");
        }
        let request = ListRequest::Add {
            place,
            kind: kind_name.unwrap_or("Int").into(),
            label,
        };
        match c.list.request(request, &|| c.stopped()).map_err(error)? {
            ListReply::Added(id) => Ok(id),
            _ => fail("Unexpected answer."),
        }
    });
    add!("removeAddress", |_lua, c, id: String| {
        c.check()?;
        c.list
            .request(ListRequest::Remove { id }, &|| c.stopped())
            .map_err(error)?;
        Ok(())
    });
    add!("getAddresses", |lua, c, _: ()| {
        c.check()?;
        let ListReply::List(entries) = c
            .list
            .request(ListRequest::List, &|| c.stopped())
            .map_err(error)?
        else {
            return fail("Unexpected answer.");
        };
        let list = lua.create_table()?;
        for entry in entries {
            list.push(listed(lua, entry)?)?;
        }
        Ok(list)
    });
    add!("setFrozen", |_lua, c, args: (String, bool, Value)| {
        c.check()?;
        let (id, frozen, value) = args;
        let value = match value {
            Value::Nil => None,
            other => Some(text(&other)?),
        };
        let request = ListRequest::Freeze { id, frozen, value };
        c.list.request(request, &|| c.stopped()).map_err(error)?;
        Ok(())
    });
    Ok(uc)
}

/// Keeps a script from catching the request to stop, and from code which runs
/// while Lua cannot be interrupted.
const PRELUDE: &str = r#"
local check = ...
local pcall_, xpcall_, resume_, setmetatable_ = pcall, xpcall, coroutine.resume, setmetatable
local rawget_, type_, error_ = rawget, type, error
local function after(...) check() return ... end
pcall = function(...) return after(pcall_(...)) end
xpcall = function(...) return after(xpcall_(...)) end
coroutine.resume = function(...) return after(resume_(...)) end
setmetatable = function(object, meta)
  if type_(meta) == "table" and rawget_(meta, "__gc") ~= nil then
    error_("__gc is not available in scripts.", 2)
  end
  return setmetatable_(object, meta)
end
load, loadfile, dofile, require, collectgarbage = nil, nil, nil, nil, nil
string.dump = nil
"#;

fn execute(context: &Context, code: &str) -> mlua::Result<()> {
    let libraries =
        StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::UTF8 | StdLib::COROUTINE;
    let lua = Lua::new_with(libraries, LuaOptions::default())?;
    lua.set_memory_limit(MEMORY)?;
    let check = context.clone();
    let hook = move |_: &Lua, _: &mlua::Debug| {
        check.check()?;
        Ok(VmState::Continue)
    };
    let triggers = HookTriggers::new().every_nth_instruction(1000);
    // For the main thread and every coroutine. `set_hook` would replace it.
    lua.set_global_hook(triggers, hook)?;
    let check = context.clone();
    let check = lua.create_function(move |_, ()| check.check())?;
    lua.load(PRELUDE).set_name("=setup").call::<()>(check)?;
    let uc = api(&lua, context)?;
    lua.globals()
        .set("print", uc.get::<mlua::Function>("log")?)?;
    lua.globals().set("uc", uc)?;
    lua.load(code)
        .set_name("=script")
        .set_mode(mlua::ChunkMode::Text)
        .exec()
}

/// The message with the line in the script.
fn explain(error: &mlua::Error) -> String {
    match error {
        mlua::Error::CallbackError { traceback, cause } => {
            let cause = explain(cause);
            let line = traceback.find("script:").and_then(|at| {
                let rest = &traceback[at + 7..];
                rest[..rest.find(':')?].parse::<u32>().ok()
            });
            match line {
                Some(line) if !cause.starts_with("script:") => format!("script:{line}: {cause}"),
                _ => cause,
            }
        }
        mlua::Error::RuntimeError(text) => text
            .split("\nstack traceback:")
            .next()
            .unwrap_or_default()
            .to_owned(),
        mlua::Error::SyntaxError { message, .. } => message.clone(),
        other => other.to_string(),
    }
}

/// Runs a script. `changed` is called when the console has news.
pub fn start(
    code: String,
    handle: Arc<Handle>,
    list: Arc<dyn AddressList>,
    console: Arc<Console>,
    limit: Duration,
    changed: impl Fn() + Send + 'static,
) -> io::Result<Run> {
    if code.len() > MAX_CODE {
        return Err(io::Error::other("The script is longer than 256 KiB."));
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicBool::new(false));
    let context = Context {
        handle,
        list,
        console,
        cancel: cancel.clone(),
        deadline: Instant::now() + limit,
        limit,
        tasks: Default::default(),
    };
    let finished = done.clone();
    thread::Builder::new().name("lua".into()).spawn(move || {
        let result = if context.handle.open() {
            execute(&context, &code)
        } else {
            fail("Connect to the game first.")
        };
        match result {
            Ok(()) => context.console.push(false, "Script finished.".into()),
            Err(e) => context.console.push(true, explain(&e)),
        }
        finished.store(true, Relaxed);
        changed();
    })?;
    Ok(Run { cancel, done })
}

const FORMAT: &str = "universalcheats-script";

/// A script in a file.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Script {
    format: String,
    version: u32,
    pub name: String,
    pub code: String,
}

/// Whether a name can be used for a file.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || " -_".contains(c))
        && name.trim() == name
}

impl Script {
    pub fn new(name: &str, code: &str) -> Self {
        Self {
            format: FORMAT.into(),
            version: 1,
            name: name.into(),
            code: code.into(),
        }
    }

    pub fn save(&self, folder: &Path) -> io::Result<()> {
        if !valid_name(&self.name) {
            return Err(io::Error::other(
                "Use letters, digits, spaces, - and _ for the name.",
            ));
        }
        if self.code.len() > MAX_CODE {
            return Err(io::Error::other("The script is longer than 256 KiB."));
        }
        std::fs::create_dir_all(folder)?;
        let mut file = tempfile::NamedTempFile::new_in(folder)?;
        serde_json::to_writer_pretty(&mut file, self)?;
        file.persist(folder.join(format!("{}.json", self.name)))?;
        Ok(())
    }

    pub fn load(file: &Path) -> io::Result<Self> {
        // Escaping can take several bytes for one.
        const MOST: u64 = 6 * MAX_CODE as u64 + 1024;
        let mut bytes = Vec::new();
        std::fs::File::open(file)?
            .take(MOST + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MOST {
            return Err(io::Error::other("The file is too large."));
        }
        let script: Self = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
        if script.format != FORMAT
            || script.version != 1
            || script.code.len() > MAX_CODE
            || !valid_name(&script.name)
        {
            return Err(io::Error::other("This is not a script of this version."));
        }
        Ok(script)
    }

    /// Names of the saved scripts in a folder.
    pub fn saved(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                let name = name.strip_suffix(".json")?;
                valid_name(name).then(|| name.to_owned())
            })
            .collect();
        names.sort();
        names
    }
}

#[cfg(test)]
#[path = "script_tests.rs"]
mod tests;
