//! The game's side of the files in src/bridges/mailbox.rs.
use std::{fs, path::PathBuf};

pub struct Mailbox {
    pub dir: PathBuf,
}

impl Mailbox {
    /// The running session, if there is one.
    pub fn token(&self) -> Option<String> {
        let token = fs::read_to_string(self.dir.join("session")).ok()?;
        let hex = token.strip_prefix('/')?;
        (hex.len() == 48 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then_some(token)
    }

    pub fn receive(&self, token: &str) -> Vec<String> {
        let path = self.dir.join("trainer.msg");
        let Ok(text) = fs::read_to_string(&path) else {
            return Vec::new();
        };
        // Otherwise it would be read again.
        if fs::remove_file(path).is_err() {
            return Vec::new();
        }
        let mut lines = text.lines();
        if lines.next() != Some(token) {
            return Vec::new();
        }
        lines.map(str::to_owned).collect()
    }

    /// Whether the last message was read.
    pub fn free(&self) -> bool {
        !self.dir.join("game.msg").exists()
    }

    pub fn send(&self, token: &str, message: &str) -> bool {
        let staged = self.dir.join("game.tmp");
        fs::write(&staged, format!("{token}\n{message}\n")).is_ok()
            && fs::rename(staged, self.dir.join("game.msg")).is_ok()
    }
}

#[test]
fn only_our_session_is_heard() {
    let dir = std::env::temp_dir().join(format!("uc-genome-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let mailbox = Mailbox { dir: dir.clone() };
    assert_eq!(mailbox.token(), None);
    let token = format!("/{}", "0a".repeat(24));
    fs::write(dir.join("session"), &token).unwrap();
    assert_eq!(mailbox.token().as_deref(), Some(&*token));
    fs::write(dir.join("trainer.msg"), "/other\n{}\n").unwrap();
    assert!(mailbox.receive(&token).is_empty());
    fs::write(dir.join("trainer.msg"), format!("{token}\na\nb\n")).unwrap();
    assert_eq!(mailbox.receive(&token), ["a", "b"]);
    assert!(mailbox.receive(&token).is_empty() && mailbox.free());
    assert!(mailbox.send(&token, "{}") && !mailbox.free());
    fs::remove_dir_all(dir).unwrap();
}
