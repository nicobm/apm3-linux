//! The host-side xWMA decoder: the one host addition that cannot move into the
//! in-game DLL (a 32-bit Windows DLL under Wine cannot use the runtime's
//! FFmpeg). The payload sends the game's format/dpds/data buffers, this module
//! writes a temporary XWMA RIFF and asks FFmpeg for s16le PCM.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

const DECODER_MAGIC: u32 = 0x314D5844; // "DXM1"
const MAX_CACHE: usize = 128;

fn fnv1a(format: &[u8], cumulative: &[u8], data: &[u8]) -> u64 {
    let mut value = 0xcbf2_9ce4_8422_2325u64;
    for byte in format.iter().chain(cumulative).chain(data) {
        value ^= u64::from(*byte);
        value = value.wrapping_mul(0x0000_0100_0000_01b3);
    }
    value
}

fn xwma_container(format: &[u8], cumulative: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    if format.len() < 18 {
        return None;
    }
    let channels = u16::from_le_bytes([format[2], format[3]]).max(1);
    let bits = u16::from_le_bytes([format[14], format[15]]).max(8);
    let mut samples = 0u32;
    if cumulative.len() >= 4 {
        let last = u32::from_le_bytes([
            cumulative[cumulative.len() - 4],
            cumulative[cumulative.len() - 3],
            cumulative[cumulative.len() - 2],
            cumulative[cumulative.len() - 1],
        ]);
        samples = last / u32::from(channels * bits / 8);
    }
    let fact = samples.to_le_bytes();
    let mut chunks = Vec::new();
    let mut push_chunk = |tag: &[u8], body: &[u8]| {
        chunks.extend_from_slice(tag);
        chunks.extend_from_slice(&(body.len() as u32).to_le_bytes());
        chunks.extend_from_slice(body);
        if body.len() % 2 != 0 {
            chunks.push(0);
        }
    };
    push_chunk(b"fmt ", format);
    push_chunk(b"fact", &fact);
    push_chunk(b"dpds", cumulative);
    push_chunk(b"data", data);
    let mut out = Vec::with_capacity(12 + chunks.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(4 + chunks.len() as u32).to_le_bytes());
    out.extend_from_slice(b"XWMA");
    out.extend_from_slice(&chunks);
    Some(out)
}

fn decode(
    format: &[u8],
    cumulative: &[u8],
    data: &[u8],
    cache: &Mutex<HashMap<u64, Vec<u8>>>,
) -> Option<Vec<u8>> {
    if format.is_empty() || cumulative.is_empty() || data.is_empty() {
        return None;
    }
    let key = fnv1a(format, cumulative, data);
    if let Some(pcm) = cache.lock().unwrap().get(&key) {
        return Some(pcm.clone());
    }
    let container = xwma_container(format, cumulative, data)?;
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "apm3-xwma-{}-{}.xwma",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&path, &container).ok()?;
    let output = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "xwma", "-i"])
        .arg(&path)
        .args(["-f", "s16le", "-acodec", "pcm_s16le", "-"])
        .output();
    let _ = std::fs::remove_file(&path);
    let output = output.ok()?;
    if !output.status.success() || output.stdout.is_empty() {
        return None;
    }
    let mut cache = cache.lock().unwrap();
    if cache.len() >= MAX_CACHE {
        cache.clear();
    }
    cache.insert(key, output.stdout.clone());
    Some(output.stdout)
}

fn handle_decoder(mut stream: TcpStream, cache: Arc<Mutex<HashMap<u64, Vec<u8>>>>) {
    let mut header = [0u8; 16];
    if stream.read_exact(&mut header).is_err() {
        return;
    }
    let magic = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    let format_len = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
    let cumulative_len = u32::from_le_bytes([header[8], header[9], header[10], header[11]]) as usize;
    let data_len = u32::from_le_bytes([header[12], header[13], header[14], header[15]]) as usize;
    if magic != DECODER_MAGIC || format_len > 4096 || data_len > 8 * 1024 * 1024 {
        return;
    }
    let mut format = vec![0u8; format_len];
    let mut cumulative = vec![0u8; cumulative_len];
    let mut data = vec![0u8; data_len];
    if stream.read_exact(&mut format).is_err()
        || stream.read_exact(&mut cumulative).is_err()
        || stream.read_exact(&mut data).is_err()
    {
        return;
    }
    let pcm = decode(&format, &cumulative, &data, &cache);
    let mut answer = Vec::new();
    match pcm {
        Some(pcm) => {
            answer.extend_from_slice(&0u32.to_le_bytes());
            answer.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
            answer.extend_from_slice(&pcm);
        }
        None => {
            answer.extend_from_slice(&1u32.to_le_bytes());
            answer.extend_from_slice(&0u32.to_le_bytes());
        }
    }
    let _ = stream.write_all(&answer);
}

pub fn run(port: u16) -> std::io::Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    eprintln!("decoder: 127.0.0.1:{port}");
    let cache = Arc::new(Mutex::new(HashMap::new()));
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let cache = cache.clone();
        thread::spawn(move || handle_decoder(stream, cache));
    }
    Ok(())
}
