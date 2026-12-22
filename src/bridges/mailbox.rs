//! File mailbox for the UE4SS mod.
//!
//! UE4SS embeds Lua 5.4 without exporting its C API, so a socket library
//! cannot be loaded there. The mod and the trainer instead exchange small
//! files using Lua's own `io` library. Each side writes a temporary file and
//! renames it, and the reader deletes it, so only complete messages are seen.
use futures_util::{SinkExt, StreamExt};
use std::{
    collections::VecDeque,
    fs, io,
    path::Path,
    time::{Duration, Instant},
};
use tokio::io::DuplexStream;
use tokio_util::codec::{Framed, LinesCodec};

const POLL: Duration = Duration::from_millis(20);
/// The mod sends a heartbeat every second, but not while a level is loading.
/// It connects again after a longer pause.
const SILENCE: Duration = Duration::from_secs(20);
const MAX: u64 = 32 * 1024 * 1024;
const NAMES: [&str; 5] = [
    "session",
    "game.msg",
    "game.tmp",
    "trainer.msg",
    "trainer.tmp",
];

pub(super) fn open(dir: &Path, token: &str) -> io::Result<()> {
    fs::write(dir.join("session"), token)
}

/// Also tells a running mod to stop.
pub(super) fn clear(dir: &Path) {
    for name in NAMES {
        let _ = fs::remove_file(dir.join(name));
    }
}

fn take(dir: &Path, token: &str) -> Option<String> {
    let path = dir.join("game.msg");
    let size = path.symlink_metadata().ok()?.len();
    let text = (size <= MAX)
        .then(|| fs::read_to_string(&path).ok())
        .flatten();
    // A busy file on Windows is retried on the next poll.
    fs::remove_file(&path).ok()?;
    let text = text?;
    let (sender, message) = text.split_once('\n')?;
    (sender == token).then(|| message.trim_end().to_owned())
}

fn post(dir: &Path, token: &str, lines: &mut VecDeque<String>) -> io::Result<()> {
    let target = dir.join("trainer.msg");
    if lines.is_empty() || target.try_exists()? {
        return Ok(());
    }
    let mut text = format!("{token}\n");
    for line in lines.iter() {
        text.push_str(line);
        text.push('\n');
    }
    let staged = dir.join("trainer.tmp");
    fs::write(&staged, text)?;
    fs::rename(staged, target)?;
    lines.clear();
    Ok(())
}

/// Wait for the mod's first message.
pub(super) async fn accept(dir: &Path, token: &str) -> String {
    loop {
        if let Some(message) = take(dir, token) {
            return message;
        }
        tokio::time::sleep(POLL).await;
    }
}

/// Carry lines between the files and a session until either side goes quiet.
pub(super) async fn pump(dir: &Path, token: &str, first: String, side: DuplexStream) {
    let (mut tx, mut rx) = Framed::new(side, LinesCodec::new()).split();
    if tx.send(first).await.is_err() {
        return;
    }
    let mut lines = VecDeque::new();
    let mut heard = Instant::now();
    let mut poll = tokio::time::interval(POLL);
    poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            line = rx.next() => match line {
                Some(Ok(line)) => lines.push_back(line),
                _ => return,
            },
            _ = poll.tick() => {
                if let Some(message) = take(dir, token) {
                    heard = Instant::now();
                    if tx.send(message).await.is_err() {
                        return;
                    }
                } else if heard.elapsed() > SILENCE {
                    return;
                }
                // The mod may be reading the previous batch. Keep the lines.
                let _ = post(dir, token, &mut lines);
            }
        }
    }
}

#[test]
fn messages_are_authenticated_and_consumed() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let message = dir.join("game.msg");
    assert_eq!(take(dir, "/a"), None);
    fs::write(&message, "/b\n{}").unwrap();
    assert_eq!(take(dir, "/a"), None);
    assert!(!message.exists());
    fs::write(&message, "/a\n{\"x\":1}\n").unwrap();
    assert_eq!(take(dir, "/a").unwrap(), "{\"x\":1}");
    let mut lines = VecDeque::from(["one".to_owned(), "two".to_owned()]);
    post(dir, "/a", &mut lines).unwrap();
    lines.push_back("three".into());
    // The previous batch is still unread, so nothing may be overwritten.
    post(dir, "/a", &mut lines).unwrap();
    assert_eq!(lines.len(), 1);
    let sent = fs::read_to_string(dir.join("trainer.msg")).unwrap();
    assert_eq!(sent, "/a\none\ntwo\n");
    open(dir, "/a").unwrap();
    clear(dir);
    assert_eq!(fs::read_dir(dir).unwrap().count(), 0);
}
