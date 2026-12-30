use super::*;
use serde_json::Value;

struct Client {
    lines: Framed<DuplexStream, LinesCodec>,
    state: Value,
}

impl Client {
    /// Connects to an engine that edits this test's own process.
    fn new() -> Self {
        let exe = std::env::current_exe().unwrap();
        let process = Process::open(std::process::id(), &exe).unwrap();
        let (client, side) = tokio::io::duplex(1024 * 1024);
        tokio::spawn(run(process, side, "", Role::Generic));
        Self {
            lines: Framed::new(client, LinesCodec::new()),
            state: Value::Null,
        }
    }

    async fn send(&mut self, op: Option<&str>, action: &str, id: &str, kind: &str, value: &str) {
        let line = serde_json::json!({"op": op, "type": "unity", "action": action,
            "id": id, "kind": kind, "value": value});
        self.lines.send(line.to_string()).await.unwrap();
    }

    async fn until(&mut self, what: &str, done: impl Fn(&Value) -> bool) {
        let wait = async {
            loop {
                let line = self.lines.next().await.unwrap().unwrap();
                self.state = serde_json::from_str::<Value>(&line).unwrap()["unity"].take();
                if done(&self.state) {
                    return;
                }
            }
        };
        if tokio::time::timeout(Duration::from_secs(60), wait)
            .await
            .is_err()
        {
            panic!("{what}: {}", self.state["message"]);
        }
    }
}

impl Client {
    /// Runs a scan and waits for its end, whatever it finds.
    async fn scan(&mut self, action: &str, kind: &str, value: &str) {
        self.send(None, action, "", kind, value).await;
        // Every command is answered before its scan begins.
        self.until("command", |s| s["searching"] == true).await;
        self.until("scan", |s| s["searching"] == false).await;
    }
}

fn row<'a>(state: &'a Value, id: &str) -> Option<&'a Value> {
    state["rows"].as_array()?.iter().find(|r| r["id"] == id)
}

#[test]
fn narrow_types_and_combined_scans_preserve_width_and_baselines() {
    let exe = std::env::current_exe().unwrap();
    let mut engine = Engine::new(Process::open(std::process::id(), &exe).unwrap(), false);
    // Restrict each scan to the fixture, including non-four-byte offsets.
    let mut data = Box::new([0u64; 32]);
    let base = data.as_mut_ptr() as u64;
    let finish = |e: &mut Engine<Process>| {
        while e.searching() {
            e.step();
        }
    };
    for (name, offset, first, next, invalid) in [
        ("Byte", 65, "218", "211", "256"),
        ("Short", 130, "-30000", "-30001", "-32769"),
    ] {
        let kind = Kind::named(name).unwrap();
        let slot = Slot {
            address: base + offset,
            kind,
        };
        assert!(kind.encode(invalid).is_none());
        assert!(engine.write(slot, kind.encode(first).unwrap(), &mut None));
        for query in [first, ""] {
            engine.first(name, query).unwrap();
            engine.searches[0].scan.as_mut().unwrap().source =
                Source::Regions(std::iter::once(base..base + 256).collect());
            finish(&mut engine);
            assert!(engine.write(slot, kind.encode(next).unwrap(), &mut None));
            engine.next("decreased", "");
            finish(&mut engine);
            assert_eq!(engine.searches[0].matches.addresses, [slot.address]);
            assert!(engine.write(slot, kind.encode(first).unwrap(), &mut None));
        }
        let bytes = engine
            .process
            .read(slot.address - 1, &mut engine.buffer[..kind.size() + 2]);
        assert_eq!(bytes, kind.size() + 2);
        assert_eq!((engine.buffer[0], engine.buffer[bytes - 1]), (0, 0));
    }
    for (i, (kind, _)) in Kind::ALL[..4].iter().enumerate() {
        data[i] = u64::from_le_bytes(kind.encode("43210").unwrap());
    }
    for query in ["43210", ""] {
        engine.first("All", query).unwrap();
        assert_eq!(engine.searches.len(), 4);
        for s in &mut engine.searches {
            s.scan.as_mut().unwrap().source =
                Source::Regions(std::iter::once(base..base + 256).collect());
        }
        finish(&mut engine);
        engine.next("exact", "43210");
        finish(&mut engine);
        let snapshot: Value = serde_json::from_str(&engine.snapshot()).unwrap();
        for (i, (kind, _)) in Kind::ALL[..4].iter().enumerate() {
            let slot = Slot {
                address: base + 8 * i as u64,
                kind: *kind,
            };
            assert_eq!(
                row(&snapshot["unity"], &slot.id()).unwrap()["value"],
                "43210"
            );
        }
    }
    std::hint::black_box(data);
}

#[cfg(target_os = "linux")]
#[test]
fn offline_game_launch_attach_and_exit() {
    use crate::bridges::{attach, launch_and_connect};
    let _guard = crate::bridges::tests::PORT_LOCK.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("TestGame");
    // Not written by this process: a program that another test starts meanwhile
    // would keep the file open, and Linux refuses to run it then.
    let mut copy = std::process::Command::new("cp");
    assert!(copy.arg("/bin/sleep").arg(&exe).status().unwrap().success());
    let game = crate::detector::detect(&exe).unwrap();
    let state = SharedState::default();
    let marker = dir.path().join("BattlEye");
    std::fs::write(&marker, "").unwrap();
    assert_eq!(
        attach(&game, state.clone()).err().unwrap().kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(
        launch_and_connect(&game, state.clone(), &Default::default())
            .err()
            .unwrap()
            .kind(),
        io::ErrorKind::PermissionDenied
    );
    std::fs::remove_file(marker).unwrap();
    let wait = |session: &Session, check: fn(&Session) -> bool| {
        let start = Instant::now();
        while !check(session) {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "{}",
                session.status()
            );
            std::thread::sleep(Duration::from_millis(25));
        }
    };
    let mut child = std::process::Command::new(&exe).arg("20").spawn().unwrap();
    let mut attached = attach(&game, state.clone()).unwrap();
    wait(&attached, Session::live);
    attached.disconnect().unwrap();
    assert!(child.try_wait().unwrap().is_none());
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(attach(&game, state.clone()).is_err());
    let options = LaunchOptions {
        text: "%command% 2".into(),
        ..Default::default()
    };
    let mut session = launch_and_connect(&game, state, &options).unwrap();
    wait(&session, Session::live);
    wait(&session, Session::finished);
    assert_eq!(session.disconnect().unwrap(), "Game exited.");

    // A wrapper can hand off to a differently named game inside the same tree.
    let child = dir.path().join("ChildGame");
    std::fs::copy(&exe, &child).unwrap();
    let options = LaunchOptions {
        wrapped: vec![
            "/bin/sh".into(),
            "-c".into(),
            "exec \"$1\" 2".into(),
            exe.into_os_string(),
            child.into_os_string(),
        ],
        ..Default::default()
    };
    let mut session = launch_and_connect(&game, SharedState::default(), &options).unwrap();
    wait(&session, Session::live);
    wait(&session, Session::finished);
    assert_eq!(session.disconnect().unwrap(), "Game exited.");
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires Wine and x86_64-w64-mingw32-gcc"]
fn wine_memory_game() {
    let _guard = crate::bridges::tests::PORT_LOCK.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("Offline Game.exe");
    let source = dir.path().join("fixture.c");
    std::fs::write(
        &source,
        r#"
        #include <windows.h>
        volatile int score = 135792468;
        int main(void) {
            for (int i=0; i<600; i++) {
                if (score == 864297531) return 0;
                Sleep(100);
            }
            return 1;
        }
    "#,
    )
    .unwrap();
    assert!(
        std::process::Command::new("x86_64-w64-mingw32-gcc")
            .arg(&source)
            .arg("-o")
            .arg(&exe)
            .status()
            .unwrap()
            .success()
    );
    let game = crate::detector::detect(&exe).unwrap();
    let state = SharedState::default();
    let options = LaunchOptions {
        wrapped: vec!["wine".into(), exe.into_os_string()],
        ..Default::default()
    };
    let mut session = crate::bridges::launch_and_connect(&game, state.clone(), &options).unwrap();
    let start = Instant::now();
    let wait = |done: &dyn Fn() -> bool| {
        while !done() {
            assert!(start.elapsed().as_secs() < 55, "{}", session.status());
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    wait(&|| session.live());
    let send = |action: &str, id: String, value: &str| {
        session
            .send(crate::bridges::Edit::Unity {
                action: action.into(),
                id,
                kind: "Int".into(),
                value: value.into(),
            })
            .unwrap()
    };
    send("find", String::new(), "135792468");
    wait(&|| !state.lock().unwrap().unity.rows.is_empty());
    let id = {
        let data = &state.lock().unwrap().unity;
        assert_eq!(data.rows.len(), 1);
        data.rows[0].id.clone()
    };
    send("match", id, "864297531");
    wait(&|| session.finished());
    assert_eq!(session.disconnect().unwrap(), "Game exited.");
}

#[tokio::test]
async fn scans_edits_and_locks_every_type() {
    let mut client = Client::new();
    for (kind, first, second, wrong) in [
        ("Int", "-1234567", "7654321", "2147483648"),
        ("Long", "-123456789012", "98765432109", "1.5"),
        ("Float", "31337.25", "4242.5", "1e60"),
        ("Double", "31338.125", "-4243.5", "NaN"),
        ("Tagged", "1234568", "7654322", "1073741824"),
    ] {
        let parsed = Kind::named(kind).unwrap();
        // The game's own variable, aligned to four bytes only.
        let mut memory = Box::new([0u32; 4]);
        let cell = &raw mut memory[1] as *mut u8;
        let size = parsed.size();
        let set = |text: &str| {
            let bytes = parsed.encode(text).unwrap();
            for (i, byte) in bytes[..size].iter().enumerate() {
                // SAFETY: the box has room for twelve bytes after `cell`.
                unsafe { cell.add(i).write_volatile(*byte) };
            }
        };
        let get = || {
            let mut bytes = [0; 8];
            for (i, byte) in bytes[..size].iter_mut().enumerate() {
                // SAFETY: as above.
                *byte = unsafe { cell.add(i).read_volatile() };
            }
            parsed.show(&bytes).unwrap()
        };
        let id = format!("{:x} {kind}", cell as u64);

        client.send(None, "find", "", kind, wrong).await;
        client
            .until("rejected", |s| !s["message"].as_str().unwrap().is_empty())
            .await;
        set(first);
        client.scan("find", kind, first).await;
        assert!(row(&client.state, &id).is_some());
        set(second);
        // Bigger or smaller, depending on the type.
        let up = second.parse::<f64>().unwrap() > first.parse::<f64>().unwrap();
        let (moved, other) = if up {
            ("increased", "decreased")
        } else {
            ("decreased", "increased")
        };
        for (compare, text) in [(moved, ""), ("exact", second), ("unchanged", "")] {
            client.scan("filter", compare, text).await;
            let row = row(&client.state, &id).unwrap();
            assert_eq!([&row["value"], &row["previous"]], [second; 2], "{compare}");
        }
        set(first);
        client
            .until("live value", |s| {
                row(s, &id).is_some_and(|r| r["value"] == first && r["previous"] == second)
            })
            .await;
        client.scan("filter", moved, "").await;
        assert_eq!(row(&client.state, &id), None);

        assert_eq!(client.state["can_back"], true);
        client.send(None, "back", "", "", "").await;
        client.until("back", |s| s["can_back"] == false).await;
        assert_eq!(client.state["can_back"], false);
        assert_eq!(row(&client.state, &id).unwrap()["previous"], second);
        client.scan("filter", other, "").await;
        assert_eq!(row(&client.state, &id).unwrap()["previous"], first);

        // Without a number. Other tests decide how much memory there is to copy.
        client.scan("find", kind, "").await;
        assert!(client.state["matches"].as_u64().unwrap() > 1000);
        set(second);
        client.scan("filter", moved, "").await;
        client.scan("filter", "exact", second).await;
        assert_eq!(row(&client.state, &id).unwrap()["value"], second);
        client.scan("filter", other, "").await;
        assert_eq!(row(&client.state, &id), None);

        client.send(None, "pin", &id, kind, "true").await;
        client.send(None, "clear", "", "", "").await;
        client
            .until("watched only", |s| {
                s["matches"] == 0 && row(s, &id).is_some_and(|r| r["owner"] == "")
            })
            .await;
        client.send(None, "match", &id, kind, first).await;
        client
            .until("edit", |s| row(s, &id).is_some_and(|r| r["value"] == first))
            .await;
        assert_eq!(get(), first);

        client.send(Some("lock"), "match", &id, kind, second).await;
        for _ in 0..3 {
            set(first);
            tokio::time::sleep(FREEZE * 3).await;
            assert_eq!(get(), second);
        }
        client
            .send(Some("unlock"), "match", &id, kind, second)
            .await;
        client.until("unlocked", |_| true).await;
        tokio::time::sleep(FREEZE * 2).await;
        set(first);
        tokio::time::sleep(FREEZE * 3).await;
        assert_eq!(get(), first);
        client.send(None, "pin", &id, kind, "false").await;
        client
            .until("unwatched", |s| s["rows"] == serde_json::json!([]))
            .await;
        drop(memory);
    }
    // Address zero is never mapped, and code must not be overwritten.
    for address in [0, scans_edits_and_locks_every_type as *const () as u64 & !3] {
        let id = format!("{address:x} Int");
        client.send(None, "match", &id, "Int", "1").await;
        client
            .until("refused", |s| {
                s["message"].as_str().unwrap().contains("released")
            })
            .await;
        client.send(None, "clear", "", "", "").await;
        client.until("reset", |s| s["message"] == "").await;
    }
}

/// Only some of the memory of this process, as other tests change the rest.
struct Part(Process, Vec<Range<u64>>);

impl route::Memory for Part {
    fn regions(&self) -> io::Result<Vec<Range<u64>>> {
        Ok(self.1.clone())
    }
    fn read(&self, address: u64, bytes: &mut [u8]) -> usize {
        self.0.read(address, bytes)
    }
}

impl Access for Part {
    fn write(&self, address: u64, bytes: &[u8]) -> bool {
        self.0.write(address, bytes)
    }
    fn alive(&self) -> bool {
        true
    }
    fn image(&self) -> Option<route::Image> {
        None
    }
}

#[test]
fn values_across_chunks_are_found_once() {
    let exe = std::env::current_exe().unwrap();
    let value = 0x1122_3344_5566_7788_i64;
    // Every third word starts a value, so some cross each chunk border.
    let words = 3 * CHUNK / 4 / 3 * 3;
    let mut memory = vec![0u32; words];
    for three in memory.as_chunks_mut::<3>().0 {
        three[0] = value as u32;
        three[1] = (value >> 32) as u32;
    }
    let start = memory.as_ptr() as u64;
    let expected: Vec<_> = (0..words as u64 / 3).map(|i| start + i * 12).collect();
    let inside = |matches: &[u64]| -> Vec<u64> {
        let end = start + words as u64 * 4;
        let found = matches.iter().filter(|a| (start..end).contains(*a));
        found.copied().collect()
    };
    let finish = |engine: &mut Engine<Part>| {
        while engine.searching() {
            engine.step();
        }
    };
    // Where `Unchanged` keeps too much for a list.
    let ballast = vec![1u32; MAX_MATCHES + MAX_MATCHES / 4];
    let from = ballast.as_ptr() as u64;
    let mut parts = vec![
        start..start + words as u64 * 4,
        from..from + ballast.len() as u64 * 4,
    ];
    parts.sort_by_key(|part| part.start);
    let process = Process::open(std::process::id(), &exe).unwrap();
    let mut engine = Engine::new(Part(process, parts), false);
    engine.first("Long", &value.to_string()).unwrap();
    finish(&mut engine);
    assert_eq!(inside(&engine.searches[0].matches.addresses), expected);
    engine.next("exact", &value.to_string());
    finish(&mut engine);
    assert_eq!(inside(&engine.searches[0].matches.addresses), expected);

    // The same from a copy.
    engine.first("Long", "").unwrap();
    finish(&mut engine);
    engine.next("unchanged", "");
    finish(&mut engine);
    assert!(
        !engine.searches[0].blocks.is_empty() && engine.searches[0].matches.addresses.is_empty()
    );
    for three in memory.as_chunks_mut::<3>().0 {
        // SAFETY: plain write that the compiler must not drop.
        unsafe { (&raw mut three[0]).write_volatile(value as u32 + 1) };
    }
    engine.next("increased", "");
    finish(&mut engine);
    let changed = inside(&engine.searches[0].matches.addresses);
    assert!(expected.iter().all(|a| changed.binary_search(a).is_ok()));
    let position = engine.searches[0]
        .matches
        .addresses
        .binary_search(&expected[7])
        .unwrap();
    let now = &engine.searches[0].matches.bytes[position * 8..][..8];
    assert_eq!(now, (value + 1).to_le_bytes());
    std::hint::black_box((&memory, &ballast));
}

#[test]
fn decimals_match_what_games_display() {
    for (text, value, found) in [
        ("100", 99.6, true),
        ("100", 100.6, false),
        ("25.5", 25.52, true),
        ("25.5", 25.6, false),
    ] {
        let target = Kind::Double.target(text, true).unwrap();
        let bytes = f64::to_le_bytes(value);
        assert_eq!(Kind::Double.passes(&bytes, &[], &target), found, "{text}");
        let exact = Kind::Double.target(text, false).unwrap();
        assert!(!Kind::Double.passes(&bytes, &[], &exact));
    }
    // An even number is not a tagged integer.
    assert_eq!(Kind::Tagged.show(&200i32.to_le_bytes()), None);
    assert_eq!(Kind::Tagged.show(&201i32.to_le_bytes()).unwrap(), "100");
    assert_eq!(Kind::Tagged.show(&(-199i32).to_le_bytes()).unwrap(), "-100");
}
/// Uses a real game, which is closed by force.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires UNIVERSALCHEATS_WOLF pointing to a WOLF RPG Editor game, and Wine or Proton"]
fn real_wolf_game() {
    use crate::bridges::{Edit, launch_and_connect};
    let exe = std::env::var_os("UNIVERSALCHEATS_WOLF").unwrap();
    let game = crate::detector::detect(Path::new(&exe)).unwrap();
    let state = SharedState::default();
    let mut session = launch_and_connect(&game, state.clone(), &Default::default()).unwrap();
    let wait = |what: &str, seconds: u64, done: &dyn Fn() -> bool| {
        let start = Instant::now();
        while !done() {
            let late = start.elapsed().as_secs() >= seconds;
            assert!(!late, "{what}: {}", session.status());
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    wait("connection", 90, &|| session.live());
    for (action, kind, value) in [
        ("find", "Int", "100"),
        ("filter", "unchanged", ""),
        ("find", "Int", ""),
        ("filter", "changed", ""),
        ("filter", "increased", ""),
        ("filter", "unchanged", ""),
    ] {
        let start = Instant::now();
        let edit = Edit::Unity {
            action: action.into(),
            id: String::new(),
            kind: kind.into(),
            value: value.into(),
        };
        session.send(edit).unwrap();
        // The next state comes within this time.
        std::thread::sleep(FREEZE * 2);
        wait("scan", 60, &|| !state.lock().unwrap().unity.searching);
        let data = &state.lock().unwrap().unity;
        eprintln!(
            "{action} {kind} {value}: {} matches after {:.1?} {}",
            data.matches,
            start.elapsed(),
            data.message
        );
        assert!(data.matches > 0 || action == "filter");
    }
    // A game that vanishes right after connecting is taken for a restart.
    std::thread::sleep(Duration::from_secs(3));
    let mut processes = System::new();
    for pid in crate::steam::processes(&mut processes, game.executable.as_ref().unwrap()) {
        // SAFETY: only sends a signal to the game started above.
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
    }
    wait("the end of the session", 30, &|| session.finished());
    assert_eq!(session.disconnect().unwrap(), "Game exited.");
}

#[test]
fn a_game_without_its_window_is_over() {
    let mut closing = Closing::default();
    let start = Instant::now();
    let at = |seconds| start + Duration::from_secs(seconds);
    // Loading, or a window that cannot be seen.
    assert!(!closing.hung(Some(false), at(0)) && !closing.hung(None, at(60)));
    assert!(!closing.hung(Some(false), at(120)));
    assert!(!closing.hung(Some(true), at(121)));
    // Switching to full screen may replace the window.
    assert!(!closing.hung(Some(false), at(122)) && !closing.hung(Some(true), at(124)));
    assert!(!closing.hung(Some(false), at(130)) && !closing.hung(Some(false), at(134)));
    assert!(closing.hung(Some(false), at(135)));
}

/// Beside the bridge of an Unreal game, the memory opens and closes with the
/// process. Nothing that belongs to one process is kept for the next.
#[cfg(target_os = "linux")]
#[test]
fn memory_beside_a_bridge_follows_the_process() {
    use crate::bridges::{Edit, process_memory};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    std::fs::create_dir_all(root.join("Engine/Binaries")).unwrap();
    let exe = root.join("Mock-Win64-Shipping.exe");
    std::fs::copy("/bin/sleep", &exe).unwrap();
    let game = crate::detector::detect(&root).unwrap();
    assert_eq!(game.engine, crate::detector::EngineKind::Unreal);
    let state = SharedState::default();
    let session = process_memory(&game, state.clone()).unwrap();
    let wait = |what: &str, done: &dyn Fn() -> bool| {
        let start = Instant::now();
        while !done() {
            let late = start.elapsed() > Duration::from_secs(10);
            assert!(!late, "{what}: {}", session.status());
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    std::thread::sleep(Duration::from_millis(100));
    assert!(!session.live() && !session.finished());
    let send = |action: &str, id: &str, kind: &str, value: &str| {
        let (action, id) = (action.into(), id.into());
        let (kind, value) = (kind.into(), value.into());
        let edit = Edit::Unity {
            action,
            id,
            kind,
            value,
        };
        session.send(edit).unwrap();
    };
    for _ in 0..2 {
        let mut child = std::process::Command::new(&exe).arg("30").spawn().unwrap();
        wait("the process", &|| session.live());
        assert!(state.lock().unwrap().held.locks.is_empty());
        send("find", "", "Int", "0");
        wait("a scan", &|| {
            let data = &state.lock().unwrap().unity;
            !data.searching && data.matches > 0 && !data.rows.is_empty()
        });
        let row = state.lock().unwrap().unity.rows[0].clone();
        // The user interface tells addresses from properties by this.
        assert!(row.class_name.is_empty() && row.group == "match");
        let lock = Edit::Unity {
            action: row.group,
            id: row.id,
            kind: row.kind,
            value: "0".into(),
        };
        crate::state::toggle_lock(&mut state.lock().unwrap().held.locks, lock);
        child.kill().unwrap();
        child.wait().unwrap();
        wait("the end", &|| !session.live());
    }
    std::fs::write(root.join("EasyAntiCheat.exe"), "").unwrap();
    assert!(process_memory(&game, state).is_err());
}

/// An Unreal game that is started with the runner and prefix of Heroic, and
/// whose bridge never connects. Its memory can be searched and locked anyway.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires Wine and x86_64-w64-mingw32-gcc"]
fn wine_memory_beside_a_bridge() {
    use crate::bridges::{Edit, Runner, launch_and_connect, process_memory};
    let _guard = crate::bridges::tests::PORT_LOCK.lock().unwrap();
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap().join("Epic 夏");
    let bin = root.join("Mock/Binaries/Win64");
    std::fs::create_dir_all(root.join("Engine/Binaries")).unwrap();
    std::fs::create_dir_all(bin.join("ue4ss/Mods")).unwrap();
    std::fs::write(bin.join("ue4ss/UE4SS.dll"), "").unwrap();
    let source = temp.path().join("game.c");
    // The game fights the lock and ends well once it has lost three times.
    std::fs::write(
        &source,
        r#"
        #include <windows.h>
        volatile int karma = 135792468;
        int main(void) {
            int lost = 0;
            for (int i = 0; i < 900; i++) {
                if (karma == 864297531) {
                    if (++lost == 3) { CloseHandle(CreateFileA("lost", GENERIC_WRITE, 0, 0, CREATE_NEW, 0, 0)); return 0; }
                    karma = 5;
                }
                Sleep(100);
            }
            return 1;
        }
    "#,
    )
    .unwrap();
    let built = std::process::Command::new("x86_64-w64-mingw32-gcc")
        .arg(&source)
        .arg("-o")
        .arg(bin.join("Mock-Win64-Shipping.exe"))
        .status();
    assert!(built.unwrap().success());
    let game = crate::detector::detect(&root).unwrap();
    let prefix = temp.path().join("My Prefix");
    let options = LaunchOptions {
        runner: Runner::Custom("/usr/bin/wine".into()),
        text: format!("WINEPREFIX='{}' WINEDEBUG=-all %command%", prefix.display()),
        ..Default::default()
    };
    let mut session = launch_and_connect(&game, SharedState::default(), &options).unwrap();
    let state = SharedState::default();
    let mut memory = process_memory(&game, state.clone()).unwrap();
    let wait = |what: &str, done: &dyn Fn() -> bool| {
        let start = Instant::now();
        while !done() {
            let late = start.elapsed() > Duration::from_secs(60);
            assert!(!late, "{what}: {}, {}", session.status(), memory.status());
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    wait("the game", &|| memory.live());
    assert!(!session.live());
    memory
        .send(Edit::Unity {
            action: "find".into(),
            id: String::new(),
            kind: "All".into(),
            value: "135792468".into(),
        })
        .unwrap();
    let int = || {
        let state = state.lock().unwrap();
        let mut rows = state.unity.rows.iter();
        rows.find(|r| r.kind == "Int" && !state.unity.searching)
            .cloned()
    };
    wait("a scan", &|| int().is_some());
    let row = int().unwrap();
    let lock = Edit::Unity {
        action: row.group,
        id: row.id,
        kind: row.kind,
        value: "864297531".into(),
    };
    crate::state::toggle_lock(&mut state.lock().unwrap().held.locks, lock);
    wait("the lock", &|| root.join("lost").exists());
    wait("the end", &|| session.finished() && !memory.live());
    assert!(prefix.join("drive_c").is_dir());
    assert_eq!(session.disconnect().unwrap(), "Game exited.");
    memory.disconnect().unwrap();
    assert!(!bin.join("ue4ss/Mods/UniversalCheatsUEBridge").exists());
}

/// Memory released after it was listed must not hide what is beside it.
#[test]
fn released_parts_are_left_out() {
    // Pages 1, 2 and 5 of six are gone, and reading stops there.
    let gone = |page: u64| [1, 2, 5].contains(&page);
    let read = |at: u64, buffer: &mut [u8]| {
        let there = (0..buffer.len()).take_while(|i| !gone((at + *i as u64) / 4096));
        let count = there.count();
        buffer[..count].fill(1);
        count
    };
    let mut buffer = vec![0; 5 * 4096 + 0xe00];
    let parts = read_parts(read, 0x200, &mut buffer);
    assert_eq!(parts, [0..0xe00, 0x2e00..0x4e00]);
    let filled: usize = parts.iter().map(|part| part.len()).sum();
    assert_eq!(buffer.iter().filter(|byte| **byte == 1).count(), filled);
    let nothing = read_parts(|_, _| 0, 0x1000, &mut buffer);
    assert!(nothing.is_empty());
}

/// A pinned address gets a path through the program's own data. It leads to the
/// value wherever the game moves it, also for a lock.
#[tokio::test]
async fn pinned_values_are_followed_by_their_path() {
    use std::sync::atomic::{AtomicPtr, Ordering::SeqCst};
    static PLAYER: AtomicPtr<[AtomicPtr<[i32; 16]>; 4]> = AtomicPtr::new(std::ptr::null_mut());
    // Behind enough unused memory of its own, because a pointer to whatever lies
    // shortly before a value is a path to it as well.
    let leak = |value: i32| {
        let memory = vec![0u64; 0x2_0000].leak();
        let place = (&raw mut memory[0x1_0000]).cast::<[i32; 16]>();
        // SAFETY: aligned, inside the memory, and not used otherwise.
        unsafe { place.write([value; 16]) };
        place
    };
    let (first, second) = (leak(4711), leak(815));
    let player = Box::leak(Box::new(
        [const { AtomicPtr::new(std::ptr::null_mut()) }; 4],
    ));
    player[2].store(first, SeqCst);
    PLAYER.store(player, SeqCst);
    // SAFETY: the memory is never freed, and only the engine changes it.
    let get = |place: *mut [i32; 16]| unsafe { (&raw const (*place)[5]).read_volatile() };

    let mut client = Client::new();
    let id = format!("{:x} Int", first as u64 + 20);
    client.send(None, "live", "", "", "false").await;
    client.send(None, "pin", &id, "Int", "true").await;
    client
        .until("a path", |s| s["routes"][&id]["found"].is_string())
        .await;
    let path = client.state["routes"][&id]["found"].as_str().unwrap();
    let path = path.to_owned();
    assert!(
        path.starts_with("memory:Int:") && path.ends_with(">10>14"),
        "{path}"
    );
    client.send(None, "live", "", "", "true").await;
    client.send(None, "track", &path, "", "").await;
    client.send(None, "pin", &id, "Int", "false").await;
    let shows = |s: &Value, value: &str| {
        let row = s["rows"].as_array().and_then(|rows| rows.first());
        row.is_some_and(|r| r["id"] == path && r["group"] == "path" && r["value"] == value)
    };
    client.until("the value", |s| shows(s, "4711")).await;
    assert_eq!(client.state["routes"], serde_json::json!({}));
    player[2].store(second, SeqCst);
    client.until("another place", |s| shows(s, "815")).await;
    assert_eq!(client.state["rows"][0]["instance"], second as u64 + 20);

    client.send(Some("lock"), "path", &path, "Int", "99").await;
    client.until("the lock", |s| shows(s, "99")).await;
    player[2].store(first, SeqCst);
    client.until("the lock elsewhere", |s| shows(s, "99")).await;
    assert_eq!([get(first), get(second)], [99, 99]);
    // A new save is loading.
    player[2].store(std::ptr::null_mut(), SeqCst);
    client
        .until("nothing", |s| s["rows"] == serde_json::json!([]))
        .await;
    client
        .send(Some("unlock"), "path", &path, "Int", "99")
        .await;
    client.until("unlocked", |_| true).await;
    // SAFETY: as above.
    unsafe { (&raw mut (*first)[5]).write_volatile(7) };
    player[2].store(first, SeqCst);
    client.until("unlocked value", |s| shows(s, "7")).await;
    client.send(None, "path", &path, "Int", "8").await;
    client.until("an edit", |s| shows(s, "8")).await;
    client.send(None, "untrack", &path, "", "").await;
    client
        .until("the end", |s| s["rows"] == serde_json::json!([]))
        .await;

    // The same place in another version of the game is something else.
    let other = path.replacen("Int:", "Int:1", 1);
    let other = other
        .split_once('|')
        .map(|(_, rest)| format!("memory:Int:1|{rest}"));
    let other = other.unwrap();
    client.send(None, "track", &other, "", "").await;
    client
        .until("outdated", |s| s["routes"][&other] == "outdated")
        .await;
    assert_eq!(client.state["rows"], serde_json::json!([]));
    // Nothing leads to this one.
    let id = format!("{:x} Int", 0x10);
    client.send(None, "pin", &id, "Int", "true").await;
    client
        .until("no path", |s| s["routes"][&id] == "missing")
        .await;
}

/// A value pinned in one run of a Windows game is found and locked in the next,
/// although everything has another address by then.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires Wine and both mingw-w64 compilers"]
fn wine_memory_paths_survive_a_restart() {
    use crate::{
        bridges::{Edit, launch_and_connect},
        state::{PATH, RouteState, UnityRow},
    };
    let _guard = crate::bridges::tests::PORT_LOCK.lock().unwrap();
    for compiler in ["x86_64-w64-mingw32-gcc", "i686-w64-mingw32-gcc"] {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("Offline Game.exe");
        let source = dir.path().join("fixture.c");
        std::fs::write(
            &source,
            r#"
            #include <windows.h>
            #include <stdlib.h>
            struct Bag { int size; int filler[8]; volatile int coins; };
            struct Player { void *name; char filler[40]; struct Bag *bag; };
            struct Player *player;
            int main(void) {
                srand(GetTickCount() ^ GetCurrentProcessId());
                for (int i = 0; i < 200; i++) if (!malloc(rand() % 5000)) return 2;
                player = calloc(1, sizeof *player);
                for (int i = 0; i < 200; i++) if (!malloc(rand() % 5000)) return 2;
                player->bag = calloc(1, sizeof *player->bag);
                player->bag->coins = 135792468;
                int lost = 0;
                for (int i = 0; i < 600; i++) {
                    if (player->bag->coins == 864297531) {
                        if (++lost == 3) return 0;
                        player->bag->coins = 5;
                    }
                    Sleep(100);
                }
                return 1;
            }
        "#,
        )
        .unwrap();
        let built = std::process::Command::new(compiler)
            .arg(&source)
            .arg("-o")
            .arg(&exe)
            .status();
        assert!(built.unwrap().success());
        let game = crate::detector::detect(&exe).unwrap();
        let options = LaunchOptions {
            wrapped: vec!["wine".into(), exe.into_os_string()],
            ..Default::default()
        };
        let mut path: Option<String> = None;
        let mut places = Vec::new();
        for _ in 0..2 {
            let state = SharedState::default();
            let mut session = launch_and_connect(&game, state.clone(), &options).unwrap();
            if let Some(path) = &path {
                let followed = &mut state.lock().unwrap().held.followed;
                followed.entry(path.clone()).or_default().pinned = true;
            }
            let start = Instant::now();
            let wait = |what: &str, done: &dyn Fn() -> bool| {
                while !done() {
                    let late = start.elapsed().as_secs() > 55;
                    assert!(!late, "{compiler} {what}: {}", session.status());
                    std::thread::sleep(Duration::from_millis(50));
                }
            };
            let send = |action: &str, id: &str, value: &str| {
                let edit = Edit::Unity {
                    action: action.into(),
                    id: id.into(),
                    kind: "Int".into(),
                    value: value.into(),
                };
                session.send(edit).unwrap();
            };
            let first =
                || -> Option<UnityRow> { state.lock().unwrap().unity.rows.first().cloned() };
            wait("start", &|| session.live());
            if path.is_none() {
                send("find", "", "135792468");
                wait("a scan", &|| {
                    first().is_some() && !state.lock().unwrap().unity.searching
                });
                let row = first().unwrap();
                send("pin", &row.id, "true");
                let found = || match state.lock().unwrap().unity.routes.get(&row.id) {
                    Some(RouteState::Found(path)) => Some(path.clone()),
                    Some(RouteState::Missing) => panic!("{compiler}: no path"),
                    _ => None,
                };
                wait("a path", &|| found().is_some());
                path = found();
                places.push(row.instance);
                send("match", &row.id, "864297531");
                wait("three edits", &|| {
                    if session.live() {
                        send("match", &row.id, "864297531");
                    }
                    session.finished()
                });
            } else {
                wait("the value", &|| first().is_some());
                let row = first().unwrap();
                assert_eq!(
                    (row.group.as_str(), row.value.as_str()),
                    (PATH, "135792468")
                );
                assert_eq!(Some(&row.id), path.as_ref());
                places.push(row.instance);
                let lock = Edit::Unity {
                    action: row.group,
                    id: row.id,
                    kind: row.kind,
                    value: "864297531".into(),
                };
                crate::state::toggle_lock(&mut state.lock().unwrap().held.locks, lock);
                wait("the lock", &|| session.finished());
            }
            assert_eq!(session.disconnect().unwrap(), "Game exited.");
        }
        assert_ne!(places[0], places[1], "{compiler}");
    }
}
