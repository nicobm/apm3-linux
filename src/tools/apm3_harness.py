#!/usr/bin/env python3
"""Run the game with the Rust `apm3-hostd` scripted stick, inside the Flatpak.

The host-side tool (`apm3_playtest.py`) starts this script as `python3` inside
the sandbox. `apm3-hostd` owns the input server and the xWMA decoder; this
wrapper only selects the daemon's `--script` mode and launches the game.

Modes:
  play   one coin, then START/J taps through the card and selection screens,
         then holds the shot button and sweeps.
  coins  16 coins at 250 ms (the coin-in hook of the game is called per coin).
  manual no scripted input: the Rust daemon reads the real keyboard/gamepad.

Options:
  --core PATH       apm3_core.py to load (the repository copy during tests)
  --game PATH       game folder as the sandbox sees it
  --payload PATH    payload DLL as the sandbox sees it
  --port PORT       input server port (WAL_PORT)
  --log PATH        payload log (removed before the run; the test reads it)
  --threads SPEC    WAL_DUMP_THREADS_AT value (empty: off)
  --watch-window    WAL_WATCH_WINDOW=1 (dump the threads when the window hangs)
"""

from __future__ import annotations

import argparse
import importlib.util
import os
import pathlib
import sys


def load_core(path: str):
    spec = importlib.util.spec_from_file_location("apm3_core", path)
    if spec is None or spec.loader is None:
        raise SystemExit(f"cannot load {path}")
    module = importlib.util.module_from_spec(spec)
    sys.modules["apm3_core"] = module
    spec.loader.exec_module(module)
    return module


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--mode", choices=("play", "coins", "coins-fast", "manual", "idle", "shoot"), default="play")
    parser.add_argument("--core", default="/app/bin/apm3_core.py")
    parser.add_argument("--game", required=True)
    parser.add_argument("--payload", required=True)
    parser.add_argument("--port", type=int, default=33700)
    parser.add_argument("--log", default="")
    parser.add_argument("--threads", default="30,45,60,75")
    parser.add_argument("--watch-window", action="store_true")
    args = parser.parse_args()

    core = load_core(args.core)
    log = pathlib.Path(args.log) if args.log else None
    if log is not None:
        log.unlink(missing_ok=True)
    if args.threads:
        os.environ["WAL_DUMP_THREADS_AT"] = args.threads
    if args.watch_window:
        os.environ["WAL_WATCH_WINDOW"] = "1"
    if args.mode == "manual":
        os.environ.pop("APM3_HOSTD_SCRIPT", None)
    else:
        os.environ["APM3_HOSTD_SCRIPT"] = args.mode

    options = core.RunOptions(
        game=args.game,
        payload=args.payload,
        no_input=False,
        port=args.port,
    )
    return core.run_game(options)


if __name__ == "__main__":
    raise SystemExit(main())
