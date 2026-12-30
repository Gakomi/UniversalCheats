//! Two threads: ours exchanges files with the trainer, and the one of the
//! game's window does everything that touches the game.
use crate::{
    bridge::{Bridge, World},
    engine::{Engine, UNKNOWN},
    mailbox::Mailbox,
};
use std::{
    ffi::c_void,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    ptr::null_mut,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering::SeqCst},
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, RECT, TRUE, WPARAM},
        System::{
            LibraryLoader::{DisableThreadLibraryCalls, GetModuleFileNameW},
            SystemServices::DLL_PROCESS_ATTACH,
            Threading::GetCurrentProcessId,
        },
        UI::WindowsAndMessaging::{
            CallNextHookEx, EnumWindows, GW_OWNER, GetWindow, GetWindowRect,
            GetWindowThreadProcessId, HHOOK, IsIconic, IsWindow, IsWindowVisible, MSG, PM_REMOVE,
            PostThreadMessageW, RegisterWindowMessageW, SetWindowsHookExW, UnhookWindowsHookEx,
            WH_GETMESSAGE,
        },
    },
    core::BOOL,
};

const POLL: Duration = Duration::from_millis(20);
const HOLD: Duration = Duration::from_millis(50);
const SNAPSHOT: Duration = Duration::from_millis(350);
const BEAT: Duration = Duration::from_secs(1);
/// A message can get lost while the game changes its window.
const LOST: Duration = Duration::from_secs(3);
/// The time between two searches for the player, for instance in a menu.
const SEARCH: Duration = Duration::from_secs(3);
/// Looks for the engine before the game counts as unknown.
const TRIES: u32 = 10;
/// Smaller windows are splash screens and message boxes.
const SMALLEST: i64 = 300 * 200;
/// Stands for the hidden size of a minimized window.
const MINIMIZED: i64 = SMALLEST + 1;

/// What both threads share.
#[derive(Default)]
struct Shared {
    commands: Vec<String>,
    /// The trainer has read the last message, so make another.
    wanted: bool,
    ready: Option<String>,
    session: Option<(Bridge, Box<dyn World + Send>)>,
}

static SHARED: Mutex<Option<Shared>> = Mutex::new(None);
static MESSAGE: AtomicU32 = AtomicU32::new(0);
static PENDING: AtomicBool = AtomicBool::new(false);
static BROKEN: AtomicBool = AtomicBool::new(false);

#[unsafe(no_mangle)]
extern "system" fn DllMain(module: *mut c_void, reason: u32, _: *mut c_void) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        let module = module as usize;
        // SAFETY: our own module, which stays loaded.
        unsafe { DisableThreadLibraryCalls(module as *mut _) };
        // It starts once the loader is done. Failing leaves a plain version.dll.
        let _ = thread::Builder::new()
            .name("universalcheats".into())
            .spawn(move || work(module));
    }
    TRUE
}

fn folder(module: usize) -> Option<PathBuf> {
    let mut path = vec![0u16; 32768];
    // SAFETY: the length is that of the buffer.
    let length =
        unsafe { GetModuleFileNameW(module as *mut _, path.as_mut_ptr(), path.len() as u32) };
    let path = PathBuf::from(std::ffi::OsString::from_wide(&path[..length as usize]));
    Some(path.parent()?.join("UniversalCheatsGenome").join("ipc"))
}

struct Largest {
    size: i64,
    window: usize,
    thread: u32,
}

/// The largest window of the game and its thread.
fn window() -> Option<(usize, u32)> {
    unsafe extern "system" fn visit(window: HWND, best: LPARAM) -> BOOL {
        // SAFETY: called by EnumWindows below with a pointer to its variable.
        unsafe {
            let best = &mut *(best as *mut Largest);
            let mut process = 0;
            let thread = GetWindowThreadProcessId(window, &mut process);
            let mut area = RECT::default();
            if process == GetCurrentProcessId()
                && IsWindowVisible(window) != 0
                && GetWindow(window, GW_OWNER).is_null()
                && GetWindowRect(window, &mut area) != 0
            {
                let size = if IsIconic(window) != 0 {
                    MINIMIZED
                } else {
                    i64::from(area.right - area.left) * i64::from(area.bottom - area.top)
                };
                if size > best.size {
                    *best = Largest {
                        size,
                        window: window as usize,
                        thread,
                    };
                }
            }
        }
        TRUE
    }
    let mut best = Largest {
        size: SMALLEST,
        window: 0,
        thread: 0,
    };
    // SAFETY: "best" outlives the call.
    unsafe { EnumWindows(Some(visit), &raw mut best as LPARAM) };
    (best.window != 0).then_some((best.window, best.thread))
}

/// Sees the messages of the window's thread as the game takes them.
unsafe extern "system" fn hook(code: i32, taken: WPARAM, message: LPARAM) -> LRESULT {
    // SAFETY: Windows passes a valid message for every code from zero.
    unsafe {
        if code >= 0
            && taken == PM_REMOVE as usize
            && (*(message as *const MSG)).message == MESSAGE.load(SeqCst)
        {
            if !BROKEN.load(SeqCst) && std::panic::catch_unwind(turn).is_err() {
                BROKEN.store(true, SeqCst);
            }
            PENDING.store(false, SeqCst);
        }
        CallNextHookEx(null_mut(), code, taken, message)
    }
}

/// On the thread of the window.
fn turn() {
    let Ok(mut shared) = SHARED.try_lock() else {
        return;
    };
    let Some(shared) = &mut *shared else { return };
    let Some((bridge, game)) = &mut shared.session else {
        return;
    };
    bridge.step(&mut **game, &std::mem::take(&mut shared.commands));
    if std::mem::take(&mut shared.wanted) {
        shared.ready = Some(bridge.snapshot(&**game));
    }
}

fn work(module: usize) {
    let Some(mailbox) = folder(module).map(|dir| Mailbox { dir }) else {
        return;
    };
    // Without a session it is only the game's version.dll.
    let Some(mut token) = mailbox.token() else {
        return;
    };
    let name: Vec<u16> = "UniversalCheatsGenome\0".encode_utf16().collect();
    // SAFETY: a text with a null at its end.
    MESSAGE.store(unsafe { RegisterWindowMessageW(name.as_ptr()) }, SeqCst);
    let mut engine: Option<Engine> = None;
    let start = |engine: &Engine| Shared {
        session: Some((Bridge::default(), engine.world())),
        ..Default::default()
    };

    let mut open: Option<(usize, u32, HHOOK)> = None;
    let (mut looked, mut asked, mut turned, mut sent) = [None::<Instant>; 4].into();
    let mut searched = None::<Instant>;
    let mut tries = 0;
    let due = |last: Option<Instant>, every| last.is_none_or(|at| at.elapsed() >= every);
    loop {
        thread::sleep(POLL);
        if due(looked, BEAT) {
            looked = Some(Instant::now());
            match mailbox.token() {
                // Disconnected. Dropping the bridge ends its locks.
                None => {
                    *SHARED.lock().unwrap_or_else(|e| e.into_inner()) = None;
                    if let Some((.., hook)) = open.take() {
                        // SAFETY: our own hook. This library stays loaded.
                        unsafe { UnhookWindowsHookEx(hook) };
                    }
                    return;
                }
                Some(now) if now != token => {
                    token = now;
                    *SHARED.lock().unwrap_or_else(|e| e.into_inner()) = engine.as_ref().map(start);
                }
                _ => (),
            }
            // SAFETY: any number may be asked about.
            if open.is_some_and(|(window, ..)| unsafe { IsWindow(window as HWND) } == 0) {
                let (.., hook) = open.take().unwrap();
                // SAFETY: our own hook.
                unsafe { UnhookWindowsHookEx(hook) };
                PENDING.store(false, SeqCst);
            }
            if open.is_none()
                && let Some((window, thread)) = window()
            {
                // SAFETY: the function stays loaded with this library.
                let hook =
                    unsafe { SetWindowsHookExW(WH_GETMESSAGE, Some(hook), null_mut(), thread) };
                if !hook.is_null() {
                    open = Some((window, thread, hook));
                }
            }
            if engine.is_none() && open.is_some() && tries < TRIES {
                tries += 1;
                engine = Engine::find();
                *SHARED.lock().unwrap_or_else(|e| e.into_inner()) = engine.as_ref().map(start);
            }
            if let Some(engine) = &engine
                && engine.searching()
                && due(searched, SEARCH)
            {
                engine.search();
                searched = Some(Instant::now());
            }
        }
        let commands = mailbox.receive(&token);
        let hurry = !commands.is_empty();
        let free = mailbox.free();
        let mut ready = None;
        let mut alive = engine.is_none() && tries < TRIES;
        // The game's thread holds it for a moment only, but must never wait.
        if let Some(shared) = &mut *SHARED.lock().unwrap_or_else(|e| e.into_inner()) {
            alive = !BROKEN.load(SeqCst);
            shared.commands.extend(commands);
            if free {
                ready = shared.ready.take();
            }
            if hurry || due(asked, SNAPSHOT) {
                asked = Some(Instant::now());
                shared.wanted = true;
            }
        }
        if let Some((_, thread, _)) = open
            && alive
            && engine.is_some()
            && (hurry || due(turned, HOLD))
            && (!PENDING.swap(true, SeqCst) || due(turned, LOST))
        {
            turned = Some(Instant::now());
            // SAFETY: a number of our own without any data.
            if unsafe { PostThreadMessageW(thread, MESSAGE.load(SeqCst), 0, 0) } == 0 {
                PENDING.store(false, SeqCst);
            }
        }
        let message = match ready {
            Some(ready) => ready,
            // Also while a save is loading and the window does not answer.
            None if free && due(sent, BEAT) => match alive {
                true => r#"{"type":"beat"}"#.into(),
                false => format!(
                    r#"{{"type":"unity","unity":{{"speed_available":false,"scale":1.0,"rows":[],"message":"{UNKNOWN}"}}}}"#
                ),
            },
            None => continue,
        };
        if mailbox.send(&token, &message) {
            sent = Some(Instant::now());
        }
    }
}
