//! F7: a RetroArch Slang preset over the playfield only (`WAL_APM3_SHADER`).
//!
//! librashader renders the preset on the game's Direct3D 9 device. The filter
//! chain receives the game's 224x288 playfield texture and draws its final pass
//! into an offscreen target the size of the playfield rectangle, or a fraction
//! of it (`WAL_APM3_SHADER_SCALE`, useful on a software Vulkan/llvmpipe VM),
//! with x/y 0 as librashader's viewport expects; that target is then copied to
//! the back buffer over the playfield only. The black bars, the controls legend
//! and the game's bezel art are never touched.

use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::Mutex;

use librashader::presets::ShaderFeatures;
use librashader::runtime::d3d9::FilterChain;
use librashader::runtime::{Size, Viewport};
use wal_payload_common::log;
use windows::Win32::Graphics::Direct3D9::{IDirect3DDevice9, IDirect3DSurface9, IDirect3DTexture9};

type P = *mut c_void;

const DEV_CREATE_TEXTURE: usize = 23;
const TEX_GET_SURFACE_LEVEL: usize = 18;
const DEV_STRETCH_RECT: usize = 34;
const D3DUSAGE_RENDERTARGET: u32 = 1;
const D3DFMT_A8R8G8B8: u32 = 21;
const D3DPOOL_DEFAULT: u32 = 0;
const D3DTEXF_POINT: u32 = 1;
const D3DTEXF_LINEAR: u32 = 2;

macro_rules! com {
    ($obj:expr,$slot:expr,fn($($t:ty),*)->$ret:ty $(,$arg:expr)*) => {{
        let obj=$obj;
        let f:unsafe extern "system" fn(P $(,$t)*)->$ret=unsafe { std::mem::transmute(*(*(obj as *const *const usize)).add($slot)) };
        unsafe { f(obj $(,$arg)*) }
    }};
}

static ENABLED: AtomicBool = AtomicBool::new(false);
static FRAME: AtomicUsize = AtomicUsize::new(0);
/// f32 bits of `WAL_APM3_SHADER_SCALE`; 0 means the full playfield size.
static SCALE: AtomicU32 = AtomicU32::new(0);
static STATE: Mutex<Option<State>> = Mutex::new(None);

struct Target {
    width: u32,
    height: u32,
    texture: P,
    surface: P,
}

struct State {
    device: usize,
    chain: FilterChain,
    target: Option<Target>,
}

unsafe impl Send for State {}

pub fn init() {
    let preset = path();
    if preset.is_empty() {
        return;
    }
    let start = std::env::var("WAL_APM3_SHADER_START").is_ok_and(|v| v == "1");
    let scale = std::env::var("WAL_APM3_SHADER_SCALE")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
        .filter(|v| (0.25..=1.0).contains(v))
        .unwrap_or(1.0);
    SCALE.store(scale.to_bits(), Ordering::Relaxed);
    ENABLED.store(start, Ordering::Relaxed);
    log!("apm3: shader preset {preset} (F7 toggles, start {start}, scale {scale})");
}

pub fn toggle() -> bool {
    let on = !ENABLED.load(Ordering::Relaxed);
    ENABLED.store(on, Ordering::Relaxed);
    if !on {
        unsafe { reset() };
    }
    log!("apm3: shader {on}");
    on
}

/// Drops the chain before a device reset: its resources belong to that device.
pub unsafe fn reset() {
    if let Some(state) = STATE.lock().unwrap().take() {
        release_target(state.target);
    }
}

unsafe fn release_target(target: Option<Target>) {
    if let Some(target) = target {
        unsafe { release(target.surface) };
        unsafe { release(target.texture) };
    }
}

unsafe fn release(obj: P) {
    if !obj.is_null() {
        let release: unsafe extern "system" fn(P) -> u32 =
            unsafe { std::mem::transmute(*(*(obj as *const *const usize)).add(2)) };
        unsafe { release(obj) };
    }
}

unsafe fn chain(device: &IDirect3DDevice9) -> Option<FilterChain> {
    let path = path();
    match unsafe { FilterChain::load_from_path(&path, ShaderFeatures::NONE, device, None) } {
        Ok(chain) => {
            log!("apm3: shader loaded {path}");
            Some(chain)
        }
        Err(error) => {
            log!("apm3: shader {path}: {error}");
            ENABLED.store(false, Ordering::Relaxed);
            None
        }
    }
}

fn path() -> String {
    std::env::var("WAL_APM3_SHADER").unwrap_or_default()
}

fn scale() -> f32 {
    let bits = SCALE.load(Ordering::Relaxed);
    if bits == 0 {
        1.0
    } else {
        f32::from_bits(bits)
    }
}

/// Draws the playfield through the preset into `rect` (`x, y, x2, y2`). Whether
/// the frame was drawn (the caller falls back to a plain stretch otherwise).
pub unsafe fn render(device: P, texture: P, back: P, rect: [i32; 4]) -> bool {
    if !ENABLED.load(Ordering::Relaxed) || device.is_null() || texture.is_null() || back.is_null() {
        return false;
    }
    let (width, height) = ((rect[2] - rect[0]).max(0) as u32, (rect[3] - rect[1]).max(0) as u32);
    if width == 0 || height == 0 {
        return false;
    }
    let scale = scale();
    let out_width = ((width as f32 * scale).round() as u32).max(1);
    let out_height = ((height as f32 * scale).round() as u32).max(1);
    // windows-rs COM interfaces are a transparent pointer to the object; the raw
    // pointers the game hands us are already that interface pointer (do not
    // dereference the object: its first word is the vtable). `ManuallyDrop`: the
    // game owns these objects, so the wrappers must not `Release` them on drop
    // (windows-rs `Drop` calls `Release`, which would free the offscreen surface
    // after a couple of frames and release the game's playfield texture).
    let device_address = device as usize;
    let device = ManuallyDrop::new(unsafe { std::mem::transmute::<P, IDirect3DDevice9>(device) });
    let texture = ManuallyDrop::new(unsafe { std::mem::transmute::<P, IDirect3DTexture9>(texture) });

    let mut guard = STATE.lock().unwrap();
    if guard.as_ref().is_some_and(|s| s.device != device_address) {
        if let Some(state) = guard.take() {
            unsafe { release_target(state.target) };
        }
    }
    if guard.is_none() {
        let Some(chain) = (unsafe { chain(&device) }) else { return false };
        *guard = Some(State { device: device_address, chain, target: None });
    }
    let state = guard.as_mut().unwrap();

    if state.target.as_ref().is_none_or(|t| t.width != out_width || t.height != out_height) {
        if let Some(target) = state.target.take() {
            unsafe { release_target(Some(target)) };
        }
        let mut target_texture: P = std::ptr::null_mut();
        let hr = com!(
            device_address as P,
            DEV_CREATE_TEXTURE,
            fn(u32, u32, u32, u32, u32, u32, *mut P, P) -> i32,
            out_width,
            out_height,
            1,
            D3DUSAGE_RENDERTARGET,
            D3DFMT_A8R8G8B8,
            D3DPOOL_DEFAULT,
            &mut target_texture,
            std::ptr::null_mut()
        );
        if hr < 0 || target_texture.is_null() {
            log!("apm3: shader target {out_width}x{out_height}: {hr:#x}");
            return false;
        }
        let mut target_surface: P = std::ptr::null_mut();
        let hr = com!(
            target_texture,
            TEX_GET_SURFACE_LEVEL,
            fn(u32, *mut P) -> i32,
            0,
            &mut target_surface
        );
        if hr < 0 || target_surface.is_null() {
            log!("apm3: shader target surface {width}x{height}: {hr:#x}");
            unsafe { release(target_texture) };
            return false;
        }
        state.target = Some(Target { width, height, texture: target_texture, surface: target_surface });
    }

    let target = state.target.as_ref().unwrap();
    let surface = ManuallyDrop::new(unsafe { std::mem::transmute::<P, IDirect3DSurface9>(target.surface) });
    let viewport = Viewport {
        x: 0.0,
        y: 0.0,
        mvp: None,
        output: &*surface,
        size: Size::new(out_width, out_height),
    };
    let frame = FRAME.fetch_add(1, Ordering::Relaxed);
    match unsafe { state.chain.frame(&texture, &viewport, frame, None) } {
        Ok(()) => {}
        Err(error) => {
            log!("apm3: shader frame: {error}");
            ENABLED.store(false, Ordering::Relaxed);
            if let Some(state) = guard.take() {
                unsafe { release_target(state.target) };
            }
            return false;
        }
    }
    // the preset drew into the offscreen playfield-sized target: put it on the
    // back buffer at the playfield rectangle, one to one (no filter).
    let hr = com!(
        device_address as P,
        DEV_STRETCH_RECT,
        fn(P, *const i32, P, *const i32, u32) -> i32,
        target.surface,
        std::ptr::null(),
        back,
        rect.as_ptr(),
        if scale < 0.999 { D3DTEXF_LINEAR } else { D3DTEXF_POINT }
    );
    hr >= 0
}
