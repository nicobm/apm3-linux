#!/usr/bin/env python3
"""Scripted virtual stick for a play test, run *inside* the APM3 Flatpak.

The host-side tool (`apm3_playtest.py`) starts the game with this script as
`python3` inside the sandbox; the payload then reads the stick over its TCP
port, so the test does not depend on the real keyboard or on focus.

Modes:
  play   one coin, then START/J taps through the card and selection screens,
         then holds the shot button and sweeps.
  coins  16 coins at 250 ms (the coin-in hook of the game is called per coin).
  manual no scripted input: the player uses the real keyboard.

Options:
  --core PATH       apm3_core.py to load (the repository copy during tests)
  --game PATH       game folder as the sandbox sees it
  --payload PATH    payload DLL as the sandbox sees it
  --port PORT       input server port (WAL_PORT)
  --log PATH        payload log, watched for `Sequence_beginPlay`
  --threads SPEC    WAL_DUMP_THREADS_AT value (empty: off)
  --watch-window    WAL_WATCH_WINDOW=1 (dump the threads when the window hangs)
"""

from __future__ import annotations

import argparse
import importlib.util
import os
import pathlib
import sys
import time

COIN = 1 << 13
START = 1 << 12
B1 = 1 << 4
LEFT = 1 << 2
RIGHT = 1 << 3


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

    class ScriptedServer(core.InputServer):  # type: ignore[misc, name-defined]
        def __init__(self, port: int) -> None:
            self._t0 = time.monotonic()
            self._started = False
            self._started_at = 0.0
            self._last_check = 0.0
            self._menu_after_start = 8.0
            self._shoot_from = 60.0
            self._mode = args.mode
            self._log = log
            super().__init__(port)

        def _check_started(self) -> None:
            if self._log is None:
                return
            now = time.monotonic()
            if now - self._last_check < 0.4:
                return
            self._last_check = now
            try:
                text = self._log.read_text(errors="ignore")
            except OSError:
                return
            if "Sequence_beginPlay" in text:
                if not self._started:
                    self._started_at = time.monotonic()
                    print(f"{time.strftime('%H:%M:%S')} play sequence started", flush=True)
                self._started = True

        def _buttons(self, t: float) -> int:
            if self._mode in ("manual", "idle"):
                if self._mode == "manual":
                    return 0
            if self._mode == "coins":
                if t < 20.0:
                    return 0
                slot = (t - 20.0) / 0.25
                if int(slot) < 16 and (t - 20.0) % 0.25 < 0.06:
                    return COIN
                return 0
            if 18.0 <= t < 18.2:
                return COIN
            if self._started:
                if t >= self._started_at + self._menu_after_start:
                    if self._mode == "idle":
                        return 0
                    if self._mode == "shoot":
                        # Pulse the shot: some games only fire on button edges.
                        return B1 if int(t * 10) % 2 == 0 else 0
                    return B1 | (LEFT if int(t) % 4 < 2 else RIGHT)
            elif t >= self._shoot_from:
                return B1 | (LEFT if int(t) % 4 < 2 else RIGHT)
            if t >= 20.0:
                phase = (t - 20.0) % 1.2
                if phase < 0.12:
                    return START
                if 0.6 <= phase < 0.72:
                    return B1
            return 0

        def broadcast(self, buttons: int) -> None:
            self._check_started()
            super().broadcast(self._buttons(time.monotonic() - self._t0))

    core.InputServer = lambda port: ScriptedServer(port)  # type: ignore[assignment]
    core._open_inputs = lambda device=None: (None, None)  # type: ignore[assignment]

    options = core.RunOptions(
        game=args.game,
        payload=args.payload,
        no_input=False,
        port=args.port,
    )
    return core.run_game(options)


if __name__ == "__main__":
    raise SystemExit(main())
