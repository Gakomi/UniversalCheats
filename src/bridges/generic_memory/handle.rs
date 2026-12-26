//! Access to the memory of the connected game for the pointer scanner and the
//! scripts, which work on threads of their own. The value scan stays with the
//! session's scanner, which is asked through `Job`s.
use super::pointer::{Module, Target};
use std::{
    fmt,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc,
    },
    time::{Duration, Instant},
};
use tokio::sync::mpsc as queue;

/// One result of a value scan.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub address: u64,
    pub kind: &'static str,
    pub value: String,
}

/// What the scanner of the session is asked to do.
#[derive(Debug)]
pub enum Request {
    /// A first scan. An empty text stands for an unknown value.
    Scan { kind: String, text: String },
    /// Compares the results with `exact`, `increased` and so on.
    Next { compare: String, text: String },
    /// The first results.
    Results { limit: usize },
}

#[derive(Debug, Default, PartialEq)]
pub struct Answer {
    /// How many results there are in all.
    pub count: usize,
    pub found: Vec<Found>,
}

pub(super) struct Job {
    pub request: Request,
    pub reply: mpsc::Sender<Result<Answer, String>>,
}

/// How long the list of modules is kept.
const FRESH: Duration = Duration::from_secs(2);
const CLOSED: &str = "The game is not connected anymore.";

pub struct Handle {
    target: Arc<dyn Target>,
    open: AtomicBool,
    jobs: queue::UnboundedSender<Job>,
    modules: Mutex<Option<(Instant, Arc<Vec<Module>>)>>,
}

impl fmt::Debug for Handle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Handle")
    }
}

impl Handle {
    pub(super) fn new(target: Arc<dyn Target>) -> (Arc<Self>, queue::UnboundedReceiver<Job>) {
        let (jobs, received) = queue::unbounded_channel();
        let handle = Self {
            target,
            open: AtomicBool::new(true),
            jobs,
            modules: Mutex::new(None),
        };
        (Arc::new(handle), received)
    }

    /// A target without a scanner behind it.
    #[cfg(test)]
    pub fn test(target: Arc<dyn Target>) -> Arc<Self> {
        Self::new(target).0
    }

    /// False once the session has ended. Nothing is read or written then.
    pub fn open(&self) -> bool {
        self.open.load(Relaxed) && self.target.alive()
    }

    /// Whether the session has ended, without asking the system.
    pub fn closed(&self) -> bool {
        !self.open.load(Relaxed)
    }

    pub(super) fn close(&self) {
        self.open.store(false, Relaxed);
    }

    /// The process, for a scan.
    pub fn target(&self) -> Result<&dyn Target, String> {
        if self.open() {
            Ok(&*self.target)
        } else {
            Err(CLOSED.into())
        }
    }

    pub fn width(&self) -> u8 {
        self.target.width()
    }

    pub fn modules(&self) -> Arc<Vec<Module>> {
        let mut cache = self.modules.lock().unwrap();
        match &*cache {
            Some((at, modules)) if at.elapsed() < FRESH => modules.clone(),
            _ => {
                let modules = Arc::new(self.target.modules());
                *cache = Some((Instant::now(), modules.clone()));
                modules
            }
        }
    }

    /// File name of the program.
    pub fn program(&self) -> String {
        self.modules()
            .first()
            .map(|m| m.name.clone())
            .unwrap_or_default()
    }

    pub fn read(&self, address: u64, buffer: &mut [u8]) -> Result<(), String> {
        if self.target()?.read(address, buffer) == buffer.len() {
            Ok(())
        } else {
            Err(format!(
                "Cannot read {} bytes at {address:X}.",
                buffer.len()
            ))
        }
    }

    pub fn write(&self, address: u64, bytes: &[u8]) -> Result<(), String> {
        if self.target()?.write(address, bytes) {
            Ok(())
        } else {
            Err(format!(
                "Cannot write {} bytes at {address:X}: the game cannot write there either.",
                bytes.len()
            ))
        }
    }

    /// Asks the scanner of the session. `cancel` stops the waiting.
    pub fn scan(&self, request: Request, cancel: &dyn Fn() -> bool) -> Result<Answer, String> {
        self.target()?;
        let (reply, answer) = mpsc::channel();
        self.jobs
            .send(Job { request, reply })
            .map_err(|_| CLOSED.to_owned())?;
        loop {
            match answer.recv_timeout(Duration::from_millis(50)) {
                Ok(answer) => return answer,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(CLOSED.into()),
                Err(mpsc::RecvTimeoutError::Timeout) if cancel() => {
                    return Err("Stopped.".into());
                }
                Err(mpsc::RecvTimeoutError::Timeout) => (),
            }
        }
    }
}
