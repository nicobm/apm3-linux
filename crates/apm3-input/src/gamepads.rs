//! SDL3 gamepads -> player 1 virtual stick.
//!
//! SDL3 must be initialized on the main thread; `Gamepads` owns the context and must stay
//! on the thread that created it.

use anyhow::{Context, Result};
use sdl3::event::Event;
use sdl3::gamepad::{Axis as PadAxis, Button};
use wal_protocol::{button, InputFrame};

pub struct Gamepads {
    _sdl: sdl3::Sdl,
    _gamepads: sdl3::GamepadSubsystem,
    pump: sdl3::EventPump,
}

impl Gamepads {
    /// Initializes SDL3 and the gamepad subsystem. Call it on the main thread.
    pub fn open() -> Result<Self> {
        let sdl = sdl3::init().context("SDL3 init")?;
        let gamepads = sdl.gamepad().context("SDL3 gamepad subsystem")?;
        let pump = sdl.event_pump().context("SDL3 event pump")?;
        Ok(Self {
            _sdl: sdl,
            _gamepads: gamepads,
            pump,
        })
    }

    /// Applies the pending gamepad events to player 1.
    pub fn poll(&mut self, frame: &mut InputFrame) -> Result<()> {
        for event in self.pump.poll_iter() {
            match event {
                Event::GamepadButtonDown { button, .. } => set_button(frame, button, true),
                Event::GamepadButtonUp { button, .. } => set_button(frame, button, false),
                Event::GamepadAxisMotion { axis, value, .. } => set_axis(frame, axis, value),
                _ => {}
            }
        }
        Ok(())
    }
}

fn set_button(frame: &mut InputFrame, button: Button, pressed: bool) {
    let bit = match button {
        Button::DPadUp => button::UP,
        Button::DPadDown => button::DOWN,
        Button::DPadLeft => button::LEFT,
        Button::DPadRight => button::RIGHT,
        Button::South => button::B1,
        Button::East => button::B2,
        Button::West => button::B3,
        Button::North => button::B4,
        Button::LeftShoulder => button::B5,
        Button::RightShoulder => button::B6,
        Button::Start => button::START,
        Button::Back => button::COIN,
        Button::Guide => button::TEST,
        _ => return,
    };
    let buttons = &mut frame.players[0].buttons;
    if pressed {
        *buttons |= bit;
    } else {
        *buttons &= !bit;
    }
}

fn set_axis(frame: &mut InputFrame, axis: PadAxis, value: i16) {
    const DEADZONE: i16 = 16000;
    let (negative, positive) = match axis {
        PadAxis::LeftX => (button::LEFT, button::RIGHT),
        PadAxis::LeftY => (button::UP, button::DOWN),
        _ => return,
    };
    let buttons = &mut frame.players[0].buttons;
    if value < -DEADZONE {
        *buttons |= negative;
        *buttons &= !positive;
    } else if value > DEADZONE {
        *buttons |= positive;
        *buttons &= !negative;
    } else {
        *buttons &= !negative;
        *buttons &= !positive;
    }
}
