use super::injector::{publish_new, stage, unchanged};
use crate::detector::{Engine, Game, Scripts};
use bytes::BytesMut;
use encoding_rs::SHIFT_JIS;
use futures_util::StreamExt;
use std::{fs, io, path::PathBuf, time::Duration};
use tokio::net::TcpStream;
use tokio_util::codec::{Decoder, Encoder, Framed};

mod archive;
mod packed;

pub(super) const PORT: u16 = 18492;
const RUBY: &str = include_str!("RpgmCheatsBridge.rb");

// The Ruby serializer emits literal quotes only at string boundaries. A single
// snapshot can mix UTF-8 actor names with legacy CP932 database strings.
fn decode_line(raw: &[u8]) -> io::Result<String> {
    if let Ok(text) = std::str::from_utf8(raw) {
        return Ok(text.to_owned());
    }
    let mut text = String::with_capacity(raw.len());
    for (i, part) in raw.split(|b| *b == b'"').enumerate() {
        if i != 0 {
            text.push('"');
        }
        if let Ok(s) = std::str::from_utf8(part) {
            text.push_str(s);
            continue;
        }
        // A CP932 trail byte 0x5c (e.g. 表) was escaped as \u005c by Ruby.
        // Restore only trail bytes; genuine JSON backslash escapes stay intact.
        let mut bytes = Vec::with_capacity(part.len());
        let mut remaining = part;
        while let Some((&b, rest)) = remaining.split_first() {
            bytes.push(b);
            remaining = rest;
            if matches!(b, 0x81..=0x9f | 0xe0..=0xfc) && !rest.is_empty() {
                bytes.push(rest[0]);
                remaining = &rest[if rest.starts_with(b"\\u005c") { 6 } else { 1 }..];
            }
        }
        let decoded = SHIFT_JIS
            .decode_without_bom_handling_and_without_replacement(&bytes)
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "Invalid UTF-8/CP932 text.")
            })?;
        text.push_str(&decoded);
    }
    Ok(text)
}

#[derive(Default)]
pub(super) struct GameLines {
    scanned: usize,
}

impl Decoder for GameLines {
    type Item = String;
    type Error = io::Error;
    fn decode(&mut self, src: &mut BytesMut) -> io::Result<Option<String>> {
        const LIMIT: usize = 8 * 1024 * 1024;
        let end = src[self.scanned..]
            .iter()
            .position(|&b| b == b'\n')
            .map(|i| self.scanned + i);
        if end.unwrap_or(src.len()) > LIMIT {
            return Err(io::Error::other("Oversized RGSS frame."));
        }
        let Some(end) = end else {
            self.scanned = src.len();
            return Ok(None);
        };
        self.scanned = 0;
        let line = src.split_to(end + 1);
        decode_line(&line[..end]).map(Some)
    }
}

impl Encoder<String> for GameLines {
    type Error = io::Error;
    fn encode(&mut self, item: String, dst: &mut BytesMut) -> io::Result<()> {
        dst.extend_from_slice(item.as_bytes());
        dst.extend_from_slice(b"\n");
        Ok(())
    }
}

pub(super) async fn authenticate(
    stream: TcpStream,
    token: &str,
) -> Option<Framed<TcpStream, GameLines>> {
    let mut lines = Framed::new(stream, GameLines::default());
    let greeting = tokio::time::timeout(Duration::from_secs(3), lines.next())
        .await
        .ok()??
        .ok()?;
    (greeting == token).then_some(lines)
}

#[test]
fn mixed_string_encodings_and_fragmented_tcp() {
    let mut codec = GameLines::default();
    let mut buf = BytesMut::from(&b"[\"\x95"[..]);
    assert!(codec.decode(&mut buf).unwrap().is_none());
    buf.extend_from_slice(b"\\u005c\x8e\xa6\",\"");
    buf.extend_from_slice("한글中文\",\"薬草\"]\n".as_bytes());
    let line = codec.decode(&mut buf).unwrap().unwrap();
    assert_eq!(line, "[\"表示\",\"한글中文\",\"薬草\"]");
    assert!(decode_line(b"\"\x81\"").is_err());
}

pub(super) struct Installation {
    file: PathBuf,
    backup: PathBuf,
    original: Vec<u8>,
    patched: Vec<u8>,
    active: bool,
}

fn patch(game: &Game, original: &[u8], token: &str) -> io::Result<Vec<u8>> {
    let version = match game.engine.rpg_version() {
        Some(Engine::XP) => "1",
        Some(Engine::VX) => "2",
        Some(Engine::VXAce) => "3",
        _ => return Err(io::Error::other("Expected an RGSS game.")),
    };
    let source = RUBY
        .replace("__RGSS_VERSION__", version)
        .replace("__PORT__", &PORT.to_string())
        .replace("__SESSION__", token);
    if !matches!(game.scripts, Scripts::Packed(_)) {
        return archive::patch(original, &source);
    }
    let name = scripts_name(game)?;
    let scripts = archive::patch(&packed::read(original, &name)?, &source)?;
    packed::replace(original, &name, &scripts)
}

fn scripts_name(game: &Game) -> io::Result<String> {
    let version = game.engine.rpg_version();
    let version = version.ok_or_else(|| io::Error::other("Expected an RGSS game."))?;
    Ok(crate::detector::packed_scripts(&game.root, version))
}

/// The largest scripts file, or archive with the scripts in it, we rewrite.
pub(super) fn limit(game: &Game) -> u64 {
    let megabytes = if matches!(game.scripts, Scripts::Packed(_)) {
        512
    } else {
        64
    };
    megabytes * 1024 * 1024
}

pub(super) fn matches_backup(game: &Game, original: &[u8], current: &[u8]) -> io::Result<bool> {
    // Rebuild with the previous session token, validating the backup even
    // when the crash occurred before the archive was replaced.
    let token = if matches!(game.scripts, Scripts::Packed(_)) {
        let scripts = packed::read(current, &scripts_name(game)?);
        scripts.ok().and_then(|s| archive::bridge_token(&s))
    } else {
        archive::bridge_token(current)
    }
    .unwrap_or_default();
    let patched = patch(game, original, &token)?;
    Ok(current == original || current == patched)
}

impl Installation {
    pub fn install(game: &Game, token: &str) -> io::Result<Self> {
        let (Scripts::Rgss(file) | Scripts::Packed(file)) = &game.scripts else {
            return Err(io::Error::other("Select an RGSS game."));
        };
        let metadata = file.symlink_metadata()?;
        if !metadata.is_file()
            || !file.canonicalize()?.starts_with(&game.root)
            || metadata.len() > limit(game)
            || metadata.permissions().readonly()
        {
            return Err(io::Error::other(
                "Expected a writable scripts file or archive inside the game (archives up to 512 MiB).",
            ));
        }
        let backup = super::recovery::backup_path(file);
        if backup.try_exists()? {
            return Err(io::Error::other(format!(
                "Existing backup: {}. Check for an active session or recover the original first.",
                backup.display()
            )));
        }
        let original = fs::read(file)?;
        let patched = patch(game, &original, token)?;
        let staged = stage(file, &patched)?;
        #[cfg(not(target_os = "android"))]
        staged.as_file().set_permissions(metadata.permissions())?;
        let copy = stage(file, &original)?;
        #[cfg(not(target_os = "android"))]
        copy.as_file().set_permissions(metadata.permissions())?;
        publish_new(copy, &backup)?;
        let files = Self {
            file: file.clone(),
            backup,
            original,
            patched,
            active: true,
        };
        unchanged(file, &files.original)?;
        staged.persist(file)?;
        Ok(files)
    }

    pub fn restore(&mut self) -> io::Result<()> {
        if !std::mem::take(&mut self.active) {
            return Ok(());
        }
        unchanged(&self.backup, &self.original)?;
        if fs::read(&self.file)? == self.original {
            fs::remove_file(&self.backup)
        } else {
            unchanged(&self.file, &self.patched)?;
            fs::rename(&self.backup, &self.file).or_else(|_| {
                // A running game holds its archive open, which forbids this on
                // Windows but not writing to it. No file in it has moved.
                fs::write(&self.file, &self.original)?;
                fs::remove_file(&self.backup)
            })
        }
    }
}

impl Drop for Installation {
    fn drop(&mut self) {
        if let Err(e) = self.restore() {
            eprintln!("RGSS cleanup: {e}");
        }
    }
}
