//! Run the game with the Rust `apm3-hostd` scripted stick, inside the Flatpak.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use apm3_core::{run_game, RunOptions, DEFAULT_PORT};

fn main() -> ExitCode {
    let mut mode = String::from("play");
    let mut game: Option<String> = None;
    let mut payload: Option<String> = None;
    let mut port: u16 = DEFAULT_PORT;
    let mut log_path: Option<PathBuf> = None;
    let mut threads = String::from("30,45,60,75");
    let mut watch_window = false;

    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--mode" => mode = args.next().expect("--mode requires value"),
            "--game" => game = Some(args.next().expect("--game requires value")),
            "--payload" => payload = Some(args.next().expect("--payload requires value")),
            "--port" => {
                port = args
                    .next()
                    .expect("--port requires value")
                    .parse()
                    .expect("invalid --port")
            }
            "--log" => log_path = Some(PathBuf::from(args.next().expect("--log requires value"))),
            "--threads" => threads = args.next().expect("--threads requires value"),
            "--watch-window" => watch_window = true,
            "-h" | "--help" => {
                println!(
                    "Usage: apm3-harness --game DIR --payload DLL [--mode play|coins|coins-fast|manual|idle|shoot] [--port PORT] [--log PATH] [--threads SPEC] [--watch-window]"
                );
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("error: unknown argument: {other}");
                return ExitCode::from(2);
            }
        }
    }

    if let Some(ref lp) = log_path {
        let _ = fs::remove_file(lp);
    }
    if !threads.is_empty() {
        env::set_var("WAL_DUMP_THREADS_AT", &threads);
    }
    if watch_window {
        env::set_var("WAL_WATCH_WINDOW", "1");
    }
    if mode == "manual" {
        env::remove_var("APM3_HOSTD_SCRIPT");
    } else {
        env::set_var("APM3_HOSTD_SCRIPT", &mode);
    }

    let opts = RunOptions {
        game,
        payload,
        no_input: false,
        port,
        ..Default::default()
    };
    match run_game(&opts) {
        Ok(code) => ExitCode::from(code as u8),
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(1)
        }
    }
}
