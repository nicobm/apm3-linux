//! Play-test tool for the APM3 Flatpak: scripted stick, audio capture, hang dumps.

use std::env;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use apm3_core::APP_ID;

const SINK_FALLBACK: &str = "alsa_output.pci-0000_00_1b.0.analog-stereo";

fn app_data_dir() -> PathBuf {
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    home.join(format!(".var/app/{APP_ID}/data/apm3"))
}

fn default_sink() -> String {
    if let Ok(out) = Command::new("pw-metadata").args(["-n", "default"]).output() {
        let text = String::from_utf8_lossy(&out.stdout);
        if let Some(pos) = text.find("default.audio.sink") {
            let slice = &text[pos..];
            if let Some(n_pos) = slice.find("\"name\":\"") {
                let rest = &slice[n_pos + 8..];
                if let Some(end) = rest.find('"') {
                    return rest[..end].to_string();
                }
            }
        }
    }
    SINK_FALLBACK.to_string()
}

fn start_recording(path: &Path) -> Option<Child> {
    let _ = Command::new("pkill")
        .args(["-f", "pw-record --target=0"])
        .status();
    let child = match Command::new("pw-record")
        .arg("--target=0")
        .arg(path)
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            eprintln!("warning: cannot record audio: {e}");
            return None;
        }
    };
    thread::sleep(Duration::from_secs(1));
    let sink = default_sink();
    for ch in ["FL", "FR"] {
        let _ = Command::new("pw-link")
            .args([&format!("{sink}:monitor_{ch}"), &format!("pw-record:input_{ch}")])
            .output();
    }
    println!("audio: recording {sink} monitor -> {}", path.display());
    Some(child)
}

fn log_state(path: &Path) -> (usize, usize) {
    let Ok(text) = fs::read_to_string(path) else {
        return (0, 0);
    };
    let tail_start = text.len().saturating_sub(200_000);
    let tail = &text[tail_start..];
    let hangs = tail.matches("main loop stopped").count() + tail.matches("not answering for").count();
    let answers = tail.matches("window answers again").count();
    (hangs, answers)
}

fn app_running() -> bool {
    Command::new("flatpak")
        .arg("ps")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains(APP_ID))
        .unwrap_or(false)
}

fn main() -> ExitCode {
    let data = app_data_dir();
    let mut mode = String::from("play");
    let mut game = data.join("library/senxin-aleste");
    let mut payload = data.join("wal_apm3_safe.dll");
    let mut out_dir: Option<PathBuf> = None;
    let mut duration: f64 = 0.0;
    let mut port: u16 = 33700;
    let mut audio_log = false;
    let mut pool_off = false;
    let mut threads = String::new();
    let mut no_watch_window = false;
    let mut no_record = false;
    let mut shader = String::new();
    let mut display_start = String::new();
    let mut extra_env: Vec<String> = Vec::new();
    let mut kill_running = false;
    let mut freeze_grace: f64 = 30.0;

    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--mode" => mode = args.next().expect("--mode requires value"),
            "--game" => game = PathBuf::from(args.next().expect("--game requires value")),
            "--payload" => payload = PathBuf::from(args.next().expect("--payload requires value")),
            "--out" => out_dir = Some(PathBuf::from(args.next().expect("--out requires value"))),
            "--duration" => duration = args.next().expect("--duration requires value").parse().unwrap(),
            "--port" => port = args.next().expect("--port requires value").parse().unwrap(),
            "--audio-log" => audio_log = true,
            "--pool-off" => pool_off = true,
            "--threads" => threads = args.next().expect("--threads requires value"),
            "--no-watch-window" => no_watch_window = true,
            "--no-record" => no_record = true,
            "--shader" => shader = args.next().expect("--shader requires value"),
            "--display-start" => display_start = args.next().expect("--display-start requires value"),
            "--env" => extra_env.push(args.next().expect("--env requires KEY=VALUE")),
            "--kill-running" => kill_running = true,
            "--freeze-grace" => freeze_grace = args.next().expect("--freeze-grace requires value").parse().unwrap(),
            "-h" | "--help" => {
                println!("Usage: apm3-playtest [--mode play|coins|coins-fast|manual|idle|shoot] [--game DIR] [--payload DLL] [--out DIR] [--duration SECS] [--no-record] [--kill-running]");
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("error: unknown argument: {other}");
                return ExitCode::from(2);
            }
        }
    }

    if !game.join("senxin_aleste_apm3.exe").is_file() {
        eprintln!("error: game not found at {}", game.display());
        return ExitCode::from(2);
    }
    if !payload.is_file() {
        eprintln!("error: payload not found at {}", payload.display());
        return ExitCode::from(2);
    }
    if app_running() {
        if !kill_running {
            eprintln!("error: {APP_ID} is running; close it or pass --kill-running");
            return ExitCode::from(2);
        }
        let _ = Command::new("flatpak").args(["kill", APP_ID]).status();
        thread::sleep(Duration::from_secs(1));
    }

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let out = out_dir.unwrap_or_else(|| PathBuf::from(format!("/tmp/opencode/playtest-{ts}")));
    fs::create_dir_all(&out).expect("create out dir");

    if duration <= 0.0 {
        duration = match mode.as_str() {
            "coins" => 80.0,
            "coins-fast" => 35.0,
            "manual" => 300.0,
            "shoot" => 60.0,
            _ => 95.0,
        };
    }
    if threads.is_empty() {
        threads = match mode.as_str() {
            "coins" => "28,40,55,70",
            "coins-fast" | "manual" => "",
            _ => "30,45,60,75",
        }
        .to_string();
    }

    let audio = out.join("audio.wav");
    let mut recorder = if no_record {
        None
    } else {
        start_recording(&audio)
    };

    let harness_bin = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("target/release/apm3-harness");
    let log_path = data.join("games/senxin-aleste/wal-apm3.log");

    let mut cmd = Command::new("flatpak");
    cmd.args([
        "run",
        &format!("--command={}", harness_bin.display()),
        &format!("--filesystem={}:ro", harness_bin.display()),
        &format!("--env=APM3_TEST_PAYLOAD={}", payload.display()),
    ]);
    if !payload.starts_with(&data) {
        cmd.arg(format!("--filesystem={}:ro", payload.display()));
    }
    if audio_log {
        cmd.arg("--env=WAL_APM3_AUDIO_LOG=1");
    }
    if pool_off {
        cmd.arg("--env=WAL_APM3_AUDIO_FIX=0");
    }
    if !shader.is_empty() {
        cmd.arg(format!("--env=WAL_APM3_SHADER={shader}"));
    }
    if !display_start.is_empty() {
        cmd.arg(format!("--env=WAL_APM3_DISPLAY_START={display_start}"));
    }
    for entry in &extra_env {
        cmd.arg(format!("--env={entry}"));
    }
    if mode != "manual" {
        cmd.arg(format!("--env=APM3_HOSTD_SCRIPT={mode}"));
    }
    cmd.args([
        APP_ID,
        "--mode",
        &mode,
        "--game",
        &game.display().to_string(),
        "--payload",
        &payload.display().to_string(),
        "--port",
        &port.to_string(),
        "--log",
        &log_path.display().to_string(),
        "--threads",
        &threads,
    ]);
    if !no_watch_window {
        cmd.arg("--watch-window");
    }

    println!(
        "test: mode {mode}, {duration:.0} s, payload {}",
        payload.file_name().unwrap().to_string_lossy()
    );
    println!("test: output {}", out.display());

    let run_log = File::create(out.join("run.log")).expect("create run.log");
    let run_log_err = run_log.try_clone().expect("clone run.log");
    let mut process = cmd
        .stdout(Stdio::from(run_log))
        .stderr(Stdio::from(run_log_err))
        .spawn()
        .expect("spawn flatpak");

    let deadline = Instant::now() + Duration::from_secs_f64(duration);
    let mut freeze = false;
    let mut hang_at: Option<Instant> = None;
    let mut hangs_seen = 0;
    let mut answers_seen = 0;
    let mut exit_code = -1;

    loop {
        if let Some(status) = process.try_wait().expect("try_wait") {
            exit_code = status.code().unwrap_or(-1);
            break;
        }
        thread::sleep(Duration::from_millis(500));
        let (hangs, answers) = log_state(&log_path);
        if hangs > hangs_seen {
            hangs_seen = hangs;
            hang_at = Some(Instant::now());
            println!("test: hang report (waiting up to {freeze_grace:.0} s for recovery)");
        }
        if answers > answers_seen {
            answers_seen = answers;
            if let Some(t) = hang_at.take() {
                println!("test: recovered after {:.1} s", t.elapsed().as_secs_f64());
            }
        }
        if let Some(t) = hang_at {
            if t.elapsed().as_secs_f64() > freeze_grace {
                freeze = true;
                println!("test: no recovery after {freeze_grace:.0} s; stopping the game");
                let _ = Command::new("flatpak").args(["kill", APP_ID]).status();
                hang_at = None;
            }
        }
        if Instant::now() >= deadline {
            println!("test: duration reached, stopping the game");
            let _ = Command::new("flatpak").args(["kill", APP_ID]).status();
            let _ = process.kill();
            let _ = process.wait();
            break;
        }
    }

    if let Some(mut rec) = recorder.take() {
        let _ = rec.kill();
        let _ = rec.wait();
    }
    let _ = fs::copy(&log_path, out.join("payload.log"));
    println!("test: game exit {exit_code}, freeze={freeze}");
    ExitCode::SUCCESS
}
