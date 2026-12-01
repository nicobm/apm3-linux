//! Input capture and the virtual arcade stick server.
//!
//! The payload DLL inside the game (`apm_x86.dll`) does not read Linux devices: it asks the
//! launcher for the state of the virtual arcade stick over TCP. This crate reads the local
//! devices (keyboard for now) and serves that state with the `wal-protocol` wire format.

pub mod gamepads;
pub mod keyboard;
mod server;

pub use gamepads::Gamepads;
pub use keyboard::Keyboard;
pub use server::InputServer;
