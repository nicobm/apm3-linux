//! Playfield only (`WAL_APM3_NOBEZEL`): the game's 224x288 playfield render
//! target stretched over the back buffer, keeping the 224:288 aspect. The F8
//! carousel turns this on for its last two views and off for the original bezel.
//!
//! The old `WAL_APM3_FILL` mode (stretch the playfield over the bezel's central
//! bars while keeping the side art) is still in the code but no profile uses it.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};

use crate::log;

type P = *mut c_void;

macro_rules! com {
    ($obj:expr,$slot:expr,fn($($t:ty),*)->$ret:ty $(,$arg:expr)*) => {{
        let obj=$obj;
        let f:unsafe extern "system" fn(P $(,$t)*)->$ret=unsafe { std::mem::transmute(*(*(obj as *const *const usize)).add($slot)) };
        unsafe { f(obj $(,$arg)*) }
    }};
}

const DEV_GET_BACK_BUFFER: usize = 18;
const DEV_GET_SWAP_CHAIN: usize = 14;
const CHAIN_GET_BACK_BUFFER: usize = 5;
const DEV_STRETCH_RECT: usize = 34;
const DEV_COLOR_FILL: usize = 35;
const TEX_GET_SURFACE_LEVEL: usize = 18;
const SURF_GET_DESC: usize = 12;
const D3DFMT_A8R8G8B8: u32 = 21;
const D3DFMT_X8R8G8B8: u32 = 22;
const D3DTEXF_POINT: u32 = 1;
/// Fill mode: the playfield is centered on the bezel's central opening, which
/// is 35 px left of the screen center at 1920 px (the side panels differ).
const FILL_SHIFT_NUM: i32 = 35;
const FILL_SHIFT_DEN: i32 = 1920;

static ENABLED: AtomicBool = AtomicBool::new(false);
static FILL: AtomicBool = AtomicBool::new(false);
static FEATURE: AtomicBool = AtomicBool::new(false);
static TEXTURE: AtomicUsize = AtomicUsize::new(0);
static SURFACE: AtomicUsize = AtomicUsize::new(0);
static STATE: AtomicU8 = AtomicU8::new(255);
/// A payload renderer that draws the playfield into the back buffer, and its
/// device-reset hook (the F8 view 3 Slang preset).
static RENDER: AtomicUsize = AtomicUsize::new(0);
static RENDER_RESET: AtomicUsize = AtomicUsize::new(0);

pub type Render = unsafe fn(device: P, texture: P, back: P, rect: [i32; 4]) -> bool;

pub fn set_renderer(render: Render, reset: unsafe fn()) {
    RENDER_RESET.store(reset as usize, Ordering::Relaxed);
    RENDER.store(render as usize, Ordering::Relaxed);
}

pub fn set_feature(on: bool) {
    FEATURE.store(on, Ordering::Relaxed);
}

pub fn feature() -> bool {
    FEATURE.load(Ordering::Relaxed)
}

pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

pub fn set_fill(on: bool) {
    FILL.store(on, Ordering::Relaxed);
}

pub fn fill() -> bool {
    FILL.load(Ordering::Relaxed)
}

pub fn toggle() -> bool {
    if !feature() {
        return false;
    }
    let on = !enabled();
    set_enabled(on);
    on
}

#[repr(C)]
#[derive(Default)]
struct SurfaceDesc {
    format: u32,
    kind: u32,
    usage: u32,
    pool: u32,
    multisample: u32,
    quality: u32,
    width: u32,
    height: u32,
}

fn release(p: P) {
    if !p.is_null() {
        let f: unsafe extern "system" fn(P) -> u32 =
            unsafe { std::mem::transmute(*(*(p as *const *const usize)).add(2)) };
        unsafe { f(p) };
    }
}

fn addref(p: P) {
    let f: unsafe extern "system" fn(P) -> u32 =
        unsafe { std::mem::transmute(*(*(p as *const *const usize)).add(1)) };
    unsafe { f(p) };
}

fn state(code: u8, message: &str) {
    if STATE.swap(code, Ordering::Relaxed) != code {
        log!("nobezel: {message}");
    }
}

/// Drops the references held on the game's playfield: a resource of the DEFAULT pool
/// still alive makes Direct3D refuse a device `Reset` (`D3DERR_INVALIDCALL`, DXVK:
/// "pending losable resources"). The game recreates its playfield after the reset and
/// `capture` takes it again.
pub unsafe fn release_all() {
    let reset = RENDER_RESET.load(Ordering::Relaxed);
    if reset != 0 {
        let reset: unsafe fn() = unsafe { std::mem::transmute(reset) };
        unsafe { reset() };
    }
    let texture = TEXTURE.swap(0, Ordering::Relaxed);
    let surface = SURFACE.swap(0, Ordering::Relaxed);
    if texture != 0 {
        release(texture as P);
    }
    if surface != 0 {
        release(surface as P);
    }
    if texture != 0 || surface != 0 {
        STATE.store(255, Ordering::Relaxed);
    }
}

/// Captures the 224x288 texture the game draws its playfield into.
pub unsafe fn capture(texture: P, width: u32, height: u32, usage: u32) {
    if !feature() || width != 224 || height != 288 || usage & 1 == 0 || texture.is_null() {
        return;
    }
    state(10, "captured the 224x288 playfield texture");
    let old = TEXTURE.swap(texture as usize, Ordering::Relaxed);
    addref(texture);
    if old != 0 {
        release(old as P);
    }
}

/// Captures the 224x288 render target surface some games use instead of a texture.
pub unsafe fn capture_surface(surface: P, width: u32, height: u32) {
    if !feature() || width != 224 || height != 288 || surface.is_null() {
        return;
    }
    state(11, "captured the 224x288 playfield surface");
    let old = SURFACE.swap(surface as usize, Ordering::Relaxed);
    addref(surface);
    if old != 0 {
        release(old as P);
    }
}

/// Stretches the captured playfield over the back buffer, keeping its aspect.
pub unsafe fn compose(dev: P) -> bool {
    let only = enabled();
    if !feature() || (!only && !fill()) {
        return false;
    }
    let mut source = SURFACE.load(Ordering::Relaxed) as P;
    let mut owned = false;
    if source.is_null() {
        let texture = TEXTURE.load(Ordering::Relaxed) as P;
        if texture.is_null() {
            state(0, "no playfield captured yet");
            return false;
        }
        let mut surface: P = std::ptr::null_mut();
        if com!(texture, TEX_GET_SURFACE_LEVEL, fn(u32, *mut P) -> i32, 0, &mut surface) < 0
            || surface.is_null()
        {
            state(1, "no surface for the playfield texture");
            return false;
        }
        source = surface;
        owned = true;
    }

    // GetBackBuffer(swap chain, back buffer, type, out)
    let mut back: P = std::ptr::null_mut();
    let mut hr = com!(dev, DEV_GET_BACK_BUFFER, fn(u32, u32, u32, *mut P) -> i32, 0, 0, 0, &mut back);
    let mut chain: P = std::ptr::null_mut();
    if hr < 0 || back.is_null() {
        // Some devices expose the back buffer only through their first swap chain.
        if com!(dev, DEV_GET_SWAP_CHAIN, fn(u32, *mut P) -> i32, 0, &mut chain) >= 0 && !chain.is_null() {
            hr = com!(chain, CHAIN_GET_BACK_BUFFER, fn(u32, u32, *mut P) -> i32, 0, 0, &mut back);
        }
    }
    if hr < 0 || back.is_null() {
        state(2, &format!("no back buffer ({hr:#x})"));
        if !chain.is_null() {
            release(chain);
        }
        if owned {
            release(source);
        }
        return false;
    }

    let mut sd = SurfaceDesc::default();
    let mut bd = SurfaceDesc::default();
    com!(source, SURF_GET_DESC, fn(*mut SurfaceDesc) -> i32, &mut sd);
    com!(back, SURF_GET_DESC, fn(*mut SurfaceDesc) -> i32, &mut bd);
    let ok = (sd.format == D3DFMT_A8R8G8B8 || sd.format == D3DFMT_X8R8G8B8)
        && (bd.format == D3DFMT_A8R8G8B8 || bd.format == D3DFMT_X8R8G8B8)
        && sd.width == 224
        && sd.height == 288
        && bd.multisample == 0;
    if !ok {
        state(
            3,
            &format!(
                "skipping: playfield {}x{} format {} / backbuffer {}x{} format {} multisample {}",
                sd.width, sd.height, sd.format, bd.width, bd.height, bd.format, bd.multisample
            ),
        );
        if owned {
            release(source);
        }
        release(back);
        return false;
    }

    // nearest-neighbour: the 224x288 pixels stay pixels, not a blurry bilinear stretch
    let scale = (bd.width as f32 / 224.0).min(bd.height as f32 / 288.0);
    let width = (224.0 * scale) as i32;
    let height = (288.0 * scale) as i32;
    // center on the bezel's opening, not the screen (the side panels differ)
    let shift = if only { 0 } else { -((bd.width as i32) * FILL_SHIFT_NUM / FILL_SHIFT_DEN) };
    let x = (bd.width as i32 - width) / 2 + shift;
    let y = (bd.height as i32 - height) / 2;
    let rect = [x, y, x + width, y + height];

    if only {
        com!(dev, DEV_COLOR_FILL, fn(P, *const i32, u32) -> i32, back, std::ptr::null(), 0);
    }
    let mut drawn = false;
    if only {
        let texture = TEXTURE.load(Ordering::Relaxed) as P;
        let render = RENDER.load(Ordering::Relaxed);
        if !texture.is_null() && render != 0 {
            let render: Render = unsafe { std::mem::transmute(render) };
            drawn = unsafe { render(dev, texture, back, rect) };
        }
    }
    let hr = if drawn {
        0
    } else {
        com!(
            dev,
            DEV_STRETCH_RECT,
            fn(P, *const i32, P, *const i32, u32) -> i32,
            source,
            std::ptr::null(),
            back,
            rect.as_ptr(),
            D3DTEXF_POINT
        )
    };
    state(
        if only { 4 } else { 5 },
        if !only {
            "playfield fill"
        } else if drawn {
            "playfield with shader"
        } else {
            "playfield only"
        },
    );
    if owned {
        release(source);
    }
    release(back);
    if !chain.is_null() {
        release(chain);
    }
    hr >= 0
}
