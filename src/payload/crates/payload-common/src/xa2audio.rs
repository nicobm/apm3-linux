//! Compressed sound effects (WMAudio2/3): Wine creates a WMA decoder per source
//! voice and its first decode takes ~0.75 s. The game creates a voice per sound
//! effect and stops it ~100 ms later, so no shot is ever heard; worse, the audio
//! thread blocks in that decode loop and the music stalls.
//!
//! With `WAL_APM3_HOST_AUDIO=1` the payload sends each buffer to the launcher,
//! which decodes it to PCM with FFmpeg. The PCM plays on a small pool of warm
//! voices and the game's own voice is created as PCM (a shadow voice), so Wine
//! never builds a WMA decoder. Pools are kept per source format (tag, rate,
//! channels, codec data). Buffers are copied and kept alive while a pool voice
//! may still read them.
//!
//! Without that option the compressed voice is left untouched: Wine decodes it
//! as before. `WAL_APM3_AUDIO_FIX=0` turns the hooks off;
//! `WAL_APM3_AUDIO_LOG=1` logs the formats and buffers.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::log;

type P = *mut c_void;
type HResult = i32;

/// {5a508685-a254-4fba-9b82-9a24b00306af}
const CLSID_XAUDIO2_7: [u8; 16] = [
    0x85, 0x86, 0x50, 0x5a, 0x54, 0xa2, 0xba, 0x4f, 0x9b, 0x82, 0x9a, 0x24, 0xb0, 0x03, 0x06, 0xaf,
];

// XAudio2 2.7: IXAudio2Voice has 18 slots (no IUnknown entries), then the
// source voice's own methods.
const CREATE_SOURCE_VOICE: usize = 8;
/// IXAudio2 2.7 (`IUnknown` 0..2, `GetDeviceCount` 3, `GetDeviceDetails` 4,
/// `Initialize` 5, callbacks 6..7, `CreateSourceVoice` 8, submix 9, mastering
/// 10, `StartEngine` 11, `StopEngine` 12, `CommitChanges` 13).
const COMMIT_CHANGES: usize = 13;
const DESTROY_VOICE: usize = 18;
const START: usize = 19;
const STOP: usize = 20;
const SUBMIT_SOURCE_BUFFER: usize = 21;
const FLUSH_SOURCE_BUFFERS: usize = 22;
const GET_STATE: usize = 25;

const POOL_VOICES: usize = 6;

#[repr(C)]
struct Buffer {
    flags: u32,
    audio_bytes: u32,
    data: *const u8,
    play_begin: u32,
    play_length: u32,
    loop_begin: u32,
    loop_length: u32,
    loop_count: u32,
    context: *mut c_void,
}

#[repr(C)]
struct VoiceState {
    current_buffer_context: *mut c_void,
    buffers_queued: u32,
    samples_played: u64,
}

#[derive(Clone, Copy)]
struct Emulated {
    voice: usize,
    started: Instant,
    duration: Duration,
    samples: u64,
    context: usize,
}

#[repr(C)]
struct BufferWma {
    cumulative: *const u32,
    packets: u32,
}

static ORIG_CREATE_INSTANCE: AtomicUsize = AtomicUsize::new(0);
static ORIG_CREATE_SOURCE: AtomicUsize = AtomicUsize::new(0);
static ORIG_COMMIT: AtomicUsize = AtomicUsize::new(0);
static ORIG_SET_VOLUME: AtomicUsize = AtomicUsize::new(0);
static ORIG_DESTROY: AtomicUsize = AtomicUsize::new(0);
static ORIG_START: AtomicUsize = AtomicUsize::new(0);
static ORIG_STOP: AtomicUsize = AtomicUsize::new(0);
static ORIG_SUBMIT: AtomicUsize = AtomicUsize::new(0);
static ORIG_FLUSH: AtomicUsize = AtomicUsize::new(0);
static ORIG_GET_STATE: AtomicUsize = AtomicUsize::new(0);
static PATCHED: AtomicBool = AtomicBool::new(false);
static ENGINE: AtomicUsize = AtomicUsize::new(0);
static VOICES: AtomicUsize = AtomicUsize::new(0);

struct Slot {
    voice: usize,
    /// The game's buffers, copied: Wine decodes them later. The last few are
    /// kept so a queued buffer is never freed under the decoder.
    keep: Vec<Vec<u8>>,
    /// Estimated end of the sound on this voice (no FAudio calls: asking the
    /// engine for its state from the game thread is what could stall it).
    busy_until: Option<Instant>,
    /// The game callback to forward when this voice ends (per voice: the game
    /// passes pContext = NULL, so a shared context map cannot tell them apart).
    state: usize,
}

struct Pool {
    format: Vec<u8>,
    slots: Vec<Slot>,
    next: usize,
}

struct State {
    pools: Vec<Pool>,
    /// Game voices using a compressed format: voice, format bytes, and the
    /// game's IXAudio2VoiceCallback (forwarded when a pool voice ends).
    voices: Vec<(usize, Vec<u8>, usize)>,
}

/// The callback vtable shared by the per-voice objects.
static CB_VTABLE: AtomicUsize = AtomicUsize::new(0);
/// Sounds we played on a pool voice, emulated on the game's own voice so a game
/// that polls GetState sees them advance and end.
static EMULATED: Mutex<Vec<Emulated>> = Mutex::new(Vec::new());
static GETSTATE_LOGGED: AtomicUsize = AtomicUsize::new(0);
static CALLBACK_LOGGED: AtomicUsize = AtomicUsize::new(0);
static START_LOGGED: AtomicUsize = AtomicUsize::new(0);
static STOP_LOGGED: AtomicUsize = AtomicUsize::new(0);
static FLUSH_LOGGED: AtomicUsize = AtomicUsize::new(0);
static DESTROY_LOGGED: AtomicUsize = AtomicUsize::new(0);

static STATE: Mutex<Option<State>> = Mutex::new(None);
/// Buffers that already played on a pool voice: FAudio keeps the pointer until
/// the voice is done with it and the end estimate can run early, so they are
/// freed after a generous delay instead of when the slot is reused.
static RETIRED: Mutex<Vec<(Instant, Vec<u8>)>> = Mutex::new(Vec::new());
const RETIRED_LIFETIME: Duration = Duration::from_secs(8);
static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

fn enabled() -> bool {
    *ENABLED.get_or_init(|| {
        std::env::var("WAL_APM3_AUDIO_FIX").map(|v| v.trim() != "0").unwrap_or(true)
    })
}

fn logging() -> bool {
    std::env::var("WAL_APM3_AUDIO_LOG").is_ok()
}

/// `WAL_APM3_HOST_AUDIO=1` (profile): decode xWMA on the host and play PCM on
/// a pool, with a PCM shadow voice for the game's voices. Off by default: other
/// games keep Wine's own XAudio2 path.
fn host_audio() -> bool {
    static HOST: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *HOST.get_or_init(|| {
        std::env::var("WAL_APM3_HOST_AUDIO").map(|v| v.trim() == "1").unwrap_or(false)
    })
}

/// `WAL_APM3_COMMIT_NOW=1` (profile): every voice operation is issued with
/// operation set 0 (committed at once) and `CommitChanges` is answered in the
/// payload. Some games spin inside FAudio's commit list otherwise.
fn commit_now() -> bool {
    static NOW: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *NOW.get_or_init(|| {
        std::env::var("WAL_APM3_COMMIT_NOW").map(|v| v.trim() == "1").unwrap_or(false)
    })
}

pub fn init() {
    if !enabled() {
        return;
    }
    install_callback();
    crate::late_hooks::hook(
        "ole32.dll",
        "CoCreateInstance",
        create_instance as *const () as usize,
        &ORIG_CREATE_INSTANCE,
    );
    log!("xaudio2: compressed-voice fix installed (enabled, log {})", logging());
}

/// The format bytes of a `WAVEFORMATEX`: 18 + cbSize, at most 256.
fn format_bytes(format: *const u8) -> Vec<u8> {
    if format.is_null() {
        return Vec::new();
    }
    let cb = unsafe { u16::from_le_bytes([*format.add(16), *format.add(17)]) } as usize;
    let len = (18 + cb).min(256);
    let mut bytes = vec![0u8; len];
    unsafe { std::ptr::copy_nonoverlapping(format, bytes.as_mut_ptr(), len) };
    bytes
}

fn tag_of(format: &[u8]) -> u16 {
    u16::from_le_bytes([format[0], format[1]])
}

fn rate_of(format: &[u8]) -> u32 {
    u32::from_le_bytes([format[4], format[5], format[6], format[7]])
}

/// WMAudio2 (0x161) and WMAudio3 (0x162) carry a `XAUDIO2_BUFFER_WMA`, the only
/// compressed formats this pool can feed.
fn is_pooled(format: &[u8]) -> bool {
    matches!(tag_of(format), 0x161 | 0x162)
}

fn orig_submit() -> unsafe extern "system" fn(P, *const Buffer, *const BufferWma) -> HResult {
    unsafe { std::mem::transmute(ORIG_SUBMIT.load(Ordering::Relaxed)) }
}

fn orig_start() -> unsafe extern "system" fn(P, u32, u32) -> HResult {
    unsafe { std::mem::transmute(ORIG_START.load(Ordering::Relaxed)) }
}

fn orig_stop() -> unsafe extern "system" fn(P, u32, u32) -> HResult {
    unsafe { std::mem::transmute(ORIG_STOP.load(Ordering::Relaxed)) }
}

fn orig_flush() -> unsafe extern "system" fn(P) -> HResult {
    unsafe { std::mem::transmute(ORIG_FLUSH.load(Ordering::Relaxed)) }
}

fn orig_get_state() -> unsafe extern "system" fn(P, *mut VoiceState) {
    unsafe { std::mem::transmute(ORIG_GET_STATE.load(Ordering::Relaxed)) }
}

/// One pool voice's callback state: the game callback of the sound it plays.
struct SlotState {
    callback: AtomicUsize,
    context: AtomicUsize,
    eos: AtomicBool,
}

/// IXAudio2VoiceCallback for the pool voices: each pool voice has its own
/// object (vtable + SlotState) so OnBufferEnd reaches the right game voice.
fn install_callback() {
    let vtable: Box<[usize; 7]> = Box::new([
        on_processing_pass_start as usize,
        on_processing_pass_end as usize,
        on_stream_end as usize,
        on_buffer_start as usize,
        on_buffer_end as usize,
        on_loop_end as usize,
        on_voice_error as usize,
    ]);
    CB_VTABLE.store(Box::into_raw(vtable) as usize, Ordering::Relaxed);
}

fn make_callback(state: usize) -> P {
    let object = Box::new([CB_VTABLE.load(Ordering::Relaxed), state]);
    Box::into_raw(object) as P
}

fn callback_state(this: P) -> usize {
    if this.is_null() {
        return 0;
    }
    unsafe { *((this as *const usize).add(1)) }
}

unsafe fn callback_of(state: usize) -> usize {
    if state == 0 {
        return 0;
    }
    unsafe { (*(state as *const SlotState)).callback.load(Ordering::Relaxed) }
}

unsafe fn forward_two(callback: usize, slot: usize, context: P) {
    if callback == 0 {
        return;
    }
    let vtable = unsafe { *(callback as *const *mut usize) };
    if vtable.is_null() {
        return;
    }
    let entry = unsafe { *vtable.add(slot) };
    if entry == 0 {
        return;
    }
    let function: unsafe extern "system" fn(P, P) = unsafe { std::mem::transmute(entry) };
    unsafe { function(callback as P, context) };
}

unsafe fn forward_one(callback: usize, slot: usize) {
    if callback == 0 {
        return;
    }
    let vtable = unsafe { *(callback as *const *mut usize) };
    if vtable.is_null() {
        return;
    }
    let entry = unsafe { *vtable.add(slot) };
    if entry == 0 {
        return;
    }
    let function: unsafe extern "system" fn(P) = unsafe { std::mem::transmute(entry) };
    unsafe { function(callback as P) };
}

unsafe extern "system" fn on_processing_pass_start(_this: P, _bytes: u32) {}
unsafe extern "system" fn on_processing_pass_end(_this: P) {}

unsafe extern "system" fn on_stream_end(this: P) {
    let callback = unsafe { callback_of(callback_state(this)) };
    unsafe { forward_one(callback, 2) };
}

unsafe extern "system" fn on_buffer_start(this: P, context: P) {
    let callback = unsafe { callback_of(callback_state(this)) };
    unsafe { forward_two(callback, 3, context) };
}

unsafe extern "system" fn on_buffer_end(this: P, context: P) {
    let state = callback_state(this);
    let callback = unsafe { callback_of(state) };
    let end_of_stream = if state == 0 {
        false
    } else {
        unsafe { (*(state as *const SlotState)).eos.load(Ordering::Relaxed) }
    };
    if logging() {
        let n = CALLBACK_LOGGED.fetch_add(1, Ordering::Relaxed);
        if n < 120 {
            log!(
                "xaudio2: OnBufferEnd cb 0x{:x} ctx 0x{:x} eos {}",
                callback,
                context as usize,
                end_of_stream
            );
        }
    }
    unsafe { forward_two(callback, 4, context) };
    if end_of_stream {
        unsafe { forward_one(callback, 2) };
    }
}

unsafe extern "system" fn on_loop_end(this: P, context: P) {
    let callback = unsafe { callback_of(callback_state(this)) };
    unsafe { forward_two(callback, 5, context) };
}

unsafe extern "system" fn on_voice_error(this: P, context: P, error: HResult) {
    let callback = unsafe { callback_of(callback_state(this)) };
    if callback != 0 {
        let vtable = unsafe { *(callback as *const *mut usize) };
        if !vtable.is_null() {
            let entry = unsafe { *vtable.add(6) };
            if entry != 0 {
                let function: unsafe extern "system" fn(P, P, HResult) = unsafe { std::mem::transmute(entry) };
                unsafe { function(callback as P, context, error) };
            }
        }
    }
}

unsafe extern "system" fn commit_changes(_engine: P, _operation_set: u32) -> HResult {
    // Every voice operation is issued with operation set 0 (committed at once),
    // so there is nothing pending: the commit that walks FAudio's list (and
    // spins with this game) is answered here.
    0
}

unsafe extern "system" fn set_volume(voice: P, volume: f32, operation_set: u32) {
    let orig: unsafe extern "system" fn(P, f32, u32) =
        unsafe { std::mem::transmute(ORIG_SET_VOLUME.load(Ordering::Relaxed)) };
    let operation_set = if commit_now() { 0 } else { operation_set };
    unsafe { orig(voice, volume, operation_set) };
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
    if hr >= 0 && !clsid.is_null() && !out.is_null() && unsafe { !(*out).is_null() } {
        let mut same = true;
        for (i, want) in CLSID_XAUDIO2_7.iter().enumerate() {
            if unsafe { *clsid.add(i) } != *want {
                same = false;
                break;
            }
        }
        if same {
            static FIRST: AtomicUsize = AtomicUsize::new(0);
            if FIRST.fetch_add(1, Ordering::Relaxed) == 0 {
                log!("xaudio2: XAudio2 2.7 created, engine hooked");
            }
            unsafe { wrap_engine(*out) };
        }
    }
    hr
}

unsafe fn patch_slot(vtable: *mut usize, slot: usize, replacement: usize, orig: &AtomicUsize) {
    use windows_sys::Win32::System::Memory::{PAGE_READWRITE, VirtualProtect};
    if vtable.is_null() {
        return;
    }
    let entry = unsafe { vtable.add(slot) };
    let mut old = 0u32;
    unsafe {
        if VirtualProtect(entry.cast(), std::mem::size_of::<usize>(), PAGE_READWRITE, &mut old) == 0 {
            return;
        }
        orig.store(*entry, Ordering::Relaxed);
        *entry = replacement;
        VirtualProtect(entry.cast(), std::mem::size_of::<usize>(), old, &mut old);
    }
}

unsafe fn wrap_engine(engine: P) {
    if PATCHED.swap(true, Ordering::Relaxed) {
        return;
    }
    let vtable = unsafe { *(engine as *const *mut usize) };
    unsafe {
        patch_slot(vtable, CREATE_SOURCE_VOICE, create_source as *const () as usize, &ORIG_CREATE_SOURCE);
        if commit_now() {
            // Every operation uses set 0, so there is nothing pending: answer
            // the commit here instead of letting the game walk an empty list.
            patch_slot(vtable, COMMIT_CHANGES, commit_changes as *const () as usize, &ORIG_COMMIT);
            log!("xaudio2: CommitChanges answered in the payload (operation set 0)");
        }
    };
}

/// Replaces the methods of a source voice vtable (shared by every source voice
/// of the engine, so once is enough).
unsafe fn patch_source_vtable(voice: P) {
    static DONE: AtomicBool = AtomicBool::new(false);
    if DONE.swap(true, Ordering::Relaxed) {
        return;
    }
    let vtable = unsafe { *(voice as *const *mut usize) };
    unsafe {
        patch_slot(vtable, DESTROY_VOICE, destroy_voice as *const () as usize, &ORIG_DESTROY);
        patch_slot(vtable, START, start as *const () as usize, &ORIG_START);
        patch_slot(vtable, STOP, stop as *const () as usize, &ORIG_STOP);
        patch_slot(vtable, SUBMIT_SOURCE_BUFFER, submit as *const () as usize, &ORIG_SUBMIT);
        patch_slot(vtable, FLUSH_SOURCE_BUFFERS, flush as *const () as usize, &ORIG_FLUSH);
        patch_slot(vtable, GET_STATE, get_state as *const () as usize, &ORIG_GET_STATE);
        patch_slot(vtable, 12, set_volume as *const () as usize, &ORIG_SET_VOLUME);
    }
}

unsafe extern "system" fn create_source(
    engine: P,
    out: *mut P,
    format: *const u8,
    flags: u32,
    ratio: f32,
    callback: P,
    sends: P,
    effects: P,
) -> HResult {
    let orig: unsafe extern "system" fn(P, *mut P, *const u8, u32, f32, P, P, P) -> HResult =
        unsafe { std::mem::transmute(ORIG_CREATE_SOURCE.load(Ordering::Relaxed)) };
    ENGINE.store(engine as usize, Ordering::Relaxed);
    let fmt = if format.is_null() { Vec::new() } else { format_bytes(format) };
    let pooled = host_audio() && !fmt.is_empty() && is_pooled(&fmt);
    // A WMA voice makes FAudio build a WMA decoder (a GStreamer pipeline)
    // inside CreateSourceVoice. The game creates a voice per sound, so give it
    // a PCM voice instead: the sound itself is decoded on the host and played
    // on our PCM pool, and Wine never decodes WMA.
    let shadow = if pooled { pcm_format(&fmt) } else { Vec::new() };
    let actual_format = if pooled { shadow.as_ptr() } else { format };
    let hr = unsafe { orig(engine, out, actual_format, flags, ratio, callback, sends, effects) };
    if hr >= 0 && !out.is_null() && !actual_format.is_null() && unsafe { !(*out).is_null() } {
        let voice = unsafe { *out };
        unsafe { patch_source_vtable(voice) };
        let n = VOICES.fetch_add(1, Ordering::Relaxed) + 1;
        if is_pooled(&fmt) && n <= 128 {
            log!(
                "xaudio2: voice {n} format 0x{:x} {} Hz cb {} flags 0x{:x} callback {}",
                tag_of(&fmt),
                rate_of(&fmt),
                fmt.len().saturating_sub(18),
                flags,
                if callback.is_null() { "no" } else { "yes" }
            );
        }
        // Only the host-audio path intercepts the buffers. With the option off
        // the voice keeps the compressed format and Wine decodes it as before.
        if pooled {
            unsafe { register(voice, fmt, callback as usize) };
        }
    }
    hr
}

/// Records a compressed game voice: its format and the game's callback. The
/// sound is decoded on the host and played on a PCM pool, so no WMA voice is
/// created and Wine's WMA decoder is never used.
unsafe fn register(voice: P, format: Vec<u8>, callback: usize) {
    {
        let mut state = STATE.lock().unwrap();
        let s = state.get_or_insert_with(|| State { pools: Vec::new(), voices: Vec::new() });
        s.voices.push((voice as usize, format, callback));
    }
    if callback != 0 && logging() {
        let vtable = unsafe { *(callback as *const *mut usize) };
        if !vtable.is_null() {
            let mut parts = Vec::new();
            for slot in 0..7 {
                let entry = unsafe { *vtable.add(slot) };
                let sym = if entry == 0 {
                    "0".to_string()
                } else {
                    crate::crash::symbolize(entry).unwrap_or_else(|| format!("0x{entry:x}"))
                };
                parts.push(format!("{slot}:{sym}"));
            }
            log!("xaudio2: game callback 0x{:x} vtable {}", callback, parts.join(" "));
        }
    }
}

unsafe fn voice_info(voice: P) -> Option<(Vec<u8>, usize)> {
    let state = STATE.lock().unwrap();
    state
        .as_ref()
        .and_then(|s| s.voices.iter().find(|(v, _, _)| *v == voice as usize).map(|(_, f, c)| (f.clone(), *c)))
}


unsafe extern "system" fn submit(voice: P, buffer: *const u8, wma: *const u8) -> HResult {
    if let Some((format, callback)) = unsafe { voice_info(voice) } {
        if !buffer.is_null() && !wma.is_null() && unsafe { play(voice, buffer, wma, &format, callback) } {
            return 0;
        }
        // The game's voice is a PCM shadow (it was created as PCM), so its
        // compressed buffer can never go to Wine: the decoder would read xWMA
        // bytes as samples. Drop the sound and report its end, so the game
        // recycles the voice instead of waiting for a buffer that never ends.
        if !buffer.is_null() {
            let game = unsafe { std::ptr::read_unaligned(buffer as *const Buffer) };
            unsafe { complete_silent(callback, game.context, game.flags & 0x40 != 0) };
        }
        if logging() {
            log!("xaudio2: pool could not play the sound, dropped");
        }
        return 0;
    }
    unsafe { orig_submit()(voice, buffer.cast(), wma.cast()) }
}

fn pcm_format(source: &[u8]) -> Vec<u8> {
    let channels = u16::from_le_bytes([source[2], source[3]]).max(1);
    let rate = u32::from_le_bytes([source[4], source[5], source[6], source[7]]).max(8000);
    let block = channels.saturating_mul(2);
    let average = rate.saturating_mul(u32::from(block));
    let mut format = vec![0u8; 18];
    format[0..2].copy_from_slice(&1u16.to_le_bytes());
    format[2..4].copy_from_slice(&channels.to_le_bytes());
    format[4..8].copy_from_slice(&rate.to_le_bytes());
    format[8..12].copy_from_slice(&average.to_le_bytes());
    format[12..14].copy_from_slice(&block.to_le_bytes());
    format[14..16].copy_from_slice(&16u16.to_le_bytes());
    format
}

/// Keeps a buffer alive for a while after its pool voice was reused, because
/// FAudio still points at it until the voice is really done.
fn retire(buffer: Vec<u8>) {
    let now = Instant::now();
    let mut retired = RETIRED.lock().unwrap();
    retired.retain(|(at, _)| now.duration_since(*at) < RETIRED_LIFETIME);
    retired.push((now, buffer));
}

/// An idle PCM pool voice for `format`, creating the pool (six PCM voices) the
/// first time. `None` when every voice is still playing.
unsafe fn choose_pcm_voice(format: &[u8], duration: Duration) -> Option<usize> {
    {
        let mut state = STATE.lock().unwrap();
        let s = state.as_mut()?;
        if let Some(pool) = s.pools.iter_mut().find(|p| p.format == format) {
            let now = Instant::now();
            let chosen = pool.slots.iter().position(|slot| match slot.busy_until {
                Some(until) => until <= now,
                None => true,
            });
            let Some(index) = chosen else { return None };
            pool.slots[index].busy_until = Some(now + duration);
            return Some(pool.slots[index].voice);
        }
    }

    let engine = ENGINE.load(Ordering::Relaxed) as P;
    if engine.is_null() {
        return None;
    }
    let create: unsafe extern "system" fn(P, *mut P, *const u8, u32, f32, P, P, P) -> HResult =
        unsafe { std::mem::transmute(ORIG_CREATE_SOURCE.load(Ordering::Relaxed)) };
    let mut slots = Vec::new();
    for _ in 0..POOL_VOICES {
        let state = Box::into_raw(Box::new(SlotState {
            callback: AtomicUsize::new(0),
            context: AtomicUsize::new(0),
            eos: AtomicBool::new(false),
        })) as usize;
        let callback = make_callback(state);
        let mut voice: P = std::ptr::null_mut();
        let hr = unsafe {
            create(
                engine,
                &mut voice,
                format.as_ptr(),
                0,
                1.0,
                callback,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if hr >= 0 && !voice.is_null() {
            slots.push(Slot {
                voice: voice as usize,
                keep: Vec::new(),
                busy_until: None,
                state,
            });
        }
    }
    if slots.is_empty() {
        return None;
    }
    log!("xaudio2: PCM pool of {} voices ({} Hz)", slots.len(), rate_of(format));
    let mut state = STATE.lock().unwrap();
    let s = state.as_mut()?;
    if !s.pools.iter().any(|p| p.format == format) {
        s.pools.push(Pool { format: format.to_vec(), slots, next: 0 });
    }
    let pool = s.pools.iter_mut().find(|p| p.format == format)?;
    let index = pool.slots.iter().position(|slot| slot.busy_until.is_none()).unwrap_or(0);
    pool.slots[index].busy_until = Some(Instant::now() + duration);
    Some(pool.slots[index].voice)
}

/// Tells the game a sound finished when it could not be played: its `OnBufferEnd`
/// clears the slot's flag, so a skipped sound never leaves the game waiting.
unsafe fn complete_silent(callback: usize, context: P, end_of_stream: bool) {
    if callback != 0 {
        unsafe { forward_two(callback, 4, context) };
        if end_of_stream {
            unsafe { forward_one(callback, 2) };
        }
    }
}

unsafe fn play(voice: P, buffer: *const u8, wma: *const u8, format: &[u8], callback: usize) -> bool {
    let started = Instant::now();
    let game = unsafe { std::ptr::read_unaligned(buffer as *const Buffer) };
    let wma_buf = unsafe { std::ptr::read_unaligned(wma as *const BufferWma) };
    let bytes = game.audio_bytes as usize;
    let packets = wma_buf.packets as usize;
    if game.data.is_null() || wma_buf.cumulative.is_null() || bytes == 0 || packets == 0 {
        return false;
    }
    let compressed = unsafe { std::slice::from_raw_parts(game.data, bytes) }.to_vec();
    let cumulative =
        unsafe { std::slice::from_raw_parts(wma_buf.cumulative as *const u8, packets * 4) }.to_vec();

    let channels = u16::from_le_bytes([format[2], format[3]]).max(1) as usize;
    let rate = u32::from_le_bytes([format[4], format[5], format[6], format[7]]).max(8000) as usize;
    let pcm = match crate::wmadecode::decode(format, &cumulative, &compressed) {
        Some(pcm) => pcm,
        None => {
            if logging() {
                log!("xaudio2: host decoder failed, skipping the sound");
            }
            unsafe { complete_silent(callback, game.context, game.flags & 0x40 != 0) };
            return true;
        }
    };
    let pcm_bytes = pcm.len();
    let seconds = pcm_bytes as f32 / (rate * channels * 2).max(1) as f32;
    let duration = Duration::from_secs_f32(seconds.clamp(0.02, 5.0)) + Duration::from_millis(60);

    {
        let mut emulated = EMULATED.lock().unwrap();
        emulated.retain(|e| e.voice != voice as usize);
        emulated.push(Emulated {
            voice: voice as usize,
            started: Instant::now(),
            duration,
            samples: (pcm_bytes / (channels * 2)) as u64,
            context: game.context as usize,
        });
        if emulated.len() > 64 {
            emulated.remove(0);
        }
    }

    let pcm_fmt = pcm_format(format);
    let Some(pool_voice) = (unsafe { choose_pcm_voice(&pcm_fmt, duration) }) else {
        if logging() {
            log!("xaudio2: all PCM pool voices busy, dropped {seconds:.3} s");
        }
        unsafe { complete_silent(callback, game.context, game.flags & 0x40 != 0) };
        return true;
    };

    let pcm_ptr = {
        let mut state = STATE.lock().unwrap();
        let mut pointer = std::ptr::null();
        if let Some(s) = state.as_mut() {
            if let Some(pool) = s.pools.iter_mut().find(|p| p.format == pcm_fmt) {
                if let Some(slot) = pool.slots.iter_mut().find(|slot| slot.voice == pool_voice) {
                    for old in slot.keep.drain(..) {
                        retire(old);
                    }
                    slot.keep.push(pcm);
                    if slot.state != 0 {
                        let slot_state = unsafe { &*(slot.state as *const SlotState) };
                        slot_state.callback.store(callback, Ordering::Relaxed);
                        slot_state.context.store(game.context as usize, Ordering::Relaxed);
                        slot_state.eos.store(game.flags & 0x40 != 0, Ordering::Relaxed);
                    }
                    if let Some(data) = slot.keep.first() {
                        pointer = data.as_ptr();
                    }
                }
            }
        }
        pointer
    };
    if pcm_ptr.is_null() {
        return false;
    }

    let b = Buffer {
        flags: game.flags & !0x40,
        audio_bytes: pcm_bytes as u32,
        data: pcm_ptr,
        play_begin: 0,
        play_length: 0,
        loop_begin: 0,
        loop_length: 0,
        loop_count: 0,
        context: game.context,
    };

    if unsafe { orig_submit()(pool_voice as P, &b, std::ptr::null()) } < 0 {
        return false;
    }
    unsafe { orig_start()(pool_voice as P, 0, 0) };
    if logging() {
        log!(
            "xaudio2: PCM {} bytes ({seconds:.3} s) on voice 0x{:x} in {:.2} ms",
            pcm_bytes,
            pool_voice,
            started.elapsed().as_secs_f64() * 1000.0
        );
    }
    true
}

unsafe extern "system" fn get_state(voice: P, state: *mut VoiceState) {
    if !state.is_null() && is_compressed_voice(voice) {
        let now = Instant::now();
        let found = {
            let mut emulated = EMULATED.lock().unwrap();
            emulated.iter().position(|e| e.voice == voice as usize).map(|index| {
                let entry = emulated[index];
                let finished = now.duration_since(entry.started) >= entry.duration;
                if finished {
                    emulated.remove(index);
                }
                (entry, finished)
            })
        };
        if let Some((entry, finished)) = found {
            let elapsed = now.duration_since(entry.started).as_secs_f64();
            let fraction = (elapsed / entry.duration.as_secs_f64().max(0.001)).min(1.0);
            unsafe {
                (*state).current_buffer_context =
                    if finished { std::ptr::null_mut() } else { entry.context as P };
                (*state).buffers_queued = u32::from(!finished);
                (*state).samples_played = (entry.samples as f64 * fraction) as u64;
            }
            if logging() {
                let n = GETSTATE_LOGGED.fetch_add(1, Ordering::Relaxed);
                if n < 120 {
                    log!(
                        "xaudio2: GetState 0x{:x} queued {} samples {}/{} ({:.0}%)",
                        voice as usize,
                        u32::from(!finished),
                        (entry.samples as f64 * fraction) as u64,
                        entry.samples,
                        fraction * 100.0
                    );
                }
            }
            return;
        }
        unsafe {
            (*state).current_buffer_context = std::ptr::null_mut();
            (*state).buffers_queued = 0;
            (*state).samples_played = 0;
        }
        return;
    }
    unsafe { orig_get_state()(voice, state) };
}

fn is_pool_voice(voice: P) -> bool {
    let state = STATE.lock().unwrap();
    state
        .as_ref()
        .is_some_and(|s| s.pools.iter().any(|p| p.slots.iter().any(|slot| slot.voice == voice as usize)))
}

fn is_compressed_voice(voice: P) -> bool {
    let state = STATE.lock().unwrap();
    state.as_ref().is_some_and(|s| s.voices.iter().any(|(v, _, _)| *v == voice as usize))
}

unsafe extern "system" fn start(voice: P, flags: u32, opset: u32) -> HResult {
    if is_compressed_voice(voice) {
        if logging() {
            let n = START_LOGGED.fetch_add(1, Ordering::Relaxed);
            if n < 120 {
                log!("xaudio2: game Start compressed voice 0x{:x}", voice as usize);
            }
        }
        // The sound already plays on a pool voice.
        return 0;
    }
    let operation_set = if commit_now() { 0 } else { opset };
    unsafe { orig_start()(voice, flags, operation_set) }
}

unsafe extern "system" fn stop(voice: P, flags: u32, opset: u32) -> HResult {
    if is_compressed_voice(voice) {
        if logging() {
            let n = STOP_LOGGED.fetch_add(1, Ordering::Relaxed);
            if n < 120 {
                log!("xaudio2: game Stop compressed voice 0x{:x}", voice as usize);
            }
        }
        return 0;
    }
    let operation_set = if commit_now() { 0 } else { opset };
    unsafe { orig_stop()(voice, flags, operation_set) }
}

unsafe extern "system" fn flush(voice: P) -> HResult {
    if is_compressed_voice(voice) || is_pool_voice(voice) {
        if logging() && is_compressed_voice(voice) {
            let n = FLUSH_LOGGED.fetch_add(1, Ordering::Relaxed);
            if n < 120 {
                log!("xaudio2: game Flush compressed voice 0x{:x}", voice as usize);
            }
        }
        return 0;
    }
    unsafe { orig_flush()(voice) }
}

unsafe extern "system" fn destroy_voice(voice: P) {
    let orig: unsafe extern "system" fn(P) = unsafe { std::mem::transmute(ORIG_DESTROY.load(Ordering::Relaxed)) };
    if logging() && is_compressed_voice(voice) {
        let n = DESTROY_LOGGED.fetch_add(1, Ordering::Relaxed);
        if n < 120 {
            log!("xaudio2: game destroyed compressed voice 0x{:x}", voice as usize);
        }
    }
    if !is_pool_voice(voice) {
        unsafe { orig(voice) };
    }
    let mut state = STATE.lock().unwrap();
    if let Some(s) = state.as_mut() {
        let callback = s
            .voices
            .iter()
            .find(|(v, _, _)| *v == voice as usize)
            .map(|(_, _, callback)| *callback);
        s.voices.retain(|(v, _, _)| *v != voice as usize);
        // A pool voice can outlive the game voice that started the sound: once
        // the game destroyed it, its callback object may be gone, so the pool
        // voice must not call it when the sound ends.
        if let Some(callback) = callback.filter(|callback| *callback != 0) {
            if !s.voices.iter().any(|(_, _, other)| *other == callback) {
                for pool in &mut s.pools {
                    for slot in &mut pool.slots {
                        if slot.state != 0 {
                            let slot_state = unsafe { &*(slot.state as *const SlotState) };
                            if slot_state.callback.load(Ordering::Relaxed) == callback {
                                slot_state.callback.store(0, Ordering::Relaxed);
                            }
                        }
                    }
                }
            }
        }
    }
    drop(state);
    EMULATED.lock().unwrap().retain(|e| e.voice != voice as usize);
}
