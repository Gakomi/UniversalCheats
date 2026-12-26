//! Shows the picture of the app above that of a Direct3D 9 game.

use crate::{input, log, protocol, shared};
use std::{
    cell::RefCell,
    ffi::c_void,
    ptr::null_mut,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};
use winapi::{
    shared::{
        d3d9::*,
        d3d9types::*,
        minwindef::{FALSE, TRUE},
        windef::{HWND, RECT},
    },
    um::{
        memoryapi::{FILE_MAP_READ, MapViewOfFile, UnmapViewOfFile},
        winnt::HRESULT,
        winuser::{CreateWindowExA, DestroyWindow, WS_OVERLAPPED},
    },
};

type Present = unsafe extern "system" fn(
    *mut IDirect3DDevice9,
    *const RECT,
    *const RECT,
    HWND,
    *const c_void,
) -> HRESULT;
type Reset =
    unsafe extern "system" fn(*mut IDirect3DDevice9, *mut D3DPRESENT_PARAMETERS) -> HRESULT;

static PRESENT: AtomicUsize = AtomicUsize::new(0);
static RESET: AtomicUsize = AtomicUsize::new(0);
static MAPPING: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn remember(mapping: usize) {
    MAPPING.store(mapping, Relaxed);
}

/// What belongs to the device of the game.
#[derive(Default)]
struct Surface {
    texture: usize,
    state: usize,
    width: u32,
    height: u32,
    /// The pixels in the shared memory, mapped for this size.
    view: usize,
    ready: bool,
}

impl Surface {
    /// Everything in the default pool has to go before the device is reset.
    fn release(&mut self) {
        // SAFETY: both were made by us and are released once.
        unsafe {
            if self.texture != 0 {
                (*(self.texture as *mut IDirect3DTexture9)).Release();
            }
            if self.state != 0 {
                (*(self.state as *mut IDirect3DStateBlock9)).Release();
            }
            if self.view != 0 {
                UnmapViewOfFile(self.view as _);
            }
        }
        *self = Self::default();
    }
}

thread_local! {
    static SURFACE: RefCell<Surface> = RefCell::default();
}

/// Learns where `Present` and `Reset` lie from a device of our own. All devices
/// share the code.
pub(crate) unsafe fn hook_direct3d() {
    // SAFETY: a hidden window and device, both destroyed before returning.
    unsafe {
        let direct = Direct3DCreate9(D3D_SDK_VERSION);
        if direct.is_null() {
            return log(format_args!("Direct3DCreate9 failed."));
        }
        let window = CreateWindowExA(
            0,
            c"STATIC".as_ptr(),
            c"UniversalCheats".as_ptr(),
            WS_OVERLAPPED,
            0,
            0,
            8,
            8,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
        );
        let mut parameters: D3DPRESENT_PARAMETERS = std::mem::zeroed();
        parameters.Windowed = TRUE;
        parameters.SwapEffect = D3DSWAPEFFECT_DISCARD;
        parameters.hDeviceWindow = window;
        let mut device: *mut IDirect3DDevice9 = null_mut();
        let mut result = 0;
        // A game in full screen can refuse a second device of the same kind.
        for kind in [D3DDEVTYPE_HAL, D3DDEVTYPE_NULLREF] {
            result = (*direct).CreateDevice(
                D3DADAPTER_DEFAULT,
                kind,
                window,
                D3DCREATE_SOFTWARE_VERTEXPROCESSING,
                &mut parameters,
                &mut device,
            );
            if result >= 0 {
                break;
            }
        }
        if result >= 0 && !device.is_null() {
            // The 17th and 18th method of IDirect3DDevice9.
            let table = *(device as *const *const *mut c_void);
            if let Some(original) =
                crate::hook(*table.add(16), reset as Reset as *mut c_void, "Reset")
            {
                RESET.store(original, Relaxed);
            }
            if let Some(original) =
                crate::hook(*table.add(17), present as Present as *mut c_void, "Present")
            {
                PRESENT.store(original, Relaxed);
            }
            (*device).Release();
        } else {
            log(format_args!("No Direct3D 9 device: {result:#010x}."));
        }
        (*direct).Release();
        DestroyWindow(window);
    }
}

unsafe extern "system" fn reset(
    device: *mut IDirect3DDevice9,
    parameters: *mut D3DPRESENT_PARAMETERS,
) -> HRESULT {
    SURFACE.with_borrow_mut(Surface::release);
    // SAFETY: stored before the hook was enabled; passed on unchanged.
    unsafe {
        let original: Reset = std::mem::transmute(RESET.load(Relaxed));
        original(device, parameters)
    }
}

/// Tells the app the size of the game's picture and whether it fills the screen.
unsafe fn describe(device: &IDirect3DDevice9, header: &protocol::Header) {
    let mut chain: *mut IDirect3DSwapChain9 = null_mut();
    // SAFETY: a live device, and the chain is released again.
    unsafe {
        if device.GetSwapChain(0, &mut chain) < 0 {
            return;
        }
        let mut parameters: D3DPRESENT_PARAMETERS = std::mem::zeroed();
        if (*chain).GetPresentParameters(&mut parameters) >= 0 {
            header.game_width.store(parameters.BackBufferWidth, Relaxed);
            header
                .game_height
                .store(parameters.BackBufferHeight, Relaxed);
            header
                .fullscreen
                .store(u32::from(parameters.Windowed == FALSE), Relaxed);
            input::watch(
                device,
                parameters.BackBufferWidth,
                parameters.BackBufferHeight,
            );
        }
        (*chain).Release();
    }
}

/// Takes over a new picture of the app, if there is one.
unsafe fn upload(device: &IDirect3DDevice9, header: &protocol::Header, surface: &mut Surface) {
    let frame = header.frame.load(std::sync::atomic::Ordering::Acquire);
    if frame == header.taken.load(Relaxed) && surface.ready {
        return;
    }
    let (width, height) = (header.width.load(Relaxed), header.height.load(Relaxed));
    if frame == 0
        || !(1..=protocol::MAX_WIDTH).contains(&width)
        || !(1..=protocol::MAX_HEIGHT).contains(&height)
    {
        return;
    }
    // SAFETY: the texture and the view have the size checked above.
    unsafe {
        if (width, height) != (surface.width, surface.height) {
            surface.release();
            let mut texture: *mut IDirect3DTexture9 = null_mut();
            let result = device.CreateTexture(
                width,
                height,
                1,
                D3DUSAGE_DYNAMIC,
                D3DFMT_A8R8G8B8,
                D3DPOOL_DEFAULT,
                &mut texture,
                null_mut(),
            );
            let length = protocol::PIXELS + width as usize * height as usize * 4;
            let view = MapViewOfFile(MAPPING.load(Relaxed) as _, FILE_MAP_READ, 0, 0, length);
            surface.texture = texture as usize;
            surface.view = view as usize;
            if result < 0 || view.is_null() {
                log(format_args!("No texture for the overlay: {result:#010x}."));
                return surface.release();
            }
            (surface.width, surface.height) = (width, height);
        }
        let texture = &*(surface.texture as *const IDirect3DTexture9);
        let mut locked: D3DLOCKED_RECT = std::mem::zeroed();
        if texture.LockRect(0, &mut locked, std::ptr::null(), D3DLOCK_DISCARD) < 0 {
            return;
        }
        let row = width as usize * 4;
        for y in 0..height as usize {
            std::ptr::copy_nonoverlapping(
                (surface.view + protocol::PIXELS + y * row) as *const u8,
                (locked.pBits as *mut u8).add(y * locked.Pitch as usize),
                row,
            );
        }
        texture.UnlockRect(0);
        surface.ready = true;
        header.taken.store(frame, Relaxed);
    }
}

#[repr(C)]
struct Corner {
    x: f32,
    y: f32,
    z: f32,
    w: f32,
    u: f32,
    v: f32,
}

#[repr(C)]
struct Dot {
    x: f32,
    y: f32,
    z: f32,
    w: f32,
    color: u32,
}

/// An arrow at the pointer, as the game shows none of Windows.
unsafe fn arrow(device: &IDirect3DDevice9, (x, y): (i32, i32), scale: f32) {
    let shape = |grow: f32, color| {
        [(0., 0.), (0., 18.), (5., 13.5), (13., 13.)].map(|(dx, dy): (f32, f32)| {
            // The dark edge reaches out from the middle of the arrow.
            let (dx, dy) = (
                dx + grow * (dx - 4.).signum(),
                dy + grow * (dy - 11.).signum(),
            );
            Dot {
                x: x as f32 + dx * scale - 0.5,
                y: y as f32 + dy * scale - 0.5,
                z: 0.,
                w: 1.,
                color,
            }
        })
    };
    // SAFETY: a live device in a scene; the corners live through the calls.
    unsafe {
        device.SetTexture(0, null_mut());
        device.SetFVF(D3DFVF_XYZRHW | D3DFVF_DIFFUSE);
        device.SetTextureStageState(0, D3DTSS_COLORARG1, D3DTA_DIFFUSE);
        device.SetTextureStageState(0, D3DTSS_ALPHAARG1, D3DTA_DIFFUSE);
        for corners in [shape(1.6, 0xFF00_0000u32), shape(0., 0xFFFF_FFFF)] {
            device.DrawPrimitiveUP(
                D3DPT_TRIANGLEFAN,
                2,
                corners.as_ptr().cast(),
                size_of::<Dot>() as u32,
            );
        }
    }
}

/// Draws the picture over the whole screen, and leaves the device as it was.
unsafe fn paint(
    device: &IDirect3DDevice9,
    header: &protocol::Header,
    surface: &mut Surface,
    pointer: Option<(i32, i32)>,
) {
    let (width, height) = (
        header.game_width.load(Relaxed),
        header.game_height.load(Relaxed),
    );
    // SAFETY: every object taken from the device is released again.
    unsafe {
        if surface.state == 0 {
            let mut block: *mut IDirect3DStateBlock9 = null_mut();
            if device.CreateStateBlock(D3DSBT_ALL, &mut block) < 0 {
                return;
            }
            surface.state = block as usize;
        }
        let block = &*(surface.state as *const IDirect3DStateBlock9);
        if block.Capture() < 0 {
            return;
        }
        // Targets are no part of a state block.
        let (mut target, mut back) = (null_mut(), null_mut());
        if device.GetRenderTarget(0, &mut target) < 0 {
            return;
        }
        if device.GetBackBuffer(0, 0, D3DBACKBUFFER_TYPE_MONO, &mut back) < 0 {
            (*target).Release();
            return;
        }
        device.SetRenderTarget(0, back);
        let viewport = D3DVIEWPORT9 {
            X: 0,
            Y: 0,
            Width: width,
            Height: height,
            MinZ: 0.,
            MaxZ: 1.,
        };
        device.SetViewport(&viewport);
        device.SetVertexShader(null_mut());
        device.SetPixelShader(null_mut());
        device.SetFVF(D3DFVF_XYZRHW | D3DFVF_TEX1);
        for (state, value) in [
            (D3DRS_ZENABLE, 0),
            (D3DRS_ZWRITEENABLE, 0),
            (D3DRS_ALPHATESTENABLE, 0),
            (D3DRS_ALPHABLENDENABLE, 1),
            (D3DRS_SEPARATEALPHABLENDENABLE, 0),
            (D3DRS_BLENDOP, D3DBLENDOP_ADD),
            // The colors are multiplied with their alpha already.
            (D3DRS_SRCBLEND, D3DBLEND_ONE),
            (D3DRS_DESTBLEND, D3DBLEND_INVSRCALPHA),
            (D3DRS_CULLMODE, D3DCULL_NONE),
            (D3DRS_FILLMODE, D3DFILL_SOLID),
            (D3DRS_LIGHTING, 0),
            (D3DRS_FOGENABLE, 0),
            (D3DRS_STENCILENABLE, 0),
            (D3DRS_SCISSORTESTENABLE, 0),
            (D3DRS_CLIPPLANEENABLE, 0),
            (D3DRS_COLORWRITEENABLE, 0xf),
            (D3DRS_SRGBWRITEENABLE, 0),
        ] {
            device.SetRenderState(state, value);
        }
        for (state, value) in [
            (D3DTSS_COLOROP, D3DTOP_SELECTARG1),
            (D3DTSS_COLORARG1, D3DTA_TEXTURE),
            (D3DTSS_ALPHAOP, D3DTOP_SELECTARG1),
            (D3DTSS_ALPHAARG1, D3DTA_TEXTURE),
            (D3DTSS_TEXCOORDINDEX, 0),
            (D3DTSS_TEXTURETRANSFORMFLAGS, 0),
        ] {
            device.SetTextureStageState(0, state, value);
        }
        device.SetTextureStageState(1, D3DTSS_COLOROP, D3DTOP_DISABLE);
        device.SetTextureStageState(1, D3DTSS_ALPHAOP, D3DTOP_DISABLE);
        for (state, value) in [
            (D3DSAMP_MINFILTER, D3DTEXF_LINEAR),
            (D3DSAMP_MAGFILTER, D3DTEXF_LINEAR),
            (D3DSAMP_MIPFILTER, D3DTEXF_NONE),
            (D3DSAMP_ADDRESSU, D3DTADDRESS_CLAMP),
            (D3DSAMP_ADDRESSV, D3DTADDRESS_CLAMP),
            (D3DSAMP_SRGBTEXTURE, 0),
        ] {
            device.SetSamplerState(0, state, value);
        }
        device.SetTexture(0, surface.texture as *mut IDirect3DBaseTexture9);
        // Half a pixel, so that pixels of the texture meet those of the screen.
        let corner = |x: f32, y: f32, u, v| Corner {
            x: x - 0.5,
            y: y - 0.5,
            z: 0.,
            w: 1.,
            u,
            v,
        };
        let (right, bottom) = (width as f32, height as f32);
        let corners = [
            corner(0., 0., 0., 0.),
            corner(right, 0., 1., 0.),
            corner(0., bottom, 0., 1.),
            corner(right, bottom, 1., 1.),
        ];
        if device.BeginScene() >= 0 {
            device.DrawPrimitiveUP(
                D3DPT_TRIANGLESTRIP,
                2,
                corners.as_ptr().cast(),
                size_of::<Corner>() as u32,
            );
            if let Some(pointer) = pointer {
                arrow(device, pointer, (height as f32 / 1080.).max(1.));
            }
            device.EndScene();
        }
        device.SetRenderTarget(0, target);
        (*back).Release();
        (*target).Release();
        block.Apply();
    }
}

unsafe extern "system" fn present(
    device: *mut IDirect3DDevice9,
    source: *const RECT,
    destination: *const RECT,
    window: HWND,
    region: *const c_void,
) -> HRESULT {
    // SAFETY: the game passes its live device.
    if let (Some(device), Some(header)) = (unsafe { device.as_ref() }, shared()) {
        let frame = header.presents.fetch_add(1, Relaxed);
        let pointer = input::poll();
        // SAFETY: as above, on the thread which presents.
        unsafe {
            if frame % 30 == 0 {
                describe(device, header);
            }
            if crate::open() && device.TestCooperativeLevel() >= 0 {
                SURFACE.with_borrow_mut(|surface| {
                    upload(device, header, surface);
                    if surface.ready {
                        paint(device, header, surface, pointer);
                    }
                });
            }
        }
    }
    // SAFETY: stored before the hook was enabled; passed on unchanged.
    unsafe {
        let original: Present = std::mem::transmute(PRESENT.load(Relaxed));
        original(device, source, destination, window, region)
    }
}
