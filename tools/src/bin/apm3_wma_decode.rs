//! Decode a dumped xWMA buffer with the host's FFmpeg.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, ExitCode};

fn build_wav(fmt: &[u8], data: &[u8], cumulative: &[u8]) -> Vec<u8> {
    let channels = u16::from_le_bytes([fmt[2], fmt[3]]).max(1);
    let bits = u16::from_le_bytes([fmt[14], fmt[15]]).max(16);
    let samples = if cumulative.len() >= 4 {
        let off = cumulative.len() - 4;
        let decoded = u32::from_le_bytes(cumulative[off..off + 4].try_into().unwrap());
        decoded / (channels as u32 * bits as u32 / 8).max(1)
    } else {
        0
    };
    let fact = samples.to_le_bytes();

    let mut chunks = Vec::new();
    let mut push_chunk = |tag: &[u8; 4], payload: &[u8]| {
        chunks.extend_from_slice(tag);
        chunks.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        chunks.extend_from_slice(payload);
        if payload.len() % 2 == 1 {
            chunks.push(0);
        }
    };
    push_chunk(b"fmt ", fmt);
    push_chunk(b"fact", &fact);
    push_chunk(b"dpds", cumulative);
    push_chunk(b"data", data);

    let mut out = Vec::with_capacity(12 + chunks.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(4 + chunks.len() as u32).to_le_bytes());
    out.extend_from_slice(b"XWMA");
    out.extend_from_slice(&chunks);
    out
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.len() < 3 {
        eprintln!("Usage: apm3-wma-decode <fmt> <pcm> <cum> [out.wav]");
        return ExitCode::from(2);
    }
    let fmt = fs::read(&args[0]).expect("read fmt");
    let data = fs::read(&args[1]).expect("read pcm");
    let cumulative = fs::read(&args[2]).expect("read cum");
    let wav = PathBuf::from(args.get(3).map(String::as_str).unwrap_or("decoded.wav"));
    let wav_bytes = build_wav(&fmt, &data, &cumulative);
    fs::write(&wav, &wav_bytes).expect("write wav");
    println!("wav: {} ({} bytes)", wav.display(), wav_bytes.len());

    let decoded = PathBuf::from(format!("{}.s16le", wav.display()));
    let out = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "warning",
            "-y",
            "-i",
            wav.to_str().unwrap(),
            "-f",
            "s16le",
            decoded.to_str().unwrap(),
        ])
        .output()
        .expect("run ffmpeg");
    if !out.status.success() {
        eprintln!("{}", String::from_utf8_lossy(&out.stderr).trim());
        return ExitCode::from(out.status.code().unwrap_or(1) as u8);
    }
    let channels = u16::from_le_bytes([fmt[2], fmt[3]]).max(1) as f64;
    let rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]).max(48000) as f64;
    let size = fs::metadata(&decoded).map(|m| m.len()).unwrap_or(0);
    let samples = size as f64 / (2.0 * channels);
    println!(
        "decoded: {} ({size} bytes, {:.3} s)",
        decoded.display(),
        samples / rate
    );
    ExitCode::SUCCESS
}
