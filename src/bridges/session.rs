use super::{injector, launcher, mv_mz, renpy, rgss, unity, unreal};
use crate::{
    detector::Game,
    state::{GameState, SharedState},
};
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use serde::{Deserialize, Serialize};
use std::{io, thread};
use tokio::{
    net::TcpListener,
    sync::{mpsc, oneshot, watch},
};

#[derive(Serialize, Debug)]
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
        field: &'static str,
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

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    #[serde(alias = "unreal")]
    Unity,
    Overlay,
    Snapshot,
    Error,
    Waiting,
}

// Decode directly through serde_json so numeric map keys use its JSON key parser.
#[derive(Deserialize)]
struct Incoming {
    #[serde(alias = "unreal")]
    unity: Option<crate::state::UnityState>,
    #[serde(rename = "type")]
    kind: Kind,
    state: Option<GameState>,
    message: Option<String>,
}

struct Status {
    connected: bool,
    toggle: bool,
    text: String,
    edits: Option<mpsc::Sender<Edit>>,
}

pub struct Session {
    pub launch_details: String,
    status: watch::Receiver<Status>,
    stop: Option<oneshot::Sender<()>>,
    worker: Option<thread::JoinHandle<io::Result<String>>>,
}

impl Session {
    pub fn connected(&self) -> bool {
        self.status.borrow().connected
    }
    pub fn toggle(&self) -> bool {
        self.status.borrow().toggle
    }
    pub fn status(&self) -> String {
        self.status.borrow().text.clone()
    }
    pub fn live(&self) -> bool {
        self.status.borrow().edits.is_some()
    }
    pub fn send(&self, edit: Edit) -> Result<(), String> {
        self.status
            .borrow()
            .edits
            .as_ref()
            .ok_or("Waiting for game state")?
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
        match self.worker.take() {
            Some(w) => w
                .join()
                .map_err(|_| io::Error::other("Bridge worker stopped unexpectedly"))?,
            None => Ok("Disconnected".into()),
        }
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
    Unreal,
    Unity,
    Plugins,
    Rgss,
    RenPy,
}

enum Installation {
    Unreal(unreal::Installation),
    Unity(unity::Installation),
    RenPy(renpy::Installation),
    Plugins(injector::Installation),
    Ruby(rgss::Installation),
}

impl Installation {
    fn restore(&mut self) -> io::Result<()> {
        match self {
            Self::Unity(files) => files.restore(),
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
    #[cfg(not(target_os = "android"))]
    let mut launch_details = launcher::details(&command);
    #[cfg(target_os = "android")]
    let mut launch_details = format!("Bridge ready at 127.0.0.1:18492. {}", options.handoff);
    if let Some(exe) = &game.executable {
        launch_details.push_str(&format!("\nExecutable: {}", exe.display()));
    }
    eprintln!("{launch_details}");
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
    let mut installation = match mode {
        Mode::Unreal => {
            #[cfg(not(target_os = "android"))]
            command.env("UNIVERSALCHEATS_SESSION", &path);
            Installation::Unreal(unreal::Installation::install(game)?)
        }
        Mode::Unity => {
            #[cfg(not(target_os = "android"))]
            command.env("UNIVERSALCHEATS_SESSION", &path);
            Installation::Unity(unity::Installation::install(game)?)
        }
        Mode::RenPy => Installation::RenPy(renpy::Installation::install(game, &path)?),
        Mode::Rgss => Installation::Ruby(rgss::Installation::install(game, &path)?),
        Mode::Plugins => {
            let url = format!("ws://{}{path}", listener.local_addr()?);
            Installation::Plugins(injector::Installation::install(game, &url)?)
        }
    };
    #[cfg(not(target_os = "android"))]
    let (monitor_exe, exited) = {
        let has_steam_appid = game.root.join("steam_appid.txt").is_file();
        let monitor_exe = (options.steam_id.is_some() || has_steam_appid)
            .then(|| game.executable.clone())
            .flatten();
        let mut child = command.spawn().map_err(|e| {
            io::Error::other(format!(
                "Could not start {}: {e}",
                command.get_program().to_string_lossy()
            ))
        })?;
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
    let (tx, status) = watch::channel(Status {
        connected: false,
        toggle: false,
        text: "Waiting for game…".into(),
        edits: None,
    });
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
                tokio::select! {
                    _ = stopped => Ok("Disconnected. The game can keep running.".into()),
                    result = wait => result,
                    result = serve(listener, path, state, tx, mode) => result,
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
    })
}

async fn serve(
    listener: TcpListener,
    path: String,
    state: SharedState,
    status: watch::Sender<Status>,
    mode: Mode,
) -> io::Result<String> {
    loop {
        let (stream, _) = listener.accept().await?;
        if matches!(mode, Mode::RenPy | Mode::Rgss | Mode::Unreal) {
            if let Some(lines) = rgss::authenticate(stream, &path).await {
                exchange(lines, &state, &status).await;
                if mode == Mode::Unreal {
                    return Ok("Unreal disconnected.".into());
                }
                if mode == Mode::RenPy {
                    return Ok("Ren'Py disconnected.".into());
                }
            }
            continue;
        }
        if let Some(socket) = mv_mz::authenticate(stream, &path).await {
            exchange(socket, &state, &status).await;
            if mode == Mode::Unity {
                return Ok("Unity disconnected.".into());
            }
        }
    }
}

async fn exchange<S, E>(mut socket: S, state: &SharedState, status: &watch::Sender<Status>)
where
    S: Stream<Item = Result<String, E>> + Sink<String> + Unpin,
{
    let (edits, mut commands) = mpsc::channel::<Edit>(128);
    status.send_modify(|s| {
        s.connected = true;
        s.text = "Connected · Load a save or start a game".into();
        s.edits = None;
    });
    let mut live = false;
    loop {
        tokio::select! {
            Some(edit) = commands.recv() => {
                let Ok(text) = serde_json::to_string(&edit) else { continue };
                if socket.send(text).await.is_err() { break; }
            }
            frame = socket.next() => {
                match frame {
                    Some(Ok(data)) => match serde_json::from_str(&data) {
                        Ok(Incoming {kind: Kind::Overlay,..}) => status.send_modify(|s| s.toggle = !s.toggle),
                        Ok(Incoming {kind: Kind::Unity, unity: Some(unity), ..}) => {
                            state.lock().unwrap().unity = unity;
                            if !live {
                                status.send_modify(|s| { s.text = "Live".into(); s.edits = Some(edits.clone()); });
                                live = true;
                            }
                        }
                        Ok(Incoming { kind: Kind::Snapshot, state: Some(snapshot), .. }) => {
                            *state.lock().unwrap() = snapshot;
                            if !live {
                                status.send_modify(|s| { s.text = "Live".into(); s.edits = Some(edits.clone()); });
                                live = true;
                            }
                        }
                        Ok(Incoming { kind: Kind::Waiting, .. }) => {
                            live = false;
                            status.send_modify(|s| { s.text = "Waiting for game data…".into(); s.edits = None; });
                        }
                        Ok(Incoming { kind: Kind::Error, message: Some(message), .. }) => {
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
            }
        }
    }
    status.send_modify(|s| {
        s.connected = false;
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
    let (tx, mut rx) = watch::channel(Status {
        connected: false,
        toggle: false,
        text: String::new(),
        edits: None,
    });
    let state = SharedState::default();
    let server = tokio::spawn(serve(
        listener,
        "/session".into(),
        state.clone(),
        tx,
        Mode::Rgss,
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
        sender.send(Edit::Item { id: 5, value: 9 }).await.unwrap();
        assert_eq!(client.next().await.unwrap().unwrap(), r#"{"type":"item","id":5,"value":9}"#);
    }).await.unwrap();
    server.abort();
}

#[tokio::test]
async fn loopback_protocol() {
    use std::time::Duration;
    use tokio_tungstenite::tungstenite::Message;
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let (tx, mut rx) = watch::channel(Status {
        connected: false,
        toggle: false,
        text: String::new(),
        edits: None,
    });
    let state = SharedState::default();
    let server = tokio::spawn(serve(
        listener,
        "/session".into(),
        state.clone(),
        tx,
        Mode::Plugins,
    ));
    tokio::time::timeout(Duration::from_secs(5), async {
        assert!(tokio_tungstenite::connect_async(format!("{url}/wrong")).await.is_err());
        let (mut client, _) = tokio_tungstenite::connect_async(format!("{url}/session")).await.unwrap();
        client.send(Message::text(r#"{"type":"snapshot","state":{"gold":100,"actors":{},"items":{},"switches":{},"variables":{"7":{"name":"Score","value":-42}}}}"#)).await.unwrap();
        let sender = rx.wait_for(|s| s.edits.is_some()).await.unwrap().edits.clone().unwrap();
        assert_eq!(state.lock().unwrap().variables[&7].value, -42);
        sender.send(Edit::Gold { value: 123 }).await.unwrap();
        let frame = client.next().await.unwrap().unwrap();
        assert_eq!(serde_json::from_str::<serde_json::Value>(frame.to_text().unwrap()).unwrap(), serde_json::json!({"type":"gold","value":123}));
        client.close(None).await.unwrap();
        drop(rx.wait_for(|s| s.edits.is_none()).await.unwrap());
    }).await.unwrap();
    server.abort();
}
