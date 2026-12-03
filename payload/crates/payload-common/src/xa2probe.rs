//! XAudio2 2.7 probe (`WAL_APM3_AUDIO_LOG=1`): logs the format of every source
//! voice the game creates and the size of the buffers it submits. The game
//! decodes its own audio, so this tells whether the sound effects are silent
//! because the buffers are empty or because of their format (ADPCM/xWMA).

use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::log;

type P = *mut c_void;
type HResult = i32;

/// {5a508685-a254-4fba-9b82-9a24b00306af}
const CLSID_XAUDIO2_7: [u8; 16] = [
    0x85, 0x86, 0x50, 0x5a, 0x54, 0xa2, 0xba, 0x4f, 0x9b, 0x82, 0x9a, 0x24, 0xb0, 0x03, 0x06, 0xaf,
];

const CREATE_SOURCE_VOICE: usize = 8;
/// XAudio2 2.7 source voice vtable, no IUnknown entries: GetVoiceDetails is 0,
/// Start 19, Stop 20, SubmitSourceBuffer 21.
const SUBMIT_SOURCE_BUFFER: usize = 21;

static ORIG_CREATE_INSTANCE: AtomicUsize = AtomicUsize::new(0);
static ORIG_CREATE_SOURCE: AtomicUsize = AtomicUsize::new(0);
static ORIG_SUBMIT: AtomicUsize = AtomicUsize::new(0);
static VOICES: AtomicUsize = AtomicUsize::new(0);
static LOGGED: AtomicUsize = AtomicUsize::new(0);
static DUMPED: AtomicUsize = AtomicUsize::new(0);

pub fn init() {
    if std::env::var("WAL_APM3_AUDIO_LOG").is_err() {
        return;
    }
    crate::late_hooks::hook(
        "ole32.dll",
        "CoCreateInstance",
        create_instance as *const () as usize,
        &ORIG_CREATE_INSTANCE,
    );
    log!("xaudio2: probe installed");
}

unsafe extern "system" fn create_instance(
    clsid: *const u8,
    outer: P,
    context: u32,
    iid: *const u8,
    out: *mut P,
) -> HResult {
    let orig: unsafe extern "system" fn(*const u8, P, u32, *const u8, *mut P) -> HResult =
        unsafe { std::mem::transmute(ORIG_CREATE_INSTANCE.load(Ordering::Relaxed)) };
    let hr = unsafe { orig(clsid, outer, context, iid, out) };
    if hr >= 0 && !clsid.is_null() && !out.is_null() {
        let mut same = true;
        for (i, want) in CLSID_XAUDIO2_7.iter().enumerate() {
            if unsafe { *clsid.add(i) } != *want {
                same = false;
                break;
            }
        }
        if same {
            unsafe { wrap_engine(*out) };
        }
    }
    hr
}

/// Replaces two entries of Wine's IXAudio2 / IXAudio2SourceVoice vtables.
unsafe fn patch_slot(vtable: *mut usize, slot: usize, replacement: usize, orig: &AtomicUsize) -> bool {
    use windows_sys::Win32::System::Memory::{PAGE_READWRITE, VirtualProtect};
    if vtable.is_null() {
        return false;
    }
    let entry = unsafe { vtable.add(slot) };
    let mut old = 0u32;
    unsafe {
        // the vtable is in the read-only .rdata of Wine's xaudio2_7.dll
        if VirtualProtect(entry.cast(), std::mem::size_of::<usize>(), PAGE_READWRITE, &mut old) == 0 {
            log!("xaudio2: cannot unprotect vtable slot {slot}");
            return false;
        }
        orig.store(*entry, Ordering::Relaxed);
        *entry = replacement;
        VirtualProtect(entry.cast(), std::mem::size_of::<usize>(), old, &mut old);
    }
    true
}

unsafe fn wrap_engine(engine: P) {
    if engine.is_null() || ORIG_CREATE_SOURCE.load(Ordering::Relaxed) != 0 {
        return;
    }
    let vtable = unsafe { *(engine as *const *mut usize) };
    if unsafe { patch_slot(vtable, CREATE_SOURCE_VOICE, create_source as *const () as usize, &ORIG_CREATE_SOURCE) } {
        log!("xaudio2: CreateSourceVoice hooked");
    }
}

unsafe extern "system" fn create_source(
    engine: P,
    out: *mut P,
    format: *const u8,
    flags: u32,
    max_ratio: f32,
    callback: P,
    sends: P,
    effects: P,
) -> HResult {
    let orig: unsafe extern "system" fn(P, *mut P, *const u8, u32, f32, P, P, P) -> HResult =
        unsafe { std::mem::transmute(ORIG_CREATE_SOURCE.load(Ordering::Relaxed)) };
    let hr = unsafe { orig(engine, out, format, flags, max_ratio, callback, sends, effects) };
    if hr >= 0 && !out.is_null() && !format.is_null() {
        let mut f = [0u8; 18];
        unsafe { std::ptr::copy_nonoverlapping(format, f.as_mut_ptr(), f.len()) };
        let tag = u16::from_le_bytes([f[0], f[1]]);
        let channels = u16::from_le_bytes([f[2], f[3]]);
        let rate = u32::from_le_bytes([f[4], f[5], f[6], f[7]]);
        let align = u16::from_le_bytes([f[12], f[13]]);
        let bits = u16::from_le_bytes([f[14], f[15]]);
        let n = VOICES.fetch_add(1, Ordering::Relaxed) + 1;
        log!(
            "xaudio2: voice {n} tag {tag} {channels}ch {rate}Hz {bits}bit align {align} flags {flags:#x} ratio {max_ratio}"
        );
        if !out.is_null() && !unsafe { *out }.is_null() {
            let vtable = unsafe { *(*out as *const *mut usize) };
            if ORIG_SUBMIT.load(Ordering::Relaxed) == 0 {
                unsafe { patch_slot(vtable, SUBMIT_SOURCE_BUFFER, submit as *const () as usize, &ORIG_SUBMIT) };
            }
            unsafe { remember_format(*out, format) };
        }
    }
    hr
}

/// The WAVEFORMATEX of the last voice created, for the buffer dump.
static LAST_FORMAT: std::sync::Mutex<Vec<u8>> = std::sync::Mutex::new(Vec::new());

unsafe fn remember_format(_voice: P, format: *const u8) {
    let mut f = [0u8; 64];
    unsafe { std::ptr::copy_nonoverlapping(format, f.as_mut_ptr(), f.len()) };
    let cb = u16::from_le_bytes([f[16], f[17]]) as usize;
    let len = (18 + cb).min(64);
    *LAST_FORMAT.lock().unwrap() = f[..len].to_vec();
}

/// Dumps a real xWMA buffer (format, packets, cumulative decoded sizes) so it can
/// be replayed against XAudio2 outside the game.
unsafe fn dump_xwma(buffer: *const u8, wma: *const u8) {
    let n = DUMPED.fetch_add(1, Ordering::Relaxed);
    if n >= 3 || buffer.is_null() || wma.is_null() {
        return;
    }
    let bytes = unsafe { u32::from_le_bytes([*buffer.add(4), *buffer.add(5), *buffer.add(6), *buffer.add(7)]) } as usize;
    let data = unsafe { std::ptr::read_unaligned(buffer.add(8) as *const usize) } as *const u8;
    let cum = unsafe { std::ptr::read_unaligned(wma as *const usize) } as *const u8;
    let packets = unsafe { u32::from_le_bytes([*wma.add(4), *wma.add(5), *wma.add(6), *wma.add(7)]) } as usize;
    if data.is_null() || cum.is_null() || bytes == 0 || packets == 0 {
        return;
    }
    let fmt = LAST_FORMAT.lock().unwrap().clone();
    let pcm = unsafe { std::slice::from_raw_parts(data, bytes) };
    let sizes = unsafe { std::slice::from_raw_parts(cum, packets * 4) };
    let _ = std::fs::write(format!("xa2wma{n}.fmt"), &fmt);
    let _ = std::fs::write(format!("xa2wma{n}.pcm"), pcm);
    let _ = std::fs::write(format!("xa2wma{n}.cum"), sizes);
    log!("xaudio2: dumped xWMA #{n}: {} bytes, {packets} packets, fmt {} bytes", bytes, fmt.len());
}

unsafe extern "system" fn submit(voice: P, buffer: *const u8, wma: *const u8) -> HResult {
    let orig: unsafe extern "system" fn(P, *const u8, *const u8) -> HResult =
        unsafe { std::mem::transmute(ORIG_SUBMIT.load(Ordering::Relaxed)) };
    let hr = unsafe { orig(voice, buffer, wma) };
    // the -3 in the log is the number of voices still alive; cap the spam
    let n = LOGGED.fetch_add(1, Ordering::Relaxed) + 1;
    if n <= 400 && !buffer.is_null() {
        let flags = unsafe { u32::from_le_bytes([*buffer, *buffer.add(1), *buffer.add(2), *buffer.add(3)]) };
        let bytes = unsafe { u32::from_le_bytes([*buffer.add(4), *buffer.add(5), *buffer.add(6), *buffer.add(7)]) };
        let data = unsafe { std::ptr::read_unaligned(buffer.add(8) as *const usize) };
        log!(
            "xaudio2: submit #{n} flags {flags:#x} bytes {bytes} data {data:#x} wma {} hr {hr:#x}",
            if wma.is_null() { "no" } else { "yes" }
        );
        if !wma.is_null() {
            unsafe { dump_xwma(buffer, wma) };
        }
    }
    hr
}
