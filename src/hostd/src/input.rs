//! Sources for player 1's virtual APM3 stick.
//!
//! The gamepad is read directly from `/dev/input/event*` (read-only, no grabs,
//! no SDL). SDL opening the pad was what made the game stop answering both the
//! keyboard and the stick, so it is now opt-in via `--sdl-gamepad`.
//! The payload reads the keyboard in-game (logical keys and layout-independent
//! scan codes), so the daemon does not duplicate it: `--evdev-keyboard` is an
//! explicit fallback. `--script` drives the stick from a fixed timeline (tests).
//!
//! Pad layout: D-pad/stick move, South/East/West/North are buttons 1-4, LB/RB
//! are 5/6, **Left Trigger inserts a coin**, **Select/View is Enter** and
//! **Start/Menu is the same APM3 start/pause switch as keyboard P/Pause**.

use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::time::Instant;

use crate::protocol::{
    B1, B2, B3, B4, B5, B6, COIN, DOWN, LEFT, RIGHT, SERVICE, START, TEST, UP,
};

const EVENT_SIZE: usize = 24;
const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
const O_NONBLOCK: i32 = 0o4000;

// Linux input-event-codes.h (BTN_* and ABS_*).
const BTN_SOUTH: u16 = 0x130;
const BTN_EAST: u16 = 0x131;
const BTN_NORTH: u16 = 0x133;
const BTN_WEST: u16 = 0x134;
const BTN_TL: u16 = 0x136;
const BTN_TR: u16 = 0x137;
const BTN_TL2: u16 = 0x138; // left trigger (digital)
const BTN_SELECT: u16 = 0x13a;
const BTN_START: u16 = 0x13b;
const BTN_DPAD_UP: u16 = 0x220;
const BTN_DPAD_DOWN: u16 = 0x221;
const BTN_DPAD_LEFT: u16 = 0x222;
const BTN_DPAD_RIGHT: u16 = 0x223;
const BTN_TOUCH: u16 = 0x14a; // touchpad/touchscreen: not a gamepad
const ABS_X: u16 = 0;
const ABS_Y: u16 = 1;
const ABS_Z: u16 = 2; // left trigger (analog)
const ABS_HAT0X: u16 = 16;
const ABS_HAT0Y: u16 = 17;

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

fn pad_key_bit(code: u16) -> u32 {
    match code {
        BTN_DPAD_UP => UP,
        BTN_DPAD_DOWN => DOWN,
        BTN_DPAD_LEFT => LEFT,
        BTN_DPAD_RIGHT => RIGHT,
        BTN_SOUTH => B1,
        BTN_EAST => B2,
        BTN_NORTH => B3,
        BTN_WEST => B4,
        BTN_TL => B5,
        BTN_TR => B6,
        BTN_TL2 => COIN,   // left trigger: the pad's coin input
        BTN_SELECT => START, // View/select: Enter in the main menus
        BTN_START => START,  // Menu/start: the game's in-game pause switch
        _ => 0,
    }
}

/// Optional evdev keyboard: raw `struct input_event`s, no crates. Kept as a
/// fallback, not as a second default keyboard owner.
struct Keyboard {
    files: Vec<File>,
    pressed: HashSet<u16>,
}

impl Keyboard {
    fn new() -> Self {
        Self { files: input_event_files(), pressed: HashSet::new() }
    }

    fn poll(&mut self) {
        let mut buffer = [0u8; EVENT_SIZE * 64];
        for file in &mut self.files {
            loop {
                match file.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(count) => {
                        for event in events(&buffer[..count]) {
                            if event.kind == EV_KEY {
                                if event.value == 0 {
                                    self.pressed.remove(&event.code);
                                } else if event.value == 1 {
                                    self.pressed.insert(event.code);
                                }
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

/// One decoded `struct input_event` (timeval 16 bytes, type, code, value).
struct Event {
    kind: u16,
    code: u16,
    value: i32,
}

fn events(buffer: &[u8]) -> impl Iterator<Item = Event> + '_ {
    buffer.chunks_exact(EVENT_SIZE).map(|chunk| Event {
        kind: u16::from_le_bytes([chunk[16], chunk[17]]),
        code: u16::from_le_bytes([chunk[18], chunk[19]]),
        value: i32::from_le_bytes([chunk[20], chunk[21], chunk[22], chunk[23]]),
    })
}

fn input_event_files() -> Vec<File> {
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
    files
}

// --- direct gamepad: no SDL, no EVIOCGRAB, no capability ioctl --------------

struct PadFile {
    file: File,
    /// A recognised gamepad button was seen: definitely a pad.
    active: bool,
    /// A keyboard, mouse or touch key was seen: never treat this node as a pad.
    nonpad: bool,
}

struct RawPad {
    files: Vec<PadFile>,
    pressed: HashSet<u16>,
    axes: HashMap<u16, i16>,
    trace: bool,
}

impl RawPad {
    fn new(trace: bool) -> Self {
        let files: Vec<PadFile> = input_event_files()
            .into_iter()
            .map(|file| PadFile { file, active: false, nonpad: false })
            .collect();
        eprintln!("gamepads: reading /dev/input/event* directly ({} device(s))", files.len());
        Self { files, pressed: HashSet::new(), axes: HashMap::new(), trace }
    }

    fn empty() -> Self {
        Self {
            files: Vec::new(),
            pressed: HashSet::new(),
            axes: HashMap::new(),
            trace: false,
        }
    }

    fn poll(&mut self) {
        let mut buffer = [0u8; EVENT_SIZE * 64];
        for pad in &mut self.files {
            loop {
                match pad.file.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(count) => {
                        for event in events(&buffer[..count]) {
                            match event.kind {
                                EV_KEY => {
                                    let bit = pad_key_bit(event.code);
                                    // Key codes below BTN_MISC are the PC
                                    // keyboard/mouse; BTN_TOUCH is a touchpad.
                                    // Neither is a gamepad, even if it has axes.
                                    if event.code < 0x100 || event.code == BTN_TOUCH {
                                        pad.nonpad = true;
                                    }
                                    if bit != 0 {
                                        pad.active = true;
                                        if self.trace {
                                            eprintln!(
                                                "gamepads: key {:#06x} value {} -> {bit:#06x}",
                                                event.code, event.value
                                            );
                                        }
                                        if event.value == 0 {
                                            self.pressed.remove(&event.code);
                                        } else {
                                            self.pressed.insert(event.code);
                                        }
                                    }
                                }
                                EV_ABS if !pad.nonpad => {
                                    self.axes.insert(event.code, event.value as i16);
                                    if self.trace {
                                        eprintln!(
                                            "gamepads: axis {} value {}",
                                            event.code, event.value
                                        );
                                    }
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
        let mut bits = 0u32;
        for code in &self.pressed {
            bits |= pad_key_bit(*code);
        }
        let axis = |code| self.axes.get(&code).copied().unwrap_or(0);
        if axis(ABS_Y) < -12000 || axis(ABS_HAT0Y) < 0 {
            bits |= UP;
        }
        if axis(ABS_Y) > 12000 || axis(ABS_HAT0Y) > 0 {
            bits |= DOWN;
        }
        if axis(ABS_X) < -12000 || axis(ABS_HAT0X) < 0 {
            bits |= LEFT;
        }
        if axis(ABS_X) > 12000 || axis(ABS_HAT0X) > 0 {
            bits |= RIGHT;
        }
        if axis(ABS_Z) > 12000 {
            bits |= COIN;
        }
        bits
    }
}

// --- optional SDL backend (the old path, kept for comparison) --------------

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
    const LEFT_X: i32 = 0;
    const LEFT_Y: i32 = 1;
    const LEFT_TRIGGER: i32 = 4; // SDL_GamepadAxis, not a button

    pub struct Gamepads {
        pads: HashMap<u32, *mut c_void>,
        ignored: HashSet<u32>,
        enabled: bool,
    }

    impl Gamepads {
        pub fn new() -> Self {
            // HIDAPI opens /dev/hidraw and can detach a composite device's
            // kernel driver; evdev reads it without grabbing it. The direct
            // backend above does not use SDL at all.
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
                    // Some boards expose an LED/RGB controller as a joystick.
                    // It is not a gamepad, and opening it can take the keyboard
                    // away from the game, so ignore it by function, not by brand.
                    if lower.contains("led controller") || lower.contains("rgb controller") {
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
                if button(BACK) || button(START_BUTTON) {
                    bits |= START;
                }
                if axis(LEFT_TRIGGER) > 12000 {
                    bits |= COIN;
                }
            }
            bits
        }
    }
}

pub struct Gamepads {
    raw: RawPad,
    sdl: Option<gamepads::Gamepads>,
}

impl Gamepads {
    pub fn new(enabled: bool, sdl_backend: bool, trace: bool) -> Self {
        if !enabled {
            return Self { raw: RawPad::empty(), sdl: None };
        }
        Self {
            raw: RawPad::new(trace),
            sdl: sdl_backend.then(gamepads::Gamepads::new),
        }
    }

    pub fn poll(&mut self) {
        self.raw.poll();
        if let Some(pads) = &mut self.sdl {
            pads.poll();
        }
    }

    pub fn bits(&self) -> u32 {
        let mut bits = self.raw.bits();
        if let Some(pads) = &self.sdl {
            bits |= pads.bits();
        }
        bits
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

pub struct Input {
    keyboard: Option<Keyboard>,
    pads: Gamepads,
    script: Option<String>,
    no_input: bool,
    started: Instant,
}

impl Input {
    pub fn new(
        script: Option<String>,
        no_input: bool,
        evdev_keyboard: bool,
        sdl_gamepad: bool,
        pad_trace: bool,
    ) -> Self {
        let enabled = !no_input && script.is_none();
        Self {
            keyboard: evdev_keyboard.then(Keyboard::new),
            pads: Gamepads::new(enabled, sdl_gamepad, pad_trace),
            script,
            no_input,
            started: Instant::now(),
        }
    }

    pub fn bits(&mut self) -> u32 {
        if let Some(mode) = &self.script {
            return script_bits(mode, self.started.elapsed().as_secs_f64());
        }
        if self.no_input {
            return 0;
        }
        self.pads.poll();
        let mut bits = self.pads.bits();
        if let Some(keyboard) = &mut self.keyboard {
            keyboard.poll();
            bits |= keyboard.bits();
        }
        bits
    }
}
