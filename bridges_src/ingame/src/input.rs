//! While the overlay is open, keyboard and mouse go to the app and the game
//! gets none. Games read them from window messages, from DirectInput, or both.

use crate::{log, open, protocol, shared};
use std::{
    ffi::c_void,
    ptr::null_mut,
    sync::Mutex,
    sync::atomic::{
        AtomicBool, AtomicI32, AtomicIsize, AtomicU32, AtomicUsize,
        Ordering::{Relaxed, Release},
    },
};
use winapi::{
    shared::{
        d3d9::IDirect3DDevice9,
        d3d9types::D3DDEVICE_CREATION_PARAMETERS,
        guiddef::GUID,
        minwindef::{BOOL, LPARAM, LRESULT, TRUE, UINT, WPARAM},
        windef::{HWND, POINT, RECT},
    },
    um::{
        libloaderapi::{GetModuleHandleA, GetProcAddress, LoadLibraryA},
        winnt::HRESULT,
        winuser::*,
    },
};

static WIDTH: AtomicI32 = AtomicI32::new(0);
static HEIGHT: AtomicI32 = AtomicI32::new(0);
/// The pointer, in pixels of the game's picture.
static X: AtomicI32 = AtomicI32::new(0);
static Y: AtomicI32 = AtomicI32::new(0);
static BUTTONS: AtomicU32 = AtomicU32::new(0);

fn send(kind: i32, a: i32, b: i32) {
    let Some(header) = shared() else { return };
    let head = header.head.load(Relaxed);
    if head.wrapping_sub(header.tail.load(Relaxed)) >= protocol::EVENTS as u32 {
        return;
    }
    let event = &header.events[head as usize % protocol::EVENTS];
    event.kind.store(kind, Relaxed);
    event.a.store(a, Relaxed);
    event.b.store(b, Relaxed);
    header.head.store(head.wrapping_add(1), Release);
}

type SetCursor = unsafe extern "system" fn(i32, i32) -> BOOL;
type GetCursor = unsafe extern "system" fn(*mut POINT) -> BOOL;
type Clip = unsafe extern "system" fn(*const RECT) -> BOOL;

static SET_CURSOR: AtomicUsize = AtomicUsize::new(0);
static GET_CURSOR: AtomicUsize = AtomicUsize::new(0);
static CLIP: AtomicUsize = AtomicUsize::new(0);
/// Where the game believes the pointer to be while the overlay is open.
static FROZEN: [AtomicI32; 2] = [AtomicI32::new(0), AtomicI32::new(0)];
/// The area the game held the pointer in.
static HELD: Mutex<Option<[i32; 4]>> = Mutex::new(None);

unsafe extern "system" fn set_cursor(x: i32, y: i32) -> BOOL {
    if open() {
        FROZEN[0].store(x, Relaxed);
        FROZEN[1].store(y, Relaxed);
        return TRUE;
    }
    // SAFETY: stored before the hook was enabled; passed on unchanged.
    unsafe { std::mem::transmute::<usize, SetCursor>(SET_CURSOR.load(Relaxed))(x, y) }
}

/// The real position, also while the overlay is open.
unsafe fn cursor(point: *mut POINT) -> BOOL {
    // SAFETY: stored before the hook was enabled; passed on unchanged.
    unsafe { std::mem::transmute::<usize, GetCursor>(GET_CURSOR.load(Relaxed))(point) }
}

unsafe extern "system" fn get_cursor(point: *mut POINT) -> BOOL {
    if open() && !point.is_null() {
        // A game which turns its camera by the pointer sees it at rest.
        // SAFETY: the pointer of the game.
        unsafe {
            *point = POINT {
                x: FROZEN[0].load(Relaxed),
                y: FROZEN[1].load(Relaxed),
            };
        }
        return TRUE;
    }
    // SAFETY: the argument of the game.
    unsafe { cursor(point) }
}

unsafe fn clip_to(area: *const RECT) -> BOOL {
    // SAFETY: stored before the hook was enabled; passed on unchanged.
    unsafe { std::mem::transmute::<usize, Clip>(CLIP.load(Relaxed))(area) }
}

unsafe extern "system" fn clip(area: *const RECT) -> BOOL {
    if open() {
        return TRUE;
    }
    // SAFETY: the argument of the game.
    unsafe { clip_to(area) }
}

pub(crate) unsafe fn hook_cursor() {
    // SAFETY: names which end with a zero, and detours of the same signature.
    unsafe {
        let library = GetModuleHandleA(c"user32.dll".as_ptr());
        for (name, detour, original) in [
            (
                c"SetCursorPos",
                set_cursor as SetCursor as *mut c_void,
                &SET_CURSOR,
            ),
            (
                c"GetCursorPos",
                get_cursor as GetCursor as *mut c_void,
                &GET_CURSOR,
            ),
            (c"ClipCursor", clip as Clip as *mut c_void, &CLIP),
        ] {
            let address = GetProcAddress(library, name.as_ptr());
            // Usable also if the hook fails.
            original.store(address as usize, Relaxed);
            if let Some(found) = crate::hook(address.cast(), detour, "A pointer function") {
                original.store(found, Relaxed);
            }
        }
    }
}

/// Frees the pointer as the overlay opens, and gives it back as it closes.
fn take_pointer(open: bool) {
    static TAKEN: AtomicBool = AtomicBool::new(false);
    if TAKEN.swap(open, Relaxed) == open {
        return;
    }
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: structures of our own.
    unsafe {
        if open {
            let mut point: POINT = std::mem::zeroed();
            cursor(&mut point);
            FROZEN[0].store(point.x, Relaxed);
            FROZEN[1].store(point.y, Relaxed);
            let mut area: RECT = std::mem::zeroed();
            *held = (GetClipCursor(&mut area) != 0).then_some([
                area.left,
                area.top,
                area.right,
                area.bottom,
            ]);
        } else if let Some([left, top, right, bottom]) = held.take() {
            let area = RECT {
                left,
                top,
                right,
                bottom,
            };
            clip_to(&area);
        }
    }
    BUTTONS.store(0, Relaxed);
    (X.store(-1, Relaxed), Y.store(-1, Relaxed));
}

/// Reads the mouse, once for each frame of the game. Returns where the pointer
/// is while the overlay is open.
pub(crate) fn poll() -> Option<(i32, i32)> {
    let open = open();
    take_pointer(open);
    let window = WINDOW.load(Relaxed) as HWND;
    if !open || window.is_null() {
        return None;
    }
    // SAFETY: structures of our own, and the window of the game.
    unsafe {
        clip_to(std::ptr::null());
        let mut point: POINT = std::mem::zeroed();
        let mut client: RECT = std::mem::zeroed();
        if cursor(&mut point) == 0
            || ScreenToClient(window, &mut point) == 0
            || GetClientRect(window, &mut client) == 0
            || client.right <= 0
            || client.bottom <= 0
        {
            return None;
        }
        let (width, height) = (WIDTH.load(Relaxed), HEIGHT.load(Relaxed));
        let x = (point.x * width / client.right).clamp(0, (width - 1).max(0));
        let y = (point.y * height / client.bottom).clamp(0, (height - 1).max(0));
        if (X.swap(x, Relaxed), Y.swap(y, Relaxed)) != (x, y) {
            send(protocol::MOVE, x, y);
        }
        let swapped = GetSystemMetrics(SM_SWAPBUTTON) != 0;
        let (left, right) = if swapped {
            (VK_RBUTTON, VK_LBUTTON)
        } else {
            (VK_LBUTTON, VK_RBUTTON)
        };
        for (index, key) in [left, right, VK_MBUTTON].into_iter().enumerate() {
            let down = GetAsyncKeyState(key) < 0;
            let bit = 1 << index;
            let before = if down {
                BUTTONS.fetch_or(bit, Relaxed)
            } else {
                BUTTONS.fetch_and(!bit, Relaxed)
            };
            if (before & bit != 0) != down {
                send(protocol::BUTTON, index as i32, i32::from(down));
            }
        }
        Some((x, y))
    }
}
// Window messages.

static WINDOW: AtomicUsize = AtomicUsize::new(0);
static PROCEDURE: AtomicIsize = AtomicIsize::new(0);

unsafe extern "system" fn procedure(
    window: HWND,
    message: UINT,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if open() {
        match message {
            WM_KEYDOWN => {
                send(protocol::KEY, wparam as i32, 1);
                // Translated here: the game may already have asked Windows to,
                // and a second time would type everything twice.
                let (mut state, mut typed) = ([0u8; 256], [0u16; 4]);
                // SAFETY: buffers of the sizes which the calls expect.
                let count = unsafe {
                    GetKeyboardState(state.as_mut_ptr());
                    let scan = (lparam >> 16) as u32 & 0xff;
                    ToUnicode(
                        wparam as u32,
                        scan,
                        state.as_ptr(),
                        typed.as_mut_ptr(),
                        4,
                        0,
                    )
                };
                for &unit in typed.iter().take(count.max(0) as usize) {
                    send(protocol::TEXT, i32::from(unit), 0);
                }
                return 0;
            }
            // The game still learns that keys it saw go down are up again.
            WM_KEYUP => send(protocol::KEY, wparam as i32, 0),
            WM_CHAR => return 0,
            WM_MOUSEWHEEL => {
                send(protocol::WHEEL, (wparam >> 16) as i16 as i32, 0);
                return 0;
            }
            // Passed on to be freed.
            // SAFETY: the message of this window.
            WM_INPUT => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_RBUTTONDOWN
            | WM_RBUTTONDBLCLK | WM_RBUTTONUP | WM_MBUTTONDOWN | WM_MBUTTONUP => return 0,
            _ => {}
        }
    }
    // SAFETY: the procedure which was there before ours.
    unsafe {
        let original: WNDPROC = std::mem::transmute(PROCEDURE.load(Relaxed));
        CallWindowProcW(original, window, message, wparam, lparam)
    }
}

/// Follows the window of the game and the size of its picture.
pub(crate) fn watch(device: &IDirect3DDevice9, width: u32, height: u32) {
    if WIDTH.swap(width as i32, Relaxed) != width as i32
        || HEIGHT.swap(height as i32, Relaxed) != height as i32
    {
        X.store(width as i32 / 2, Relaxed);
        Y.store(height as i32 / 2, Relaxed);
    }
    // SAFETY: the structure is filled by the call.
    let mut created: D3DDEVICE_CREATION_PARAMETERS = unsafe { std::mem::zeroed() };
    if unsafe { device.GetCreationParameters(&mut created) } < 0 {
        return;
    }
    let window = created.hFocusWindow;
    if window.is_null() || WINDOW.swap(window as usize, Relaxed) == window as usize {
        return;
    }
    // SAFETY: the window of this device, subclassed once.
    unsafe {
        let previous = GetWindowLongPtrW(window, GWLP_WNDPROC);
        PROCEDURE.store(previous as isize, Relaxed);
        SetWindowLongPtrW(window, GWLP_WNDPROC, procedure as *const () as _);
    }
}

// DirectInput.

type GetState = unsafe extern "system" fn(*mut c_void, u32, *mut u8) -> HRESULT;
type GetData = unsafe extern "system" fn(*mut c_void, u32, *mut u8, *mut u32, u32) -> HRESULT;

/// One pair of originals for the ANSI and one for the Unicode interface.
static STATE: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];
static DATA: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];

unsafe fn method(object: *mut c_void, index: usize) -> *mut c_void {
    // SAFETY: a COM object starts with a pointer to its table of methods.
    unsafe { *(*(object as *const *const *mut c_void)).add(index) }
}

/// 0x12 for a mouse, 0x13 for a keyboard.
unsafe fn kind(device: *mut c_void) -> u8 {
    // DIDEVCAPS, whose third number is the type.
    let mut capabilities = [0u32; 11];
    capabilities[0] = size_of_val(&capabilities) as u32;
    // SAFETY: GetCapabilities is the fourth method, and the size is announced.
    unsafe {
        let ask: unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT =
            std::mem::transmute(method(device, 3));
        if ask(device, capabilities.as_mut_ptr()) < 0 {
            return 0;
        }
    }
    capabilities[2] as u8
}

static ACQUIRE: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];

unsafe fn acquire(which: usize, device: *mut c_void) -> HRESULT {
    // SAFETY: stored before the hook was enabled; passed on unchanged.
    unsafe {
        if open() && kind(device) == 0x12 {
            return 0;
        }
        let original: unsafe extern "system" fn(*mut c_void) -> HRESULT =
            std::mem::transmute(ACQUIRE[which].load(Relaxed));
        original(device)
    }
}

/// An acquired mouse of DirectInput can hold the pointer of Windows still.
/// The game takes it again once the overlay is closed.
unsafe fn let_go(device: *mut c_void) {
    // SAFETY: Unacquire is the ninth method.
    unsafe {
        let unacquire: unsafe extern "system" fn(*mut c_void) -> HRESULT =
            std::mem::transmute(method(device, 8));
        unacquire(device);
    }
}
unsafe fn state(which: usize, device: *mut c_void, size: u32, data: *mut u8) -> HRESULT {
    // SAFETY: stored before the hook was enabled; passed on unchanged.
    unsafe {
        let original: GetState = std::mem::transmute(STATE[which].load(Relaxed));
        let result = original(device, size, data);
        if result < 0 || data.is_null() || !open() {
            return result;
        }
        if kind(device) == 0x12 {
            let_go(device);
        }
        std::ptr::write_bytes(data, 0, size as usize);
        result
    }
}
unsafe fn events(
    which: usize,
    device: *mut c_void,
    size: u32,
    data: *mut u8,
    count: *mut u32,
    flags: u32,
) -> HRESULT {
    // SAFETY: stored before the hook was enabled; passed on unchanged.
    unsafe {
        let original: GetData = std::mem::transmute(DATA[which].load(Relaxed));
        let result = original(device, size, data, count, flags);
        if result < 0 || count.is_null() || !open() {
            return result;
        }
        if kind(device) == 0x12 {
            let_go(device);
        }
        *count = 0;
        result
    }
}

macro_rules! detours {
    ($state:ident, $data:ident, $acquire:ident, $which:literal) => {
        unsafe extern "system" fn $acquire(device: *mut c_void) -> HRESULT {
            // SAFETY: the argument of the game.
            unsafe { acquire($which, device) }
        }
        unsafe extern "system" fn $state(device: *mut c_void, size: u32, data: *mut u8) -> HRESULT {
            // SAFETY: the arguments of the game.
            unsafe { state($which, device, size, data) }
        }
        unsafe extern "system" fn $data(
            device: *mut c_void,
            size: u32,
            data: *mut u8,
            count: *mut u32,
            flags: u32,
        ) -> HRESULT {
            // SAFETY: the arguments of the game.
            unsafe { events($which, device, size, data, count, flags) }
        }
    };
}
detours!(state_a, data_a, acquire_a, 0);
detours!(state_w, data_w, acquire_w, 1);

/// Hooks the mouse and keyboard reading of DirectInput, if the game has it.
pub(crate) unsafe fn hook_direct_input() {
    const ANSI: GUID = GUID {
        Data1: 0xBF798030,
        Data2: 0x483A,
        Data3: 0x4DA2,
        Data4: [0xAA, 0x99, 0x5D, 0x64, 0xED, 0x36, 0x97, 0x00],
    };
    const UNICODE: GUID = GUID {
        Data1: 0xBF798031,
        ..ANSI
    };
    const MOUSE: GUID = GUID {
        Data1: 0x6F1D2B60,
        Data2: 0xD5A0,
        Data3: 0x11CF,
        Data4: [0xBF, 0xC7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00],
    };
    // SAFETY: COM calls by their documented position, released again.
    unsafe {
        if GetModuleHandleA(c"dinput8.dll".as_ptr()).is_null() {
            return;
        }
        // The library the game loaded, which can be that of a mod.
        let library = LoadLibraryA(c"dinput8.dll".as_ptr());
        let address = GetProcAddress(library, c"DirectInput8Create".as_ptr());
        if address.is_null() {
            return;
        }
        let create: unsafe extern "system" fn(
            *mut c_void,
            u32,
            *const GUID,
            *mut *mut c_void,
            *mut c_void,
        ) -> HRESULT = std::mem::transmute(address);
        let states: [GetState; 2] = [state_a, state_w];
        let datas: [GetData; 2] = [data_a, data_w];
        let acquires: [unsafe extern "system" fn(*mut c_void) -> HRESULT; 2] =
            [acquire_a, acquire_w];
        for (which, interface) in [ANSI, UNICODE].iter().enumerate() {
            let mut direct = null_mut();
            let instance = GetModuleHandleA(std::ptr::null());
            if create(instance.cast(), 0x0800, interface, &mut direct, null_mut()) < 0 {
                log(format_args!("No DirectInput to learn from."));
                continue;
            }
            let device_of: unsafe extern "system" fn(
                *mut c_void,
                *const GUID,
                *mut *mut c_void,
                *mut c_void,
            ) -> HRESULT = std::mem::transmute(method(direct, 3));
            let release = |object: *mut c_void| {
                let release: unsafe extern "system" fn(*mut c_void) -> u32 =
                    std::mem::transmute(method(object, 2));
                release(object);
            };
            let mut device = null_mut();
            if device_of(direct, &MOUSE, &mut device, null_mut()) >= 0 {
                if let Some(original) = crate::hook(
                    method(device, 9),
                    states[which] as *mut c_void,
                    "GetDeviceState",
                ) {
                    STATE[which].store(original, Relaxed);
                }
                if let Some(original) = crate::hook(
                    method(device, 10),
                    datas[which] as *mut c_void,
                    "GetDeviceData",
                ) {
                    DATA[which].store(original, Relaxed);
                }
                if let Some(original) =
                    crate::hook(method(device, 7), acquires[which] as *mut c_void, "Acquire")
                {
                    ACQUIRE[which].store(original, Relaxed);
                }
                release(device);
            }
            release(direct);
        }
    }
}

// Controllers.

type XInputGetState = unsafe extern "system" fn(u32, *mut u8) -> u32;

static PADS: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];

unsafe fn pad(which: usize, user: u32, state: *mut u8) -> u32 {
    // SAFETY: stored before the hook was enabled; passed on unchanged.
    unsafe {
        let original: XInputGetState = std::mem::transmute(PADS[which].load(Relaxed));
        let result = original(user, state);
        if result == 0 && !state.is_null() && open() {
            // XINPUT_STATE: a packet number, then 12 bytes of buttons and sticks.
            std::ptr::write_bytes(state.add(4), 0, 12);
        }
        result
    }
}

macro_rules! pad_detour {
    ($name:ident, $which:literal) => {
        unsafe extern "system" fn $name(user: u32, state: *mut u8) -> u32 {
            // SAFETY: the arguments of the game.
            unsafe { pad($which, user, state) }
        }
    };
}
pad_detour!(pad_3, 0);
pad_detour!(pad_4, 1);
pad_detour!(pad_9, 2);

/// Hooks the controllers of every XInput which the game has loaded.
pub(crate) unsafe fn hook_xinput() {
    let libraries: [(_, XInputGetState); 3] = [
        (c"xinput1_3.dll", pad_3),
        (c"xinput1_4.dll", pad_4),
        (c"xinput9_1_0.dll", pad_9),
    ];
    for (which, (name, detour)) in libraries.into_iter().enumerate() {
        // SAFETY: names which end with a zero.
        unsafe {
            let library = GetModuleHandleA(name.as_ptr());
            if library.is_null() {
                continue;
            }
            let address = GetProcAddress(library, c"XInputGetState".as_ptr());
            if address.is_null() {
                continue;
            }
            if let Some(original) = crate::hook(address.cast(), detour as *mut c_void, "XInput") {
                PADS[which].store(original, Relaxed);
            }
        }
    }
}
