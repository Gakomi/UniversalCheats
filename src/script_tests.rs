use super::*;
use crate::bridges::pointer::{Target, tests::Fake};

/// A list in memory.
#[derive(Default)]
struct List(Mutex<Vec<Listed>>);

impl AddressList for List {
    fn request(&self, request: ListRequest, _: &dyn Fn() -> bool) -> Result<ListReply, String> {
        let mut list = self.0.lock().unwrap();
        Ok(match request {
            ListRequest::Add { place, kind, label } => {
                let id = match place {
                    Place::Address(address) => format!("{address:x} {kind}"),
                    Place::Path(path) => path.encode(),
                };
                list.push(Listed {
                    id: id.clone(),
                    label,
                    kind,
                    value: None,
                    frozen: false,
                });
                ListReply::Added(id)
            }
            ListRequest::Remove { id } => {
                list.retain(|e| e.id != id);
                ListReply::Done
            }
            ListRequest::List => ListReply::List(list.clone()),
            ListRequest::Freeze { id, frozen, .. } => {
                let entry = list.iter_mut().find(|e| e.id == id).ok_or("unknown")?;
                entry.frozen = frozen;
                ListReply::Done
            }
        })
    }
}

fn fake() -> Arc<Fake> {
    Arc::new(Fake::new(8, 0x40_0000, 0x1200_0000))
}

fn wait(run: &Run) {
    let start = Instant::now();
    while run.running() {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "the script hangs"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

fn begin(code: &str, handle: &Arc<Handle>, list: &Arc<List>, limit: u64) -> (Run, Arc<Console>) {
    let console = Arc::new(Console::default());
    let run = start(
        code.into(),
        handle.clone(),
        list.clone(),
        console.clone(),
        Duration::from_secs(limit),
        || (),
    )
    .unwrap();
    (run, console)
}

/// The output of a script, and its error if it failed.
fn output(code: &str, handle: &Arc<Handle>) -> (Vec<String>, Option<String>) {
    let (run, console) = begin(code, handle, &Default::default(), 300);
    let start = Instant::now();
    wait(&run);
    eprintln!("TOOK {:?}", start.elapsed());
    let mut lines = console.lines();
    let (failed, last) = lines.pop().unwrap();
    (
        lines.into_iter().map(|(_, line)| line).collect(),
        failed.then_some(last),
    )
}

fn run_ok(code: &str, fake: &Arc<Fake>) -> Vec<String> {
    let (lines, error) = output(code, &Handle::test(fake.clone()));
    assert_eq!(error, None, "{lines:?}");
    lines
}

fn error_of(code: &str, fake: &Arc<Fake>) -> String {
    output(code, &Handle::test(fake.clone())).1.expect(code)
}

#[test]
fn values_of_all_types_are_read_and_written() {
    let fake = fake();
    let lines = run_ok(
        &format!(
            r#"
local a = {}
print(uc.readInteger(a), uc.readInteger(a, "u8"), uc.readInteger(a, "u16"))
uc.writeInteger(a, -2)
print(uc.readInteger(a), uc.readInteger(a, "u32"), uc.readInteger(a, "i8"))
uc.writeFloat(a, 1.5); print(uc.readFloat(a))
uc.writeDouble(a, 2.25); print(uc.readDouble(a))
uc.writeInteger(a, 1 << 40, "i64"); print(uc.readInteger(a, "i64"))
uc.writeBytes(a, {{1, 2, 3}}); local b = uc.readBytes(a, 3); print(b[1], b[2], b[3])
uc.writeString(a, "héllo"); print(uc.readString(a))
uc.writeString(a, "hé", "utf16"); print(uc.readString(a, 32, "utf16"))
local m = uc.getModules()[1]
print(m.name, m.base, m.size, uc.resolveModuleAddress("GAME.EXE", 256))
print(uc.getAttachedProcess().pointerSize, uc.readPointer(m.base + 256))
"#,
            fake.gold()
        ),
        &fake,
    );
    assert_eq!(
        lines,
        [
            "500\t244\t500",
            "-2\t4294967294\t-2",
            "1.5",
            "2.25",
            "1099511627776",
            "1\t2\t3",
            "héllo",
            "hé",
            "game.exe\t4194304\t8192\t4194560",
            "8\t301990400",
        ]
    );
}

#[test]
fn pointer_paths_scans_and_the_address_list() {
    let fake = fake();
    let list = Arc::new(List::default());
    let handle = Handle::test(fake.clone());
    let (run, console) = begin(
        r#"
local gold = uc.resolveModuleAddress("game.exe")
local path = uc.pointerPath{module="game.exe", base=256, offsets={32, 72}, label="Gold"}
assert(path:validate())
local address = uc.resolvePointerPath(path)
print(address, path:read(), tostring(path))
path:write(900)
print(path:read())
local task = uc.scanPointers(address, {depth=3, maxOffset=256})
local paths, warnings = task:wait()
print(task:done(), task:progress(), #paths, #warnings, paths[1])
local kept = uc.rescanPointers(paths, address):wait()
print(#kept)
local id = uc.addAddress{path=path}
uc.addAddress{address=address, type="i32", label="Raw"}
uc.setFrozen(id, true)
for _, e in ipairs(uc.getAddresses()) do print(e.label, e.type, e.frozen) end
uc.removeAddress(id)
print(#uc.getAddresses())
local broken = uc.pointerPath{module="game.exe", base=1280, offsets={0}}
print(broken:resolve())
broken:write(1)
"#,
        &handle,
        &list,
        30,
    );
    wait(&run);
    let lines: Vec<_> = console.lines();
    let text: Vec<&str> = lines.iter().map(|(_, l)| l.as_str()).collect();
    let described = "game.exe+100 → +20 → +48";
    assert_eq!(
        text,
        [
            format!("{}\t500\t{described}", fake.gold()).as_str(),
            "900",
            format!("true\t100\t1\t0\t{described}").as_str(),
            "1",
            "Gold\ti32\ttrue",
            "Raw\ti32\tfalse",
            "1",
            "nil\tStep 1: the pointer is empty.",
            "script:22: Step 1: the pointer is empty.",
        ]
    );
    // Nothing was written through the broken path.
    assert_eq!(*fake.writes.lock().unwrap(), 1);
}

#[test]
fn errors_name_the_line() {
    let fake = fake();
    assert!(error_of("local a =", &fake).starts_with("script:1:"));
    assert!(error_of("\nerror('boom')", &fake).starts_with("script:2: boom"));
    for (code, part) in [
        ("\n\nuc.readInteger(16)", "Cannot read 4 bytes"),
        ("\n\nuc.readInteger(-1)", "positive"),
        ("\n\nuc.writeInteger(100, 'x')", "whole number"),
        ("\n\nuc.writeInteger(100, 300, 'u8')", "does not fit"),
        ("\n\nuc.writeFloat(100, 0/0)", "finite"),
        ("\n\nuc.readInteger(100, 'i128')", "Unknown integer type"),
        ("\n\nuc.scanPointers(100, {depth=50})", "depth"),
        ("\n\nuc.readBytes(100, 1000000)", "65536"),
    ] {
        let error = error_of(code, &fake);
        assert!(
            error.starts_with("script:3:") && error.contains(part),
            "{code} -> {error}"
        );
    }
}

#[test]
fn there_is_no_way_out_of_the_script() {
    let lines = run_ok(
        "print(io, os, package, debug, require, load, loadfile, dofile, string.dump)\n\
         print(pcall(setmetatable, {}, {__gc = function() end}))",
        &fake(),
    );
    assert_eq!(lines[0], ["nil"; 9].join("\t"));
    assert!(lines[1].starts_with("false"), "{lines:?}");
    let error = error_of(
        "local t = {} while true do t[#t+1] = string.rep('x', 1<<20) .. #t end",
        &fake(),
    );
    assert!(error.contains("memory"), "{error}");
}

#[test]
fn endless_scripts_stop_at_the_limit_and_on_request() {
    let handle = Handle::test(fake());
    let list = Arc::new(List::default());
    for code in [
        "while true do end",
        "while true do pcall(function() while true do end end) end",
        "local c = coroutine.create(function() while true do end end) \
         while true do coroutine.resume(c) c = coroutine.create(function() while true do end end) end",
        "coroutine.wrap(function() while true do end end)()",
        "while true do uc.sleep(100000) end",
    ] {
        let (run, console) = begin(code, &handle, &list, 1);
        wait(&run);
        let last = console.lines().pop().unwrap();
        assert!(last.0 && last.1.contains("time limit"), "{code}: {last:?}");
        let (run, console) = begin(code, &handle, &list, 60);
        thread::sleep(Duration::from_millis(100));
        assert!(run.running(), "{code}: {:?}", console.lines());
        run.stop();
        wait(&run);
        assert!(console.lines().pop().unwrap().1.contains("Stopped."));
    }
}

#[test]
fn nothing_is_written_after_the_game_is_gone() {
    let fake = fake();
    let handle = Handle::test(fake.clone());
    let code = format!(
        "uc.writeInteger({0}, 1) while true do pcall(uc.writeInteger, {0}, 2) end",
        fake.gold()
    );
    let (run, console) = begin(&code, &handle, &Default::default(), 30);
    thread::sleep(Duration::from_millis(100));
    fake.running.store(false, Relaxed);
    thread::sleep(Duration::from_millis(50));
    let written = *fake.writes.lock().unwrap();
    thread::sleep(Duration::from_millis(100));
    assert_eq!(*fake.writes.lock().unwrap(), written);
    run.stop();
    wait(&run);
    drop(console);
    let error = output("uc.writeInteger(1, 1)", &handle).1.unwrap();
    assert!(error.contains("Connect to the game"), "{error}");
}

#[test]
fn a_script_uses_the_scanner_of_the_session() {
    use crate::bridges::pointer::tests::live::Game;
    let mut game = Game::start();
    let (handle, _session) = game.session();
    let (lines, error) = output(
        &format!(
            r#"
assert(uc.scanValue(1234567, "i32") > 0)
assert(uc.nextScan("unchanged") > 0)
local found
for _, r in ipairs(uc.getScanResults(10000)) do
  if r.address == {0} then found = r end
end
print(found.value, found.type)
local path = uc.scanPointers(found.address, {{depth=3, maxOffset=128}}):wait()[1]
path:write(77)
print(path:read())
"#,
            game.gold
        ),
        &handle,
    );
    assert_eq!(error, None, "{lines:?}");
    assert_eq!(lines, ["1234567\ti32", "77"]);
    game.ask("value");
    assert_eq!(game.value, 77);
    assert!(Target::alive(&game.open()));
}

#[test]
fn scripts_are_saved_with_a_version() {
    let folder = tempfile::tempdir().unwrap();
    let script = Script::new("My script", "print('ゲーム')");
    script.save(folder.path()).unwrap();
    assert_eq!(Script::saved(folder.path()), ["My script"]);
    let file = folder.path().join("My script.json");
    assert_eq!(Script::load(&file).unwrap(), script);
    for name in ["", "../up", "a/b", " x", &"a".repeat(65)] {
        assert!(Script::new(name, "").save(folder.path()).is_err(), "{name}");
    }
    let good = std::fs::read_to_string(&file).unwrap();
    for bad in [
        good.replace("\"version\": 1", "\"version\": 9"),
        "not json".into(),
        "x".repeat(2 * 1024 * 1024),
    ] {
        std::fs::write(&file, bad).unwrap();
        assert!(Script::load(&file).is_err());
    }
}

#[test]
fn the_examples_run() {
    let fake = fake();
    for code in [
        include_str!("../assets/scripts/inspect.lua"),
        include_str!("../assets/scripts/pointer_path.lua"),
    ] {
        run_ok(code, &fake);
    }
    // The second one with an address.
    let code = include_str!("../assets/scripts/pointer_path.lua").replace(
        "local address = 0",
        &format!("local address = {}", fake.gold()),
    );
    assert!(run_ok(&code, &fake).iter().any(|l| l.contains("500")));
}
