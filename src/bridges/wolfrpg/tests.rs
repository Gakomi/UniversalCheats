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
        tokio::spawn(run(process, side));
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

fn row<'a>(state: &'a Value, id: &str) -> Option<&'a Value> {
    state["rows"].as_array()?.iter().find(|r| r["id"] == id)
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
        client.send(None, "find", "", kind, first).await;
        client
            .until("first scan", |s| {
                s["searching"] == false && row(s, &id).is_some()
            })
            .await;
        set(second);
        client.send(None, "filter", "", "", second).await;
        client
            .until("next scan", |s| {
                s["searching"] == false && row(s, &id).is_some_and(|r| r["value"] == second)
            })
            .await;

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

#[test]
fn values_across_chunks_are_found_once() {
    let exe = std::env::current_exe().unwrap();
    let mut engine = Engine::new(Process::open(std::process::id(), &exe).unwrap());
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
    for first in [true, false] {
        engine.start(Kind::Long, &value.to_string(), first).unwrap();
        while engine.scan.is_some() {
            engine.step();
        }
        assert_eq!(inside(&engine.matches), expected);
    }
    std::hint::black_box(&memory);
}

#[test]
fn decimals_match_what_games_display() {
    for (text, value, found) in [
        ("100", 99.6, true),
        ("100", 100.6, false),
        ("25.5", 25.52, true),
        ("25.5", 25.6, false),
    ] {
        let target = Kind::Double.target(text).unwrap();
        let bytes = f64::to_le_bytes(value);
        assert_eq!(Kind::Double.matches(&bytes, &target), found, "{text}");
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
    let edit = Edit::Unity {
        action: "find".into(),
        id: String::new(),
        kind: "Int".into(),
        value: "100".into(),
    };
    session.send(edit).unwrap();
    wait("matches", 30, &|| {
        let data = &state.lock().unwrap().unity;
        !data.searching && data.matches > 0
    });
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
