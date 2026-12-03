//! Display modes (F8): the playfield alone with a controls legend, and the
//! playfield alone (its sides black).
//!
//! The legend is drawn over the black bar on the right of the playfield. The
//! profile supplies its lines (`WAL_APM3_CONTROLS`, `LABEL=KEYBOARD|GAMEPAD`
//! separated by `;`).

use std::ffi::c_void;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

use wal_payload_common::d3d9_quads::{back_buffer_size, draw_over, lost, quad, release, state_block, texture, Image};
use wal_payload_common::{log, nobezel, screenshot};

use windows_sys::Win32::Foundation::{COLORREF, HANDLE};
use windows_sys::Win32::Graphics::Gdi::{
    ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection,
    CreateFontW, DEFAULT_CHARSET, DIB_RGB_COLORS, DeleteDC, DeleteObject, FW_BOLD, FW_NORMAL,
    SelectObject, SetBkMode, SetTextColor, TRANSPARENT, TextOutW,
};

type P = *mut c_void;

const MODE_TEXT: u8 = 0;
const MODE_PLAYFIELD: u8 = 1;
const MODE_BEZEL: u8 = 2;

static MODE: AtomicU8 = AtomicU8::new(MODE_TEXT);
static MODES: OnceLock<Vec<u8>> = OnceLock::new();
static CONTROLS: OnceLock<Vec<(String, String, String)>> = OnceLock::new();

/// The controls legend's device resources.
struct Res {
    device: usize,
    states: P,
    texture: P,
    width: u32,
    height: u32,
    x: u32,
    bar: u32,
}

static RES: Mutex<Option<Res>> = Mutex::new(None);

unsafe impl Send for Res {}

pub fn init() {
    if !nobezel::feature() {
        return;
    }
    let controls = controls_from_env();
    let has_text = !controls.is_empty();
    let _ = CONTROLS.set(controls);

    let mut modes = Vec::new();
    if has_text {
        modes.push(MODE_TEXT);
    }
    modes.push(MODE_PLAYFIELD);
    modes.push(MODE_BEZEL);
    let _ = MODES.set(modes);

    if has_text {
        unsafe { screenshot::set_overlay(draw, reset) };
    }

    let start = std::env::var("WAL_APM3_DISPLAY_START")
        .ok()
        .and_then(|v| mode_from_name(v.trim()))
        .unwrap_or_else(|| {
            let start = std::env::var("WAL_APM3_NOBEZEL_START").is_ok_and(|v| v == "1");
            if start {
                if has_text { MODE_TEXT } else { MODE_PLAYFIELD }
            } else {
                MODE_BEZEL
            }
        });
    apply(start);
    log!("apm3: display modes {:?}", MODES.get().map(Vec::as_slice).unwrap_or_default());
}

/// F8: the next display mode, wrapping around.
pub fn next() {
    let Some(modes) = MODES.get() else { return };
    if modes.is_empty() {
        return;
    }
    let current = MODE.load(Ordering::Relaxed);
    let index = modes.iter().position(|&m| m == current).unwrap_or(0);
    apply(modes[(index + 1) % modes.len()]);
}

fn apply(mode: u8) {
    MODE.store(mode, Ordering::Relaxed);
    nobezel::set_enabled(mode != MODE_BEZEL);
    log!("apm3: display {}", name(mode));
}

fn name(mode: u8) -> &'static str {
    match mode {
        MODE_TEXT => "playfield + controls",
        MODE_PLAYFIELD => "playfield",
        _ => "game bezel",
    }
}

fn mode_from_name(name: &str) -> Option<u8> {
    match name.to_ascii_lowercase().as_str() {
        "text" | "controls" => Some(MODE_TEXT),
        "playfield" | "nobezel" => Some(MODE_PLAYFIELD),
        "bezel" | "game" => Some(MODE_BEZEL),
        _ => None,
    }
}

fn controls_from_env() -> Vec<(String, String, String)> {
    std::env::var("WAL_APM3_CONTROLS")
        .unwrap_or_default()
        .split(';')
        .filter_map(|item| {
            let (label, actions) = item.split_once('=')?;
            let label = label.trim();
            let (keyboard, gamepad) = actions.split_once('|').unwrap_or((actions, ""));
            let (keyboard, gamepad) = (keyboard.trim(), gamepad.trim());
            (!label.is_empty() && !keyboard.is_empty())
                .then(|| (label.to_uppercase(), keyboard.to_uppercase(), gamepad.to_uppercase()))
        })
        .collect()
}

/// The right black bar of the playfield: its left edge and width.
fn right_bar(width: u32, height: u32) -> (u32, u32) {
    let scale = (width as f32 / 224.0).min(height as f32 / 288.0);
    let playfield = (224.0 * scale) as u32;
    let right = (width - playfield) / 2 + playfield;
    (right, width - right)
}

unsafe fn reset(_device: P) {
    if let Some(res) = RES.lock().unwrap().take() {
        unsafe {
            release(res.texture);
            release(res.states);
        }
    }
}

unsafe fn draw(device: P, _window: P) -> Option<P> {
    if MODE.load(Ordering::Relaxed) != MODE_TEXT {
        return None;
    }
    let controls = CONTROLS.get()?;
    if controls.is_empty() {
        return None;
    }
    let mut guard = RES.lock().unwrap();
    unsafe {
        if lost(device) {
            drop(guard);
            reset(device);
            return None;
        }
        if guard.as_ref().is_some_and(|r| r.device != device as usize) {
            drop(guard);
            reset(device);
            guard = RES.lock().unwrap();
        }
        if guard.is_none() {
            let states = state_block(device);
            if states.is_null() {
                return None;
            }
            *guard = Some(Res {
                device: device as usize,
                states,
                texture: std::ptr::null_mut(),
                width: 0,
                height: 0,
                x: 0,
                bar: 0,
            });
        }
        let res = guard.as_mut().unwrap();
        let Some((width, height)) = back_buffer_size(device) else {
            return None;
        };
        let (right, bar) = right_bar(width, height);
        if bar == 0 {
            return None;
        }
        if res.texture.is_null() || res.width != width || res.height != height {
            if !res.texture.is_null() {
                release(res.texture);
                res.texture = std::ptr::null_mut();
            }
            if let Some(bgra) = legend(bar, height, controls) {
                let tex = texture(device, &Image { w: bar, h: height, bgra });
                if !tex.is_null() {
                    res.texture = tex;
                    res.width = width;
                    res.height = height;
                    res.x = right;
                    res.bar = bar;
                }
            }
        }
        let (x, bar, tex) = (res.x, res.bar, res.texture);
        if !tex.is_null() {
            draw_over(device, res.states, |_, _| {
                quad(device, tex, (x as f32, 0.0, bar as f32, height as f32));
            });
        }
    }
    None
}

/// White antialiased text over transparent black, BGRA with the glyph coverage in
/// the alpha channel (straight alpha, white ink).
fn legend(width: u32, height: u32, controls: &[(String, String, String)]) -> Option<Vec<u8>> {
    if width == 0 || height == 0 {
        return None;
    }
    unsafe {
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        if dc.is_null() {
            return None;
        }
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width as i32;
        info.bmiHeader.biHeight = -(height as i32);
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut::<c_void>() as HANDLE, 0);
        if bitmap.is_null() || bits.is_null() {
            DeleteDC(dc);
            return None;
        }
        let old = SelectObject(dc, bitmap);
        std::ptr::write_bytes(bits as *mut u8, 0, width as usize * height as usize * 4);
        SetBkMode(dc, TRANSPARENT as i32);

        let unit = (height as f32 / 48.0).max(12.0);
        let line = (unit * 1.55) as i32;
        let title_height = (unit * 1.35) as i32;
        let pad = (height as f32 / 45.0).max(12.0) as i32;
        let rows = controls.len() as i32;
        let total = title_height + rows * line + line * 7;
        let mut y = ((height as i32 - total) / 2).max(pad);

        let title_font = CreateFontW(title_height, 0, 0, 0, FW_BOLD as i32, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, ANTIALIASED_QUALITY as u32, 0, wide("ARIAL").as_ptr());
        let body_font = CreateFontW(unit as i32, 0, 0, 0, FW_NORMAL as i32, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, ANTIALIASED_QUALITY as u32, 0, wide("ARIAL").as_ptr());
        let old_font = SelectObject(dc, title_font);
        SetTextColor(dc, white());
        let title = wide("CONTROLS");
        TextOutW(dc, pad, y, title.as_ptr(), title.len() as i32 - 1);
        y += title_height + line;

        SelectObject(dc, body_font);
        let label_x = pad;
        let content = (width as i32 - pad * 2).max(1);
        let keyboard_x = pad + content * 28 / 100;
        let gamepad_x = pad + content * 68 / 100;
        SetTextColor(dc, dim());
        let header = wide("KEYBOARD");
        TextOutW(dc, keyboard_x, y, header.as_ptr(), header.len() as i32 - 1);
        let header = wide("GAMEPAD");
        TextOutW(dc, gamepad_x, y, header.as_ptr(), header.len() as i32 - 1);
        y += line;

        for (label, keyboard, gamepad) in controls {
            SetTextColor(dc, dim());
            let text = wide(label);
            TextOutW(dc, label_x, y, text.as_ptr(), text.len() as i32 - 1);
            SetTextColor(dc, white());
            let text = wide(keyboard);
            TextOutW(dc, keyboard_x, y, text.as_ptr(), text.len() as i32 - 1);
            let text = wide(gamepad);
            TextOutW(dc, gamepad_x, y, text.as_ptr(), text.len() as i32 - 1);
            y += line;
        }

        y += line;
        SetTextColor(dc, dim());
        for hint in ["F7  SHADER", "F8  NEXT VIEW", "F11 WINDOW", "ESC QUIT"] {
            let text = wide(hint);
            TextOutW(dc, label_x, y, text.as_ptr(), text.len() as i32 - 1);
            y += line;
        }

        SelectObject(dc, old_font);
        DeleteObject(title_font);
        DeleteObject(body_font);

        // the DIB is black with the glyphs in grey: white ink, the brightness is
        // the coverage.
        let pixels = width as usize * height as usize;
        let source = std::slice::from_raw_parts(bits as *const u8, pixels * 4);
        let mut out = vec![0u8; pixels * 4];
        for i in 0..pixels {
            let (b, g, r) = (source[i * 4], source[i * 4 + 1], source[i * 4 + 2]);
            let alpha = r.max(g).max(b);
            out[i * 4] = 255;
            out[i * 4 + 1] = 255;
            out[i * 4 + 2] = 255;
            out[i * 4 + 3] = alpha;
        }

        SelectObject(dc, old);
        DeleteObject(bitmap);
        DeleteDC(dc);
        Some(out)
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn white() -> COLORREF {
    0x00FF_FFFF
}

fn dim() -> COLORREF {
    0x00B0_B0B0
}
