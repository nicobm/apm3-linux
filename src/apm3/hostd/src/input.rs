//! Sources for player 1's virtual APM3 stick.
//!
//! The gamepad is the only source enabled by default. The payload reads the
//! keyboard in-game (logical keys and layout-independent scan codes), so the
//! daemon must not duplicate it: two owners for one set of switches is what
//! made the input path hard to follow. `--evdev-keyboard` re-enables the old
//! /dev/input keyboard as an explicit fallback for a payload whose hook cannot
//! be installed. `--script` drives the stick from a fixed timeline (tests).

use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::time::Instant;

use crate::protocol::{
    B1, B2, B3, B4, B5, B6, COIN, DOWN, LEFT, RIGHT, SERVICE, START, TEST, UP,
};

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

/// Optional evdev keyboard: raw `struct input_event`s, no crates. Kept as a
/// fallback, not as a second default keyboard owner.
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
                            let value = i32::from_le_bytes([
                                chunk[20], chunk[21], chunk[22], chunk[23],
                            ]);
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
    pads: gamepads::Gamepads,
    script: Option<String>,
    no_input: bool,
    started: Instant,
}

impl Input {
    pub fn new(script: Option<String>, no_input: bool, evdev_keyboard: bool) -> Self {
        Self {
            keyboard: evdev_keyboard.then(Keyboard::new),
            pads: gamepads::Gamepads::new(),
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
