//! Mute or restore a game's BGM volume (test helper).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use apm3_core::APP_ID;

const TREES: &[&str] = &["sound", "sound_apm3"];

fn data_dir() -> PathBuf {
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    home.join(format!(".var/app/{APP_ID}/data/apm3"))
}

fn volume_files(game: &Path) -> Vec<PathBuf> {
    let resource = game.join("windata/resource");
    TREES
        .iter()
        .map(|tree| resource.join(tree).join("master_volume.txt"))
        .collect()
}

fn backup_path(backup_root: &Path, game: &Path, source: &Path) -> PathBuf {
    let slug = game
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("game");
    let tree = source
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .unwrap_or("sound");
    let name = source
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("master_volume.txt");
    backup_root.join(slug).join(format!("{tree}__{name}"))
}

fn rewrite_bgm_lines(text: &str) -> String {
    text.lines()
        .map(|line| {
            if line.starts_with("BGM=") {
                "BGM=0"
            } else if line.starts_with("BGM_dB=") {
                "BGM_dB=-60"
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    let Some(cmd) = args.next() else {
        eprintln!("Usage: apm3-volume <mute|restore|status> [--game DIR]");
        return ExitCode::from(2);
    };
    let mut game = data_dir().join("library/senxin-aleste");
    while let Some(arg) = args.next() {
        if arg == "--game" {
            if let Some(v) = args.next() {
                game = PathBuf::from(v);
            }
        }
    }
    if !game.is_dir() {
        eprintln!("error: game not found at {}", game.display());
        return ExitCode::from(2);
    }

    let backup_root = data_dir().join("volume-backup");
    match cmd.as_str() {
        "mute" => {
            for source in volume_files(&game) {
                if !source.is_file() {
                    eprintln!("warning: missing {}", source.display());
                    continue;
                }
                let target = backup_path(&backup_root, &game, &source);
                if !target.exists() {
                    if let Some(p) = target.parent() {
                        let _ = fs::create_dir_all(p);
                    }
                    let _ = fs::copy(&source, &target);
                }
                let raw = fs::read_to_string(&source).unwrap_or_default();
                let _ = fs::write(&source, rewrite_bgm_lines(&raw));
                println!("muted BGM in {}", source.display());
            }
        }
        "restore" => {
            for source in volume_files(&game) {
                let target = backup_path(&backup_root, &game, &source);
                if !target.is_file() {
                    eprintln!("warning: no backup for {}", source.display());
                    continue;
                }
                let _ = fs::copy(&target, &source);
                println!("restored {}", source.display());
            }
        }
        "status" => {
            for source in volume_files(&game) {
                println!("{}", source.display());
                if let Ok(text) = fs::read_to_string(&source) {
                    for line in text.lines() {
                        if line.starts_with("BGM")
                            || line.starts_with("SE")
                            || line.starts_with("VOICE")
                        {
                            println!("  {line}");
                        }
                    }
                }
            }
        }
        other => {
            eprintln!("error: unknown command {other}");
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}
