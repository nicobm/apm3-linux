//! apm3: run Sega APM3 games on Linux.

use std::env;
use std::process::ExitCode;

use apm3_core::{doctor, launch_gui, print_profiles, run_game, RunOptions, DEFAULT_PORT};

fn print_help() {
    println!(
        "Usage: apm3 [GAME] | apm3 <COMMAND> [OPTIONS]\n\n\
         Commands:\n  \
           run [GAME]   Run an APM3 game folder (none: opens the launcher)\n  \
           doctor       Check Wayland, Vulkan, Wine, the payload, apm3-hostd and input\n  \
           list         List the bundled game profiles\n\n\
         Options for `run`:\n  \
           --exe <EXE>          Executable inside the game folder\n  \
           --payload <DLL>      Payload DLL path\n  \
           --profile <TOML>     Profile TOML path\n  \
           --arg <ARG>          Argument for the game (repeatable; replaces profile's)\n  \
           --port <PORT>        Input server port (default: {DEFAULT_PORT})\n  \
           --no-input           Do not read keyboard/gamepads\n  \
           --dry-run            Print command and environment without running"
    );
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        if let Err(e) = launch_gui(None) {
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
        return ExitCode::SUCCESS;
    }

    match args[0].as_str() {
        "-h" | "--help" => {
            print_help();
            ExitCode::SUCCESS
        }
        "--version" => {
            println!("apm3 0.1.0");
            ExitCode::SUCCESS
        }
        "doctor" => ExitCode::from(doctor() as u8),
        "list" => ExitCode::from(print_profiles() as u8),
        "run" => run_subcommand(&args[1..]),
        other if other.starts_with('-') => {
            eprintln!("error: unknown option: {other}");
            ExitCode::from(2)
        }
        game_path => {
            if let Err(e) = launch_gui(Some(game_path)) {
                eprintln!("error: {e}");
                return ExitCode::from(1);
            }
            ExitCode::SUCCESS
        }
    }
}

fn run_subcommand(args: &[String]) -> ExitCode {
    let mut opts = RunOptions::default();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if let Some(val) = arg.strip_prefix("--arg=") {
            opts.args.push(val.to_string());
            i += 1;
            continue;
        }
        match arg.as_str() {
            "-h" | "--help" => {
                print_help();
                return ExitCode::SUCCESS;
            }
            "--exe" => {
                i += 1;
                opts.exe = args.get(i).cloned();
            }
            "--payload" => {
                i += 1;
                opts.payload = args.get(i).cloned();
            }
            "--profile" => {
                i += 1;
                opts.profile = args.get(i).cloned();
            }
            "--arg" => {
                i += 1;
                if let Some(v) = args.get(i) {
                    opts.args.push(v.clone());
                }
            }
            "--port" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("error: --port requires a value");
                    return ExitCode::from(2);
                };
                match v.parse() {
                    Ok(p) => opts.port = p,
                    Err(_) => {
                        eprintln!("error: invalid --port: {v}");
                        return ExitCode::from(2);
                    }
                }
            }
            "--no-input" => opts.no_input = true,
            "--dry-run" => opts.dry_run = true,
            other if other.starts_with('-') => {
                eprintln!("error: unknown option: {other}");
                return ExitCode::from(2);
            }
            pos => {
                if opts.game.is_none() {
                    opts.game = Some(pos.to_string());
                } else {
                    eprintln!("error: unexpected argument: {pos}");
                    return ExitCode::from(2);
                }
            }
        }
        i += 1;
    }

    if opts.game.is_none() {
        if opts.dry_run {
            eprintln!("Error: run --dry-run needs a game folder (the Flatpak embeds no game)");
            return ExitCode::from(2);
        }
        if let Err(e) = launch_gui(None) {
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
        return ExitCode::SUCCESS;
    }

    match run_game(&opts) {
        Ok(code) => ExitCode::from(code as u8),
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(1)
        }
    }
}
