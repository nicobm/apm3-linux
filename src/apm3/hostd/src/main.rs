//! apm3-hostd: the APM3 host daemon.
//!
//! Two independent jobs, one process:
//!   * the virtual arcade stick over loopback (`protocol.rs` + `input.rs`);
//!   * the game's xWMA buffers decoded with the runtime's FFmpeg (`audio.rs`).
//!
//! No external crates: input comes straight from the kernel ABI (SDL3 is an
//! opt-in comparison backend) and the decoder calls the FFmpeg binary. The
//! keyboard is owned by the payload in-game; evdev is an explicit fallback.

mod audio;
mod input;
mod protocol;

use std::net::TcpListener;
use std::thread;
use std::time::Duration;

use input::Input;
use protocol::Clients;

fn run_input(port: u16, name: String, input: Input) -> std::io::Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    eprintln!("input: 127.0.0.1:{port}");
    let clients: Clients = Clients::default();
    {
        let clients = clients.clone();
        thread::spawn(move || protocol::accept_clients(listener, clients, name));
    }
    let mut input = input;
    loop {
        let bits = input.bits();
        protocol::broadcast(&clients, &protocol::stick(bits));
        // 2 ms: below a 60 fps frame, still a negligible CPU cost (500 wakes/s)
        thread::sleep(Duration::from_millis(2));
    }
}

fn main() {
    let mut input_port = 33700u16;
    let mut decoder_port = 33701u16;
    let mut script: Option<String> = None;
    let mut no_input = false;
    let mut evdev_keyboard = false;
    let mut sdl_gamepad = false;
    let mut pad_trace = false;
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
            "--evdev-keyboard" => evdev_keyboard = true,
            "--sdl-gamepad" => sdl_gamepad = true,
            "--pad-trace" => pad_trace = true,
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
        if let Err(error) = audio::run(decoder_port) {
            eprintln!("decoder: {error}");
        }
    });
    let input = Input::new(script, no_input, evdev_keyboard, sdl_gamepad, pad_trace);
    if let Err(error) = run_input(input_port, name, input) {
        eprintln!("input: {error}");
        std::process::exit(1);
    }
}
