//! The memory of an Android game. No app can look into another one, so a small
//! library inside the game copies what is asked for. It knows nothing about
//! values: android/cocos_bridge_native/memory.cpp is the other side.
use super::{Access, mapping, route};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    io::{self, BufReader, Read, Write},
    net::{Shutdown, TcpStream},
    ops::Range,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::Duration,
};

/// Bytes that the game sends in one part, and how many reads it takes at once.
const PART: usize = 256 * 1024 - 4;
const READS: usize = 4096;
const PATIENCE: Duration = Duration::from_secs(3);

/// What the library tells about the game.
#[derive(Deserialize)]
struct About {
    begin: u64,
    end: u64,
    own_begin: u64,
    own_end: u64,
    wide: bool,
    /// Whether it can also work on the game's own thread.
    #[serde(default)]
    hook: bool,
}

pub(in crate::bridges) struct Remote {
    stream: Mutex<TcpStream>,
    alive: AtomicBool,
    image: Option<route::Image>,
    /// Where the library copies to, which is no part of the game.
    own: Range<u64>,
    pub hook: bool,
}

fn line(stream: &mut TcpStream) -> io::Result<String> {
    let mut line = Vec::new();
    let mut next = [0];
    while line.len() < 512 {
        stream.read_exact(&mut next)?;
        if next == *b"\n" {
            return String::from_utf8(line).map_err(io::Error::other);
        }
        line.push(next[0]);
    }
    Err(io::Error::other("Unexpected answer from the game."))
}

fn proof(who: &str, token: &str, random: &str) -> String {
    let hash = Sha256::digest(format!("{who} {token}{random}"));
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

impl Remote {
    /// Both sides show that they know the token, which is never sent. Otherwise
    /// any app could pretend to be the trainer while it is not running.
    pub fn greet(mut stream: TcpStream, token: &str) -> io::Result<Self> {
        let wrong = || io::Error::other("Not the bridge of this game.");
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(PATIENCE))?;
        stream.set_write_timeout(Some(PATIENCE))?;
        let hello = line(&mut stream)?;
        let theirs = hello
            .strip_prefix("universalcheats-memory 1 ")
            .filter(|random| random.len() == 32)
            .ok_or_else(wrong)?;
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).map_err(|e| io::Error::other(e.to_string()))?;
        let mine: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let both = format!("{theirs}{mine}");
        writeln!(stream, "{mine} {}", proof("trainer", token, &both))?;
        let answer = line(&mut stream)?;
        let about = answer
            .strip_prefix(&proof("game", token, &both))
            .ok_or_else(wrong)?;
        let about: About = serde_json::from_str(about)?;
        // A game that Android has stopped answers when it goes on.
        stream.set_read_timeout(None)?;
        stream.set_write_timeout(None)?;
        let mut game = Self {
            stream: Mutex::new(stream),
            alive: AtomicBool::new(true),
            image: None,
            own: about.own_begin..about.own_end,
            hook: about.hook,
        };
        // The file's header tells versions of the game apart.
        let mut header = [0; 4096];
        if about.begin < about.end && game.copy(about.begin, &mut header) == header.len() {
            game.image = Some(route::Image {
                range: about.begin..about.end,
                stamp: super::stamp(&header),
                wide: about.wide,
                android: true,
            });
        }
        Ok(game)
    }

    /// Sends a question and reads its answer. The game is gone if that fails.
    fn ask<T>(
        &self,
        question: &[u8],
        answer: impl FnOnce(&mut TcpStream) -> io::Result<T>,
    ) -> io::Result<T> {
        let mut stream = self.stream.lock().unwrap();
        if !self.alive() {
            return Err(io::ErrorKind::NotConnected.into());
        }
        let result = stream.write_all(question).and_then(|_| answer(&mut stream));
        if result.is_err() {
            self.alive.store(false, Relaxed);
            let _ = stream.shutdown(Shutdown::Both);
        }
        result
    }

    fn request(parts: &[(u64, usize)]) -> Vec<u8> {
        let mut request = vec![b'r'];
        request.extend((parts.len() as u32).to_le_bytes());
        for (address, size) in parts {
            request.extend(address.to_le_bytes());
            request.extend((*size as u32).to_le_bytes());
        }
        request
    }

    /// Reads the answer for one part of a request, which is empty or ends early
    /// if the game has no such memory.
    fn receive(stream: &mut impl Read, buffer: &mut [u8]) -> io::Result<usize> {
        let mut done = 0;
        while done < buffer.len() {
            let wanted = PART.min(buffer.len() - done);
            let mut count = [0; 4];
            stream.read_exact(&mut count)?;
            let count = u32::from_le_bytes(count) as usize;
            if count > wanted {
                return Err(io::ErrorKind::InvalidData.into());
            }
            stream.read_exact(&mut buffer[done..done + count])?;
            done += count;
            if count < wanted {
                break;
            }
        }
        Ok(done)
    }

    fn copy(&self, address: u64, buffer: &mut [u8]) -> usize {
        if buffer.is_empty() {
            return 0;
        }
        let request = Self::request(&[(address, buffer.len())]);
        self.ask(&request, |stream| Self::receive(stream, buffer))
            .unwrap_or(0)
    }

    fn speed(&self, speed: f32) -> bool {
        self.confirm(&[&b"s"[..], &speed.to_le_bytes()].concat())
    }

    /// Asks something that is answered with one byte, which is 1 for yes.
    pub fn confirm(&self, request: &[u8]) -> bool {
        let mut answer = [0];
        self.ask(request, |stream| stream.read_exact(&mut answer))
            .is_ok()
            && answer == [1]
    }

    pub fn numbers<const N: usize>(&self, request: &[u8]) -> Option<[u32; N]> {
        let mut answer = vec![0; 4 * N];
        self.ask(request, |stream| stream.read_exact(&mut answer))
            .ok()?;
        Some(std::array::from_fn(|i| {
            u32::from_le_bytes(answer[4 * i..][..4].try_into().unwrap())
        }))
    }

    /// Sends text of any length and gets one byte and text back.
    pub fn exchange(&self, what: u8, text: &[u8]) -> Option<(u8, Vec<u8>)> {
        let request = [&[what][..], &(text.len() as u32).to_le_bytes(), text].concat();
        self.ask(&request, |stream| {
            let mut head = [0; 5];
            stream.read_exact(&mut head)?;
            let size = u32::from_le_bytes(head[1..].try_into().unwrap());
            if size > 1 << 20 {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let mut out = vec![0; size as usize];
            stream.read_exact(&mut out)?;
            Ok((head[0], out))
        })
        .ok()
    }

    /// Everything that is mapped into the game, as Linux lists it.
    pub fn text(&self) -> io::Result<String> {
        let maps = self.ask(b"m", |stream| {
            let mut size = [0; 4];
            stream.read_exact(&mut size)?;
            let mut maps = Vec::new();
            let size = u32::from_le_bytes(size).into();
            if stream.take(size).read_to_end(&mut maps)? as u64 != size {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            Ok(maps)
        })?;
        Ok(String::from_utf8_lossy(&maps).into_owned())
    }

    /// Copies many parts behind each other and tells which ones are complete.
    /// What the game does not have is zero.
    pub fn gather(&self, parts: &[(u64, usize)]) -> (Vec<u8>, Vec<bool>) {
        let mut data = vec![0; parts.iter().map(|(_, size)| size).sum()];
        let mut done = Vec::with_capacity(parts.len());
        let mut at = 0;
        for parts in parts.chunks(READS) {
            let read = self.ask(&Self::request(parts), |stream| {
                // Nothing follows this answer, so it cannot take too much.
                let mut stream = BufReader::with_capacity(PART, stream);
                for (_, size) in parts {
                    let count = Self::receive(&mut stream, &mut data[at..at + size])?;
                    done.push(count == *size);
                    at += size;
                }
                Ok(())
            });
            if read.is_err() {
                break;
            }
        }
        done.resize(parts.len(), false);
        (data, done)
    }
}

/// Memory which can hold values of the game.
fn parse(maps: &str, image: Option<&Range<u64>>, own: &Range<u64>) -> Vec<Range<u64>> {
    /// Java's objects move at any time, and the rest belongs to Android.
    const FOREIGN: [&str; 11] = [
        "dalvik",
        "art",
        "stack_and_tls",
        "thread signal stack",
        "linker",
        "bionic",
        ".bss",
        "cfi shadow",
        "arc4random",
        "atexit",
        "System property",
    ];
    let mut out: Vec<Range<u64>> = Vec::new();
    let mut last = 0;
    for (range, access, path) in maps.lines().filter_map(mapping) {
        let wanted = match path
            .strip_prefix("[anon:")
            .or_else(|| path.strip_prefix("[anon_shmem:"))
        {
            _ if image.is_some_and(|i| i.start <= range.start && range.end <= i.end) => true,
            Some(name) => !FOREIGN.iter().any(|foreign| name.starts_with(foreign)),
            None => path.is_empty() || path == "[heap]",
        };
        let start = range.start.max(last);
        last = last.max(range.end);
        if !wanted || !access.starts_with("rw") || !access.ends_with('p') {
            continue;
        }
        for part in [
            start..range.end.min(own.start),
            start.max(own.end)..range.end,
        ] {
            if part.start < part.end {
                out.push(part);
            }
        }
    }
    out
}

impl route::Memory for Remote {
    fn regions(&self) -> io::Result<Vec<Range<u64>>> {
        let maps = self.text()?;
        let image = self.image.as_ref().map(|image| &image.range);
        Ok(parse(&maps, image, &self.own))
    }

    fn read(&self, address: u64, buffer: &mut [u8]) -> usize {
        self.copy(address, buffer)
    }

    fn peek(&self, parts: &[(u64, usize)]) -> Vec<Option<[u8; 8]>> {
        let mut out = Vec::new();
        for parts in parts.chunks(READS) {
            let read = self.ask(&Self::request(parts), |stream| {
                // Nothing follows this answer, so it cannot take too much.
                let mut stream = BufReader::new(stream);
                let mut read = Vec::new();
                for (_, size) in parts {
                    let mut bytes = [0; 8];
                    let count = Self::receive(&mut stream, &mut bytes[..*size])?;
                    read.push((count == *size).then_some(bytes));
                }
                Ok(read)
            });
            out.extend(read.unwrap_or_else(|_| vec![None; parts.len()]));
        }
        out
    }
}

impl Access for Remote {
    /// Asking takes longer than copying this much.
    const GAP: u64 = 32 * 1024;

    fn write(&self, address: u64, bytes: &[u8]) -> bool {
        let mut request = vec![b'w'];
        request.extend(address.to_le_bytes());
        request.extend((bytes.len() as u32).to_le_bytes());
        request.extend(bytes);
        let mut answer = [0];
        self.ask(&request, |stream| stream.read_exact(&mut answer))
            .is_ok()
            && answer == [1]
    }

    fn alive(&self) -> bool {
        self.alive.load(Relaxed)
    }

    fn image(&self) -> Option<route::Image> {
        self.image.clone()
    }

    fn has_speed(&self) -> bool {
        self.speed(0.)
    }

    fn set_speed(&self, speed: f32) -> bool {
        self.speed(speed)
    }
}

#[cfg(test)]
pub(in crate::bridges) mod tests;
