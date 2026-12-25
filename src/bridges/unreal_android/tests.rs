use super::{memory::*, names::*, objects::*, types::*};
use crate::bridges::generic_memory::remote::{Remote, tests::TOKEN};
use std::{collections::HashMap, io::Write, process::*, time::Instant};

fn adb(serial: &str, arguments: &[&str]) -> Command {
    let mut command = Command::new(std::env::var("ADB").unwrap_or("adb".into()));
    command.args(["-s", serial]).args(arguments);
    command
}

pub(super) fn game() -> (Memory, Child) {
    let serial = std::env::var("UNREAL_DEVICE").unwrap();
    let pid = std::env::var("UNREAL_PID").unwrap();
    let listener = std::net::TcpListener::bind(("127.0.0.1", 18492)).unwrap();
    assert!(
        adb(&serial, &["reverse", "tcp:18492", "tcp:18492"])
            .status()
            .unwrap()
            .success()
    );
    let command = format!("su 0 /data/local/tmp/ucagent {pid}");
    let mut agent = adb(&serial, &["shell", "-T", &command])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(agent.stdin.as_mut().unwrap(), "{TOKEN}").unwrap();
    let remote = Remote::greet(listener.accept().unwrap().0, TOKEN).unwrap();
    (
        Memory::new(Box::new(std::sync::Arc::new(remote))).unwrap(),
        agent,
    )
}

#[test]
#[ignore]
fn explore() {
    let t = Instant::now();
    let (memory, _agent) = game();
    println!(
        "{:?} wide {} {:x?}",
        t.elapsed(),
        memory.wide,
        memory.library
    );
    let t = Instant::now();
    println!(
        "symbols {:x?} {:?}",
        memory.symbols(&["JNI_OnLoad", "GUObjectArray", "GEngine", "GWorld"]),
        t.elapsed()
    );
    let t = Instant::now();
    let mut names = Names::find(&memory);
    println!("names {} {:?}", names.is_some(), t.elapsed());
    let t = Instant::now();
    let mut objects = Objects::find(&memory);
    println!("objects {} {:?}", objects.is_some(), t.elapsed());
    let (Some(names), Some(objects)) = (&mut names, &mut objects) else {
        return;
    };
    let t = Instant::now();
    objects.refresh(&memory, false);
    println!("{} objects {:?}", objects.len(), t.elapsed());
    let t = Instant::now();
    names.load(
        &memory,
        objects.iter().map(|o| o.name.0).collect::<Vec<_>>(),
    );
    println!("names {:?}", t.elapsed());
    let mut classes: HashMap<_, usize> = HashMap::new();
    for object in objects.iter() {
        *classes
            .entry(
                objects
                    .get(object.class)
                    .map(|c| names.get(c.name.0))
                    .unwrap_or_default(),
            )
            .or_default() += 1;
    }
    let mut classes: Vec<_> = classes.into_iter().collect();
    classes.sort_by_key(|c| std::cmp::Reverse(c.1));
    println!("{:?}", &classes[..classes.len().min(40)]);
    let t = Instant::now();
    println!(
        "again {} {:?}",
        objects.refresh(&memory, false),
        t.elapsed()
    );
    let t = Instant::now();
    let mut types = match Types::new(&memory, names, objects) {
        Ok(t) => t,
        Err(e) => {
            println!("TYPES: {e}");
            return;
        }
    };
    println!("layout {:x?} {:?}", types.layout, t.elapsed());
    if let Some(world) = objects.iter().find(|o| {
        !o.template()
            && objects
                .get(o.class)
                .is_some_and(|c| &*names.get(c.name.0) == "World")
    }) {
        let t = Instant::now();
        let functions = super::calls::table(&memory, world);
        println!(
            "event {:?} by code {:?} of {} {:?}",
            super::calls::event_slot(&memory, world, types.flags_at()),
            super::calls::by_code(&memory, &functions, types.flags_at()),
            functions.len(),
            t.elapsed()
        );
    }
    let t = Instant::now();
    let all: Vec<u64> = objects
        .iter()
        .filter(|o| {
            !o.template()
                && objects.get(o.class).is_some_and(|c| {
                    ![
                        "Function",
                        "ScriptStruct",
                        "Class",
                        "Package",
                        "Enum",
                        "DelegateFunction",
                    ]
                    .contains(&&*names.get(c.name.0))
                })
        })
        .map(|o| o.class)
        .collect::<std::collections::HashSet<_>>()
        .into_iter()
        .collect();
    types.load(&memory, names, objects, &all);
    println!("{} classes {:?}", all.len(), t.elapsed());
    for name in std::env::var("CLASSES")
        .unwrap_or("PlayerController,Character".into())
        .split(',')
    {
        let Some(class) = objects
            .iter()
            .find(|o| {
                *names.full(o.name.0, o.name.1) == *name
                    && objects
                        .get(o.class)
                        .is_some_and(|c| names.get(c.name.0).ends_with("Class"))
            })
            .copied()
        else {
            continue;
        };
        types.load(&memory, names, objects, &[class.address]);
        for part in types.chain(class.address) {
            println!(
                "{} : {} size {:x} align {} functions {}",
                part.name,
                part.package,
                part.size,
                part.align,
                part.functions.len()
            );
            for p in part.properties.iter().take(60) {
                if let Type::Enum { of, .. } = &p.kind {
                    println!(
                        "      enum {:?}",
                        types.enumeration(*of).map(|e| e
                            .values
                            .iter()
                            .take(4)
                            .cloned()
                            .collect::<Vec<_>>())
                    );
                }
                println!(
                    "    {:x} +{:x} {} {:?} dim {} flags {:x}",
                    p.offset, p.size, p.name, p.kind, p.dim, p.flags
                );
            }
        }
        let functions: Vec<u64> = types
            .chain(class.address)
            .flat_map(|c| c.functions.clone())
            .collect();
        types.load_functions(&memory, names, objects, &functions);
        for f in functions.iter().take(25) {
            if let Some(f) = types.function(*f) {
                println!(
                    "    fn {} {:x} size {:x} ({})",
                    f.name,
                    f.flags,
                    f.size,
                    f.parameters
                        .iter()
                        .map(|p| format!("{} {}@{:x}:{:x}", p.title, p.name, p.offset, p.flags))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
        }
    }
}

/// Works through the commands in DO with a real game: `view NAME`, `show TEXT`,
/// `edit ACTION ID KIND VALUE`, `lock …`, `unlock`, `speed X`, `scan MODE NUMBER`,
/// `wait SECONDS`, and any other action with its ID.
#[test]
#[ignore]
fn drive() {
    use crate::{
        bridges::{
            Edit,
            session::{self, Mode},
        },
        state::{GameState, SharedState},
    };
    use std::time::Duration;
    let state = SharedState::default();
    let ways = std::env::var("UC_WAYS").unwrap_or_default();
    let mut session = if ways.is_empty() {
        session::listen(Mode::UnrealApp, TOKEN, state.clone(), Default::default()).unwrap()
    } else {
        use crate::android_native::{
            link,
            strategy::{self, Phone, Strategy},
        };
        let device = device();
        let phone = Phone::read(&device).unwrap();
        let game =
            strategy::inspect(&device, &phone, &std::env::var("UNREAL_PACKAGE").unwrap()).unwrap();
        let ways = Strategy::ALL
            .into_iter()
            .filter(|way| ways.contains(&format!("{way:?}")))
            .collect();
        let copies = std::env::var("UC_COPIES")
            .ok()
            .map(|dir| crate::android_native::copies::Copies::new(dir.as_ref(), &device.serial));
        let token = copies
            .and_then(|copies| copies.token(&game.package))
            .unwrap_or(TOKEN.into());
        link::connect(
            &device,
            &phone,
            &game,
            ways,
            &token,
            state.clone(),
            Default::default(),
        )
        .unwrap()
    };
    let mut agent = std::env::var("UNREAL_PID")
        .ok()
        .filter(|p| !p.is_empty() && std::env::var("UC_INSIDE").is_err())
        .map(|pid| {
            let serial = std::env::var("UNREAL_DEVICE").unwrap();
            assert!(
                adb(&serial, &["reverse", "tcp:18492", "tcp:18492"])
                    .status()
                    .unwrap()
                    .success()
            );
            let command =
                std::env::var("UC_AGENT").unwrap_or(format!("su 0 /data/local/tmp/ucagent {pid}"));
            let mut agent = adb(&serial, &["shell", "-T", &command])
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            writeln!(agent.stdin.as_mut().unwrap(), "{TOKEN}").unwrap();
            agent
        });
    let start = Instant::now();
    let mut said = String::new();
    while !session.live() && start.elapsed() < Duration::from_secs(75) {
        std::thread::sleep(Duration::from_millis(100));
        if session.status() != said {
            said = session.status();
            println!("  {:?} {said}", start.elapsed());
        }
    }
    println!(
        "live {} after {:?}: {}",
        session.live(),
        start.elapsed(),
        session.status()
    );
    let edit = |action: &str, id: &str, kind: &str, value: &str| Edit::Unity {
        action: action.into(),
        id: id.into(),
        kind: kind.into(),
        value: value.into(),
    };
    let show = |state: &GameState, text: &str| {
        let unity = &state.unity;
        println!(
            "  scale {} speed {} matches {} searching {} rows {} «{}»",
            unity.scale,
            unity.speed_available,
            unity.matches,
            unity.searching,
            unity.rows.len(),
            unity.message
        );
        let words: Vec<_> = text.split('|').collect();
        for row in unity
            .rows
            .iter()
            .filter(|r| {
                let l = format!("{} {} {} {}", r.owner, r.class_name, r.name, r.kind);
                words.iter().all(|w| l.contains(w))
            })
            .take(std::env::var("ROWS").map_or(25, |r| r.parse().unwrap()))
        {
            println!(
                "  [{} {}] {} · {} · {} {} = {} ({:?})",
                row.group,
                row.id,
                row.class_name,
                row.owner,
                row.name,
                row.kind,
                row.value,
                row.previous
            );
        }
    };
    for command in std::env::var("DO").unwrap_or_default().split(';') {
        let words: Vec<&str> = command.trim().split(' ').collect();
        let word = |i: usize| words.get(i).copied().unwrap_or("");
        println!("> {command}");
        match word(0) {
            "wait" => std::thread::sleep(Duration::from_secs_f32(word(1).parse().unwrap())),
            "show" => show(&state.lock().unwrap(), word(1)),
            "world" => {
                session.send(edit("actors", word(1), "", "")).unwrap();
                std::thread::sleep(Duration::from_millis(700));
                let state = state.lock().unwrap();
                let Some(world) = &state.unity.world else {
                    println!("  no world");
                    continue;
                };
                println!(
                    "  {} levels {:?} actors {} matching {} objects {} {:?}",
                    world.name,
                    world.levels,
                    world.actors,
                    world.matching,
                    world.objects,
                    world.access
                );
                for part in world
                    .parts
                    .iter()
                    .take(std::env::var("PARTS").map_or(6, |r| r.parse().unwrap()))
                {
                    println!(
                        "  #{} {} : {} in {}",
                        part.number, part.name, part.class, part.level
                    );
                }
                if let Some(open) = &world.open {
                    println!(
                        "  open {} bases {:?} outer {:?}",
                        open.part.name,
                        open.bases,
                        open.outer.as_ref().map(|o| &o.name)
                    );
                    for c in &open.components {
                        println!("    + #{} {} : {}", c.number, c.name, c.class);
                    }
                    println!("    {} functions", open.functions.len());
                    for f in open.functions.iter().take(12) {
                        println!(
                            "    {}::{}({:?}) -> {:?} {}",
                            f.class, f.name, f.inputs, f.outputs, f.problem
                        );
                    }
                }
            }
            "open" => {
                // By the name of an actor
                let number = state.lock().unwrap().unity.world.as_ref().and_then(|w| {
                    w.parts
                        .iter()
                        .chain(w.open.iter().flat_map(|o| &o.components))
                        .find(|p| p.name.contains(word(1)) || p.class.contains(word(1)))
                        .map(|p| p.number)
                });
                println!("  {number:?}");
                if let Some(number) = number {
                    session
                        .send(edit("open", &number.to_string(), "", ""))
                        .unwrap();
                }
            }
            "status" => println!("  {}", session.status()),
            "speed" => session.set_speed(word(1).parse().unwrap()).unwrap(),
            "scan" => {
                // Step, mode, value and other settings, such as class=Hero
                let mut request = serde_json::json!({
                    "step": word(1), "mode": if word(2).is_empty() { "exact" } else { word(2) }, "value": if word(3).contains('=') { "" } else { word(3) },
                });
                for (name, value) in words.iter().filter_map(|w| w.split_once('=')) {
                    request[name] = value.into();
                }
                session
                    .scan(&serde_json::from_value(request).unwrap())
                    .unwrap();
                let start = Instant::now();
                std::thread::sleep(Duration::from_millis(300));
                while state.lock().unwrap().unity.searching {
                    std::thread::sleep(Duration::from_millis(50));
                }
                println!("  {:?}", start.elapsed());
            }
            // The value of the first row with this name
            "follow" => {
                let row = state
                    .lock()
                    .unwrap()
                    .unity
                    .rows
                    .iter()
                    .filter(|r| r.group == "world" && r.name.contains(word(1)))
                    .min_by_key(|r| r.name.len())
                    .cloned();
                println!("  {:?}", row.as_ref().map(|r| (&r.name, &r.value)));
                if let Some(row) = row {
                    session.send(edit("follow", &row.id, "", "")).unwrap();
                }
            }
            what @ ("set" | "hold") => {
                let row = state
                    .lock()
                    .unwrap()
                    .unity
                    .rows
                    .iter()
                    .find(|r| {
                        word(1)
                            .split('|')
                            .all(|w| format!("{} {} {}", r.owner, r.class_name, r.name).contains(w))
                    })
                    .cloned();
                let Some(row) = row else {
                    println!("  no row");
                    continue;
                };
                let edit = edit(&row.group, &row.id, &row.kind, &words[2..].join(" "));
                println!("  {} was {}", row.name, row.value);
                if what == "hold" {
                    state.lock().unwrap().held.locks.insert(edit.key(), edit);
                } else {
                    session.send(edit).unwrap();
                }
            }
            "release" => state.lock().unwrap().held.locks.clear(),
            "pin" => {
                state.lock().unwrap().held.followed.insert(
                    words[1..].join(" "),
                    crate::state::Followed {
                        pinned: true,
                        picked: None,
                    },
                );
            }
            "call" => session
                .send(edit(
                    "call",
                    word(1),
                    "",
                    &serde_json::to_string(&words[2..]).unwrap(),
                ))
                .unwrap(),
            action => session
                .send(edit(action, word(1), word(2), word(3)))
                .unwrap(),
        }
    }
    println!("status {} ", session.status());
    println!("{}", session.launch_details);
    println!("{:?}", session.disconnect());
    drop(session);
    if let Some(agent) = &mut agent {
        let _ = agent.wait();
    }
}

/// Lists the entries of sets and maps in all objects of a game.
#[test]
#[ignore]
fn tables() {
    use super::{values, world::Runtime};
    let (memory, _agent) = game();
    let mut runtime = Runtime::new(memory.source).unwrap();
    let objects: Vec<_> = runtime
        .objects
        .iter()
        .filter(|o| !o.dying())
        .copied()
        .collect();
    let owners: Vec<_> = objects.iter().map(|o| runtime.owner(o)).collect();
    let (mut found, mut lists, mut count) = (Vec::new(), 0, 0);
    let start = Instant::now();
    let (plans, mut game) = runtime.parts();
    for owners in owners.chunks(2000) {
        plans.walk(
            &mut game,
            owners,
            values::Extent::All,
            None,
            |slot, bytes| {
                count += 1;
                lists += usize::from(slot.name().contains('['));
                if slot.in_table() {
                    found.push((slot, bytes.to_vec()));
                }
                true
            },
        );
    }
    println!(
        "{count} values, {lists} in lists or maps, {} in tables {:?}",
        found.len(),
        start.elapsed()
    );
    let mut seen: HashMap<String, usize> = HashMap::new();
    found.retain(|(slot, _)| {
        let n = seen
            .entry(slot.owner.class.to_string() + slot.name().split(['[', '{']).next().unwrap())
            .or_default();
        *n += 1;
        *n <= 4
    });
    let slots: Vec<_> = found.iter().map(|(slot, _)| slot).collect();
    let again = values::read(&game, &slots);
    let same = again
        .iter()
        .zip(&found)
        .filter(|(a, (_, b))| a.as_ref().is_some_and(|a| a == b))
        .count();
    println!("{same} of {} are read again", found.len());
    let known: Vec<_> = found
        .iter()
        .map(|(slot, bytes)| (slot.leaf, &bytes[..]))
        .collect();
    let texts = values::show(&mut game, &known);
    for ((slot, _), text) in found
        .iter()
        .zip(texts)
        .take(std::env::var("ROWS").map_or(60, |r| r.parse().unwrap()))
    {
        println!(
            "  {} · {} · {} {} = {text}",
            slot.owner.class,
            slot.owner.name,
            slot.name(),
            slot.leaf.kind()
        );
    }
}

/// Writes a copy of UNREAL_APK with the bridge to UNREAL_OUT.
#[test]
#[ignore]
fn patch() {
    use crate::{android_native::patch::tests::sign_with_openssl, bridges::native};
    let source = std::path::PathBuf::from(std::env::var("UNREAL_APK").unwrap());
    let start = Instant::now();
    let changes = native::changes(std::slice::from_ref(&source), TOKEN).unwrap();
    println!(
        "{} {:?} {:?}",
        changes.package,
        changes.files[0]
            .iter()
            .map(|(n, d)| format!("{n} {}", d.len()))
            .collect::<Vec<_>>(),
        start.elapsed()
    );
    let dir = tempfile::tempdir().unwrap();
    sign_with_openssl(
        dir.path(),
        &source,
        std::path::Path::new(&std::env::var("UNREAL_OUT").unwrap()),
        &changes.files[0],
    );
}

/// Lists the Unreal games of UNREAL_DEVICE and how each can be reached.
#[test]
#[ignore]
fn list() {
    use crate::android_native::{adb::Adb, strategy};
    let adb = Adb::find(None).unwrap();
    println!("{adb:?} {:?}", adb.devices());
    let device = device();
    let phone = strategy::Phone::read(&device).unwrap();
    println!("{}", phone.label());
    let start = Instant::now();
    let mut packages = Vec::new();
    strategy::search(&device, |package| {
        println!("  {package} {:?}", start.elapsed());
        packages.push(package.to_owned());
        true
    })
    .unwrap();
    println!("searched {:?}", start.elapsed());
    for package in packages {
        let start = Instant::now();
        let game = strategy::inspect(&device, &phone, &package).unwrap();
        println!(
            "{package} {} {} running {} in {:?}\n  {:?}\n  {:?}",
            game.version,
            game.abi,
            game.running,
            start.elapsed(),
            game.unreal.as_ref().map(|u| (
                u.label(),
                &u.containers,
                &u.signs,
                u.debuggable,
                u.patched
            )),
            strategy::usable(&strategy::ways(&phone, &game, true))
        );
        println!(
            "  patchable {:?} obb {:?}",
            strategy::patchable(&phone, &game),
            strategy::obb(&device, &package)
        );
    }
}

/// Makes a patched copy of UNREAL_PACKAGE on UNREAL_DEVICE in the folder UC_COPIES,
/// installs it, or the original if UC_BACK is set. UC_ERASE uninstalls before.
#[test]
#[ignore]
fn copy() {
    use crate::android_native::{copies::Copies, strategy};
    let (device, package) = (device(), std::env::var("UNREAL_PACKAGE").unwrap());
    let phone = strategy::Phone::read(&device).unwrap();
    let copies = Copies::new(std::env::var("UC_COPIES").unwrap().as_ref(), &device.serial);
    let progress = Default::default();
    let start = Instant::now();
    let job = if std::env::var("UC_BACK").is_ok() {
        copies.original(&package).unwrap()
    } else if let Some(job) = copies.waiting(&package) {
        println!("waiting since before");
        job
    } else {
        let game = strategy::inspect(&device, &phone, &package).unwrap();
        println!("patchable {:?}", strategy::patchable(&phone, &game));
        copies.make(&device, &game, &progress).unwrap()
    };
    println!(
        "made {:?} after {:?}, {progress:?} bytes",
        job.files,
        start.elapsed()
    );
    println!(
        "install: {:?} after {:?}",
        copies.install(&device, &job),
        start.elapsed()
    );
    if std::env::var("UC_ERASE").is_ok() {
        println!("{:?}", device.shell(&format!("pm uninstall {package}")));
        println!(
            "install: {:?} after {:?}",
            copies.install(&device, &job),
            start.elapsed()
        );
    }
    println!(
        "token {} waiting {} original {}",
        copies.token(&package).is_some(),
        copies.waiting(&package).is_some(),
        copies.original(&package).is_some()
    );
    let game = strategy::inspect(&device, &phone, &package).unwrap();
    println!(
        "{:?}",
        strategy::ways(&phone, &game, copies.token(&package).is_some())
    );
}

fn device() -> crate::android_native::adb::Device {
    let serial = std::env::var("UNREAL_DEVICE").unwrap();
    crate::android_native::adb::Adb::find(None)
        .unwrap()
        .devices()
        .unwrap()
        .into_iter()
        .find(|d| d.serial == serial)
        .unwrap()
}
