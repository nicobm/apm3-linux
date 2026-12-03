#!/usr/bin/env python3
"""Mute or restore the game's BGM volume (test helper).

The game reads `master_volume.txt` at boot from `windata/resource/sound` and
`sound_apm3`. This tool backs the files up under the app's data directory and
sets `BGM`/`BGM_dB` to silence, keeping the sound effects and voices. Run
`restore` afterwards; the game files are never left modified.

  python3 src/tools/apm3_volume.py mute
  python3 src/tools/apm3_volume.py restore
  python3 src/tools/apm3_volume.py status
"""

from __future__ import annotations

import argparse
import pathlib
import re
import shutil
import sys

APP = "io.github.nicobm.Apm3Linux"
DATA = pathlib.Path.home() / ".var" / "app" / APP / "data" / "apm3"
DEFAULT_GAME = DATA / "library" / "senxin-aleste"
BACKUP = DATA / "volume-backup"
TREES = ("sound", "sound_apm3")


def volume_files(game: pathlib.Path) -> list[pathlib.Path]:
    resource = game / "windata" / "resource"
    return [resource / tree / "master_volume.txt" for tree in TREES]


def backup_path(game: pathlib.Path, source: pathlib.Path) -> pathlib.Path:
    slug = game.name
    return BACKUP / slug / f"{source.parent.parent.name}__{source.name}"


def mute(game: pathlib.Path) -> None:
    for source in volume_files(game):
        if not source.is_file():
            print(f"warning: missing {source}", file=sys.stderr)
            continue
        target = backup_path(game, source)
        if not target.exists():
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(source, target)
        data = source.read_bytes()
        data = re.sub(rb"(?m)^BGM=\d+", b"BGM=0", data)
        data = re.sub(rb"(?m)^BGM_dB=-?\d+", b"BGM_dB=-60", data)
        source.write_bytes(data)
        print(f"muted BGM in {source}")


def restore(game: pathlib.Path) -> None:
    for source in volume_files(game):
        target = backup_path(game, source)
        if not target.is_file():
            print(f"warning: no backup for {source}", file=sys.stderr)
            continue
        shutil.copy2(target, source)
        print(f"restored {source}")


def status(game: pathlib.Path) -> None:
    for source in volume_files(game):
        try:
            text = source.read_text(errors="replace")
        except OSError as exc:
            print(f"{source}: {exc}")
            continue
        lines = [
            line
            for line in text.splitlines()
            if line.startswith("BGM") or line.startswith("SE") or line.startswith("VOICE")
        ]
        print(source)
        for line in lines:
            print(f"  {line}")


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("command", choices=("mute", "restore", "status"))
    parser.add_argument("--game", default=str(DEFAULT_GAME))
    args = parser.parse_args()
    game = pathlib.Path(args.game)
    if not game.is_dir():
        print(f"error: game not found at {game}", file=sys.stderr)
        return 2
    {"mute": mute, "restore": restore, "status": status}[args.command](game)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
