#!/usr/bin/env python3
"""Decode a dumped xWMA buffer with the host's FFmpeg (feasibility test).

The payload (`WAL_APM3_DUMP_WMA=1`) writes `wmaN.fmt` (WAVEFORMATEX),
`wmaN.pcm` (the WMA packets) and `wmaN.cum` (the decoded packet sizes). This
tool wraps them in a WAV container (with the `fact` chunk compressed WAV needs)
and decodes it to raw PCM, printing the duration.

  python3 src/tools/apm3_wma_decode.py wma0.fmt wma0.pcm wma0.cum [out.pcm]
"""

from __future__ import annotations

import argparse
import pathlib
import struct
import subprocess
import sys


def build_wav(fmt: bytes, data: bytes, cumulative: bytes) -> bytes:
    channels = struct.unpack_from("<H", fmt, 2)[0] or 1
    bits = struct.unpack_from("<H", fmt, 14)[0] or 16
    samples = 0
    if len(cumulative) >= 4:
        decoded = struct.unpack_from("<I", cumulative, len(cumulative) - 4)[0]
        samples = decoded // max(1, channels * bits // 8)
    fact = struct.pack("<I", samples)
    chunks = (
        b"fmt " + struct.pack("<I", len(fmt)) + fmt + (b"\0" if len(fmt) % 2 else b"")
        + b"fact" + struct.pack("<I", len(fact)) + fact
        # `dpds`: the decoded size after each WMA packet (FFmpeg's xwma demuxer)
        + b"dpds" + struct.pack("<I", len(cumulative)) + cumulative + (b"\0" if len(cumulative) % 2 else b"")
        + b"data" + struct.pack("<I", len(data)) + data + (b"\0" if len(data) % 2 else b"")
    )
    return b"RIFF" + struct.pack("<I", 4 + len(chunks)) + b"XWMA" + chunks


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("fmt")
    parser.add_argument("pcm")
    parser.add_argument("cum")
    parser.add_argument("out", nargs="?", default="")
    args = parser.parse_args()

    fmt = pathlib.Path(args.fmt).read_bytes()
    data = pathlib.Path(args.pcm).read_bytes()
    cumulative = pathlib.Path(args.cum).read_bytes()
    wav = pathlib.Path(args.out or "decoded.wav")
    wav.write_bytes(build_wav(fmt, data, cumulative))
    print(f"wav: {wav} ({wav.stat().st_size} bytes)")

    decoded = pathlib.Path(str(wav) + ".s16le")
    command = ["ffmpeg", "-hide_banner", "-loglevel", "warning", "-y", "-i", str(wav), "-f", "s16le", str(decoded)]
    result = subprocess.run(command, capture_output=True, text=True)
    if result.returncode != 0:
        print(result.stderr.strip(), file=sys.stderr)
        return result.returncode
    channels = struct.unpack_from("<H", fmt, 2)[0] or 1
    rate = struct.unpack_from("<I", fmt, 4)[0] or 48000
    samples = decoded.stat().st_size // (2 * channels)
    print(f"decoded: {decoded} ({decoded.stat().st_size} bytes, {samples / rate:.3f} s)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
