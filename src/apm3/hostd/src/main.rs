//! apm3-hostd: the APM3 host daemon.
//!
//! Serves the virtual stick over TCP (`--input-port`) and decodes the game's
//! xWMA buffers with the runtime's FFmpeg (`--decoder-port`). No external
//! crates: evdev comes straight from the kernel ABI, gamepads from SDL3, and
//! the decoder calls the FFmpeg binary.

use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::OpenOptionsExt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

// --- wire protocol (wal-protocol) ------------------------------------------

const KIND_HELLO: u8 = 1;
const KIND_INPUT: u8 = 2;
const VERSION: u16 = 1;
const PLAYERS: usize = 4;

const UP: u32 = 1 << 0;
const DOWN: u32 = 1 << 1;
const LEFT: u32 = 1 << 2;
const RIGHT: u32 = 1 << 3;
const B1: u32 = 1 << 4;
const B2: u32 = 1 << 5;
const B3: u32 = 1 << 6;
const B4: u32 = 1 << 7;
const B5: u32 = 1 << 8;
const B6: u32 = 1 << 9;
const START: u32 = 1 << 12;
const COIN: u32 = 1 << 13;
const SERVICE: u32 = 1 << 14;
const TEST: u32 = 1 << 15;

fn frame(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + payload.len());
    out.push(kind);
    out.push(0);
    out.extend_from_slice(&(payload.len() as u16).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

fn hello(name: &str) -> Vec<u8> {
    let mut payload = Vec::with_capacity(2 + name.len());
    payload.extend_from_slice(&VERSION.to_le_bytes());
    payload.extend_from_slice(name.as_bytes());
    frame(KIND_HELLO, &payload)
}

fn input_frame(bits: u32) -> Vec<u8> {
    let mut payload = Vec::with_capacity(PLAYERS * 16);
    for player in 0..PLAYERS {
        let buttons = if player == 0 { bits } else { 0 };
        payload.extend_from_slice(&buttons.to_le_bytes());
        for _ in 0..6 {
            payload.extend_from_slice(&0i16.to_le_bytes());
        }
    }
    frame(KIND_INPUT, &payload)
}

type Clients = Arc<Mutex<Vec<TcpStream>>>;

fn accept_clients(listener: TcpListener, clients: Clients, name: String) {
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        let _ = stream.set_nodelay(true);
        let _ = stream.write_all(&hello(&name));
        let _ = stream.write_all(&input_frame(0));
        clients.lock().unwrap().push(stream);
    }
}

fn broadcast(clients: &Clients, data: &[u8]) {
    let mut list = clients.lock().unwrap();
    list.retain_mut(|stream| stream.write_all(data).is_ok());
}

// --- keyboard (evdev, no crates) -------------------------------------------

/// `struct input_event` on Linux: timeval (16 bytes), type, code, value.
const EVENT_SIZE: usize = 24;
const EV_KEY: u16 = 1;
const O_NONBLOCK: i32 = 0o4000;

fn key_bit(code: u16) -> u32 {
    match code {
        103 | 17 => UP,    // Up, W
        108 | 31 => DOWN,  // Down, S
        105 | 30 => LEFT,  // Left, A
        106 | 32 => RIGHT, // Right, D
        44 | 36 => B1,     // Z, J
        45 | 37 => B2,     // X, K
        46 | 38 => B3,     // C, L
        47 | 23 => B4,     // V, I
        28 => START,       // Enter
        25 | 119 => START, // P, Pause (same as Enter: the game's start/pause)
        6 => COIN,         // 5
        7 => SERVICE,      // 6
        15 => TEST,        // Tab
        _ => 0,
    }
}

struct Keyboard {
    files: Vec<File>,
    pressed: HashSet<u16>,
}

impl Keyboard {
    fn new() -> Self {
        let mut files = Vec::new();
        if let Ok(entries) = std::fs::read_dir("/dev/input") {
            for entry in entries.flatten() {
                let path = entry.path();
                let is_event = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("event"));
                if !is_event {
                    continue;
                }
                if let Ok(file) = OpenOptions::new()
                    .read(true)
                    .custom_flags(O_NONBLOCK)
                    .open(&path)
                {
                    files.push(file);
                }
            }
        }
        Self { files, pressed: HashSet::new() }
    }

    fn poll(&mut self) {
        let mut buffer = [0u8; EVENT_SIZE * 64];
        for file in &mut self.files {
            loop {
                match file.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(count) => {
                        for chunk in buffer[..count].chunks_exact(EVENT_SIZE) {
                            let kind = u16::from_le_bytes([chunk[16], chunk[17]]);
                            if kind != EV_KEY {
                                continue;
                            }
                            let code = u16::from_le_bytes([chunk[18], chunk[19]]);
                            let value = i32::from_le_bytes([chunk[20], chunk[21], chunk[22], chunk[23]]);
                            match value {
                                0 => {
                                    self.pressed.remove(&code);
                                }
                                1 => {
                                    self.pressed.insert(code);
                                }
                                _ => {}
                            }
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(_) => break,
                }
            }
        }
    }

    fn bits(&self) -> u32 {
        self.pressed.iter().fold(0, |bits, code| bits | key_bit(*code))
    }
}

// --- gamepads (SDL3) -------------------------------------------------------

mod gamepads {
    use super::{B1, B2, B3, B4, B5, B6, COIN, DOWN, LEFT, RIGHT, START, UP};
    use std::collections::{HashMap, HashSet};
    use std::ffi::CStr;
    use std::os::raw::{c_char, c_void};
    
    #[link(name = "SDL3")]
    extern "C" {
        fn SDL_Init(flags: u32) -> bool;
        fn SDL_SetHint(name: *const c_char, value: *const c_char) -> bool;
        fn SDL_PumpEvents();
        fn SDL_GetGamepads(count: *mut i32) -> *mut u32;
        fn SDL_OpenGamepad(id: u32) -> *mut c_void;
        fn SDL_CloseGamepad(gamepad: *mut c_void);
        fn SDL_GetGamepadName(gamepad: *mut c_void) -> *const c_char;
        fn SDL_GamepadHasButton(gamepad: *mut c_void, button: i32) -> bool;
        fn SDL_GetGamepadAxis(gamepad: *mut c_void, axis: i32) -> i16;
        fn SDL_free(memory: *mut c_void);
    }

    const SDL_INIT_GAMEPAD: u32 = 0x0000_2000;
    // SDL_GamepadButton
    const SOUTH: i32 = 0;
    const EAST: i32 = 1;
    const WEST: i32 = 2;
    const NORTH: i32 = 3;
    const BACK: i32 = 4;
    const START_BUTTON: i32 = 6;
    const LEFT_SHOULDER: i32 = 9;
    const RIGHT_SHOULDER: i32 = 10;
    const DPAD_UP: i32 = 11;
    const DPAD_DOWN: i32 = 12;
    const DPAD_LEFT: i32 = 13;
    const DPAD_RIGHT: i32 = 14;
    // SDL_GamepadAxis
    const LEFT_X: i32 = 0;
    const LEFT_Y: i32 = 1;

    pub struct Gamepads {
        pads: HashMap<u32, *mut c_void>,
        ignored: HashSet<u32>,
        enabled: bool,
    }

    impl Gamepads {
        pub fn new() -> Self {
            // SDL's HIDAPI backend opens /dev/hidraw and can detach the kernel
            // driver of a composite device (an RGB/LED controller that also
            // exposes a joystick). The keyboard then stops reaching the game.
            // The evdev/joystick backend reads the pad without grabbing it.
            unsafe {
                SDL_SetHint(c"SDL_JOYSTICK_HIDAPI".as_ptr(), c"0".as_ptr());
            }
            let enabled = unsafe { SDL_Init(SDL_INIT_GAMEPAD) };
            eprintln!("gamepads: SDL_Init({enabled})");
            Self { pads: HashMap::new(), ignored: HashSet::new(), enabled }
        }

        fn name(pad: *mut c_void) -> String {
            let name = unsafe { SDL_GetGamepadName(pad) };
            if name.is_null() {
                return String::new();
            }
            unsafe { CStr::from_ptr(name).to_string_lossy().into_owned() }
        }

        pub fn poll(&mut self) {
            if !self.enabled {
                return;
            }
            unsafe {
                SDL_PumpEvents();
                let mut count = 0i32;
                let ids = SDL_GetGamepads(&mut count);
                if ids.is_null() {
                    return;
                }
                let mut present = HashSet::new();
                for index in 0..count.max(0) as usize {
                    let id = *ids.add(index);
                    present.insert(id);
                    if self.ignored.contains(&id) || self.pads.contains_key(&id) {
                        continue;
                    }
                    let pad = SDL_OpenGamepad(id);
                    if pad.is_null() {
                        eprintln!("gamepads: id {id} is not recognized as a gamepad");
                        continue;
                    }
                    let name = Self::name(pad);
                    let lower = name.to_ascii_lowercase();
                    // The motherboard's LED controller exposes a joystick
                    // interface but is not a gamepad; opening it can take the
                    // keyboard away from the game.
                    if lower.contains("asrock") || lower.contains("led controller") {
                        eprintln!("gamepads: ignored id {id} ({name})");
                        SDL_CloseGamepad(pad);
                        self.ignored.insert(id);
                    } else {
                        eprintln!("gamepads: opened id {id} ({name})");
                        self.pads.insert(id, pad);
                    }
                }
                self.ignored.retain(|id| present.contains(id));
                self.pads.retain(|id, pad| {
                    if present.contains(id) {
                        true
                    } else {
                        eprintln!("gamepads: closed id {id}");
                        SDL_CloseGamepad(*pad);
                        false
                    }
                });
                SDL_free(ids as *mut c_void);
            }
        }

        pub fn bits(&self) -> u32 {
            let mut bits = 0;
            for pad in self.pads.values() {
                let button = |code: i32| unsafe { SDL_GamepadHasButton(*pad, code) };
                let axis = |code: i32| unsafe { SDL_GetGamepadAxis(*pad, code) };
                if button(DPAD_UP) || axis(LEFT_Y) < -12000 {
                    bits |= UP;
                }
                if button(DPAD_DOWN) || axis(LEFT_Y) > 12000 {
                    bits |= DOWN;
                }
                if button(DPAD_LEFT) || axis(LEFT_X) < -12000 {
                    bits |= LEFT;
                }
                if button(DPAD_RIGHT) || axis(LEFT_X) > 12000 {
                    bits |= RIGHT;
                }
                if button(SOUTH) {
                    bits |= B1;
                }
                if button(EAST) {
                    bits |= B2;
                }
                if button(WEST) {
                    bits |= B3;
                }
                if button(NORTH) {
                    bits |= B4;
                }
                if button(LEFT_SHOULDER) {
                    bits |= B5;
                }
                if button(RIGHT_SHOULDER) {
                    bits |= B6;
                }
                if button(START_BUTTON) {
                    bits |= START;
                }
                if button(BACK) {
                    bits |= COIN;
                }
            }
            bits
        }
    }
}

// --- scripted stick (tests) ------------------------------------------------

fn script_bits(mode: &str, seconds: f64) -> u32 {
    match mode {
        "coins-fast" => {
            // test-only: 10 coin edges per second after the game has booted
            if seconds >= 15.0 && seconds < 30.0 && ((seconds * 20.0) as u64) % 2 == 0 {
                return COIN;
            }
            0
        }
        "coins" => {
            if seconds >= 20.0 {
                let slot = (seconds - 20.0) / 0.25;
                if slot < 16.0 && (seconds - 20.0) % 0.25 < 0.06 {
                    return COIN;
                }
            }
            0
        }
        "play" | "shoot" | "idle" => {
            if (18.0..18.2).contains(&seconds) {
                return COIN;
            }
            if seconds < 20.0 {
                return 0;
            }
            if seconds < 34.0 {
                let phase = (seconds - 20.0) % 1.2;
                if phase < 0.12 {
                    return START;
                }
                if (0.6..0.72).contains(&phase) {
                    return B1;
                }
                return 0;
            }
            match mode {
                "play" => B1 | if (seconds as u64 / 2) % 2 == 0 { LEFT } else { RIGHT },
                "shoot" => {
                    if ((seconds * 10.0) as u64) % 2 == 0 {
                        B1
                    } else {
                        0
                    }
                }
                _ => 0,
            }
        }
        _ => 0,
    }
}

// --- xWMA decoder (FFmpeg) -------------------------------------------------

const DECODER_MAGIC: u32 = 0x314D5844; // "DXM1"

fn fnv1a(format: &[u8], cumulative: &[u8], data: &[u8]) -> u64 {
    let mut value = 0xcbf2_9ce4_8422_2325u64;
    for byte in format.iter().chain(cumulative).chain(data) {
        value ^= u64::from(*byte);
        value = value.wrapping_mul(0x0000_0100_0000_01b3);
    }
    value
}

fn xwma_container(format: &[u8], cumulative: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    if format.len() < 18 {
        return None;
    }
    let channels = u16::from_le_bytes([format[2], format[3]]).max(1);
    let bits = u16::from_le_bytes([format[14], format[15]]).max(8);
    let mut samples = 0u32;
    if cumulative.len() >= 4 {
        let last = u32::from_le_bytes([
            cumulative[cumulative.len() - 4],
            cumulative[cumulative.len() - 3],
            cumulative[cumulative.len() - 2],
            cumulative[cumulative.len() - 1],
        ]);
        samples = last / u32::from(channels * bits / 8);
    }
    let fact = samples.to_le_bytes();
    let mut chunks = Vec::new();
    let mut push_chunk = |tag: &[u8], body: &[u8]| {
        chunks.extend_from_slice(tag);
        chunks.extend_from_slice(&(body.len() as u32).to_le_bytes());
        chunks.extend_from_slice(body);
        if body.len() % 2 != 0 {
            chunks.push(0);
        }
    };
    push_chunk(b"fmt ", format);
    push_chunk(b"fact", &fact);
    push_chunk(b"dpds", cumulative);
    push_chunk(b"data", data);
    let mut out = Vec::with_capacity(12 + chunks.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(4 + chunks.len() as u32).to_le_bytes());
    out.extend_from_slice(b"XWMA");
    out.extend_from_slice(&chunks);
    Some(out)
}

fn decode(
    format: &[u8],
    cumulative: &[u8],
    data: &[u8],
    cache: &Mutex<HashMap<u64, Vec<u8>>>,
) -> Option<Vec<u8>> {
    if format.is_empty() || cumulative.is_empty() || data.is_empty() {
        return None;
    }
    let key = fnv1a(format, cumulative, data);
    if let Some(pcm) = cache.lock().unwrap().get(&key) {
        return Some(pcm.clone());
    }
    let container = xwma_container(format, cumulative, data)?;
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "apm3-xwma-{}-{}.xwma",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&path, &container).ok()?;
    let output = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "xwma", "-i"])
        .arg(&path)
        .args(["-f", "s16le", "-acodec", "pcm_s16le", "-"])
        .output();
    let _ = std::fs::remove_file(&path);
    let output = output.ok()?;
    if !output.status.success() || output.stdout.is_empty() {
        return None;
    }
    let mut cache = cache.lock().unwrap();
    if cache.len() >= 128 {
        cache.clear();
    }
    cache.insert(key, output.stdout.clone());
    Some(output.stdout)
}

fn handle_decoder(mut stream: TcpStream, cache: Arc<Mutex<HashMap<u64, Vec<u8>>>>) {
    let mut header = [0u8; 16];
    if stream.read_exact(&mut header).is_err() {
        return;
    }
    let magic = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    let format_len = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
    let cumulative_len = u32::from_le_bytes([header[8], header[9], header[10], header[11]]) as usize;
    let data_len = u32::from_le_bytes([header[12], header[13], header[14], header[15]]) as usize;
    if magic != DECODER_MAGIC || format_len > 4096 || data_len > 8 * 1024 * 1024 {
        return;
    }
    let mut format = vec![0u8; format_len];
    let mut cumulative = vec![0u8; cumulative_len];
    let mut data = vec![0u8; data_len];
    if stream.read_exact(&mut format).is_err()
        || stream.read_exact(&mut cumulative).is_err()
        || stream.read_exact(&mut data).is_err()
    {
        return;
    }
    let pcm = decode(&format, &cumulative, &data, &cache);
    let mut answer = Vec::new();
    match pcm {
        Some(pcm) => {
            answer.extend_from_slice(&0u32.to_le_bytes());
            answer.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
            answer.extend_from_slice(&pcm);
        }
        None => {
            answer.extend_from_slice(&1u32.to_le_bytes());
            answer.extend_from_slice(&0u32.to_le_bytes());
        }
    }
    let _ = stream.write_all(&answer);
}

fn run_decoder(port: u16) -> std::io::Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    eprintln!("decoder: 127.0.0.1:{port}");
    let cache = Arc::new(Mutex::new(HashMap::new()));
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let cache = cache.clone();
        thread::spawn(move || handle_decoder(stream, cache));
    }
    Ok(())
}

// --- main ------------------------------------------------------------------

fn run_input(port: u16, name: String, script: Option<String>, no_input: bool) -> std::io::Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    eprintln!("input: 127.0.0.1:{port}");
    let clients: Clients = Arc::new(Mutex::new(Vec::new()));
    {
        let clients = clients.clone();
        thread::spawn(move || accept_clients(listener, clients, name));
    }
    let mut keyboard = Keyboard::new();
    let mut pads = gamepads::Gamepads::new();
    let started = Instant::now();
    loop {
        let bits = if let Some(mode) = &script {
            script_bits(mode, started.elapsed().as_secs_f64())
        } else if no_input {
            0
        } else {
            keyboard.poll();
            pads.poll();
            keyboard.bits() | pads.bits()
        };
        broadcast(&clients, &input_frame(bits));
        // 2 ms: below a 60 fps frame, still a negligible CPU cost (500 wakes/s)
        thread::sleep(Duration::from_millis(2));
    }
}

fn main() {
    let mut input_port = 33700u16;
    let mut decoder_port = 33701u16;
    let mut script: Option<String> = None;
    let mut no_input = false;
    let mut name = String::from("apm3");

    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--input-port" => {
                index += 1;
                input_port = args.get(index).and_then(|value| value.parse().ok()).unwrap_or(input_port);
            }
            "--decoder-port" => {
                index += 1;
                decoder_port = args.get(index).and_then(|value| value.parse().ok()).unwrap_or(decoder_port);
            }
            "--script" => {
                index += 1;
                script = args.get(index).cloned();
            }
            "--no-input" => no_input = true,
            "--name" => {
                index += 1;
                if let Some(value) = args.get(index) {
                    name = value.clone();
                }
            }
            _ => {}
        }
        index += 1;
    }

    thread::spawn(move || {
        if let Err(error) = run_decoder(decoder_port) {
            eprintln!("decoder: {error}");
        }
    });
    if let Err(error) = run_input(input_port, name, script, no_input) {
        eprintln!("input: {error}");
        std::process::exit(1);
    }
}
