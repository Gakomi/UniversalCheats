//! The way from a computer to a phone: Google's `adb`, started once per request.
//!
//! It only reaches phones whose owner has allowed this computer. Every request
//! has a time limit, as a phone can be unplugged at any moment.
use std::{
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, String>;

const SHORT: Duration = Duration::from_secs(10);
/// Large games take a while to copy and to install.
const LONG: Duration = Duration::from_secs(30 * 60);
const PROGRAM: &str = if cfg!(windows) { "adb.exe" } else { "adb" };
/// Reads of an APK on the phone, which grow while it is read in order.
const BLOCK: u64 = 64 * 1024;
const LARGEST: u64 = 8 * 1024 * 1024;

pub const MISSING: &str = "adb was not found. Install Android's platform tools (package android-tools or adb), or choose the program yourself.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adb(PathBuf);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Ready,
    /// Why it cannot be used yet.
    Problem(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    adb: Adb,
    pub serial: String,
    pub model: String,
    pub state: State,
}

/// What one program answered.
struct Answer {
    good: bool,
    out: Vec<u8>,
    error: String,
}

/// Android's shell sees one word, whatever is in it.
pub fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

pub fn valid_package(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_'))
}

fn collect(source: Option<impl Read + Send + 'static>) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut all = Vec::new();
        if let Some(mut source) = source {
            let _ = source.read_to_end(&mut all);
        }
        let _ = tx.send(all);
    });
    rx
}

/// Waits for a program without ever waiting forever.
fn wait(mut child: Child, input: Option<Vec<u8>>, limit: Duration) -> Result<Answer> {
    let end = Instant::now() + limit;
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
    }
    let (out, error) = (collect(child.stdout.take()), collect(child.stderr.take()));
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let last = Duration::from_secs(2);
                let error = error.recv_timeout(last).unwrap_or_default();
                return Ok(Answer {
                    good: status.success(),
                    out: out.recv_timeout(last).unwrap_or_default(),
                    error: String::from_utf8_lossy(&error).trim().to_owned(),
                });
            }
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("The phone did not answer in time.".into());
            }
        }
    }
}

/// What an error of adb means for the user.
fn explain(error: &str) -> String {
    let known = [
        (
            "unauthorized",
            "Allow USB debugging on the phone and try again.",
        ),
        (
            "offline",
            "The phone is offline. Unplug it and plug it in again.",
        ),
        ("not found", "The phone is no longer connected."),
        ("no devices", "The phone is no longer connected."),
        (
            "UPDATE_INCOMPATIBLE",
            "The installed game has another signature, so Android does not replace it. Uninstall it on the phone yourself and install again. This deletes its saves.",
        ),
        (
            "USER_RESTRICTED",
            "The phone refused the installation. Allow \"Install via USB\" in its developer options and confirm the installation on its screen.",
        ),
        (
            "VERIFICATION_FAILURE",
            "Google Play Protect stopped the installation, as it does not know this copy. If you trust the game, open \"More details\" in its window on the phone and choose \"Install anyway\".",
        ),
        (
            "PARSE_FAILED",
            "This game does not fit the phone's version of Android.",
        ),
        (
            "INSUFFICIENT_STORAGE",
            "The phone has not enough free storage.",
        ),
        (
            "VERSION_DOWNGRADE",
            "A newer version of this game is installed. Refresh the list and make a new copy.",
        ),
        (
            "Address already in use",
            "Another app on the phone uses the port of the trainer. Close UniversalCheats on the phone.",
        ),
    ];
    let line = error.lines().rev().find(|line| !line.trim().is_empty());
    match known.iter().find(|(part, _)| error.contains(part)) {
        // "sh: something: not found" is no lost phone.
        Some((part, text)) if *part != "not found" || error.contains("device") => (*text).into(),
        _ => line.map_or_else(
            || "The phone refused this.".into(),
            |line| line.trim().into(),
        ),
    }
}

impl Adb {
    pub fn at(path: &Path) -> Option<Self> {
        path.is_file().then(|| Self(path.into()))
    }

    /// The chosen program, one in a usual place, or the one that already runs.
    pub fn find(chosen: Option<&Path>) -> Option<Self> {
        let variable = |name| std::env::var_os(name).map(PathBuf::from);
        let sdk = |dir: PathBuf| dir.join("platform-tools").join(PROGRAM);
        let mut places: Vec<PathBuf> = chosen.map(Path::to_owned).into_iter().collect();
        places.extend(variable("ADB"));
        if let Some(path) = std::env::var_os("PATH") {
            places.extend(std::env::split_paths(&path).map(|dir| dir.join(PROGRAM)));
        }
        places.extend(
            ["ANDROID_HOME", "ANDROID_SDK_ROOT"]
                .into_iter()
                .filter_map(variable)
                .map(sdk),
        );
        places.extend(dirs::home_dir().map(|home| sdk(home.join("Android/Sdk"))));
        places.extend(dirs::data_local_dir().map(|data| sdk(data.join("Android").join("Sdk"))));
        places.iter().find_map(|path| Self::at(path)).or_else(|| {
            let mut system = sysinfo::System::new();
            system.refresh_processes_specifics(
                sysinfo::ProcessesToUpdate::All,
                true,
                sysinfo::ProcessRefreshKind::nothing().with_exe(sysinfo::UpdateKind::Always),
            );
            let mut running = system
                .processes()
                .values()
                .filter_map(|process| process.exe());
            running
                .find(|path| path.file_name().is_some_and(|name| name == PROGRAM))
                .and_then(Self::at)
        })
    }

    fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(&self.0);
        command.args(arguments);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // Without a console window
            command.creation_flags(0x0800_0000);
        }
        command
    }

    fn run(&self, arguments: &[&str], input: Option<Vec<u8>>, limit: Duration) -> Result<Answer> {
        let mut command = self.command(arguments);
        if input.is_some() {
            command.stdin(Stdio::piped());
        }
        let child = command
            .spawn()
            .map_err(|e| format!("Cannot start adb: {e}"))?;
        wait(child, input, limit)
    }

    /// All phones that adb knows. The first request also starts its server.
    pub fn devices(&self) -> Result<Vec<Device>> {
        let answer = self.run(&["devices", "-l"], None, SHORT * 2)?;
        if !answer.good {
            return Err(explain(&answer.error));
        }
        Ok(devices(self, &String::from_utf8_lossy(&answer.out)))
    }
}

fn devices(adb: &Adb, text: &str) -> Vec<Device> {
    let lines = text
        .lines()
        .skip_while(|line| !line.starts_with("List of devices"))
        .skip(1);
    let device = |line: &str| {
        let (serial, rest) = line.split_once(char::is_whitespace)?;
        let rest = rest.trim_start();
        let state = rest.split_whitespace().next()?;
        let model = rest
            .split_whitespace()
            .find_map(|word| word.strip_prefix("model:"));
        Some(Device {
            adb: adb.clone(),
            serial: serial.into(),
            model: model.map_or_else(|| serial.into(), |name| name.replace('_', " ")),
            state: match state {
                "device" => State::Ready,
                "unauthorized" | "authorizing" => State::Problem(
                    "Unlock the phone and allow USB debugging for this computer.".into(),
                ),
                "no" => State::Problem(
                    "This user may not open the phone. Install Android's udev rules.".into(),
                ),
                "offline" => {
                    State::Problem("Offline. Unplug the phone and plug it in again.".into())
                }
                other => State::Problem(format!("Not available ({other}).")),
            },
        })
    };
    lines.filter_map(device).collect()
}

impl Device {
    fn run(&self, arguments: &[&str], input: Option<Vec<u8>>, limit: Duration) -> Result<Vec<u8>> {
        let mut all = vec!["-s", &self.serial];
        all.extend(arguments);
        let answer = self.adb.run(&all, input, limit)?;
        if answer.good {
            return Ok(answer.out);
        }
        let out = String::from_utf8_lossy(&answer.out);
        Err(explain(&format!("{out}\n{}", answer.error)))
    }

    pub fn connected(&self) -> bool {
        self.run(&["get-state"], None, SHORT)
            .is_ok_and(|state| state.starts_with(b"device"))
    }

    /// Runs commands of Android's shell, which does not have the rights of root.
    pub fn shell(&self, script: &str) -> Result<String> {
        self.send(script, None)
    }

    /// The same with something to read for the commands.
    pub fn send(&self, script: &str, input: Option<Vec<u8>>) -> Result<String> {
        let limit = if input.is_some() { SHORT * 6 } else { SHORT };
        let out = self.run(&["shell", "-T", script], input, limit)?;
        Ok(String::from_utf8_lossy(&out).trim().to_owned())
    }

    /// A command that goes on. Every line arrives as soon as it is there.
    pub fn lines(&self, script: &str, mut each: impl FnMut(&str) -> bool) -> Result<()> {
        use std::io::BufRead;
        let mut command = self
            .adb
            .command(&["-s", &self.serial, "shell", "-T", script]);
        command.stderr(Stdio::null());
        let mut child = command
            .spawn()
            .map_err(|e| format!("Cannot start adb: {e}"))?;
        let out = io::BufReader::new(child.stdout.take().unwrap());
        let mut wanted = true;
        for line in out.lines().map_while(io::Result::ok) {
            wanted = each(line.trim());
            if !wanted {
                let _ = child.kill();
                break;
            }
        }
        let status = child.wait().map_err(|e| e.to_string())?;
        if wanted && !status.success() && !self.connected() {
            return Err("The phone is no longer connected.".into());
        }
        Ok(())
    }

    /// Starts a command that runs until it is dropped, and gives it one line.
    pub fn keep(&self, script: &str, line: &str) -> Result<Running> {
        let mut command = self
            .adb
            .command(&["-s", &self.serial, "shell", "-T", script]);
        command.stdin(Stdio::piped()).stdout(Stdio::null());
        let mut child = command
            .spawn()
            .map_err(|e| format!("Cannot start adb: {e}"))?;
        let stdin = child.stdin.take();
        let sent = stdin.map(|mut stdin| writeln!(stdin, "{line}").map(|()| stdin));
        let error = collect(child.stderr.take());
        match sent {
            Some(Ok(stdin)) => Ok(Running {
                child,
                error,
                _stdin: stdin,
            }),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                Err("The phone did not take the command.".into())
            }
        }
    }

    pub fn push(&self, bytes: &[u8], target: &str) -> Result<()> {
        let mut file = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
        file.write_all(bytes).map_err(|e| e.to_string())?;
        self.copy_to(file.path(), target)
    }

    pub fn copy_to(&self, source: &Path, target: &str) -> Result<()> {
        let source = source.to_str().ok_or("Unsupported file name.")?;
        self.run(&["push", source, target], None, LONG).map(drop)
    }

    /// Copies a file to the computer. `progress` grows with what has arrived.
    pub fn pull(&self, source: &str, target: &Path, progress: &AtomicU64) -> Result<()> {
        let before = progress.load(Ordering::Relaxed);
        let path = target.to_str().ok_or("Unsupported file name.")?;
        let (done, over) = mpsc::channel::<()>();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let over = over;
                while over.recv_timeout(Duration::from_millis(200))
                    == Err(mpsc::RecvTimeoutError::Timeout)
                {
                    let size = target.metadata().map_or(0, |m| m.len());
                    progress.store(before + size, Ordering::Relaxed);
                }
            });
            let result = self.run(&["pull", source, path], None, LONG).map(drop);
            drop(done);
            result
        })?;
        let size = target.metadata().map_err(|e| e.to_string())?.len();
        progress.store(before + size, Ordering::Relaxed);
        Ok(())
    }

    /// Replaces an installed app only if Android accepts the signature.
    pub fn install(&self, files: &[PathBuf]) -> Result<()> {
        let paths: Vec<&str> = files.iter().filter_map(|path| path.to_str()).collect();
        if paths.is_empty() || paths.len() != files.len() {
            return Err("Unsupported file name.".into());
        }
        let command = if paths.len() == 1 {
            "install"
        } else {
            "install-multiple"
        };
        let mut arguments = vec![command, "-r"];
        arguments.extend(paths);
        let out = self.run(&arguments, None, LONG)?;
        let out = String::from_utf8_lossy(&out);
        // Old versions of adb report success in any case.
        if out.contains("Failure") {
            return Err(explain(&out));
        }
        Ok(())
    }

    /// Lets apps on the phone reach a port of this computer, and nothing else.
    /// Only what listens there decides whom it answers.
    pub fn reverse(&self, port: u16) -> Result<()> {
        let port = format!("tcp:{port}");
        let list = self.run(&["reverse", "--list"], None, SHORT)?;
        let wanted = format!("{port} {port}");
        if String::from_utf8_lossy(&list)
            .lines()
            .any(|line| line.ends_with(&wanted))
        {
            return Ok(());
        }
        self.run(&["reverse", "--no-rebind", &port, &port], None, SHORT)
            .map(drop)
    }

    pub fn unreverse(&self, port: u16) {
        let _ = self.run(
            &["reverse", "--remove", &format!("tcp:{port}")],
            None,
            SHORT,
        );
    }

    /// Opens an APK on the phone without copying all of it.
    pub fn open(&self, path: &str) -> Result<Remote> {
        let size = self.shell(&format!("stat -L -c %s {}", quoted(path)))?;
        Ok(Remote {
            device: self.clone(),
            path: quoted(path),
            size: size.parse().map_err(|_| "Cannot read this APK.")?,
            at: 0,
            block: Default::default(),
            next: BLOCK,
        })
    }

    #[cfg(test)]
    pub fn test(program: &Path) -> Self {
        Self {
            adb: Adb(program.into()),
            serial: "test".into(),
            model: "Test".into(),
            state: State::Ready,
        }
    }
}

/// A command on the phone that ends together with this.
pub struct Running {
    child: Child,
    error: mpsc::Receiver<Vec<u8>>,
    _stdin: std::process::ChildStdin,
}

impl Running {
    /// What it said at the end, if it has ended.
    pub fn ended(&mut self) -> Option<String> {
        let status = self.child.try_wait().ok()??;
        let error = self
            .error
            .recv_timeout(Duration::from_secs(1))
            .unwrap_or_default();
        let error = String::from_utf8_lossy(&error).trim().to_owned();
        Some(if status.success() {
            String::new()
        } else {
            explain(&error)
        })
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A file on the phone, of which only the needed parts are copied.
pub struct Remote {
    device: Device,
    path: String,
    size: u64,
    at: u64,
    /// The last part, and where it starts.
    block: (u64, Vec<u8>),
    next: u64,
}

impl Read for Remote {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.at >= self.size || buffer.is_empty() {
            return Ok(0);
        }
        let block = &mut self.block;
        let end = block.0 + block.1.len() as u64;
        if !(block.0..end).contains(&self.at) {
            let start = self.at / BLOCK * BLOCK;
            // In order: ask for more at once.
            let in_order = !block.1.is_empty() && start == end;
            self.next = if in_order {
                (self.next * 2).min(LARGEST)
            } else {
                BLOCK
            };
            let script = format!(
                "dd if={} bs={BLOCK} skip={} count={} 2>/dev/null",
                self.path,
                start / BLOCK,
                self.next / BLOCK
            );
            let bytes = self.device.run(&["exec-out", &script], None, SHORT * 3);
            *block = (start, bytes.map_err(io::Error::other)?);
        }
        let from = (self.at - block.0) as usize;
        let part = block.1.get(from..).filter(|part| !part.is_empty());
        let part = part.ok_or_else(|| io::Error::other("The APK on the phone cannot be read."))?;
        let count = part.len().min(buffer.len());
        buffer[..count].copy_from_slice(&part[..count]);
        self.at += count as u64;
        Ok(count)
    }
}

impl Seek for Remote {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::End(by) => self.size.checked_add_signed(by),
            SeekFrom::Current(by) => self.at.checked_add_signed(by),
        };
        self.at = at.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        Ok(self.at)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn devices_are_listed_with_their_state() {
        let text = "* daemon started successfully\nList of devices attached\n\
            a1b2c3d4               device usb:1-2 product:shiba model:Pixel_8 device:shiba transport_id:3\n\
            emulator-5580          offline transport_id:4\n\
            R58M123                unauthorized usb:1-3 transport_id:5\n\
            0123                   no permissions (user in plugdev group); see [http://developer.android.com] usb:1-4\n\n";
        let found = devices(&Adb("adb".into()), text);
        assert_eq!(found.len(), 4);
        assert_eq!(
            (&*found[0].serial, &*found[0].model),
            ("a1b2c3d4", "Pixel 8")
        );
        assert_eq!(found[0].state, State::Ready);
        for (device, part) in found[1..].iter().zip(["Offline", "allow USB", "udev"]) {
            assert!(matches!(&device.state, State::Problem(text) if text.contains(part)));
        }
        assert!(devices(&Adb("adb".into()), "List of devices attached\n\n").is_empty());
    }

    #[test]
    fn errors_are_explained() {
        for (error, part) in [
            ("error: device 'a1b2c3d4' not found", "no longer connected"),
            (
                "error: device unauthorized.\nThis adb server's $ADB_VENDOR_KEYS is not set",
                "USB debugging",
            ),
            (
                "Failure [INSTALL_FAILED_UPDATE_INCOMPATIBLE: Existing package x signatures do not match]",
                "deletes its saves",
            ),
            (
                "Failure [INSTALL_FAILED_USER_RESTRICTED: Install canceled by user]",
                "Install via USB",
            ),
            (
                "Failure [INSTALL_FAILED_VERIFICATION_FAILURE: Install not allowed for file:///data/app/x.tmp]",
                "Play Protect",
            ),
            (
                "Failure [INSTALL_PARSE_FAILED_MANIFEST_MALFORMED: Failed parse during installPackageLI]",
                "version of Android",
            ),
            (
                "adb: error: cannot bind listener: Address already in use",
                "Close UniversalCheats",
            ),
            ("sh: su: inaccessible or not found", "su: inaccessible"),
            ("", "refused"),
        ] {
            assert!(explain(error).contains(part), "{error}: {}", explain(error));
        }
        assert_eq!(quoted("a'b $(c)"), r"'a'\''b $(c)'");
        assert!(
            valid_package("com.example.Game_1") && !valid_package("a b") && !valid_package("a;b")
        );
        assert!(!valid_package("") && !valid_package(".."));
    }

    /// Stands in for adb: a script that sees all arguments.
    #[cfg(unix)]
    pub fn stand_in(dir: &Path, script: &str) -> Device {
        let (text, path) = (dir.join("adb.sh"), dir.join("adb"));
        std::fs::write(&text, format!("#!/bin/sh\nshift 2\n{script}\n")).unwrap();
        // Not written by this process: a program that another test starts meanwhile
        // would keep the file open, and Linux refuses to run it then.
        let mut install = Command::new("install");
        let done = install.args(["-m", "755"]).args([&text, &path]).status();
        assert!(done.unwrap().success());
        Device::test(&path)
    }

    #[cfg(unix)]
    #[test]
    fn files_on_the_phone_are_read_in_parts() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a file.bin");
        let bytes: Vec<u8> = (0..700_000u32).map(|i| (i * 7 / 5) as u8).collect();
        std::fs::write(&file, &bytes).unwrap();
        let calls = dir.path().join("calls");
        let script = format!(
            "shift; [ \"$1\" = -T ] && shift; echo \"$1\" >> '{}'; eval \"$1\"",
            calls.display()
        );
        let device = stand_in(dir.path(), &script);
        let mut remote = device.open(file.to_str().unwrap()).unwrap();
        let mut all = Vec::new();
        remote.read_to_end(&mut all).unwrap();
        assert!(all == bytes);
        // 64, 128, 256 KB and so on, behind the question for the size.
        assert_eq!(std::fs::read_to_string(&calls).unwrap().lines().count(), 5);
        remote.seek(SeekFrom::End(-5)).unwrap();
        let mut last = [0; 5];
        remote.read_exact(&mut last).unwrap();
        assert_eq!(last, bytes[bytes.len() - 5..]);
        assert_eq!(remote.read(&mut last).unwrap(), 0);
        assert!(remote.seek(SeekFrom::Current(-1_000_000)).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn failures_and_silence_are_errors() {
        let dir = tempfile::tempdir().unwrap();
        let device = stand_in(
            dir.path(),
            "echo \"error: device 'test' not found\" >&2; exit 1",
        );
        assert!(
            device
                .shell("true")
                .unwrap_err()
                .contains("no longer connected")
        );
        assert!(!device.connected());
        // Takes its line first, or it may be gone before the line is sent.
        let device = stand_in(
            dir.path(),
            "read -r line; echo \"error: device 'test' not found\" >&2; exit 1",
        );
        let mut running = device.keep("agent 5", "token").unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert!(running.ended().unwrap().contains("no longer connected"));
        let device = stand_in(dir.path(), "exec sleep 60");
        let start = Instant::now();
        assert!(
            device
                .run(&["shell"], None, Duration::from_millis(200))
                .is_err()
        );
        assert!(start.elapsed() < Duration::from_secs(5));
        let mut running = device.keep("agent 5", "token").unwrap();
        assert_eq!(running.ended(), None);
        // Old versions of adb do not fail when Android refuses an APK.
        let device = stand_in(
            dir.path(),
            "echo 'Failure [INSTALL_FAILED_INSUFFICIENT_STORAGE]'",
        );
        assert!(
            device
                .install(&["a.apk".into()])
                .unwrap_err()
                .contains("storage")
        );
    }
}
