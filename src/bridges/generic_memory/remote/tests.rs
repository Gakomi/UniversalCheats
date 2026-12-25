use super::*;
use crate::{
    bridges::Edit,
    detector::EngineKind,
    state::{Followed, PATH, RouteState, SharedState},
};
use std::{
    io::{BufRead, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    time::Instant,
};

pub(in crate::bridges) const TOKEN: &str = "/777777777777777777777777777777777777777777777777";

#[test]
fn only_the_games_own_memory_is_listed() {
    let maps = "\
12c00000-22c00000 rw-p 00000000 00:00 0                                  [anon:dalvik-main space (region space)]
70000000-70100000 rw-p 00000000 00:00 0                                  [anon:scudo:primary]
70100000-70200000 rw-p 00000000 00:00 0                                  [anon:libc_malloc]
70200000-70300000 rw-p 00000000 00:00 0
70300000-70400000 r--p 00000000 00:00 0                                  [anon:scudo:primary]
70400000-70500000 ---p 00000000 00:00 0
70500000-70600000 rw-s 00000000 00:05 9                                  /dev/ashmem/gralloc (deleted)
70600000-70700000 rw-p 00000000 00:00 0                                  [anon:stack_and_tls:812]
70700000-70800000 r-xp 00000000 fe:2c 7                                  /data/app/x/base.apk
70800000-70810000 rw-p 00100000 fe:2c 7                                  /data/app/x/base.apk
70810000-70820000 rw-p 00000000 00:00 0                                  [anon:.bss]
70900000-70910000 rw-p 00100000 fe:2c 8                                  /system/lib64/libutils.so
70910000-70920000 rw-p 00000000 00:00 0                                  [anon:.bss]
70a00000-70b00000 rw-p 00000000 00:00 0                                  [anon:v8]
";
    let listed = parse(
        maps,
        Some(&(0x7070_0000..0x7082_0000)),
        &(0x7020_4000..0x7020_8000),
    );
    assert_eq!(
        listed,
        [
            0x7000_0000..0x7010_0000,
            0x7010_0000..0x7020_0000,
            0x7020_0000..0x7020_4000,
            0x7020_8000..0x7030_0000,
            0x7080_0000..0x7081_0000,
            0x7081_0000..0x7082_0000,
            0x70a0_0000..0x70b0_0000,
        ]
    );
}

#[test]
fn an_app_without_the_token_is_no_game() {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = listener.local_addr().unwrap();
    for hello in [
        "/another\n".to_owned(),
        format!(
            "universalcheats-memory 1 {}\n{}{{}}\n",
            "0".repeat(32),
            "0".repeat(64)
        ),
        "x".repeat(2000),
    ] {
        let mut app = TcpStream::connect(address).unwrap();
        app.write_all(hello.as_bytes()).unwrap();
        assert!(Remote::greet(listener.accept().unwrap().0, TOKEN).is_err());
        // It has learned nothing but a proof for this one connection.
        let mut seen = String::new();
        let _ = app.read_to_string(&mut seen);
        assert!(!seen.contains(&TOKEN[1..]));
    }
}

/// The stand-in from tests/cocos_native, which contains the real bridge.
struct Game {
    app: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Game {
    fn start() -> Self {
        let command = std::env::var("COCOS_GAME").expect("see tests/cocos_native/run.sh");
        let mut app = Command::new("sh")
            .args(["-c", &command])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = app.stdin.take().unwrap();
        let output = BufReader::new(app.stdout.take().unwrap());
        let mut game = Self { app, input, output };
        assert_eq!(game.line(), "ready");
        game
    }

    fn line(&mut self) -> String {
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        line.trim().to_owned()
    }

    /// Its gold, HP, time as it believes, and how wrong its time of day is.
    fn ask(&mut self, command: &str) -> [f64; 4] {
        writeln!(self.input, "{command}").unwrap();
        let line = self.line();
        let numbers: Vec<f64> = line.split(' ').map(|n| n.parse().unwrap()).collect();
        numbers.try_into().unwrap()
    }

    /// How fast its time goes.
    fn pace(&mut self) -> f64 {
        std::thread::sleep(Duration::from_millis(100));
        let (start, before) = (Instant::now(), self.ask("show"));
        std::thread::sleep(Duration::from_millis(1500));
        let after = self.ask("show");
        assert!(
            after[3].abs() < 0.1,
            "the time of day is off by {}",
            after[3]
        );
        (after[2] - before[2]) / start.elapsed().as_secs_f64()
    }
}

impl Drop for Game {
    fn drop(&mut self) {
        let _ = self.app.kill();
        let _ = self.app.wait();
    }
}

/// The whole way from a click to the memory of a game and back.
#[test]
#[ignore = "started by tests/cocos_native/run.sh"]
fn a_real_bridge_is_searched_locked_followed_and_sped_up() {
    let _port = crate::bridges::tests::PORT_LOCK.lock().unwrap();
    let state = SharedState::default();
    let connect = || {
        let kind = EngineKind::Cocos;
        crate::bridges::native::connect(kind, TOKEN, state.clone(), Default::default()).unwrap()
    };
    let wait = |what: &str, done: &mut dyn FnMut() -> bool| {
        let start = Instant::now();
        while !done() {
            let state = state.lock().unwrap();
            let routes = &state.unity.routes;
            assert!(start.elapsed().as_secs() < 60, "{what}, {routes:?}");
            drop(state);
            std::thread::sleep(Duration::from_millis(20));
        }
        println!("{what}: {:.1} s", start.elapsed().as_secs_f32());
    };
    let mut session = connect();
    let send = |session: &crate::bridges::Session, action: &str, id: &str, kind: &str, value| {
        let [action, id, kind, value] = [action, id, kind, value].map(str::to_owned);
        let edit = Edit::Unity {
            action,
            id,
            kind,
            value,
        };
        session.send(edit).unwrap()
    };
    let scanned = |what: &str| {
        // A command is answered before its scan begins.
        std::thread::sleep(Duration::from_millis(400));
        wait(what, &mut || !state.lock().unwrap().unity.searching);
        let state = state.lock().unwrap();
        println!("  {} results. {}", state.unity.matches, state.unity.message);
        let mut rows = state.unity.rows.iter().filter(|r| r.owner == "match");
        (state.unity.matches, rows.next().map(|r| r.id.clone()))
    };

    let mut game = Game::start();
    wait("connected", &mut || session.live());
    send(&session, "find", "", "Int", "4711");
    let (count, _) = scanned("first scan");
    assert!(count >= 1);
    game.ask("gold 4712");
    send(&session, "filter", "", "increased", "");
    let (count, id) = scanned("next scan");
    let id = id.unwrap();
    assert_eq!(count, 1);
    send(&session, "match", &id, "Int", "99999");
    wait("change", &mut || game.ask("show")[0] == 99999.);
    // Unknown values, and one that is not a whole number.
    send(&session, "find", "", "Float", "");
    assert!(scanned("unknown scan").0 >= 1);
    send(&session, "find", "", "Float", "37.5");
    assert!(scanned("float scan").0 >= 1);

    // A path leads there again, also after a restart.
    send(&session, "pin", &id, "Int", "true");
    let mut path = String::new();
    wait("path", &mut || {
        let state = state.lock().unwrap();
        match state.unity.routes.get(&id) {
            Some(RouteState::Found(found)) => path.clone_from(found),
            Some(RouteState::Missing) => panic!("there is no path"),
            _ => (),
        }
        !path.is_empty()
    });
    println!("  {path}");
    let follow = Followed {
        pinned: true,
        picked: None,
    };
    let row = |value: &str| {
        let state = state.lock().unwrap();
        let mut rows = state.unity.rows.iter();
        rows.any(|r| (&*r.group, &*r.id, &*r.value) == (PATH, &*path, value))
    };
    state
        .lock()
        .unwrap()
        .held
        .followed
        .insert(path.clone(), follow);
    wait("followed", &mut || row("99999"));
    send(&session, PATH, &path, "Int", "123");
    wait("change by path", &mut || game.ask("show")[0] == 123.);
    crate::state::toggle_lock(
        &mut state.lock().unwrap().held.locks,
        Edit::Unity {
            action: PATH.into(),
            id: path.clone(),
            kind: "Int".into(),
            value: "500".into(),
        },
    );
    wait("lock", &mut || game.ask("show")[0] == 500.);
    game.ask("gold 3");
    wait("lock holds", &mut || game.ask("show")[0] == 500.);
    // The game puts it somewhere else.
    game.ask("move");
    game.ask("gold 4");
    wait("lock follows", &mut || game.ask("show")[0] == 500.);
    state.lock().unwrap().held.locks.clear();

    // Time goes faster and slower, for new and old engines.
    wait("speed available", &mut || {
        state.lock().unwrap().unity.speed_available
    });
    for clock in ["old 0", "old 1"] {
        game.ask(clock);
        for speed in [1., 4., 0.5, 1.] {
            session.set_speed(speed).unwrap();
            wait("speed", &mut || state.lock().unwrap().unity.scale == speed);
            let pace = game.pace();
            println!("  {clock}: {speed}x is {pace:.2}x");
            assert!((pace / f64::from(speed) - 1.).abs() < 0.15, "{pace}");
        }
    }
    state.lock().unwrap().held.speed = Some(4.);

    drop(game);
    wait("game over", &mut || !session.connected());
    assert!(state.lock().unwrap().unity.rows.is_empty());
    let mut game = Game::start();
    wait("connected again", &mut || session.live());
    wait("found by its path", &mut || row("4711"));
    send(&session, PATH, &path, "Int", "77");
    wait("change after a restart", &mut || game.ask("show")[0] == 77.);
    wait("speed after a restart", &mut || {
        state.lock().unwrap().unity.scale == 4.
    });
    assert!(game.pace() > 3.);

    // The trainer leaves nothing behind and can come back.
    let start = Instant::now();
    session.disconnect().unwrap();
    assert!(start.elapsed() < Duration::from_secs(2));
    assert!((game.pace() - 1.).abs() < 0.15);
    let session = connect();
    wait("the trainer comes back", &mut || session.live());
    // Nor does it wait for a game that Android has stopped.
    let start = Instant::now();
    drop(session);
    assert!(start.elapsed() < Duration::from_secs(2));
}
