//! Brings the trainer and an Unreal game on a phone together, and keeps them
//! together: the game can end and start again, and the phone can be unplugged.
use super::{
    adb::{Device, Running, quoted},
    strategy::{Installed, Phone, Root, Strategy},
};
use crate::bridges::{self, Reporter, Session, native::PORT};
use crate::state::SharedState;
use std::{
    io,
    sync::mpsc::{self, RecvTimeoutError},
    thread::JoinHandle,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, String>;

/// How often the phone and the game are looked at.
const WATCH: Duration = Duration::from_millis(1500);
/// How long a way into the game may take until the next one is tried.
const PATIENCE: Duration = Duration::from_secs(12);
/// A patched game without an answer for this long has a problem.
const SILENT: Duration = Duration::from_secs(40);
const HELPER: &str = "/data/local/tmp/universalcheats-agent";
/// Files of ours in the game's own folder.
const OWN: &str = "code_cache/universalcheats-";

/// Our programs for each architecture of Android: the bridge and the helper.
type Build = (&'static str, &'static [u8], &'static [u8]);
macro_rules! build {
    ($abi:literal) => {
        (
            $abi,
            include_bytes!(concat!(env!("OUT_DIR"), "/unreal-", $abi, ".so")),
            include_bytes!(concat!(env!("OUT_DIR"), "/unreal-agent-", $abi, ".so")),
        )
    };
}
const BUILDS: [Build; 3] = [build!("arm64-v8a"), build!("armeabi-v7a"), build!("x86_64")];

fn build(abi: &str) -> Result<&'static Build> {
    let build = BUILDS
        .iter()
        .find(|(name, bridge, agent)| *name == abi && !bridge.is_empty() && !agent.is_empty());
    build.ok_or_else(|| format!("This build of UniversalCheats has no Android bridge for {abi}."))
}

/// The part that works beside a session and ends with it.
pub struct Link {
    stop: Option<mpsc::Sender<()>>,
    worker: Option<JoinHandle<()>>,
}

impl Drop for Link {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct Worker {
    device: Device,
    package: String,
    abi: String,
    /// The architecture of the phone itself, for the helper.
    helper_abi: String,
    root: Root,
    ways: Vec<Strategy>,
    /// Which of them is used now, and whether it has worked before.
    way: usize,
    worked: bool,
    token: String,
    report: Reporter,
    /// The game was started, or already ran.
    started: bool,
    /// The process that was tried last.
    tried: Option<(u32, Instant)>,
    helper: Option<Running>,
    /// Files were left on the phone.
    files: bool,
}

/// Starts the game if needed and connects to it. Returns at once.
pub fn connect(
    device: &Device,
    phone: &Phone,
    game: &Installed,
    ways: Vec<Strategy>,
    token: &str,
    state: SharedState,
    settings: crate::config::SharedSettings,
) -> io::Result<Session> {
    let first = *ways
        .first()
        .ok_or_else(|| io::Error::other("This game cannot be reached."))?;
    // Checked once more, as this is the last step before the game is touched.
    if let Err(reason) = &game.unreal {
        return Err(io::Error::other(reason.clone()));
    }
    let (mut session, report) = bridges::native::connect_from_afar(token, state, settings)?;
    session.launch_details = format!(
        "{} · {}\n{}\nWay: {} · {}\nThe phone reaches this computer through adb at 127.0.0.1:{PORT} only while connected.",
        game.package,
        game.version,
        phone.label(),
        first.label(),
        first.abilities(),
    );
    let mut worker = Worker {
        device: device.clone(),
        package: game.package.clone(),
        abi: game.abi.clone(),
        helper_abi: phone.abis.first().cloned().unwrap_or_default(),
        root: phone.root,
        ways,
        way: 0,
        worked: false,
        token: token.into(),
        report,
        started: false,
        tried: None,
        helper: None,
        files: false,
    };
    let (stop, stopped) = mpsc::channel();
    let thread = std::thread::Builder::new().name("android-link".into());
    let worker = thread.spawn(move || {
        loop {
            if let Err(problem) = worker.step() {
                worker.report.say(&problem);
            }
            if stopped.recv_timeout(WATCH) != Err(RecvTimeoutError::Timeout) {
                break;
            }
        }
        worker.clean();
    })?;
    session.accompany(Link {
        stop: Some(stop),
        worker: Some(worker),
    });
    Ok(session)
}

impl Worker {
    fn step(&mut self) -> Result<()> {
        if !self.device.connected() {
            self.tried = None;
            self.helper = None;
            return Err("The phone is not connected. Plug it in to go on.".into());
        }
        self.device.reverse(PORT)?;
        let Some(process) = self.process()? else {
            self.tried = None;
            self.helper = None;
            if self.started {
                self.report.say("The game is not running. Start it on the phone, and answer what Android asks before it starts.");
            } else {
                self.start()?;
                self.started = true;
                self.report
                    .say("Starting the game. Unlock the phone and keep the game visible…");
            }
            return Ok(());
        };
        self.started = true;
        if self.report.connected() {
            self.worked = true;
            // A new process can start at any time, so it is known that this one works.
            self.tried = Some((process, Instant::now()));
            return Ok(());
        }
        if let Some((known, since)) = self.tried
            && known == process
        {
            if self.ways[self.way] == Strategy::Patched {
                if since.elapsed() > SILENT {
                    return Err("The game runs, but its bridge does not answer yet. Switch to the game and answer what it asks, such as for permissions, or restart it on the phone.".into());
                }
                return Ok(());
            }
            let ended = self.helper.as_mut().and_then(Running::ended);
            if ended.is_none() && since.elapsed() < PATIENCE {
                return Ok(());
            }
            if let Some(reason) = ended.filter(|reason| !reason.is_empty()) {
                self.report.say(&reason);
            }
            if !self.worked && self.way + 1 < self.ways.len() {
                self.way += 1;
            }
        }
        self.tried = Some((process, Instant::now()));
        let way = self.ways[self.way];
        self.report
            .say(&format!("Connecting to the game · {}…", way.label()));
        self.helper = None;
        match way {
            Strategy::Patched => Ok(()),
            Strategy::Attach => self.attach(process),
            Strategy::RunAs => self.run_as(process),
            Strategy::Root => self.run_as_root(process),
        }
    }

    fn process(&self) -> Result<Option<u32>> {
        let out = self
            .device
            .shell(&format!("pidof {} || true", self.package))?;
        Ok(out
            .split_whitespace()
            .next()
            .and_then(|pid| pid.parse().ok()))
    }

    fn start(&self) -> Result<()> {
        let package = &self.package;
        let activity = self.device.shell(&format!(
            "cmd package resolve-activity --brief -a android.intent.action.MAIN -c android.intent.category.LAUNCHER {package} | tail -n 1"
        ))?;
        if !activity.starts_with(&format!("{package}/")) {
            return Err("The game cannot be started from here. Start it on the phone.".into());
        }
        self.device
            .shell(&format!("am start -n {}", quoted(&activity)))
            .map(drop)
    }

    /// Puts a file into the game's own folder, as only the game itself and
    /// `run-as` can. Always a new one, as an old one may still be in use.
    fn place(&mut self, bytes: &[u8], end: &str) -> Result<String> {
        let mut random = [0u8; 4];
        getrandom::fill(&mut random).map_err(|e| e.to_string())?;
        let name = format!("{OWN}{:08x}{end}", u32::from_le_bytes(random));
        self.files = true;
        let script = format!(
            "mkdir -p code_cache && rm -f {OWN}* && cat > {name} && chmod 700 {name} && pwd"
        );
        let out = self.device.send(
            &format!("run-as {} sh -c {}", self.package, quoted(&script)),
            Some(bytes.to_vec()),
        )?;
        let folder = out.lines().last().filter(|line| line.starts_with('/'));
        let folder = folder.ok_or("Android did not give access to the game's folder.")?;
        Ok(format!("{}/{name}", folder.trim_end_matches('/')))
    }

    fn attach(&mut self, process: u32) -> Result<()> {
        let (_, bridge, _) = build(&self.abi)?;
        let library = self.place(bridge, ".so")?;
        let agent = quoted(&format!("{library}={}", self.token));
        self.device
            .shell(&format!("am attach-agent {process} {agent}"))
            .map(drop)
    }

    fn run_as(&mut self, process: u32) -> Result<()> {
        let (_, _, agent) = build(&self.helper_abi)?;
        let agent = self.place(agent, "")?;
        let script = format!("exec run-as {} {} {process}", self.package, quoted(&agent));
        self.helper = Some(self.device.keep(&script, &self.token)?);
        Ok(())
    }

    fn run_as_root(&mut self, process: u32) -> Result<()> {
        let (_, _, agent) = build(&self.helper_abi)?;
        let command = format!("{HELPER} {process}");
        let command = match self.root {
            Root::Shell => format!("exec {command}"),
            _ => {
                // The first question may ask the user on the phone.
                self.report.say("Allow root access on the phone…");
                // Android's own su has another order than those of root tools.
                let asked = [
                    ("su -c 'id -u'", format!("exec su -c {}", quoted(&command))),
                    ("su 0 id -u", format!("exec su 0 {command}")),
                ];
                let found = asked.into_iter().find(|(ask, _)| {
                    self.device
                        .shell(ask)
                        .is_ok_and(|user| user.lines().last() == Some("0"))
                });
                found.ok_or("The phone did not allow root access.")?.1
            }
        };
        self.files = true;
        self.device.push(agent, HELPER)?;
        self.device.shell(&format!("chmod 755 {HELPER}"))?;
        self.helper = Some(self.device.keep(&command, &self.token)?);
        Ok(())
    }

    /// Leaves nothing of ours on the phone except for a patched copy.
    fn clean(&mut self) {
        self.helper = None;
        self.device.unreverse(PORT);
        if self.files {
            let _ = self.device.shell(&format!("rm -f {HELPER}"));
            if self
                .ways
                .iter()
                .any(|way| matches!(way, Strategy::Attach | Strategy::RunAs))
            {
                let script = quoted(&format!("rm -f {OWN}*"));
                let _ = self
                    .device
                    .shell(&format!("run-as {} sh -c {script}", self.package));
            }
        }
    }
}

/// Whether this build can patch and connect Unreal games at all.
pub fn available() -> bool {
    build("arm64-v8a").is_ok()
}
