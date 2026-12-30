use super::generic_memory::Role;
#[cfg(not(target_os = "android"))]
use super::generic_memory::Scope;
use super::{godot, injector, launcher, mailbox, mv_mz, provision, renpy, rgss, unity, unreal};
use crate::{
    config::SharedSettings,
    detector::Game,
    state::{ActorField, GameState, Held, LockKey, Locks, PATH, SharedState, is_memory_path},
    variables::Ask,
};
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashSet},
    io, thread,
    time::{Duration, Instant},
};
use tokio::{
    net::TcpListener,
    sync::{mpsc, oneshot, watch},
};

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Edit {
    Unity {
        action: String,
        id: String,
        kind: String,
        value: String,
    },
    Store {
        key: String,
        value: serde_json::Value,
    },
    Gold {
        value: u64,
    },
    Actor {
        id: u32,
        field: ActorField,
        value: u64,
    },
    Stat {
        id: u32,
        index: usize,
        value: i64,
    },
    Item {
        id: u32,
        value: u32,
    },
    Switch {
        id: u32,
        value: bool,
    },
    Variable {
        id: u32,
        value: serde_json::Value,
    },
}

impl Edit {
    pub fn key(&self) -> LockKey {
        match self {
            Self::Unity { action, id, .. } => LockKey::Unity(action.clone(), id.clone()),
            Self::Store { key, .. } => LockKey::Store(key.clone()),
            Self::Gold { .. } => LockKey::Gold,
            Self::Actor { id, field, .. } => LockKey::Actor(*id, *field),
            Self::Stat { id, index, .. } => LockKey::Stat(*id, *index),
            Self::Item { id, .. } => LockKey::Item(*id),
            Self::Switch { id, .. } => LockKey::Switch(*id),
            Self::Variable { id, .. } => LockKey::Variable(*id),
        }
    }
}

const FREEZE_TICK: Duration = Duration::from_millis(120);
/// How long an error of the game stays in the status line.
const ERROR_TIME: Duration = Duration::from_secs(6);
// Bridges drain a bounded queue once per frame.
const LOCK_BATCH: usize = 32;

/// What one connection knows of the locks and followed values. Bridges clamp
/// locked values every frame; this keeps them informed and re-sends any value
/// that drifted. A new connection starts empty, so it gets everything again.
#[derive(Default)]
struct Freeze {
    sent: Locks,
    tracked: HashSet<String>,
    /// Ren'Py variables that the game sends in addition to the plain ones.
    paths: BTreeSet<String>,
    drifted: HashSet<LockKey>,
}

impl Freeze {
    fn commands(&mut self, state: &SharedState) -> Vec<String> {
        #[derive(Serialize)]
        struct Command<'a> {
            op: &'static str,
            #[serde(flatten)]
            edit: &'a Edit,
        }
        let encode = |op, edit: &Edit| serde_json::to_string(&Command { op, edit }).ok();
        let track = |action: &str, path: &str, kind: &str, value: &str| {
            serde_json::to_string(&Edit::Unity {
                action: action.into(),
                id: path.into(),
                kind: kind.into(),
                value: value.into(),
            })
            .ok()
        };
        let mut state = state.lock().unwrap();
        let mut out = Vec::new();
        let paths: BTreeSet<_> = {
            let locks = state.held.locks.keys().filter_map(|key| match key {
                LockKey::Store(path) if !path.starts_with("Plugin: ") => Some(path),
                _ => None,
            });
            let paths = locks.chain(&state.held.pinned);
            let paths = paths.filter(|path| !state.store.contains_key(*path));
            paths.cloned().collect()
        };
        if paths != self.paths {
            let ask = Ask::Follow {
                paths: paths.iter().cloned().collect(),
            };
            out.extend(serde_json::to_string(&ask).ok());
            self.paths = paths;
        }
        let Held {
            locks, followed, ..
        } = &mut state.held;
        self.sent.retain(|key, edit| {
            if out.len() >= LOCK_BATCH || locks.contains_key(key) {
                return true;
            }
            out.extend(encode("unlock", edit));
            false
        });
        followed.retain(|path, value| {
            let key = LockKey::Unity(PATH.into(), path.clone());
            if out.len() >= LOCK_BATCH || self.sent.contains_key(&key) {
                return true;
            }
            let wanted = value.pinned || locks.contains_key(&key);
            if wanted && self.tracked.insert(path.clone()) {
                // Name the object, as others may have the same path.
                let (group, id) = match &value.picked {
                    Some((group, id, _)) if group != "pref" => (group.as_str(), id.as_str()),
                    _ => ("", ""),
                };
                out.extend(track("track", path, group, id));
            }
            wanted
        });
        self.tracked.retain(|path| {
            if out.len() >= LOCK_BATCH || followed.contains_key(path) {
                return true;
            }
            out.extend(track("untrack", path, "", ""));
            false
        });
        for (key, edit) in &state.held.locks {
            if out.len() >= LOCK_BATCH {
                break;
            }
            if !self.drifted.contains(key) && self.sent.get(key) == Some(edit) {
                continue;
            }
            // A saved lock can name an actor who has not joined yet. Snapshots of
            // these engines hold every value, so wait until this one appears.
            if !matches!(key, LockKey::Unity(..)) && state.current(key).is_none() {
                continue;
            }
            self.drifted.remove(key);
            out.extend(encode("lock", edit));
            self.sent.insert(key.clone(), edit.clone());
        }
        // An unlock must reach the bridge before edits made after it.
        while out.len() < LOCK_BATCH
            && let Some(edit) = state.held.outbox.pop_front()
        {
            out.extend(serde_json::to_string(&edit).ok());
        }
        out
    }

    fn observe(&mut self, state: &GameState) {
        self.drifted = state.drifted().cloned().collect();
    }
}

fn speed_command(speed: f32) -> String {
    format!(r#"{{"cmd":"set_speed","speed":{speed}}}"#)
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    #[serde(alias = "unreal", alias = "godot")]
    Unity,
    Overlay,
    Snapshot,
    Error,
    Waiting,
    /// The game's own thread is busy or paused, but the bridge is there.
    Beat,
}

// Decode directly through serde_json so numeric map keys use its JSON key parser.
#[derive(Deserialize)]
struct Incoming {
    #[serde(alias = "unreal", alias = "godot")]
    unity: Option<crate::state::UnityState>,
    #[serde(rename = "type")]
    kind: Kind,
    state: Option<GameState>,
    message: Option<String>,
}

const LIVE: &str = "Connected · Live";
/// Snapshots arrive several times per second.
const QUIET: Duration = Duration::from_secs(3);

#[derive(Default)]
struct Status {
    connected: bool,
    toggle: bool,
    text: String,
    edits: Option<mpsc::Sender<String>>,
    /// The last message of the game, and the usual time between two of them.
    heard: Option<Instant>,
    interval: Duration,
    /// Only the bridge answers, as the game does not go on.
    paused: bool,
}

impl Status {
    fn new(text: &str) -> Self {
        Self {
            text: text.into(),
            ..Default::default()
        }
    }

    fn hear(&mut self) {
        let now = Instant::now();
        if let Some(last) = self.heard.replace(now) {
            let step = now - last;
            // Pauses would hide how fast the connection is.
            if step < QUIET {
                self.interval = match self.interval {
                    Duration::ZERO => step,
                    usual => (usual * 7 + step) / 8,
                };
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    /// Values arrive.
    Live,
    /// Connected, but no values yet or for a while.
    Quiet,
    Waiting,
}

pub struct Session {
    pub launch_details: String,
    status: watch::Receiver<Status>,
    stop: Option<oneshot::Sender<()>>,
    worker: Option<thread::JoinHandle<io::Result<String>>>,
    /// Works beside the session and ends after it.
    #[cfg(not(target_os = "android"))]
    companion: Option<Box<dyn std::any::Any + Send>>,
}

/// Tells the user how far a game is that is still on its way here.
#[cfg(not(target_os = "android"))]
pub struct Reporter(watch::Sender<Status>);

#[cfg(not(target_os = "android"))]
impl Reporter {
    pub fn connected(&self) -> bool {
        self.0.borrow().connected
    }

    pub fn say(&self, text: &str) {
        self.0.send_if_modified(|status| {
            let new = !status.connected && status.text != text;
            if new {
                status.text = text.into();
            }
            new
        });
    }
}

impl Session {
    /// A live connection that leads nowhere.
    #[cfg(all(test, not(target_os = "android")))]
    pub fn test() -> Self {
        Self::listening().0
    }
    /// The same with what is sent to the game.
    #[cfg(all(test, not(target_os = "android")))]
    pub fn listening() -> (Self, mpsc::Receiver<String>) {
        let (edits, sent) = mpsc::channel(64);
        let (_, status) = watch::channel(Status {
            connected: true,
            edits: Some(edits),
            heard: Some(Instant::now()),
            ..Status::new(LIVE)
        });
        let (stop, stopped) = oneshot::channel();
        let worker = thread::spawn(|| {
            let _ = stopped.blocking_recv();
            Ok(String::new())
        });
        let session = Self {
            launch_details: String::new(),
            status,
            stop: Some(stop),
            worker: Some(worker),
            #[cfg(not(target_os = "android"))]
            companion: None,
        };
        (session, sent)
    }
    /// The same before the game has connected.
    #[cfg(all(test, not(target_os = "android")))]
    pub fn waiting() -> Self {
        let mut session = Self::test();
        session.status = watch::channel(Status::new("Waiting for game…")).1;
        session
    }
    pub fn connected(&self) -> bool {
        self.status.borrow().connected
    }
    pub fn toggle(&self) -> bool {
        self.status.borrow().toggle
    }
    #[cfg(test)]
    pub fn status(&self) -> String {
        self.status.borrow().text.clone()
    }
    /// How the connection is doing, in a few words and in detail.
    pub fn health(&self) -> (Health, String, String) {
        let status = self.status.borrow();
        let Some(heard) = status.heard.filter(|_| status.connected) else {
            return (Health::Waiting, status.text.clone(), String::new());
        };
        if status.paused {
            let detail = "The game is paused or loading. Switch to it or tap it: it applies changes and sends its values once it goes on.";
            return (
                Health::Quiet,
                "Connected · Game paused".into(),
                detail.into(),
            );
        }
        let age = heard.elapsed();
        let mut detail = format!("Last update {:.1} s ago", age.as_secs_f32());
        if !status.interval.is_zero() {
            detail += &format!(", usually every {} ms", status.interval.as_millis());
        }
        if age >= QUIET {
            detail += ". The game may be loading, paused or minimized.";
            let text = format!("Connected · No update for {} s", age.as_secs());
            return (Health::Quiet, text, detail);
        }
        let health = if status.edits.is_some() {
            Health::Live
        } else {
            Health::Quiet
        };
        (health, status.text.clone(), detail)
    }
    pub fn live(&self) -> bool {
        self.status.borrow().edits.is_some()
    }
    pub fn send(&self, edit: Edit) -> Result<(), String> {
        self.enqueue(serde_json::to_string(&edit).map_err(|e| e.to_string())?)
    }
    pub fn set_speed(&self, speed: f32) -> Result<(), String> {
        if !(0.25..=10.0).contains(&speed) {
            return Err("Speed must be between 0.25× and 10×.".into());
        }
        self.enqueue(speed_command(speed))
    }
    /// Asks a Ren'Py game for variables.
    pub fn ask(&self, ask: &Ask) -> Result<(), String> {
        self.enqueue(serde_json::to_string(ask).map_err(|e| e.to_string())?)
    }
    /// Searches inside a Unity, Unreal or Ren'Py game.
    pub fn scan(&self, request: &crate::scan::Request) -> Result<(), String> {
        #[derive(serde::Serialize)]
        struct Command<'a> {
            cmd: &'a str,
            #[serde(flatten)]
            request: &'a crate::scan::Request,
        }
        let command = Command {
            cmd: "scan",
            request,
        };
        self.enqueue(serde_json::to_string(&command).map_err(|e| e.to_string())?)
    }
    fn enqueue(&self, edit: String) -> Result<(), String> {
        self.status
            .borrow()
            .edits
            .as_ref()
            .ok_or("Waiting for game state.")?
            .try_send(edit)
            .map_err(|e| format!("Edit not sent: {e}"))
    }
    pub fn finished(&self) -> bool {
        self.worker.as_ref().is_none_or(|w| w.is_finished())
    }
    pub fn disconnect(&mut self) -> io::Result<String> {
        if let Some(tx) = self.stop.take() {
            let _ = tx.send(());
        }
        let result = match self.worker.take() {
            Some(w) => w
                .join()
                .map_err(|_| io::Error::other("Bridge worker stopped unexpectedly."))?,
            None => Ok("Disconnected".into()),
        };
        #[cfg(not(target_os = "android"))]
        drop(self.companion.take());
        result
    }
    #[cfg(not(target_os = "android"))]
    pub fn accompany(&mut self, companion: impl std::any::Any + Send) {
        self.companion = Some(Box::new(companion));
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Err(e) = self.disconnect() {
            eprintln!("Disconnect: {e}");
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Mode {
    #[cfg(not(target_os = "android"))]
    Memory,
    #[cfg(not(target_os = "android"))]
    Genome,
    #[cfg(not(target_os = "android"))]
    Sims4,
    /// A game whose bridge only passes its memory on.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    App,
    /// The same for Unreal games on Android, whose objects the trainer knows.
    UnrealApp,
    Godot,
    Unreal,
    Unity,
    Plugins,
    Rgss,
    RenPy,
}

enum Installation {
    /// WOLF RPG games are edited from outside.
    #[cfg(not(target_os = "android"))]
    None,
    /// The Genome Engine and The Sims 4 as well. They exchange messages through files.
    Unreal(unreal::Installation),
    /// Unity and Godot need nothing beyond the listed files.
    Files(provision::Installation),
    RenPy(renpy::Installation),
    Plugins(injector::Installation),
    Ruby(rgss::Installation),
}

impl Installation {
    fn restore(&mut self) -> io::Result<()> {
        match self {
            #[cfg(not(target_os = "android"))]
            Self::None => Ok(()),
            Self::Files(files) => files.restore(),
            Self::Unreal(files) => files.restore(),
            Self::RenPy(files) => files.restore(),
            Self::Plugins(files) => files.restore(),
            Self::Ruby(files) => files.restore(),
        }
    }
}

pub(super) fn launch_and_connect(
    game: &Game,
    state: SharedState,
    options: &launcher::LaunchOptions,
    mode: Mode,
) -> io::Result<Session> {
    #[cfg(not(target_os = "android"))]
    let mut command = launcher::command(game, options)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let port = rgss::PORT;
    let listener = runtime
        .block_on(TcpListener::bind(("127.0.0.1", port)))
        .map_err(|e| io::Error::other(format!("Cannot bind 127.0.0.1:{port}: {e}")))?;
    // Both protocols share this port. Keep it reserved across recovery and injection.
    if matches!(mode, Mode::Plugins | Mode::Rgss) {
        super::recovery::recover_if_needed(game, false)?;
    }
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(|e| io::Error::other(e.to_string()))?;
    let path = format!(
        "/{}",
        bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
    );
    // The Epic Games Launcher would take our arguments for a part of the address.
    // It also stays open and would give this session to games started later, so
    // the bridges find it in their file instead.
    #[cfg(not(target_os = "android"))]
    let direct = options.epic.is_none();
    let mut installation = match mode {
        Mode::Unreal => {
            // For the search in process memory beside the bridge.
            #[cfg(target_os = "linux")]
            super::generic_memory::adopt_descendants()?;
            #[cfg(not(target_os = "android"))]
            if direct {
                command.env("UNIVERSALCHEATS_SESSION", &path);
            }
            Installation::Unreal(unreal::install(game, &path)?)
        }
        #[cfg(not(target_os = "android"))]
        Mode::Genome => {
            #[cfg(target_os = "linux")]
            {
                super::generic_memory::adopt_descendants()?;
                launcher::override_dll(&mut command, "version");
            }
            Installation::Unreal(super::genome::install(game, &path)?)
        }
        #[cfg(not(target_os = "android"))]
        Mode::Sims4 => {
            #[cfg(target_os = "linux")]
            super::generic_memory::adopt_descendants()?;
            Installation::Unreal(super::sims4::install(game, &path)?)
        }
        Mode::Unity => {
            #[cfg(not(target_os = "android"))]
            if direct {
                command.env("UNIVERSALCHEATS_SESSION", &path);
                unity::borderless(game, &mut command);
            }
            Installation::Files(unity::install(game, &path)?)
        }
        Mode::Godot => Installation::Files(godot::install(game, &path)?),
        Mode::App | Mode::UnrealApp => {
            return Err(io::Error::other("This game is not started here."));
        }
        #[cfg(not(target_os = "android"))]
        Mode::Memory => {
            #[cfg(target_os = "linux")]
            {
                super::generic_memory::adopt_descendants()?;
                command.env("UNIVERSALCHEATS_GAME", &path);
                super::generic_memory::configure_speed(
                    &mut command,
                    &path,
                    options.settings.lock().unwrap().fast_speed(),
                );
                launcher::release_pipes(&mut command);
            }
            Installation::None
        }
        Mode::RenPy => Installation::RenPy(renpy::Installation::install(game, &path)?),
        Mode::Rgss => Installation::Ruby(rgss::Installation::install(game, &path)?),
        Mode::Plugins => {
            let url = format!("ws://{}{path}", listener.local_addr()?);
            Installation::Plugins(injector::Installation::install(game, &url)?)
        }
    };
    #[cfg(target_os = "linux")]
    {
        command = match mode {
            Mode::Unity => unity::prepare(game, command)?,
            Mode::Unreal => unreal::prepare(game, command)?,
            _ => command,
        };
    }
    #[cfg(not(target_os = "android"))]
    let speed_token = if command
        .get_envs()
        .any(|(k, _)| k == "UNIVERSALCHEATS_WOLF_SPEED")
    {
        path.clone()
    } else {
        String::new()
    };
    #[cfg(not(target_os = "android"))]
    let mut launch_details = launcher::details(&command);
    #[cfg(target_os = "android")]
    let mut launch_details = format!("Bridge ready at 127.0.0.1:18492. {}", options.handoff);
    if let Some(exe) = &game.executable {
        launch_details.push_str(&format!("\nExecutable: {}", exe.display()));
    }
    eprintln!("{launch_details}");
    let files = match &installation {
        Installation::Unreal(files) => Some(files.ipc.clone()),
        _ => None,
    };
    let startup_log = (mode == Mode::Unity).then(|| unity::StartupLog::new(game));
    #[cfg(not(target_os = "android"))]
    let (monitor_exe, exited) = {
        // Follow the game's own processes, not the launcher we started: Steam
        // games may restart themselves and leave the first process behind.
        let relaunches = options.steam_id.is_some()
            || options.epic.is_some()
            || matches!(
                mode,
                Mode::Unity
                    | Mode::Unreal
                    | Mode::Godot
                    | Mode::Memory
                    | Mode::Genome
                    | Mode::Sims4
            )
            || game.root.join("steam_appid.txt").is_file()
            || crate::steam::installed(&game.root).is_some();
        let monitor_exe = relaunches.then(|| game.executable.clone()).flatten();
        crate::log(format_args!(
            "Game files are prepared; starting the process."
        ));
        let mut child = command.spawn().map_err(|e| {
            io::Error::other(format!(
                "Could not start {}: {e}",
                command.get_program().to_string_lossy()
            ))
        })?;
        crate::log(format_args!("Process {} started.", child.id()));
        let (exit, exited) = oneshot::channel();
        // Keep reaping the child even if the user disconnects without closing the game.
        thread::spawn(move || {
            let result = child.wait();
            eprintln!("Launcher finished: {result:?}");
            let _ = exit.send(result);
        });
        (monitor_exe, exited)
    };
    *state.lock().unwrap() = GameState::default();
    let (stop, stopped) = oneshot::channel();
    let (tx, status) = watch::channel(Status::new("Waiting for game…"));
    let settings = options.settings.clone();
    #[cfg(not(target_os = "android"))]
    let memory = (mode == Mode::Memory)
        .then(|| game.executable.clone())
        .flatten();
    #[cfg(not(target_os = "android"))]
    let role = if game.engine.memory_only() {
        Role::Generic
    } else {
        Role::Wolf
    };
    #[cfg(not(target_os = "android"))]
    let connection = status.clone();
    let worker = thread::Builder::new()
        .name("game-bridge".into())
        .spawn(move || {
            let result = runtime.block_on(async {
                #[cfg(target_os = "android")]
                let wait = std::future::pending::<io::Result<String>>();
                #[cfg(not(target_os = "android"))]
                let wait = async {
                    if let Some(exe) = monitor_exe {
                        crate::steam::monitor(exe, exited, || connection.borrow().connected).await
                    } else {
                        exited
                            .await
                            .map_err(io::Error::other)
                            .and_then(|r| r)
                            .map(|s| {
                                if s.success() {
                                    format!("Game exited ({s}).")
                                } else {
                                    format!(
                                        "Launch failed ({s}). Check the terminal for runner errors."
                                    )
                                }
                            })
                    }
                };
                let diagnostics = async {
                    if let Some(log) = startup_log {
                        tokio::time::sleep(Duration::from_secs(15)).await;
                        while !tx.borrow().connected {
                            let text = log.status();
                            tx.send_modify(|s| s.text = text);
                            tokio::time::sleep(Duration::from_secs(5)).await;
                        }
                    }
                    std::future::pending::<()>().await
                };
                tokio::select! {
                    _ = diagnostics => unreachable!(),
                    _ = stopped => Ok("Disconnected. The game can keep running.".into()),
                    result = wait => result,
                    result = async {
                        #[cfg(not(target_os = "android"))]
                        if let Some(exe) = memory {
                            return serve_memory(&exe, &state, &tx, &speed_token, role, &path).await;
                        }
                        match files {
                            // The bound port still keeps other sessions out.
                            Some(dir) => serve_files(&dir, &path, &state, &tx).await,
                            None => serve(listener, path, state, tx.clone(), mode, settings).await,
                        }
                    } => result,
                }
            });
            installation
                .restore()
                .map_err(|e| io::Error::other(format!("Cleanup incomplete: {e}")))?;
            result
        })?;
    Ok(Session {
        launch_details,
        status,
        stop: Some(stop),
        worker: Some(worker),
        #[cfg(not(target_os = "android"))]
        companion: None,
    })
}

#[cfg(not(target_os = "android"))]
pub(super) fn attach(
    process: super::generic_memory::Process,
    exe: &std::path::Path,
    state: SharedState,
) -> io::Result<Session> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let guard = std::net::TcpListener::bind(("127.0.0.1", rgss::PORT))?;
    let (stop, stopped) = oneshot::channel();
    let (tx, status) = watch::channel(Status::new("Attaching…"));
    *state.lock().unwrap() = GameState::default();
    let worker = thread::Builder::new()
        .name("attached-game".into())
        .spawn(move || {
            let _guard = guard;
            runtime.block_on(async {
                tokio::select! {
                    _ = stopped => Ok("Disconnected. The game can keep running.".into()),
                    _ = memory_exchange(process, &state, &tx, "", Role::Generic) => Ok("Game exited.".into()),
                }
            })
        })?;
    Ok(Session {
        launch_details: format!("Attached to {}", exe.display()),
        status,
        stop: Some(stop),
        worker: Some(worker),
        #[cfg(not(target_os = "android"))]
        companion: None,
    })
}

/// Opens the memory of a game which another session started. It waits for the
/// game, also after a restart, until it is disconnected.
#[cfg(not(target_os = "android"))]
pub(super) fn beside(exe: std::path::PathBuf, state: SharedState) -> io::Result<Session> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let (stop, stopped) = oneshot::channel();
    let (tx, status) = watch::channel(Status::new("Waiting for the game's process…"));
    *state.lock().unwrap() = GameState::default();
    let launch_details = format!("Memory of {}", exe.display());
    let worker = thread::Builder::new()
        .name("game-memory".into())
        .spawn(move || {
            runtime.block_on(async {
                tokio::select! {
                    _ = stopped => Ok("Disconnected.".into()),
                    result = serve_memory(&exe, &state, &tx, "", Role::Beside, "") => result,
                }
            })
        })?;
    Ok(Session {
        launch_details,
        status,
        stop: Some(stop),
        worker: Some(worker),
        #[cfg(not(target_os = "android"))]
        companion: None,
    })
}

/// Serve a game that already contains its bridge and is started separately.
#[cfg(any(target_os = "android", test))]
pub(super) fn listen(
    mode: Mode,
    token: &str,
    state: SharedState,
    settings: SharedSettings,
) -> io::Result<Session> {
    let (tx, status) = watch::channel(Status::new("Waiting for game…"));
    listen_as(mode, token, state, settings, tx, status)
}

#[cfg(not(target_os = "android"))]
pub(super) fn listen_with_reporter(
    mode: Mode,
    token: &str,
    state: SharedState,
    settings: SharedSettings,
) -> io::Result<(Session, Reporter)> {
    let (tx, status) = watch::channel(Status::new("Waiting for game…"));
    let session = listen_as(mode, token, state, settings, tx.clone(), status)?;
    Ok((session, Reporter(tx)))
}

fn listen_as(
    mode: Mode,
    token: &str,
    state: SharedState,
    settings: SharedSettings,
    tx: watch::Sender<Status>,
    status: watch::Receiver<Status>,
) -> io::Result<Session> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let port = rgss::PORT;
    let listener = runtime
        .block_on(TcpListener::bind(("127.0.0.1", port)))
        .map_err(|e| io::Error::other(format!("Cannot bind 127.0.0.1:{port}: {e}")))?;
    let (stop, stopped) = oneshot::channel();
    *state.lock().unwrap() = GameState::default();
    let token = token.to_owned();
    let worker = thread::Builder::new()
        .name("native-game".into())
        .spawn(move || {
            runtime.block_on(async {
                tokio::select! {
                    _ = stopped => Ok("Disconnected. The game can keep running.".into()),
                    result = async {
                        if matches!(mode, Mode::App | Mode::UnrealApp) {
                            return serve_app(listener, token, state, tx, mode).await;
                        }
                        serve(listener, token, state, tx, mode, settings).await
                    } => result,
                }
            })
        })?;
    Ok(Session {
        launch_details: format!("Bridge port: 127.0.0.1:{port}"),
        status,
        stop: Some(stop),
        worker: Some(worker),
        #[cfg(not(target_os = "android"))]
        companion: None,
    })
}

#[cfg(not(target_os = "android"))]
async fn memory_exchange(
    process: super::generic_memory::Process,
    state: &SharedState,
    status: &watch::Sender<Status>,
    token: &str,
    role: Role,
) {
    use tokio_util::codec::{Framed, LinesCodec};
    let (session, side) = tokio::io::duplex(1024 * 1024);
    tokio::join!(
        super::generic_memory::serve(process, side, token, role, Some(state.clone())),
        exchange(Framed::new(session, LinesCodec::new()), state, status, None),
    );
}

#[cfg(not(target_os = "android"))]
async fn serve_memory(
    exe: &std::path::Path,
    state: &SharedState,
    status: &watch::Sender<Status>,
    token: &str,
    role: Role,
    launch: &str,
) -> io::Result<String> {
    let mut processes = sysinfo::System::new();
    let mut ended: Option<Instant> = None;
    let scope = if role == Role::Generic {
        Scope::Launch(launch)
    } else {
        Scope::Game
    };
    loop {
        match super::generic_memory::find(&mut processes, exe, scope) {
            Ok(Some(process)) => {
                let start = Instant::now();
                memory_exchange(process, state, status, token, role).await;
                if role != Role::Wolf {
                    forget_addresses(state);
                }
                // One that ends right away was a launcher or is starting again.
                // Then the monitor decides, which waits longer.
                let over = match role {
                    Role::Wolf => start.elapsed() >= Duration::from_secs(5),
                    Role::Beside => false,
                    _ => true,
                };
                ended = over.then(Instant::now);
            }
            // Only the game counts. Wine's own programs may stay a while.
            Ok(None) if ended.is_some_and(|at| at.elapsed() >= Duration::from_secs(1)) => {
                return Ok("Game exited.".into());
            }
            Ok(None) => (),
            Err(e) => {
                status.send_modify(|s| s.text = e.to_string());
            }
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// Addresses, pins and locks must never migrate to a successor of the game.
fn forget_addresses(state: &SharedState) {
    let mut state = state.lock().unwrap();
    let held = std::mem::take(&mut state.held);
    *state = GameState::default();
    state.held.speed = held.speed;
    // These are found by their path instead.
    state.held.followed = held.followed;
}

/// Works on the memory of an app until it closes, again and again.
async fn serve_app(
    listener: TcpListener,
    token: String,
    state: SharedState,
    status: watch::Sender<Status>,
    mode: Mode,
) -> io::Result<String> {
    use super::{
        generic_memory::{remote::Remote, serve},
        unreal_android,
    };
    use tokio_util::codec::{Framed, LinesCodec};
    /// Ends a read which waits for a game that Android has stopped. Before that,
    /// the other thread has a moment to leave the game as it was.
    struct HangUp(std::net::TcpStream, std::sync::mpsc::Receiver<()>);
    impl Drop for HangUp {
        fn drop(&mut self) {
            let _ = self.1.recv_timeout(Duration::from_millis(1500));
            let _ = self.0.shutdown(std::net::Shutdown::Both);
        }
    }
    loop {
        let (stream, _) = listener.accept().await?;
        let stream = stream.into_std()?;
        stream.set_nonblocking(false)?;
        let (over, wait) = std::sync::mpsc::channel::<()>();
        let _hang_up = HangUp(stream.try_clone()?, wait);
        let (session, side) = tokio::io::duplex(1024 * 1024);
        let (greeted, ready) = oneshot::channel();
        let token = token.clone();
        let shared = state.clone();
        thread::Builder::new()
            .name("game-memory".into())
            .spawn(move || {
                let _over = over;
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build();
                match (Remote::greet(stream, &token), runtime) {
                    (Ok(game), Ok(runtime)) => {
                        let _ = greeted.send(());
                        if mode == Mode::UnrealApp {
                            runtime.block_on(unreal_android::run(game, side));
                        } else {
                            runtime.block_on(serve(game, side, "", Role::App, Some(shared)));
                        }
                    }
                    (Err(e), _) | (_, Err(e)) => eprintln!("Game refused: {e}"),
                }
            })?;
        if ready.await.is_ok() {
            exchange(
                Framed::new(session, LinesCodec::new()),
                &state,
                &status,
                None,
            )
            .await;
            forget_addresses(&state);
        }
    }
}

async fn serve_files(
    dir: &std::path::Path,
    token: &str,
    state: &SharedState,
    status: &watch::Sender<Status>,
) -> io::Result<String> {
    use tokio_util::codec::{Framed, LinesCodec};
    loop {
        let first = mailbox::accept(dir, token).await;
        let (session, side) = tokio::io::duplex(1024 * 1024);
        // The pump closes its side when the mod goes quiet, ending the exchange.
        tokio::join!(
            mailbox::pump(dir, token, first, side),
            exchange(Framed::new(session, LinesCodec::new()), state, status, None),
        );
    }
}

/// How long a Ren'Py game may take to load its scripts again.
const RELOAD: Duration = Duration::from_secs(12);

async fn serve(
    listener: TcpListener,
    path: String,
    state: SharedState,
    status: watch::Sender<Status>,
    mode: Mode,
    settings: SharedSettings,
) -> io::Result<String> {
    let mut played = false;
    loop {
        let (stream, _) = if played && mode == Mode::RenPy {
            // The script connects once per start. Reloading it is another start.
            match tokio::time::timeout(RELOAD, listener.accept()).await {
                Ok(connection) => connection?,
                Err(_) => return Ok("Ren'Py disconnected.".into()),
            }
        } else {
            listener.accept().await?
        };
        if matches!(mode, Mode::RenPy | Mode::Rgss | Mode::Godot) {
            if let Some(lines) = rgss::authenticate(stream, &path).await {
                exchange(lines, &state, &status, None).await;
                played = true;
            }
            continue;
        }
        if let Some(socket) = mv_mz::authenticate(stream, &path).await {
            // Only the JavaScript bridge listens for the overlay key in game.
            let keys = (mode == Mode::Plugins).then_some(&settings);
            exchange(socket, &state, &status, keys).await;
        }
    }
}

async fn exchange<S, E>(
    mut socket: S,
    state: &SharedState,
    status: &watch::Sender<Status>,
    settings: Option<&SharedSettings>,
) where
    S: Stream<Item = Result<String, E>> + Sink<String> + Unpin,
{
    let (edits, mut commands) = mpsc::channel::<String>(128);
    status.send_modify(|s| {
        *s = Status {
            connected: true,
            toggle: s.toggle,
            heard: Some(Instant::now()),
            ..Status::new("Connected · Load a save or start a game")
        };
    });
    {
        let state = &mut *state.lock().unwrap();
        state.tree = None;
        // Objects have other numbers after a restart, so only locks by name
        // still mean the same value. Unsent edits are stale.
        let held = &mut state.held;
        held.outbox.clear();
        held.locks.retain(|key, _| match key {
            // The user has to see first that its path still leads to the value.
            key if is_memory_path(key) => false,
            LockKey::Unity(action, _) => [PATH, "pref", "scale"].contains(&action.as_str()),
            _ => true,
        });
        for value in held.followed.values_mut() {
            value.picked = None;
        }
    }
    let mut live = false;
    let mut greeted = false;
    let mut freeze = Freeze::default();
    // The bridge script starts out listening for the default key.
    let mut hotkey = crate::config::ToggleKey::default();
    let mut tick = tokio::time::interval(FREEZE_TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut error: Option<tokio::time::Instant> = None;
    'session: loop {
        tokio::select! {
            _ = tick.tick() => {
                if live && error.is_some_and(|at| at.elapsed() > ERROR_TIME) {
                    error = None;
                    status.send_modify(|s| s.text = LIVE.into());
                }
                let mut frames = if live { freeze.commands(state) } else { Vec::new() };
                if let Some(settings) = settings {
                    let key = settings.lock().unwrap().toggle_key;
                    if key != hotkey {
                        hotkey = key;
                        frames.push(key.message());
                    }
                }
                for text in frames {
                    if socket.send(text).await.is_err() { break 'session; }
                }
            }
            Some(text) = commands.recv() => {
                // An unlock must reach the bridge before edits made after it.
                for text in freeze.commands(state) {
                    if socket.send(text).await.is_err() { break 'session; }
                }
                if socket.send(text).await.is_err() { break; }
            }
            frame = socket.next() => {
                let was_live = live;
                if matches!(frame, Some(Ok(_))) {
                    status.send_modify(Status::hear);
                }
                match frame {
                    Some(Ok(data)) => match serde_json::from_str(&data) {
                        Ok(Incoming {kind: Kind::Overlay,..}) => status.send_modify(|s| s.toggle = !s.toggle),
                        Ok(Incoming {kind: Kind::Unity, unity: Some(unity), ..}) => {
                            let mut state = state.lock().unwrap();
                            state.speed = Some(unity.scale);
                            state.unity = unity;
                            freeze.observe(&state);
                            drop(state);
                            status.send_modify(|s| s.paused = false);
                            live = true;
                        }
                        Ok(Incoming { kind: Kind::Snapshot, state: Some(snapshot), .. }) => {
                            let mut state = state.lock().unwrap();
                            state.replace(snapshot);
                            freeze.observe(&state);
                            drop(state);
                            status.send_modify(|s| s.paused = false);
                            live = true;
                        }
                        Ok(Incoming { kind: Kind::Beat, .. }) => status.send_modify(|s| s.paused = true),
                        Ok(Incoming { kind: Kind::Waiting, .. }) => {
                            live = false;
                            status.send_modify(|s| { s.text = "Waiting for game data…".into(); s.edits = None; });
                        }
                        Ok(Incoming { kind: Kind::Error, message: Some(message), .. }) => {
                            error = Some(tokio::time::Instant::now());
                            status.send_modify(|s| s.text = format!("Game: {message}"));
                        }
                        Ok(_) => status.send_modify(|s| s.text = "Incomplete bridge message".into()),
                        Err(e) => {
                            status.send_modify(|s| { s.text = format!("Invalid snapshot: {e}"); s.edits = None; });
                            live = false;
                        }
                    },
                    Some(Err(_)) | None => break,
                }
                if live && !was_live {
                    status.send_modify(|s| { s.text = LIVE.into(); s.edits = Some(edits.clone()); });
                    // The game starts at its own speed.
                    let speed = state.lock().unwrap().held.speed;
                    if !std::mem::replace(&mut greeted, true)
                        && let Some(speed) = speed.filter(|s| *s != 1.)
                        && socket.send(speed_command(speed)).await.is_err()
                    {
                        break;
                    }
                }
            }
        }
    }
    status.send_modify(|s| {
        s.connected = false;
        s.paused = false;
        s.text = "Connection lost · waiting for game…".into();
        s.edits = None;
    });
}

#[tokio::test]
async fn rgss_tcp_protocol() {
    use tokio::net::TcpStream;
    use tokio_util::codec::{Framed, LinesCodec};
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, mut rx) = watch::channel(Status::default());
    let state = SharedState::default();
    let server = tokio::spawn(serve(
        listener,
        "/session".into(),
        state.clone(),
        tx,
        Mode::Rgss,
        Default::default(),
    ));
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        let mut bad = Framed::new(TcpStream::connect(addr).await.unwrap(), LinesCodec::new());
        bad.send("/wrong").await.unwrap();
        assert!(bad.next().await.is_none());
        let mut client = Framed::new(TcpStream::connect(addr).await.unwrap(), LinesCodec::new());
        client.send("/session").await.unwrap();
        client.send(r#"{"type":"snapshot","state":{"gold":42,"actors":{},"items":{},"switches":{},"variables":{}}}"#).await.unwrap();
        let sender = rx.wait_for(|s| s.edits.is_some()).await.unwrap().edits.clone().unwrap();
        assert_eq!(state.lock().unwrap().gold, 42);
        sender.send(serde_json::to_string(&Edit::Item { id: 5, value: 9 }).unwrap()).await.unwrap();
        assert_eq!(client.next().await.unwrap().unwrap(), r#"{"type":"item","id":5,"value":9}"#);
        let lock = r#"{"op":"lock","type":"gold","value":42}"#;
        state.lock().unwrap().held.locks.insert(LockKey::Gold, Edit::Gold { value: 42 });
        assert_eq!(client.next().await.unwrap().unwrap(), lock);
        // Drift re-sends the lock, and the snapshot must not erase it.
        client.send(r#"{"type":"snapshot","state":{"gold":7,"actors":{},"items":{},"switches":{},"variables":{}}}"#).await.unwrap();
        assert_eq!(client.next().await.unwrap().unwrap(), lock);
        state.lock().unwrap().held.locks.clear();
        sender.send(serde_json::to_string(&Edit::Gold { value: 1 }).unwrap()).await.unwrap();
        assert_eq!(client.next().await.unwrap().unwrap(), r#"{"op":"unlock","type":"gold","value":42}"#);
        assert_eq!(client.next().await.unwrap().unwrap(), r#"{"type":"gold","value":1}"#);
    }).await.unwrap();
    server.abort();
}

#[tokio::test]
async fn loopback_protocol() {
    use tokio_tungstenite::tungstenite::Message;
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let settings = SharedSettings::default();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let (tx, mut rx) = watch::channel(Status::default());
    let state = SharedState::default();
    let server = tokio::spawn(serve(
        listener,
        "/session".into(),
        state.clone(),
        tx,
        Mode::Plugins,
        settings.clone(),
    ));
    tokio::time::timeout(Duration::from_secs(5), async {
        assert!(tokio_tungstenite::connect_async(format!("{url}/wrong")).await.is_err());
        let (mut client, _) = tokio_tungstenite::connect_async(format!("{url}/session")).await.unwrap();
        client.send(Message::text(r#"{"type":"snapshot","state":{"gold":100,"actors":{},"items":{},"switches":{},"variables":{"7":{"name":"Score","value":-42}}}}"#)).await.unwrap();
        let sender = rx.wait_for(|s| s.edits.is_some()).await.unwrap().edits.clone().unwrap();
        assert_eq!(state.lock().unwrap().variables[&7].value, -42);
        sender.send(serde_json::to_string(&Edit::Gold { value: 123 }).unwrap()).await.unwrap();
        let frame = client.next().await.unwrap().unwrap();
        assert_eq!(serde_json::from_str::<serde_json::Value>(frame.to_text().unwrap()).unwrap(), serde_json::json!({"type":"gold","value":123}));
        settings.lock().unwrap().toggle_key = crate::config::ToggleKey::F8;
        let frame = client.next().await.unwrap().unwrap();
        let hotkey: serde_json::Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
        assert_eq!((&hotkey["type"], &hotkey["codes"]), (&"hotkey".into(), &serde_json::json!([119])));
        client.close(None).await.unwrap();
        drop(rx.wait_for(|s| s.edits.is_none()).await.unwrap());
    }).await.unwrap();
    server.abort();
}

/// A game that restarts gets its speed, locks and pinned values again.
#[tokio::test]
async fn a_new_connection_gets_everything_again() {
    use crate::state::Followed;
    use tokio::net::TcpStream;
    use tokio_util::codec::{Framed, LinesCodec};
    const SNAPSHOT: &str = r#"{"type":"unity","unity":{"scale":1.0,"rows":[],"message":""}}"#;
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, mut rx) = watch::channel(Status::default());
    let state = SharedState::default();
    let value = |action: &str, id: &str| Edit::Unity {
        action: action.into(),
        id: id.into(),
        kind: "Int".into(),
        value: "5".into(),
    };
    {
        let held = &mut state.lock().unwrap().held;
        held.speed = Some(2.);
        for (path, pinned) in [("Player.hp", false), ("Player.name", true)] {
            let picked = Some(("field".into(), format!("7:{path}"), 7));
            held.followed
                .insert(path.into(), Followed { pinned, picked });
        }
        for edit in [value(PATH, "Player.hp"), value("field", "9:mp")] {
            held.locks.insert(edit.key(), edit);
        }
    }
    let server = tokio::spawn(serve(
        listener,
        "/session".into(),
        state.clone(),
        tx,
        Mode::Godot,
        Default::default(),
    ));
    let track = |id: &str| {
        format!(r#"{{"type":"unity","action":"track","id":"{id}","kind":"","value":""}}"#)
    };
    let lock =
        r#"{"op":"lock","type":"unity","action":"path","id":"Player.hp","kind":"Int","value":"5"}"#;
    tokio::time::timeout(Duration::from_secs(5), async {
        for _ in 0..2 {
            let stream = TcpStream::connect(addr).await.unwrap();
            let mut client = Framed::new(stream, LinesCodec::new());
            client.send("/session").await.unwrap();
            client.send(SNAPSHOT).await.unwrap();
            // The row number of another run could now be another object, so it is
            // neither used to find a value nor locked.
            for expected in [
                speed_command(2.),
                track("Player.hp"),
                track("Player.name"),
                lock.into(),
            ] {
                assert_eq!(client.next().await.unwrap().unwrap(), expected);
            }
            assert!(!rx.borrow().paused);
            client.send(r#"{"type":"beat"}"#).await.unwrap();
            drop(rx.wait_for(|s| s.paused).await.unwrap());
            client.send(SNAPSHOT).await.unwrap();
            drop(rx.wait_for(|s| !s.paused).await.unwrap());
        }
    })
    .await
    .unwrap();
    drop(rx.wait_for(|s| !s.connected).await.unwrap());
    server.abort();

    // Unlock first, then stop following, then send edits in small batches.
    let mut freeze = Freeze::default();
    assert_eq!(freeze.commands(&state).len(), 3);
    {
        let held = &mut state.lock().unwrap().held;
        held.locks.clear();
        held.outbox
            .extend((0..40).map(|_| value(PATH, "Player.name")));
    }
    let commands = freeze.commands(&state);
    assert_eq!(commands.len(), LOCK_BATCH);
    assert_eq!(commands[0], lock.replace("lock", "unlock"));
    assert_eq!(commands[1], track("Player.hp").replace("track", "untrack"));
    assert_eq!(state.lock().unwrap().held.followed.len(), 1);
    assert_eq!(freeze.commands(&state).len(), 10);
    assert!(freeze.commands(&state).is_empty());
}

/// Ren'Py always sends its plain variables, and others while they are pinned or
/// locked.
#[test]
fn pinned_paths_are_asked_for() {
    let state = SharedState::default();
    {
        let state = &mut *state.lock().unwrap();
        state.store.insert("gold".into(), 5.into());
        state.held.pinned = ["gold", "hero.hp"].map(String::from).into();
        let lock = Edit::Store {
            key: "persistent.best".into(),
            value: 3.into(),
        };
        state.held.locks.insert(lock.key(), lock);
    }
    let follow = |paths: &str| format!(r#"{{"cmd":"follow","paths":[{paths}]}}"#);
    let both = follow(r#""hero.hp","persistent.best""#);
    let mut freeze = Freeze::default();
    // A lock waits until its value exists.
    assert_eq!(freeze.commands(&state), [&*both]);
    assert!(freeze.commands(&state).is_empty());
    let deep = [("persistent.best".to_owned(), 1.into())];
    state.lock().unwrap().deep = deep.into();
    let lock = freeze.commands(&state);
    assert!(lock.len() == 1 && lock[0].contains(r#""op":"lock""#));
    state.lock().unwrap().held.pinned.clear();
    let one = follow(r#""persistent.best""#);
    assert_eq!(freeze.commands(&state), [one]);
    // The next connection starts with it again.
    state.lock().unwrap().held.pinned.insert("hero.hp".into());
    assert_eq!(Freeze::default().commands(&state)[0], both);
}
