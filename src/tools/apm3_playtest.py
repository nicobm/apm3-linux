#!/usr/bin/env python3
"""Play-test tool for the APM3 Flatpak: scripted stick, audio capture, hang dumps.

It runs the game through the installed Flatpak but with a *test* payload, so the
installed app and Wine stay untouched. The game is driven by `apm3_harness.py`
inside the sandbox (the payload reads the virtual stick over TCP), the system
audio is recorded from the sink monitor, and the payload log is collected.

Examples:
  python3 src/tools/apm3_playtest.py                      # play: menus + shooting
  python3 src/tools/apm3_playtest.py --mode coins         # 16 coins at 250 ms
  python3 src/tools/apm3_playtest.py --mode manual        # you play, it records
  python3 src/tools/apm3_playtest.py --audio-log          # pool logs too

The output directory (default /tmp/opencode/playtest-<time>) gets `audio.wav`,
`run.log` and `payload.log`.
"""

from __future__ import annotations

import argparse
import json
import math
import os
import pathlib
import re
import signal
import struct
import subprocess
import sys
import time
import wave

APP = "io.github.nicobm.Apm3Linux"
DATA = pathlib.Path.home() / ".var" / "app" / APP / "data" / "apm3"
REPO = pathlib.Path(__file__).resolve().parents[2]
DEFAULT_GAME = DATA / "library" / "senxin-aleste"
DEFAULT_PAYLOAD = DATA / "wal_apm3_safe.dll"
LOG = DATA / "games" / "senxin-aleste" / "wal-apm3.log"
SINK_FALLBACK = "alsa_output.pci-0000_00_1b.0.analog-stereo"


def default_sink() -> str:
    try:
        meta = subprocess.run(
            ["pw-metadata", "-n", "default"], capture_output=True, text=True, timeout=5
        ).stdout
        match = re.search(r'default\.audio\.sink.*?"name":"([^"]+)"', meta)
        if match:
            return match.group(1)
    except (OSError, subprocess.SubprocessError):
        pass
    try:
        dump = subprocess.run(["pw-dump"], capture_output=True, text=True, timeout=10).stdout
        nodes = json.loads(dump)
        for node in nodes:
            props = node.get("info", {}).get("props", {})
            if props.get("media.class") == "Audio/Sink" and props.get("node.name"):
                return props["node.name"]
    except (OSError, subprocess.SubprocessError, json.JSONDecodeError):
        pass
    return SINK_FALLBACK


def stop_stale_recorders() -> None:
    try:
        listing = subprocess.run(
            ["pgrep", "-f", "pw-record --target=0"], capture_output=True, text=True, timeout=5
        ).stdout
    except (OSError, subprocess.SubprocessError):
        return
    for line in listing.split():
        try:
            os.kill(int(line), signal.SIGTERM)
        except (OSError, ValueError):
            pass


def start_recording(path: pathlib.Path) -> subprocess.Popen | None:
    stop_stale_recorders()
    try:
        record = subprocess.Popen(["pw-record", "--target=0", str(path)])
    except OSError as exc:
        print(f"warning: cannot record audio: {exc}", file=sys.stderr)
        return None
    time.sleep(1.0)
    sink = default_sink()
    for channel in ("FL", "FR"):
        subprocess.run(
            ["pw-link", f"{sink}:monitor_{channel}", f"pw-record:input_{channel}"],
            capture_output=True,
            text=True,
        )
    print(f"audio: recording {sink} monitor -> {path}")
    return record


def analyze_audio(path: pathlib.Path) -> None:
    try:
        handle = wave.open(str(path))
    except (OSError, wave.Error) as exc:
        print(f"audio: no file to analyze ({exc})")
        return
    channels = handle.getnchannels()
    rate = handle.getframerate()
    frames = handle.getnframes()
    data = handle.readframes(frames)
    samples = struct.unpack(f"<{len(data) // 2}h", data)
    print(f"audio: {frames / rate:.1f} s, {channels} ch @ {rate} Hz")

    step = int(rate * 0.5) * channels
    levels: list[float] = []
    for start in range(0, len(samples), step):
        chunk = samples[start : start + step]
        if not chunk:
            break
        levels.append(math.sqrt(sum(value * value for value in chunk) / len(chunk)))
    if not levels:
        return
    peak = max(levels)
    print(f"audio: peak RMS {peak:.0f}")
    threshold = max(30.0, peak * 0.02)
    loud = False
    start_at = 0.0
    for index, level in enumerate(levels):
        if level > threshold and not loud:
            loud = True
            start_at = index * 0.5
        elif level <= threshold and loud:
            loud = False
            print(f"audio: sound {start_at:6.1f} - {index * 0.5:6.1f} s")
    if loud:
        print(f"audio: sound {start_at:6.1f} - {len(levels) * 0.5:6.1f} s")


def log_state(path: pathlib.Path) -> tuple[int, int]:
    """(hang reports, recoveries) in the tail of the payload log."""
    try:
        with path.open("r", errors="ignore") as handle:
            try:
                handle.seek(-200_000, 2)
            except OSError:
                pass
            text = handle.read()
    except OSError:
        return (0, 0)
    hangs = text.count("main loop stopped") + text.count("not answering for")
    answers = text.count("window answers again")
    return (hangs, answers)


def app_running() -> bool:
    try:
        out = subprocess.run(["flatpak", "ps"], capture_output=True, text=True, timeout=10).stdout
    except (OSError, subprocess.SubprocessError):
        return False
    return any(APP in line for line in out.splitlines())


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--mode", choices=("play", "coins", "coins-fast", "manual", "idle", "shoot"), default="play")
    parser.add_argument("--game", default=str(DEFAULT_GAME), help="game folder as the sandbox sees it")
    parser.add_argument("--payload", default=str(DEFAULT_PAYLOAD), help="payload DLL as the sandbox sees it")
    parser.add_argument("--out", default="", help="output directory")
    parser.add_argument("--duration", type=float, default=0.0, help="seconds (default: 95 play, 80 coins, 300 manual)")
    parser.add_argument("--port", type=int, default=33700)
    parser.add_argument("--audio-log", action="store_true", help="WAL_APM3_AUDIO_LOG=1 (pool debug lines)")
    parser.add_argument("--pool-off", action="store_true", help="WAL_APM3_AUDIO_FIX=0 (no audio pool)")
    parser.add_argument("--threads", default="", help="WAL_DUMP_THREADS_AT (default: 30,45,60,75)")
    parser.add_argument("--no-watch-window", action="store_true", help="do not ping the window")
    parser.add_argument("--no-record", action="store_true", help="do not record audio")
    parser.add_argument(
        "--shader",
        default="",
        help="WAL_APM3_SHADER preset, e.g. Z:/app/share/apm3/shaders/crt-easymode.slangp",
    )
    parser.add_argument(
        "--display-start",
        choices=("bezel", "playfield", "shader"),
        default="",
        help="WAL_APM3_DISPLAY_START (default bezel; shader starts in view 3)",
    )
    parser.add_argument(
        "--env",
        action="append",
        default=[],
        metavar="KEY=VALUE",
        help="extra sandbox environment (repeatable), e.g. WAL_SCREENSHOT=2",
    )
    parser.add_argument("--kill-running", action="store_true", help="kill a running APM3 instance first")
    parser.add_argument("--freeze-grace", type=float, default=30.0, help="seconds to wait for recovery after a hang report")
    args = parser.parse_args()

    game = pathlib.Path(args.game)
    payload = pathlib.Path(args.payload)
    if not (game / "senxin_aleste_apm3.exe").is_file():
        print(f"error: game not found at {game}", file=sys.stderr)
        return 2
    if not payload.is_file():
        print(f"error: payload not found at {payload}", file=sys.stderr)
        return 2

    if app_running():
        if not args.kill_running:
            print(f"error: {APP} is running; close it or pass --kill-running", file=sys.stderr)
            return 2
        subprocess.run(["flatpak", "kill", APP], capture_output=True, text=True)
        time.sleep(1)

    out = pathlib.Path(args.out or f"/tmp/opencode/playtest-{time.strftime('%Y%m%d-%H%M%S')}")
    out.mkdir(parents=True, exist_ok=True)
    duration = args.duration or {"play": 95.0, "coins": 80.0, "coins-fast": 35.0, "manual": 300.0, "idle": 95.0, "shoot": 60.0}[args.mode]
    threads = args.threads or {"play": "30,45,60,75", "coins": "28,40,55,70", "coins-fast": "", "manual": "", "idle": "30,45,60,75", "shoot": "30,45,60,75"}[args.mode]

    audio = out / "audio.wav"
    recorder = None if args.no_record else start_recording(audio)

    # Only the test harness file is exposed, read-only (never home or host).
    # The payload, game and log live under the app's own data directory.
    harness = REPO / "src" / "tools" / "apm3_harness.py"
    core = REPO / "src" / "wrapper" / "core" / "apm3_core.py"
    command = [
        "flatpak",
        "run",
        "--command=python3",
        f"--filesystem={harness}:ro",
        f"--filesystem={core}:ro",
        f"--env=APM3_TEST_PAYLOAD={payload}",
    ]
    if DATA not in payload.parents:
        command.append(f"--filesystem={payload}:ro")
    if args.audio_log:
        command.append("--env=WAL_APM3_AUDIO_LOG=1")
    if args.pool_off:
        command.append("--env=WAL_APM3_AUDIO_FIX=0")
    if args.shader:
        command.append(f"--env=WAL_APM3_SHADER={args.shader}")
    if args.display_start:
        command.append(f"--env=WAL_APM3_DISPLAY_START={args.display_start}")
    for entry in args.env:
        if "=" not in entry:
            print(f"error: --env needs KEY=VALUE, got {entry!r}", file=sys.stderr)
            return 2
        command.append(f"--env={entry}")
    if args.mode in ("play", "coins", "coins-fast", "idle", "shoot"):
        command.append(f"--env=APM3_HOSTD_SCRIPT={args.mode}")
    command += [
        APP,
        str(harness),
        "--core",
        str(core),
        "--mode",
        args.mode,
        "--game",
        str(game),
        "--payload",
        str(payload),
        "--port",
        str(args.port),
        "--log",
        str(LOG),
        "--threads",
        threads,
    ]
    if not args.no_watch_window:
        command.append("--watch-window")

    print(f"test: mode {args.mode}, {duration:.0f} s, payload {payload.name}")
    print(f"test: output {out}")
    freeze = False
    hang_at = None
    hangs_seen = 0
    answers_seen = 0
    with (out / "run.log").open("w") as run_log:
        process = subprocess.Popen(command, stdout=run_log, stderr=subprocess.STDOUT)
        deadline = time.monotonic() + duration
        while True:
            try:
                code = process.wait(timeout=0.5)
                break
            except subprocess.TimeoutExpired:
                pass
            hangs, answers = log_state(LOG)
            if hangs > hangs_seen:
                hangs_seen = hangs
                hang_at = time.monotonic()
                print(
                    f"test: hang report at {time.strftime('%H:%M:%S')} "
                    f"(waiting up to {args.freeze_grace:.0f} s for recovery)"
                )
            if answers > answers_seen:
                answers_seen = answers
                if hang_at is not None:
                    print(f"test: recovered after {time.monotonic() - hang_at:.1f} s")
                hang_at = None
            if hang_at is not None and time.monotonic() - hang_at > args.freeze_grace:
                freeze = True
                print(f"test: no recovery after {args.freeze_grace:.0f} s; stopping the game")
                subprocess.run(["flatpak", "kill", APP], capture_output=True, text=True)
                hang_at = None
            if time.monotonic() >= deadline:
                print("test: duration reached, stopping the game")
                subprocess.run(["flatpak", "kill", APP], capture_output=True, text=True)
                try:
                    code = process.wait(timeout=20)
                except subprocess.TimeoutExpired:
                    process.terminate()
                    code = -1
                break

    if recorder is not None:
        recorder.terminate()
        try:
            recorder.wait(timeout=5)
        except subprocess.TimeoutExpired:
            recorder.kill()

    try:
        (out / "payload.log").write_text(LOG.read_text(errors="ignore"))
    except OSError as exc:
        print(f"warning: no payload log ({exc})", file=sys.stderr)

    print(f"test: game exit {code}, freeze={freeze}")
    if audio.exists():
        analyze_audio(audio)

    payload_log = out / "payload.log"
    if payload_log.exists():
        text = payload_log.read_text(errors="ignore")
        interesting = [
            line
            for line in text.splitlines()
            if "hang:" in line or "xaudio2:" in line or "Sequence_beginPlay" in line or "coin," in line
        ]
        if interesting:
            print("log:")
            for line in interesting[-40:]:
                print(f"  {line}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
