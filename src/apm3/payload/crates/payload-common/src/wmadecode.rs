//! xWMA decoding through the launcher (the host's FFmpeg).
//!
//! Wine's WMA decoder creates a GStreamer pipeline per source voice and its
//! `ProcessMessage` is a stub, which costs ~0.75 s per sound and leaves some
//! streams without an end. The payload instead sends the game's WMA buffer to
//! the launcher, which rebuilds the tiny `RIFF/XWMA` container (`fmt`, `dpds`,
//! `data`) and decodes it with the FFmpeg that ships in the runtime. The PCM
//! comes back over loopback and is played on a PCM pool voice, so Wine never
//! decodes WMA.
//!
//! Wire (`WAL_DECODER_PORT`, default 33701): request `[magic][fmt_len]
//! [cum_len][data_len]` + blobs, answer `[status][pcm_len]` + s16le PCM.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::log;

const MAGIC: u32 = 0x314D5844; // "DXM1"
const DEFAULT_PORT: u16 = 33701;
const MAX_PCM: usize = 16 * 1024 * 1024;

static CACHE: Mutex<Option<HashMap<u64, Vec<u8>>>> = Mutex::new(None);

fn logging() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("WAL_APM3_AUDIO_LOG").is_ok())
}

/// The decoded size of the last packet (bytes of s16le PCM), from the xWMA
/// `dpds` table.
fn expected_bytes(cumulative: &[u8]) -> usize {
    let len = cumulative.len();
    if len < 4 {
        return 0;
    }
    u32::from_le_bytes([
        cumulative[len - 4],
        cumulative[len - 3],
        cumulative[len - 2],
        cumulative[len - 1],
    ]) as usize
}

/// Leading silence (bytes) before the first audible sample. A WMA decoder that
/// does not trim its codec delay makes every sound start late.
fn leading_silence(pcm: &[u8], block: usize) -> usize {
    let mut offset = 0;
    while offset + block <= pcm.len() {
        let mut audible = false;
        for pair in pcm[offset..offset + block].chunks_exact(2) {
            let sample = i16::from_le_bytes([pair[0], pair[1]]);
            if sample.unsigned_abs() > 8 {
                audible = true;
                break;
            }
        }
        if audible {
            break;
        }
        offset += block;
    }
    offset
}

fn hash(format: &[u8], cumulative: &[u8], data: &[u8]) -> u64 {
    let mut value = 0xcbf2_9ce4_8422_2325u64;
    for byte in format.iter().chain(cumulative).chain(data) {
        value ^= u64::from(*byte);
        value = value.wrapping_mul(0x0000_0100_0000_01b3);
    }
    value
}

fn read_u32(bytes: &[u8]) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(0..4)?.try_into().ok()?))
}

/// Decodes one xWMA buffer to s16le PCM, with a small in-process cache (the
/// game reuses the same buffers for every shot).
pub fn decode(format: &[u8], cumulative: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    if format.is_empty() || cumulative.is_empty() || data.is_empty() {
        return None;
    }
    let started = Instant::now();
    let key = hash(format, cumulative, data);
    if let Some(map) = CACHE.lock().unwrap().as_ref() {
        if let Some(pcm) = map.get(&key) {
            if logging() {
                log!(
                    "xaudio2: wma cache hit {} B in {:.3} ms",
                    pcm.len(),
                    started.elapsed().as_secs_f64() * 1000.0
                );
            }
            return Some(pcm.clone());
        }
    }

    let port = std::env::var("WAL_DECODER_PORT")
        .ok()
        .and_then(|value| value.trim().parse::<u16>().ok())
        .unwrap_or(DEFAULT_PORT);
    let address = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(1)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(4))).ok()?;
    stream.set_write_timeout(Some(Duration::from_secs(4))).ok()?;

    let mut header = [0u8; 16];
    header[0..4].copy_from_slice(&MAGIC.to_le_bytes());
    header[4..8].copy_from_slice(&(format.len() as u32).to_le_bytes());
    header[8..12].copy_from_slice(&(cumulative.len() as u32).to_le_bytes());
    header[12..16].copy_from_slice(&(data.len() as u32).to_le_bytes());
    stream.write_all(&header).ok()?;
    stream.write_all(format).ok()?;
    stream.write_all(cumulative).ok()?;
    stream.write_all(data).ok()?;

    let mut answer = [0u8; 8];
    stream.read_exact(&mut answer).ok()?;
    let status = read_u32(&answer)?;
    let length = read_u32(&answer[4..])? as usize;
    if status != 0 || length == 0 || length > MAX_PCM {
        return None;
    }
    let mut pcm = vec![0u8; length];
    stream.read_exact(&mut pcm).ok()?;

    if logging() {
        let channels = u16::from_le_bytes([format[2], format[3]]).max(1) as usize;
        let block = channels * 2;
        let rate = u32::from_le_bytes([format[4], format[5], format[6], format[7]]).max(1);
        let lead = leading_silence(&pcm, block);
        let lead_ms = lead as f64 / (rate as f64 * block as f64) * 1000.0;
        let expected = expected_bytes(cumulative);
        log!(
            "xaudio2: wma decoded {} B in {:.1} ms (expected {} B, lead {:.1} ms, {} packets)",
            pcm.len(),
            started.elapsed().as_secs_f64() * 1000.0,
            expected,
            lead_ms,
            cumulative.len() / 4
        );
    }

    let mut guard = CACHE.lock().unwrap();
    let map = guard.get_or_insert_with(HashMap::new);
    if map.len() >= 128 {
        map.clear();
    }
    map.insert(key, pcm.clone());
    Some(pcm)
}
