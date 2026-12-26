use super::*;
use std::sync::{Arc, Mutex, atomic::AtomicBool};

/// Memory with a program file at `base` and a heap at `heap`.
pub(crate) struct Fake {
    pub memory: Mutex<Vec<(u64, Vec<u8>)>>,
    pub width: u8,
    pub base: u64,
    pub heap: u64,
    pub stamp: u32,
    pub running: AtomicBool,
    pub writes: Mutex<usize>,
}

const SIZE: usize = 0x2000;
/// Offset of the root pointer in the program, and of the fields in the objects.
pub(crate) const ROOT: u64 = 0x100;
pub(crate) const PLAYER: u64 = 0x20;
pub(crate) const GOLD: u64 = 0x48;

impl Fake {
    /// `module+ROOT → manager`, `manager+PLAYER → player`, `player+GOLD` holds
    /// the number 500.
    pub fn new(width: u8, base: u64, heap: u64) -> Self {
        let fake = Self {
            memory: Mutex::new(vec![(base, vec![0; SIZE]), (heap, vec![0; SIZE])]),
            width,
            base,
            heap,
            stamp: 7,
            running: AtomicBool::new(true),
            writes: Mutex::new(0),
        };
        fake.pointer(base + ROOT, heap + 0x200);
        fake.pointer(heap + 0x200 + PLAYER, heap + 0x800);
        fake.put(heap + 0x800 + GOLD, &500i32.to_le_bytes());
        fake
    }

    pub fn gold(&self) -> u64 {
        self.heap + 0x800 + GOLD
    }

    pub fn put(&self, address: u64, bytes: &[u8]) {
        let mut memory = self.memory.lock().unwrap();
        let (start, data) = memory
            .iter_mut()
            .find(|(start, data)| (*start..*start + data.len() as u64).contains(&address))
            .unwrap();
        let at = (address - *start) as usize;
        data[at..at + bytes.len()].copy_from_slice(bytes);
    }

    pub fn pointer(&self, address: u64, value: u64) {
        self.put(address, &value.to_le_bytes()[..usize::from(self.width)]);
    }

    pub fn path(&self) -> PointerPath {
        PointerPath {
            width: self.width,
            module: Some("game.exe".into()),
            module_stamp: self.stamp,
            base: ROOT,
            offsets: vec![PLAYER as i64, GOLD as i64],
        }
    }
}

impl Target for Fake {
    fn read(&self, address: u64, buffer: &mut [u8]) -> usize {
        let memory = self.memory.lock().unwrap();
        let Some((start, data)) = memory
            .iter()
            .find(|(start, data)| (*start..*start + data.len() as u64).contains(&address))
        else {
            return 0;
        };
        let at = (address - start) as usize;
        let count = buffer.len().min(data.len() - at);
        buffer[..count].copy_from_slice(&data[at..at + count]);
        count
    }

    fn write(&self, address: u64, bytes: &[u8]) -> bool {
        if Target::read(self, address, &mut vec![0; bytes.len()]) != bytes.len() {
            return false;
        }
        *self.writes.lock().unwrap() += 1;
        self.put(address, bytes);
        true
    }

    fn regions(&self) -> io::Result<Vec<Range<u64>>> {
        let memory = self.memory.lock().unwrap();
        let mut all: Vec<_> = memory
            .iter()
            .map(|(start, data)| *start..*start + data.len() as u64)
            .collect();
        all.sort_by_key(|r| r.start);
        Ok(all)
    }

    fn modules(&self) -> Vec<Module> {
        vec![Module {
            name: "game.exe".into(),
            range: self.base..self.base + SIZE as u64,
            stamp: self.stamp,
        }]
    }

    fn width(&self) -> u8 {
        self.width
    }

    fn alive(&self) -> bool {
        self.running.load(Relaxed)
    }
}

fn settings() -> Settings {
    Settings {
        max_offset: 0x100,
        ..Settings::default()
    }
}

fn run(fake: &Fake, settings: &Settings) -> Outcome {
    scan(fake, fake.gold(), settings, &Control::default()).unwrap()
}

#[test]
fn chains_are_found_and_followed() {
    for (width, base, heap) in [
        (8, 0x7ff6_0000_0000, 0x2_1000_0000),
        (4, 0x40_0000, 0x1200_0000),
    ] {
        let fake = Fake::new(width, base, heap);
        let outcome = run(&fake, &settings());
        assert_eq!(outcome.paths, [fake.path()], "{:?}", outcome.warnings);
        assert!(outcome.warnings.is_empty(), "{:?}", outcome.warnings);
        assert_eq!(
            fake.path().resolve(&fake, &fake.modules(), true),
            Ok(fake.gold())
        );
        // A static value needs no offsets.
        let static_value = scan(&fake, base + 0x40, &settings(), &Control::default()).unwrap();
        assert_eq!(static_value.paths[0].offsets, [0i64; 0]);
        assert_eq!(static_value.paths[0].base, 0x40);
    }
}

#[test]
fn offsets_can_be_negative_and_depth_and_range_limit_them() {
    let fake = Fake::new(8, 0x40_0000, 0x1200_0000);
    // Another way: a pointer behind the value.
    fake.pointer(fake.base + 0x300, fake.gold() + 0x10);
    let found = run(&fake, &settings()).paths;
    assert_eq!(found, [fake.path()]);
    let negative = run(
        &fake,
        &Settings {
            max_negative: 0x20,
            ..settings()
        },
    );
    assert!(negative.paths.iter().any(|p| p.offsets == [-0x10]));
    let shallow = Settings {
        depth: 1,
        ..settings()
    };
    assert!(run(&fake, &shallow).paths.is_empty());
    let narrow = Settings {
        max_offset: 0x30,
        ..settings()
    };
    assert!(run(&fake, &narrow).paths.is_empty());
}

#[test]
fn unstable_roots_and_filters() {
    let fake = Fake::new(8, 0x40_0000, 0x1200_0000);
    let other = Settings {
        modules: vec!["other.dll".into()],
        ..settings()
    };
    assert!(run(&fake, &other).paths.is_empty());
    let outside = Settings {
        from: 0x1200_0000,
        ..settings()
    };
    assert!(run(&fake, &outside).paths.is_empty());
    // Without the root pointer only an absolute path remains.
    fake.pointer(fake.base + ROOT, 0);
    assert!(run(&fake, &settings()).paths.is_empty());
    let unstable = Settings {
        unstable: true,
        ..settings()
    };
    let paths = run(&fake, &unstable).paths;
    assert!(!paths.is_empty() && paths.iter().all(|p| !p.stable()));
}

#[test]
fn a_path_survives_another_load_address_and_rescans() {
    let before = Fake::new(8, 0x40_0000, 0x1200_0000);
    let mut paths = run(&before, &settings()).paths;
    // A path which led there by chance.
    paths.push(PointerPath {
        offsets: vec![0x999],
        ..before.path()
    });
    let after = Fake::new(8, 0x7ff0_0000_0000, 0x3_4000_0000);
    let kept = rescan(&after, &paths, after.gold(), &Control::default()).unwrap();
    assert_eq!(kept, [after.path()]);
    // Rescanning checks only the earlier candidates.
    assert!(
        rescan(&after, &kept, after.gold() + 4, &Control::default())
            .unwrap()
            .is_empty()
    );
    // A new version of the module is noted.
    let mut update = Fake::new(8, 0x40_0000, 0x1200_0000);
    update.stamp = 8;
    assert_eq!(
        after.path().resolve(&update, &update.modules(), true),
        Err(ResolveError::ModuleChanged("game.exe".into()))
    );
    let kept = rescan(&update, &paths, update.gold(), &Control::default()).unwrap();
    assert_eq!(kept[0].module_stamp, 8);
    let cancelled = Control::default();
    cancelled.cancel.store(true, Relaxed);
    assert_eq!(rescan(&update, &paths, update.gold(), &cancelled), None);
}

#[test]
fn broken_chains_name_the_first_bad_step() {
    let fake = Fake::new(8, 0x40_0000, 0x1200_0000);
    let path = fake.path();
    let resolve = |path: &PointerPath| path.resolve(&fake, &fake.modules(), true);
    let with = |change: fn(&mut PointerPath)| {
        let mut path = fake.path();
        change(&mut path);
        path
    };
    assert_eq!(
        resolve(&with(|p| p.width = 4)),
        Err(ResolveError::Width {
            path: 4,
            process: 8
        })
    );
    assert_eq!(
        resolve(&with(|p| p.module = Some("gone.dll".into()))),
        Err(ResolveError::ModuleMissing("gone.dll".into()))
    );
    assert_eq!(
        resolve(&with(|p| p.base = 0x10_0000)),
        Err(ResolveError::Base)
    );
    assert_eq!(
        resolve(&with(|p| p.base = 0x500)),
        Err(ResolveError::Null { step: 1 })
    );
    fake.pointer(fake.heap + 0x200 + PLAYER, 0xdead_0000);
    assert_eq!(
        resolve(&path),
        Err(ResolveError::Unreadable {
            step: 3,
            address: 0xdead_0000 + GOLD
        })
    );
    fake.pointer(fake.heap + 0x200 + PLAYER, u64::MAX - 1);
    assert_eq!(resolve(&path), Err(ResolveError::Overflow { step: 2 }));
    assert!(scan(&fake, 0x1234, &settings(), &Control::default()).is_err());
    let small = Fake::new(4, 0x40_0000, 0x1200_0000);
    small.pointer(small.heap + 0x200 + PLAYER, u64::from(u32::MAX));
    assert_eq!(
        small.path().resolve(&small, &small.modules(), true),
        Err(ResolveError::Overflow { step: 2 })
    );
}

#[test]
fn budgets_and_cancellation_give_partial_results_with_a_warning() {
    let fake = Fake::new(8, 0x40_0000, 0x1200_0000);
    for i in 0..100 {
        fake.pointer(fake.base + 0x400 + i * 8, fake.gold());
    }
    let few = run(
        &fake,
        &Settings {
            max_results: 10,
            ..settings()
        },
    );
    assert_eq!(few.paths.len(), 10);
    assert!(few.warnings.iter().any(|w| w.contains("more paths")));
    let places = run(
        &fake,
        &Settings {
            max_nodes: 5,
            ..settings()
        },
    );
    assert!(places.warnings.iter().any(|w| w.contains("places")));
    // One MiB holds 65536 pointers.
    let big = Fake::new(8, 0x40_0000, 0x1200_0000);
    big.memory.lock().unwrap().push((0x5000_0000, {
        let mut data = vec![0; 1 << 20];
        for word in data.as_chunks_mut::<8>().0 {
            *word = big.gold().to_le_bytes();
        }
        data
    }));
    let budget = run(
        &big,
        &Settings {
            memory_mb: 1,
            ..settings()
        },
    );
    assert!(budget.warnings.iter().any(|w| w.contains("memory budget")));
    let control = Control::default();
    control.cancel.store(true, Relaxed);
    let cancelled = scan(&fake, fake.gold(), &settings(), &control).unwrap();
    assert!(cancelled.warnings.iter().any(|w| w.contains("cancelled")));
    assert!(
        settings().check().is_ok()
            && Settings {
                depth: 8,
                ..settings()
            }
            .check()
            .is_err()
    );
}

#[test]
fn saved_paths_keep_their_meaning_and_reject_damage() {
    let path = PointerPath {
        width: 8,
        module: Some("My Game;v2 ゲーム.exe".into()),
        module_stamp: 0xabcd,
        base: 0x10f0,
        offsets: vec![8, -0x10, 0x20],
    };
    let text = path.encode();
    assert!(text.chars().all(|c| c.is_ascii_graphic()), "{text}");
    assert_eq!(PointerPath::decode(&text), Some(path.clone()));
    let absolute = PointerPath {
        module: None,
        offsets: Vec::new(),
        ..path.clone()
    };
    assert_eq!(PointerPath::decode(&absolute.encode()), Some(absolute));
    for bad in [
        "ptr1;8;-;0;10",
        "ptr1;6;-;0;10;",
        "ptr1;4;-;0;100000000;",
        "ptr1;8;%zz;0;10;",
        "ptr1;8;-;0;10;1000000000",
        "ptr1;8;-;0;10;;x",
        "ptr2;8;-;0;10;",
    ] {
        assert_eq!(PointerPath::decode(bad), None, "{bad}");
    }

    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("scans/game.json");
    let saved = SavedScan::new("game.exe", 8, "Int", "Gold", &settings(), &[path]);
    saved.save(&file).unwrap();
    assert_eq!(SavedScan::load(&file, "GAME.exe", 8), Ok(saved));
    let why = |program, width| SavedScan::load(&file, program, width).unwrap_err();
    assert!(why("game.exe", 4).contains("64-bit"));
    assert!(why("other.exe", 8).contains("game.exe"));
    let good = fs::read_to_string(&file).unwrap();
    for bad in [
        good.replace("\"version\":1", "\"version\":2"),
        good.replace("\"kind\":\"Int\"", "\"kind\":\"Huge\""),
        good[..good.len() / 2].into(),
    ] {
        fs::write(&file, bad).unwrap();
        assert!(SavedScan::load(&file, "game.exe", 8).is_err());
    }
}

/// The synthetic program of the test below: a chain of objects from a variable.
mod synthetic {
    use std::{
        io::{BufRead, Write},
        sync::atomic::{AtomicPtr, Ordering::SeqCst},
    };

    #[repr(C)]
    struct Player {
        other: [u8; 0x48],
        gold: i32,
    }

    #[repr(C)]
    struct Manager {
        other: [u8; 0x20],
        player: *mut Player,
    }

    static ROOT: AtomicPtr<Manager> = AtomicPtr::new(std::ptr::null_mut());

    fn create(gold: i32) {
        let player = Box::into_raw(Box::new(Player {
            other: [0; 0x48],
            gold,
        }));
        let manager = Box::into_raw(Box::new(Manager {
            other: [0; 0x20],
            player,
        }));
        // The old objects stay, so that the new ones are elsewhere.
        ROOT.store(manager, SeqCst);
    }

    fn gold() -> *mut i32 {
        // SAFETY: both were allocated above and are never freed.
        unsafe { &raw mut (*(*ROOT.load(SeqCst)).player).gold }
    }

    fn say(text: String) {
        // Not through `print!`, which the test harness captures.
        let mut out = std::io::stdout();
        writeln!(out, "{text}").unwrap();
        out.flush().unwrap();
    }

    /// Does nothing unless it is started by the test below.
    #[test]
    fn target() {
        if std::env::var_os("UC_SYNTHETIC").is_none() {
            return;
        }
        create(1_234_567);
        let tell = || {
            // SAFETY: `gold` points into an object which is never freed. The
            // trainer changes it from outside.
            let value = unsafe { gold().read_volatile() };
            say(format!(
                "@ {} {} {value}",
                gold() as usize,
                &raw const ROOT as usize
            ));
        };
        tell();
        for line in std::io::stdin().lock().lines() {
            match line.unwrap().as_str() {
                "move" => create(1_234_567),
                "exit" => break,
                _ => (),
            }
            tell();
        }
    }
}

#[cfg(not(target_os = "android"))]
pub(crate) mod live {
    use super::super::super::{Process, Role, handle::Handle, serve};
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        process::{Child, ChildStdin, ChildStdout, Command, Stdio},
        time::{Duration, Instant},
    };
    use tokio::io::AsyncWriteExt;

    /// This test program, or with `UC_SYNTHETIC_EXE` another build of it.
    fn program() -> std::path::PathBuf {
        std::env::var_os("UC_SYNTHETIC_EXE")
            .map_or_else(|| std::env::current_exe().unwrap(), Into::into)
            .canonicalize()
            .unwrap()
    }

    /// A running copy of the synthetic program.
    pub(crate) struct Game {
        child: Child,
        input: ChildStdin,
        output: std::io::Lines<BufReader<ChildStdout>>,
        /// Where its number is, and the variable which leads there.
        pub gold: u64,
        pub root: u64,
        pub value: i32,
    }

    impl Game {
        pub fn start() -> Self {
            let name = module_path!()
                .split_once("::")
                .unwrap()
                .1
                .replace("::live", "::synthetic::target");
            let program = program();
            // A Windows build of these tests can stand in for a game in Wine.
            let mut command = if program.extension().is_some_and(|e| e == "exe") && cfg!(unix) {
                let mut command = Command::new("wine");
                command.arg(&program);
                command
            } else {
                Command::new(&program)
            };
            let mut child = command
                .args(["--exact", &name, "--nocapture", "--test-threads=1"])
                .env("UC_SYNTHETIC", "1")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let input = child.stdin.take().unwrap();
            let output = BufReader::new(child.stdout.take().unwrap()).lines();
            let mut game = Self {
                child,
                input,
                output,
                gold: 0,
                root: 0,
                value: 0,
            };
            game.hear();
            game
        }

        fn hear(&mut self) {
            loop {
                let line = self.output.next().expect("the program ended").unwrap();
                if let Some((_, rest)) = line.split_once("@ ") {
                    let mut parts = rest.split(' ');
                    self.gold = parts.next().unwrap().parse().unwrap();
                    self.root = parts.next().unwrap().parse().unwrap();
                    self.value = parts.next().unwrap().parse().unwrap();
                    return;
                }
            }
        }

        pub fn ask(&mut self, what: &str) {
            writeln!(self.input, "{what}").unwrap();
            self.hear();
        }

        pub fn open(&self) -> Process {
            Process::open(self.child.id(), &program()).unwrap()
        }

        /// The session's scanner for this program, as after Attach.
        pub fn session(&self) -> (Arc<Handle>, Session) {
            let process = self.open();
            let state = crate::state::SharedState::default();
            let (stream, other) = tokio::io::duplex(1024 * 1024);
            let (lines, mut queued) = tokio::sync::mpsc::unbounded_channel::<String>();
            let shared = state.clone();
            let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
            let thread = std::thread::spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                runtime.block_on(async {
                    let (mut read, mut write) = tokio::io::split(other);
                    let drain = async {
                        let mut sink = tokio::io::sink();
                        let send = async {
                            while let Some(line) = queued.recv().await {
                                let line = format!("{line}\n");
                                let _ = write.write_all(line.as_bytes()).await;
                            }
                        };
                        let _ = tokio::join!(tokio::io::copy(&mut read, &mut sink), send);
                    };
                    tokio::select! {
                        _ = serve(process, stream, "", Role::Generic, Some(shared)) => (),
                        _ = drain => (),
                        _ = stopped => (),
                    }
                });
            });
            let start = Instant::now();
            let handle = loop {
                if let Some(handle) = state.lock().unwrap().memory.clone() {
                    break handle;
                }
                assert!(start.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(5));
            };
            let session = Session {
                lines,
                stop: Some(stop),
                thread: Some(thread),
            };
            (handle, session)
        }
    }

    pub(crate) struct Session {
        /// Commands to the scanner, as the window sends them.
        pub lines: tokio::sync::mpsc::UnboundedSender<String>,
        stop: Option<tokio::sync::oneshot::Sender<()>>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl Drop for Session {
        fn drop(&mut self) {
            drop(self.stop.take());
            let _ = self.thread.take().unwrap().join();
        }
    }

    impl Drop for Game {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    #[test]
    fn a_saved_path_is_locked_only_while_it_leads_to_the_value() {
        let mut game = Game::start();
        let (handle, session) = game.session();
        let settings = Settings {
            depth: 3,
            max_offset: 0x80,
            ..Settings::default()
        };
        let target = handle.target().unwrap();
        let outcome = scan(target, game.gold, &settings, &Control::default()).unwrap();
        let path = outcome.paths.into_iter().find(PointerPath::stable).unwrap();
        let id = format!("memory:Int:{}", path.encode());
        let send = |op: &str, value: &str| {
            let line = serde_json::json!({
                "type": "unity", "op": op, "action": "path",
                "id": id, "kind": "Int", "value": value,
            });
            session.lines.send(line.to_string()).unwrap();
        };
        let wait = |game: &mut Game, wanted| {
            let start = Instant::now();
            loop {
                game.ask("value");
                if game.value == wanted {
                    return;
                }
                assert!(start.elapsed() < Duration::from_secs(10), "{}", game.value);
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        send("lock", "999");
        wait(&mut game, 999);
        // The new object is found and held as well.
        game.ask("move");
        wait(&mut game, 999);
        send("unlock", "999");
        std::thread::sleep(Duration::from_millis(600));
        game.ask("move");
        std::thread::sleep(Duration::from_millis(600));
        game.ask("value");
        assert_eq!(game.value, 1_234_567);
    }

    #[test]
    fn a_real_program_is_scanned_restarted_and_rescanned() {
        let mut game = Game::start();
        let process = game.open();
        let modules = Target::modules(&process);
        let exe = program();
        assert!(
            modules[0]
                .name
                .eq_ignore_ascii_case(&exe.file_name().unwrap().to_string_lossy())
        );
        let settings = Settings {
            depth: 3,
            max_offset: 0x80,
            ..Settings::default()
        };
        let outcome = scan(&process, game.gold, &settings, &Control::default()).unwrap();
        let expected = PointerPath {
            width: if cfg!(target_pointer_width = "64") {
                8
            } else {
                4
            },
            module: Some(modules[0].name.clone()),
            module_stamp: modules[0].stamp,
            base: game.root - modules[0].range.start,
            offsets: vec![0x20, 0x48],
        };
        assert!(
            outcome.paths.contains(&expected),
            "{:?} {:?}",
            outcome.warnings,
            outcome.paths
        );

        // The objects are created anew, the path follows.
        let before = game.gold;
        game.ask("move");
        assert_ne!(game.gold, before);
        assert_eq!(
            expected.resolve(&process, &Target::modules(&process), true),
            Ok(game.gold)
        );
        assert!(Target::write(&process, game.gold, &42i32.to_le_bytes()));
        game.ask("value");
        assert_eq!(game.value, 42);
        // Code is not data.
        assert!(!Target::write(&process, modules[0].range.start, &[0]));

        // A restart: new process, new addresses.
        drop(game);
        assert!(!Target::alive(&process));
        assert!(!Target::write(&process, before, &[0]));
        let game = Game::start();
        let process = game.open();
        let kept = rescan(&process, &outcome.paths, game.gold, &Control::default()).unwrap();
        assert!(kept.contains(&expected), "{kept:?}");
    }
}
