//! Display carousel (F8 only): the three views of the game, in order.
//!
//! 1. `bezel`: the game as it came out, with its original bezel and no shader.
//! 2. `playfield`: the 224x288 playfield stretched over the back buffer, keeping
//!    its aspect ratio (black bars on the sides), no shader.
//! 3. `shader`: the same scaled playfield with the CRT Slang preset.
//!
//! F8 always moves to the next mode and wraps from 3 back to 1. F7 does
//! nothing: the shader is owned entirely by mode 3.

use std::sync::atomic::{AtomicU8, Ordering};

use wal_payload_common::{log, nobezel};

use crate::shader;

const MODE_BEZEL: u8 = 0;
const MODE_PLAYFIELD: u8 = 1;
const MODE_SHADER: u8 = 2;

static MODE: AtomicU8 = AtomicU8::new(MODE_BEZEL);
static MODES: [u8; 3] = [MODE_BEZEL, MODE_PLAYFIELD, MODE_SHADER];

pub fn init() {
    if !nobezel::feature() {
        return;
    }
    let start = std::env::var("WAL_APM3_DISPLAY_START")
        .ok()
        .and_then(|value| mode_from_name(value.trim()))
        .unwrap_or(MODE_BEZEL);
    apply(start);
    log!("apm3: display carousel bezel -> playfield -> shader (start {})", name(start));
}

/// F8: next mode, wrapping around.
pub fn next() {
    let current = MODE.load(Ordering::Relaxed);
    let index = MODES.iter().position(|&mode| mode == current).unwrap_or(0);
    apply(MODES[(index + 1) % MODES.len()]);
}

fn apply(mode: u8) {
    MODE.store(mode, Ordering::Relaxed);
    nobezel::set_enabled(mode != MODE_BEZEL);
    shader::set(mode == MODE_SHADER);
    log!("apm3: display {}", name(mode));
}

fn name(mode: u8) -> &'static str {
    match mode {
        MODE_PLAYFIELD => "playfield",
        MODE_SHADER => "playfield + shader",
        _ => "game bezel",
    }
}

fn mode_from_name(name: &str) -> Option<u8> {
    match name.to_ascii_lowercase().as_str() {
        "bezel" | "game" => Some(MODE_BEZEL),
        "playfield" | "nobezel" => Some(MODE_PLAYFIELD),
        "shader" | "crt" => Some(MODE_SHADER),
        _ => None,
    }
}
