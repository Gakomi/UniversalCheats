use std::{
    fs::{self, File, OpenOptions},
    io,
    ops::Range,
    os::unix::fs::FileExt,
    path::Path,
    sync::Once,
    time::Duration,
};

/// One game process. The open file belongs to this process image, so it can
/// never reach another program that reuses the process ID.
pub(crate) struct Process {
    pid: u32,
    memory: File,
    exe: String,
    limit: u64,
}

impl Process {
    pub(crate) fn open(pid: u32, exe: &Path) -> io::Result<Self> {
        let memory = OpenOptions::new()
            .read(true)
            .write(true)
            .open(format!("/proc/{pid}/mem"))
            .map_err(|e| match e.kind() {
                io::ErrorKind::PermissionDenied => io::Error::other(
                    "Linux denied access to the game's memory. Start the game with Launch & Connect or the --wrap launch option.",
                ),
                _ => e,
            })?;
        Ok(Self {
            pid,
            memory,
            exe: exe
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            limit: super::address_limit(exe),
        })
    }

    /// Private writable memory: heaps, stacks and the game's own data section.
    /// Empty once the process has ended.
    pub(crate) fn regions(&self) -> io::Result<Vec<Range<u64>>> {
        let maps = fs::read(format!("/proc/{}/maps", self.pid))?;
        Ok(parse(
            &String::from_utf8_lossy(&maps),
            &self.exe,
            self.limit,
        ))
    }

    /// Bytes read from the start of `buffer`. Zero if nothing is mapped there.
    pub(crate) fn read(&self, address: u64, buffer: &mut [u8]) -> usize {
        let mut done = 0;
        while done < buffer.len() {
            match self
                .memory
                .read_at(&mut buffer[done..], address + done as u64)
            {
                Ok(0) => break,
                Ok(count) => done += count,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => (),
                Err(_) => break,
            }
        }
        done
    }

    pub(crate) fn write(&self, address: u64, bytes: &[u8]) -> bool {
        self.memory.write_all_at(bytes, address).is_ok()
    }
}

fn parse(maps: &str, exe: &str, limit: u64) -> Vec<Range<u64>> {
    maps.lines()
        .filter_map(|line| {
            let mut fields = line.splitn(6, ' ');
            let (start, end) = fields.next()?.split_once('-')?;
            let access = fields.next()?;
            let path = fields.nth(3).unwrap_or_default().trim();
            // Libraries, devices and shared memory hold nothing of the game.
            let own = path.is_empty()
                || path == "[heap]"
                || path.starts_with("[anon")
                || path
                    .rsplit('/')
                    .next()
                    .is_some_and(|name| name.eq_ignore_ascii_case(exe));
            let range = u64::from_str_radix(start, 16).ok()?..u64::from_str_radix(end, 16).ok()?;
            (own && access.starts_with("rw") && access.ends_with('p') && range.end <= limit)
                .then_some(range)
        })
        .collect()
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
                    unsafe { libc::waitpid(*pid, std::ptr::null_mut(), libc::WNOHANG) };
                }
                before = ended;
            }
        });
    });
    Ok(())
}

fn ended_children() -> Vec<libc::pid_t> {
    let own = std::process::id().to_string();
    fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let pid = entry.file_name().to_str()?.parse().ok()?;
            let stat = fs::read(entry.path().join("stat")).ok()?;
            let stat = String::from_utf8_lossy(&stat);
            // The name in parentheses may contain anything.
            let mut fields = stat.rsplit_once(')')?.1.split_whitespace();
            (fields.next() == Some("Z") && fields.next() == Some(&own)).then_some(pid)
        })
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
}
