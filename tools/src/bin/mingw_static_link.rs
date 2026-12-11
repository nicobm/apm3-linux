//! MinGW linker wrapper: link the C++ runtime statically.

use std::env;
use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let compiler = env::var("WAL_MINGW_CC").unwrap_or_else(|_| String::from("i686-w64-mingw32-gcc"));
    let mut args = Vec::new();
    for arg in env::args().skip(1) {
        if arg == "-lstdc++" || arg == "-lwinpthread" {
            args.push(String::from("-Wl,-Bstatic"));
            args.push(arg);
            args.push(String::from("-Wl,-Bdynamic"));
        } else {
            args.push(arg);
        }
    }
    match Command::new(&compiler).args(&args).status() {
        Ok(s) => ExitCode::from(s.code().unwrap_or(1) as u8),
        Err(e) => {
            eprintln!("error: failed to run {compiler}: {e}");
            ExitCode::from(1)
        }
    }
}
