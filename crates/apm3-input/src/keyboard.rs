//! Keyboard -> player 1 virtual stick, through evdev.
//!
//! This needs read access to `/dev/input/event*`: the active session usually gets an ACL from
//! systemd-logind; if not, add the user to the `input` group and log in again.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use evdev::{Device, EventType, KeyCode};
use wal_protocol::{button, InputFrame};

pub struct Keyboard {
    device: Device,
    path: PathBuf,
}

impl Keyboard {
    /// Opens `path`, or the first readable keyboard when `None`.
    pub fn open(path: Option<&Path>) -> Result<Self> {
        let path = match path {
            Some(p) => p.to_path_buf(),
            None => find_keyboard()?,
        };
        let device = Device::open(&path).with_context(|| {
            format!(
                "opening {} (add your user to the 'input' group and log in again)",
                path.display()
            )
        })?;
        device.set_nonblocking(true)?;
        Ok(Self { device, path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Applies the pending key events to `frame.players[0]`.
    pub fn poll(&mut self, frame: &mut InputFrame) -> Result<()> {
        let events = self
            .device
            .fetch_events()
            .context("reading keyboard events")?;
        for ev in events {
            if ev.event_type() != EventType::KEY {
                continue;
            }
            let pressed = ev.value() != 0;
            if let Some(bit) = key_bit(KeyCode::new(ev.code())) {
                if pressed {
                    frame.players[0].buttons |= bit;
                } else {
                    frame.players[0].buttons &= !bit;
                }
            }
        }
        Ok(())
    }
}

fn find_keyboard() -> Result<PathBuf> {
    for (path, device) in evdev::enumerate() {
        let Some(keys) = device.supported_keys() else {
            continue;
        };
        if keys.contains(KeyCode::KEY_ENTER)
            && (keys.contains(KeyCode::KEY_Z) || keys.contains(KeyCode::KEY_SPACE))
        {
            return Ok(path);
        }
    }
    bail!(
        "no readable keyboard under /dev/input (add your user to the 'input' group and log in again)"
    )
}

fn key_bit(key: KeyCode) -> Option<u32> {
    let bit = if key == KeyCode::KEY_UP || key == KeyCode::KEY_W {
        button::UP
    } else if key == KeyCode::KEY_DOWN || key == KeyCode::KEY_S {
        button::DOWN
    } else if key == KeyCode::KEY_LEFT || key == KeyCode::KEY_A {
        button::LEFT
    } else if key == KeyCode::KEY_RIGHT || key == KeyCode::KEY_D {
        button::RIGHT
    } else if key == KeyCode::KEY_Z || key == KeyCode::KEY_J {
        button::B1
    } else if key == KeyCode::KEY_X || key == KeyCode::KEY_K {
        button::B2
    } else if key == KeyCode::KEY_C || key == KeyCode::KEY_L {
        button::B3
    } else if key == KeyCode::KEY_V || key == KeyCode::KEY_I {
        button::B4
    } else if key == KeyCode::KEY_ENTER {
        button::START
    } else if key == KeyCode::KEY_5 {
        button::COIN
    } else if key == KeyCode::KEY_6 {
        button::SERVICE
    } else if key == KeyCode::KEY_TAB {
        button::TEST
    } else {
        return None;
    };
    Some(bit)
}
