//! The wal-protocol wire format: the bridge between the payload and the daemon.
//!
//! A frame is `kind, flags, u16 length, payload`. The input payload is four
//! players of 16 bytes (buttons + axes); only player 1 is driven here. Both
//! sides are in this repository, so the constants live in one place.

use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

const KIND_HELLO: u8 = 1;
const KIND_INPUT: u8 = 2;
const VERSION: u16 = 1;
const PLAYERS: usize = 4;

pub const UP: u32 = 1 << 0;
pub const DOWN: u32 = 1 << 1;
pub const LEFT: u32 = 1 << 2;
pub const RIGHT: u32 = 1 << 3;
pub const B1: u32 = 1 << 4;
pub const B2: u32 = 1 << 5;
pub const B3: u32 = 1 << 6;
pub const B4: u32 = 1 << 7;
pub const B5: u32 = 1 << 8;
pub const B6: u32 = 1 << 9;
pub const START: u32 = 1 << 12;
/// Custom virtual button (upstream protocol's `b7`): the pad's start/menu
/// button, which the payload turns into the game's P/Pause key.
pub const PAUSE: u32 = 1 << 10;
pub const COIN: u32 = 1 << 13;
pub const SERVICE: u32 = 1 << 14;
pub const TEST: u32 = 1 << 15;

pub type Clients = Arc<Mutex<Vec<TcpStream>>>;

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

pub fn accept_clients(listener: TcpListener, clients: Clients, name: String) {
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        let _ = stream.set_nodelay(true);
        let _ = stream.write_all(&hello(&name));
        let _ = stream.write_all(&input_frame(0));
        clients.lock().unwrap().push(stream);
    }
}

pub fn broadcast(clients: &Clients, data: &[u8]) {
    let mut list = clients.lock().unwrap();
    list.retain_mut(|stream| stream.write_all(data).is_ok());
}

/// The frame sent on every tick and to a client that has just connected.
pub fn stick(bits: u32) -> Vec<u8> {
    input_frame(bits)
}
