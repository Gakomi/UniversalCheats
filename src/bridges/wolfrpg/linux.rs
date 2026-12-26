use super::mapping;
use std::{
    fs, io,
    ops::Range,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    path::Path,
    sync::{Once, OnceLock},
    time::Duration,
};
use x11rb::{
    connection::Connection,
    errors::ReplyError,
    protocol::xproto::{Atom, AtomEnum, ConnectionExt, Window},
    rust_connection::RustConnection,
};

// Only opt in when the actual Proton script implements the SpeedHack API.
// Tag this launch so a second game's Wine helper can never be selected by name.
pub(crate) fn configure_speed(cmd: &mut std::process::Command, token: &str, speed: f32) {
    let supported = std::iter::once(cmd.get_program())
        .chain(cmd.get_args())
        .map(Path::new)
        .any(|p| {
            p.ends_with("proton")
                && p.is_file()
                && fs::read_to_string(p).is_ok_and(|s| s.contains("def speedhack_setup_env("))
        });
    if supported {
        cmd.env("UNIVERSALCHEATS_WOLF_SPEED", token)
            .env("SPEEDHACK_SPEED", speed.to_string())
            .env("SPEEDHACK_TOGGLE", "1")
            .env("SPEEDHACK_KEYS", "control,shift,alt,f12");
    }
}

pub(super) struct SpeedRunner {
    pid: i32,
    marker: String,
    active: bool,
}

impl SpeedRunner {
    pub(super) fn find(token: &str) -> Option<Self> {
        if token.is_empty() {
            return None;
        }
        let marker = format!("UNIVERSALCHEATS_WOLF_SPEED={token}");
        fs::read_dir("/proc").ok()?.flatten().find_map(|dir| {
            let pid = dir.file_name().to_str()?.parse().ok()?;
            let runner = Self {
                pid,
                marker: marker.clone(),
                active: false,
            };
            runner.matches().then_some(runner)
        })
    }

    fn matches(&self) -> bool {
        let root = format!("/proc/{}", self.pid);
        fs::read_to_string(format!("{root}/comm"))
            .is_ok_and(|s| s.trim().eq_ignore_ascii_case("steam.exe"))
            && fs::read(format!("{root}/environ")).is_ok_and(|s| {
                s.split(|b| *b == 0)
                    .any(|entry| entry == self.marker.as_bytes())
            })
            && fs::read_to_string(format!("{root}/status")).is_ok_and(|s| {
                let mask = (1 << (libc::SIGUSR1 - 1)) | (1 << (libc::SIGUSR2 - 1));
                s.lines()
                    .find_map(|line| {
                        u64::from_str_radix(line.strip_prefix("SigCgt:")?.trim(), 16).ok()
                    })
                    .is_some_and(|bits| bits & mask == mask)
            })
    }

    fn toggle(&mut self, tenths: u32) -> io::Result<()> {
        if !self.matches() {
            return Err(io::Error::other("Speed helper unavailable."));
        }
        // Proton-SpeedHack 8.0-5 steam_helper/steam.cpp: update the multiplier
        // (bit 4), toggle its keyboard listener (3) and toggle scaling (2).
        let payload = (tenths << 5) | 0x1c;
        // SAFETY: the helper reads sival_int; the pointer is never dereferenced.
        let result = unsafe {
            libc::sigqueue(
                self.pid,
                libc::SIGUSR1,
                libc::sigval {
                    sival_ptr: payload as *mut _,
                },
            )
        };
        if result != 0 {
            return Err(io::Error::last_os_error());
        }
        self.active = !self.active;
        Ok(())
    }

    pub(super) async fn set(&mut self, speed: f32) -> io::Result<f32> {
        let tenths = (speed * 10.).round() as u32;
        // The helper latches its multiplier on activation. Separate the two
        // edges because concurrent non-realtime signals can coalesce.
        if self.active {
            self.toggle(10)?;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        if tenths != 10 {
            self.toggle(tenths)?;
        }
        Ok(tenths as f32 / 10.)
    }
}

impl Drop for SpeedRunner {
    fn drop(&mut self) {
        if self.active {
            let _ = self.toggle(10);
        }
    }
}

#[cfg(test)]
#[tokio::test]
#[ignore = "requires Python 3 and Linux /proc"]
async fn proton_speed_round_trip() {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};
    let temp = tempfile::tempdir().unwrap();
    let script = temp.path().join("proton");
    fs::write(
        &script,
        r#"
import ctypes, os, signal
def speedhack_setup_env():
    assert os.environ["SPEEDHACK_SPEED"] == "3"
    assert os.environ["SPEEDHACK_TOGGLE"] == "1"
speedhack_setup_env()
ctypes.CDLL(None).prctl(15, b"steam.exe", 0, 0, 0)
signal.pthread_sigmask(signal.SIG_BLOCK, {signal.SIGUSR1})
for sig in (signal.SIGUSR1, signal.SIGUSR2):
    signal.signal(sig, lambda *args: None)
print("ready", flush=True)
for factor in (15, 10, 30, 10):
    info = signal.sigtimedwait({signal.SIGUSR1}, 3)
    assert info and info.si_status == (factor << 5 | 28), info
    print("ok", flush=True)
"#,
    )
    .unwrap();
    let mut cmd = Command::new("python3");
    cmd.arg(script).stdout(Stdio::piped());
    let token = temp.path().to_str().unwrap();
    configure_speed(&mut cmd, token, 3.);
    let mut child = cmd.spawn().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    assert_eq!(lines.next().unwrap().unwrap(), "ready");
    assert!(SpeedRunner::find("wrong session").is_none());
    let mut runner = SpeedRunner::find(token).unwrap();
    runner.set(1.5).await.unwrap();
    assert_eq!(lines.next().unwrap().unwrap(), "ok");
    runner.set(3.).await.unwrap();
    for _ in 0..2 {
        assert_eq!(lines.next().unwrap().unwrap(), "ok");
    }
    drop(runner);
    assert!(child.wait().unwrap().success());
}

/// One game process. Its memory is accessed with `process_vm_readv` and
/// `process_vm_writev`, which never stop the game, unlike a debugger.
pub(crate) struct Process {
    pid: u32,
    /// Refers to this process only, even if its ID is used again.
    handle: OwnedFd,
    exe: String,
    header: super::Header,
    windows: OnceLock<Option<Windows>>,
    /// Kept once found, as finding it reads the list of mappings.
    image: OnceLock<super::route::Image>,
}

fn part(address: u64, len: usize) -> libc::iovec {
    libc::iovec {
        iov_base: address as usize as *mut libc::c_void,
        iov_len: len,
    }
}

impl Process {
    pub(crate) fn open(pid: u32, exe: &Path) -> io::Result<Self> {
        let process = Self {
            pid,
            handle: handle(pid)?,
            exe: exe
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            header: super::Header::read(exe),
            windows: OnceLock::new(),
            image: OnceLock::new(),
        };
        // Nothing is mapped at address zero, so this only checks for access.
        if process.read(0, &mut [0]) == 0
            && io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
        {
            return Err(denied(pid));
        }
        Ok(process)
    }

    /// Exact and cheap: becomes readable when this very process ends, even if
    /// it stays behind as a zombie.
    pub(crate) fn alive(&self) -> bool {
        let mut poll = libc::pollfd {
            fd: self.handle.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid entry, and no waiting.
        unsafe { libc::poll(&mut poll, 1, 0) == 0 }
    }

    /// Whether the game has a window. None if that cannot be known, for
    /// example with Wine's Wayland driver.
    pub(crate) fn has_window(&self) -> Option<bool> {
        self.windows
            .get_or_init(Windows::connect)
            .as_ref()?
            .any(self.pid)
    }

    pub(crate) fn kill(&self) -> io::Result<()> {
        kill(&self.handle)
    }

    /// Private writable memory: heaps, stacks and the game's own data section.
    /// Guard pages, libraries, devices and shared memory are left out.
    pub(crate) fn regions(&self) -> io::Result<Vec<Range<u64>>> {
        let maps = fs::read(format!("/proc/{}/maps", self.pid))?;
        Ok(parse(
            &String::from_utf8_lossy(&maps),
            &self.exe,
            self.header.limit,
        ))
    }

    /// Writable data of the program and its libraries.
    pub(crate) fn data_regions(&self) -> io::Result<Vec<Range<u64>>> {
        let maps = fs::read(format!("/proc/{}/maps", self.pid))?;
        Ok(data(&String::from_utf8_lossy(&maps), self.header.limit))
    }

    /// Loaded program files and libraries, the program itself first.
    pub(super) fn modules(&self) -> Vec<super::pointer::Module> {
        let Ok(maps) = fs::read(format!("/proc/{}/maps", self.pid)) else {
            return Vec::new();
        };
        let maps = String::from_utf8_lossy(&maps);
        let read = |at: u64, buffer: &mut [u8]| self.read(at, buffer);
        let mut seen = std::collections::HashSet::new();
        let mut modules = Vec::new();
        for (range, _, path) in maps.lines().filter_map(mapping) {
            let Some(name) = path.strip_prefix('/').and_then(|p| p.rsplit('/').next()) else {
                continue;
            };
            if path.starts_with("/dev/") || seen.contains(&name.to_lowercase()) {
                continue;
            }
            // Fonts and other data are mapped too.
            let mut magic = [0; 4];
            if read(range.start, &mut magic) != 4 || magic != *b"\x7fELF" && magic[..2] != *b"MZ" {
                continue;
            }
            seen.insert(name.to_lowercase());
            let Some(mut whole) = file_range(&maps, name) else {
                continue;
            };
            // Wine does not map every section of a Windows file from it.
            if let Some(size) = super::Header::size(read, whole.start) {
                whole.end = whole.start.saturating_add(size);
            }
            modules.push(super::pointer::Module {
                name: name.to_owned(),
                stamp: super::module_stamp(read, whole.start),
                range: whole,
            });
        }
        modules.sort_by_key(|m| (!m.name.eq_ignore_ascii_case(&self.exe), m.range.start));
        modules
    }

    /// The kernel refuses to write where the game cannot.
    pub(crate) fn write_data(&self, address: u64, bytes: &[u8]) -> bool {
        self.write(address, bytes)
    }

    /// Where the program file is loaded.
    pub(super) fn image(&self) -> Option<super::route::Image> {
        if let Some(image) = self.image.get() {
            return Some(image.clone());
        }
        let image = self.find_image()?;
        Some(self.image.get_or_init(|| image).clone())
    }

    fn find_image(&self) -> Option<super::route::Image> {
        let maps = fs::read(format!("/proc/{}/maps", self.pid)).ok()?;
        let mut range = file_range(&String::from_utf8_lossy(&maps), &self.exe)?;
        // Wine does not map every section of a Windows program from its file.
        let read = |at: u64, buffer: &mut [u8]| self.read(at, buffer);
        if let Some(size) = super::Header::size(read, range.start) {
            range.end = range.start + size;
        }
        Some(super::route::Image {
            range,
            stamp: self.header.stamp,
            wide: self.header.wide,
            android: false,
        })
    }

    /// Bytes read from the start of `buffer`. Zero if nothing is mapped there.
    pub(crate) fn read(&self, address: u64, buffer: &mut [u8]) -> usize {
        let mut done = 0;
        while done < buffer.len() {
            let rest = &mut buffer[done..];
            let local = part(rest.as_mut_ptr() as u64, rest.len());
            let remote = part(address + done as u64, rest.len());
            // SAFETY: `local` is a valid buffer, and the kernel checks `remote`.
            let count = unsafe {
                libc::process_vm_readv(self.pid as libc::pid_t, &local, 1, &remote, 1, 0)
            };
            if count <= 0 {
                break;
            }
            done += count as usize;
        }
        done
    }

    pub(crate) fn write(&self, address: u64, bytes: &[u8]) -> bool {
        let local = part(bytes.as_ptr() as u64, bytes.len());
        let remote = part(address, bytes.len());
        // The ID still belongs to the game if the game has not ended.
        self.alive()
            // SAFETY: `local` is only read, and the kernel checks `remote`.
            && unsafe {
                libc::process_vm_writev(self.pid as libc::pid_t, &local, 1, &remote, 1, 0)
            } == bytes.len() as isize
    }
}

fn handle(pid: u32) -> io::Result<OwnedFd> {
    // SAFETY: takes no pointers.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a new descriptor that nothing else owns.
    Ok(unsafe { OwnedFd::from_raw_fd(fd as i32) })
}

fn kill(handle: &OwnedFd) -> io::Result<()> {
    // SAFETY: a null pointer means default signal information.
    let result = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            handle.as_raw_fd(),
            libc::SIGKILL,
            std::ptr::null::<libc::siginfo_t>(),
            0,
        )
    };
    if result < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(crate) fn end(pid: u32) -> io::Result<()> {
    kill(&handle(pid)?)
}

/// The process state and parent from `/proc/<pid>/stat`.
fn stat(pid: u32) -> Option<(char, u32)> {
    let stat = fs::read(format!("/proc/{pid}/stat")).ok()?;
    let stat = String::from_utf8_lossy(&stat);
    // The name in parentheses may contain anything.
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace();
    Some((fields.next()?.chars().next()?, fields.next()?.parse().ok()?))
}

fn started_by_us(mut pid: u32) -> bool {
    let own = std::process::id();
    while pid > 1 {
        if pid == own {
            return true;
        }
        let Some((_, parent)) = stat(pid) else { break };
        pid = parent;
    }
    false
}

fn denied(pid: u32) -> io::Error {
    let scope = fs::read_to_string("/proc/sys/kernel/yama/ptrace_scope")
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        explain(pid, scope, started_by_us(pid)),
    )
}

fn explain(pid: u32, scope: u32, ours: bool) -> String {
    match scope {
        2.. => format!(
            "This system blocks memory access even for games started here (kernel.yama.ptrace_scope = {scope})."
        ),
        1 if !ours => format!(
            "The game is already running (process {pid}), but UniversalCheats did not start it, so Linux denies access to its memory (kernel.yama.ptrace_scope = 1). Close it, then use Launch & Connect, or start it from Steam with the launch option --wrap %command%."
        ),
        _ => format!(
            "Linux denied access to the game (process {pid}). Try Launch & Connect or --wrap %command%."
        ),
    }
}

/// Looks for the windows of a process on the X server which Wine uses too.
struct Windows {
    connection: RustConnection,
    root: Window,
    pid: Atom,
}

impl Windows {
    fn connect() -> Option<Self> {
        let (connection, screen) = x11rb::connect(None).ok()?;
        let root = connection.setup().roots.get(screen)?.root;
        let pid = connection.intern_atom(false, b"_NET_WM_PID").ok()?;
        let pid = pid.reply().ok()?.atom;
        Some(Self {
            connection,
            root,
            pid,
        })
    }

    fn any(&self, pid: u32) -> Option<bool> {
        // A window may close at any time, which is no failure.
        fn ok<T>(reply: Result<T, ReplyError>) -> Option<Option<T>> {
            match reply {
                Ok(reply) => Some(Some(reply)),
                Err(ReplyError::X11Error(_)) => Some(None),
                Err(ReplyError::ConnectionError(_)) => None,
            }
        }
        let mut level = vec![self.root];
        // Window managers may put a window into one or two frames.
        for _ in 0..3 {
            let trees: Result<Vec<_>, _> = level
                .iter()
                .map(|w| self.connection.query_tree(*w))
                .collect();
            let mut children = Vec::new();
            for tree in trees.ok()? {
                children.extend(ok(tree.reply())?.into_iter().flat_map(|t| t.children));
            }
            let owners: Result<Vec<_>, _> = children
                .iter()
                .map(|w| {
                    self.connection
                        .get_property(false, *w, self.pid, AtomEnum::CARDINAL, 0, 1)
                })
                .collect();
            let mut found = false;
            for owner in owners.ok()? {
                let owner = ok(owner.reply())?;
                found |= owner.and_then(|o| o.value32()?.next()) == Some(pid);
            }
            if found {
                return Some(true);
            }
            level = children;
        }
        Some(false)
    }
}

fn is_file(path: &str, exe: &str) -> bool {
    let name = path.rsplit('/').next();
    name.is_some_and(|name| name.eq_ignore_ascii_case(exe))
}

/// Every section of a program file, with the variables which follow it.
fn file_range(maps: &str, exe: &str) -> Option<Range<u64>> {
    let mut found: Option<Range<u64>> = None;
    for (range, access, path) in maps.lines().filter_map(mapping) {
        let follows = |known: &Range<u64>| {
            path.is_empty() && access.starts_with("rw") && range.start == known.end
        };
        match &mut found {
            None if is_file(path, exe) => found = Some(range),
            Some(known) if is_file(path, exe) || follows(known) => known.end = range.end,
            _ => (),
        }
    }
    found
}

/// Private writable memory, without devices.
fn data(maps: &str, limit: u64) -> Vec<Range<u64>> {
    let mut last = 0;
    maps.lines()
        .filter_map(|line| {
            let (range, access, path) = mapping(line)?;
            (!path.starts_with("/dev/")
                && access.starts_with("rw")
                && access.ends_with('p')
                && range.end <= limit)
                .then_some(range)
        })
        .filter_map(|range| {
            let start = range.start.max(last);
            last = last.max(range.end);
            (start < range.end).then_some(start..range.end)
        })
        .collect()
}

fn parse(maps: &str, exe: &str, limit: u64) -> Vec<Range<u64>> {
    let mut last = 0;
    maps.lines()
        .filter_map(|line| {
            let (range, access, path) = mapping(line)?;
            // Libraries, devices and shared memory hold nothing of the game.
            let own = path.is_empty()
                || path == "[heap]"
                || path.starts_with("[anon")
                || is_file(path, exe);
            (own && access.starts_with("rw") && access.ends_with('p') && range.end <= limit)
                .then_some(range)
        })
        // The kernel lists a region again if it grows downwards meanwhile.
        .filter_map(|range| {
            let start = range.start.max(last);
            last = last.max(range.end);
            (start < range.end).then_some(start..range.end)
        })
        .collect()
}

#[test]
fn regions_that_changed_meanwhile_do_not_overlap() {
    let maps = "\
1000-3000 rw-p 00000000 00:00 0
2000-4000 rw-p 00000000 00:00 0
2000-4000 rw-p 00000000 00:00 0
5000-6000 rw-p 00000000 00:00 0
";
    assert_eq!(
        parse(maps, "Game.exe", u64::MAX),
        [0x1000..0x3000, 0x3000..0x4000, 0x5000..0x6000]
    );
}

/// Wine detaches the game from its launcher. By default Linux only lets a
/// program access its descendants, so make detached processes ours again.
/// Call this before the launch.
pub(crate) fn adopt_descendants() -> io::Result<()> {
    // SAFETY: this option only sets a flag on our process and takes no pointers.
    if unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) } != 0 {
        return Err(io::Error::last_os_error());
    }
    static REAPER: Once = Once::new();
    REAPER.call_once(|| {
        std::thread::spawn(|| {
            let mut before = Vec::new();
            loop {
                std::thread::sleep(Duration::from_secs(5));
                let ended = ended_children();
                // Whoever started a child itself collects it right away. Those
                // still there after five seconds were adopted.
                for pid in ended.iter().filter(|pid| before.contains(*pid)) {
                    // SAFETY: a null status pointer is allowed.
                    unsafe {
                        libc::waitpid(*pid as libc::pid_t, std::ptr::null_mut(), libc::WNOHANG)
                    };
                }
                before = ended;
            }
        });
    });
    Ok(())
}

fn ended_children() -> Vec<u32> {
    let own = std::process::id();
    fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .filter(|pid| stat(*pid) == Some(('Z', own)))
        .collect()
}

#[test]
fn only_the_games_own_memory_is_listed() {
    let maps = "\
00400000-00500000 r-xp 00000000 08:01 1  /games/夏 1/Game.exe
00500000-00510000 rw-p 00100000 08:01 1  /games/夏 1/Game.exe
00600000-00700000 rw-p 00000000 00:00 0 
00700000-00800000 rw-p 00000000 00:00 0                                  [heap]
00800000-00900000 rwxp 00000000 00:00 0 
00900000-00a00000 ---p 00000000 00:00 0 
00a00000-00b00000 rw-s 00000000 00:05 7                                  /dev/nvidia0
00b00000-00c00000 rw-p 00000000 08:01 2                                  /wine/ntdll.so
00c00000-00d00000 rw-s 00000000 00:01 3 
7f0000000000-7f0000100000 rw-p 00000000 00:00 0 
";
    let mut expected = vec![
        0x500000..0x510000,
        0x600000..0x700000,
        0x700000..0x800000,
        0x800000..0x900000,
    ];
    assert_eq!(parse(maps, "game.EXE", 1 << 32), expected);
    expected.push(0x7f0000000000..0x7f0000100000);
    assert_eq!(parse(maps, "Game.exe", u64::MAX), expected);
    // The next mapping holds variables that start with zero.
    assert_eq!(file_range(maps, "game.EXE"), Some(0x400000..0x510000));
    assert_eq!(
        file_range(&maps.replace("00600000-", "00510000-"), "Game.exe"),
        Some(0x400000..0x700000)
    );
    assert_eq!(file_range(maps, "Other.exe"), None);
}

#[test]
fn denied_access_is_explained() {
    assert!(started_by_us(std::process::id()));
    assert!(!started_by_us(1));
    let foreign = explain(42, 1, false);
    assert!(foreign.contains("process 42") && foreign.contains("--wrap %command%"));
    assert!(explain(42, 3, true).contains("ptrace_scope = 3"));
    assert!(!explain(42, 0, false).contains("ptrace_scope"));
}

#[test]
fn a_process_is_followed_until_it_ends() {
    let _lock = crate::bridges::tests::PORT_LOCK.lock().unwrap();
    let mut child = std::process::Command::new("sleep")
        .arg("60")
        .spawn()
        .unwrap();
    let process = Process::open(child.id(), Path::new("/usr/bin/sleep")).unwrap();
    assert!(process.alive() && process.has_window() != Some(true));
    let region = process.regions().unwrap().pop().unwrap();
    assert_eq!(process.read(region.start, &mut [0; 8]), 8);
    process.kill().unwrap();
    // The zombie keeps its ID until it is collected, but it has ended.
    while process.alive() {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!process.write(region.start, &[1]));
    child.wait().unwrap();
}
