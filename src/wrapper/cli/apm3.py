#!/usr/bin/python3
"""apm3: run Sega APM3 games on Linux (Python host)."""

from __future__ import annotations

import argparse
import sys

from apm3_core import (
    DEFAULT_PORT,
    RunOptions,
    doctor,
    launch_gui,
    print_profiles,
    run_game,
    serve,
)

COMMANDS = ("run", "serve", "doctor", "list")


def _rewrite_args(argv: list[str]) -> list[str]:
    """Allow `--arg -skiplogos` (argparse would read it as an option)."""
    out = []
    index = 0
    while index < len(argv):
        if argv[index] == "--arg" and index + 1 < len(argv):
            out.append("--arg=" + argv[index + 1])
            index += 2
        else:
            out.append(argv[index])
            index += 1
    return out


def _add_commands(sub) -> None:
    run = sub.add_parser(
        "run", help="Run an APM3 game folder (none: the launcher opens)."
    )
    run.add_argument("game", nargs="?", metavar="GAME")
    run.add_argument(
        "--exe",
        help="Executable inside the game folder (default: profile's, else first .exe).",
    )
    run.add_argument(
        "--payload",
        help="Payload DLL (default: $APM3_PAYLOAD, dist/payloads, or installed).",
    )
    run.add_argument(
        "--profile", help="Profile TOML (default: the one whose exe matches)."
    )
    run.add_argument(
        "--arg",
        dest="args",
        action="append",
        default=[],
        metavar="ARG",
        help="Argument for the game (repeatable; replaces the profile's).",
    )
    run.add_argument(
        "--runtime",
        default="auto",
        help="auto, flatpak-wine, umu or wine (default: auto).",
    )
    run.add_argument(
        "--port",
        type=int,
        default=DEFAULT_PORT,
        help="Input server port (passed to the payload as WAL_PORT).",
    )
    run.add_argument(
        "--no-input",
        action="store_true",
        help="Do not read the keyboard/gamepads (the payload still connects).",
    )
    run.add_argument(
        "--dry-run",
        action="store_true",
        help="Print the command and environment; run nothing.",
    )

    serve_p = sub.add_parser(
        "serve",
        help="Serve the virtual stick without launching a game.",
    )
    serve_p.add_argument("--port", type=int, default=DEFAULT_PORT)
    serve_p.add_argument(
        "--device", help="Input device (default: the first readable keyboard)."
    )
    serve_p.add_argument(
        "--no-input",
        action="store_true",
        help="Serve default (empty) frames and do not read a device.",
    )

    sub.add_parser(
        "doctor",
        help="Check Wayland, Vulkan, Wine, the payload and the input device.",
    )
    sub.add_parser("list", help="List the bundled game profiles.")


def build_parser(with_game: bool = False) -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="apm3",
        description=(
            "Run Sega APM3 arcade games on Linux (Wine/Proton + payload)."
        ),
    )
    parser.add_argument(
        "--version", action="version", version="apm3 0.1.0"
    )
    if with_game:
        parser.add_argument(
            "game_path",
            nargs="?",
            metavar="GAME",
            help="A game folder or .zip: opens the launcher and plays it.",
        )
    sub = parser.add_subparsers(dest="cmd", metavar="COMMAND")
    _add_commands(sub)
    return parser


def _run_command(args: argparse.Namespace) -> int:
    if args.cmd == "run":
        if args.game is None:
            if args.dry_run:
                print(
                    "Error: run --dry-run needs a game folder "
                    "(the Flatpak embeds no game)",
                    file=sys.stderr,
                )
                return 1
            return launch_gui(None)
        return run_game(
            RunOptions(
                game=args.game,
                exe=args.exe,
                payload=args.payload,
                profile=args.profile,
                args=args.args,
                runtime=args.runtime,
                port=args.port,
                no_input=args.no_input,
                dry_run=args.dry_run,
            )
        )
    if args.cmd == "serve":
        return serve(args.port, args.device, args.no_input)
    if args.cmd == "doctor":
        return doctor()
    if args.cmd == "list":
        return print_profiles()
    return 2


def main(argv: list[str] | None = None) -> int:
    try:
        sys.stdout.reconfigure(line_buffering=True)
    except (AttributeError, OSError):
        pass
    raw = _rewrite_args(list(sys.argv[1:] if argv is None else argv))
    if not raw:
        return launch_gui(None)

    try:
        # The command has to be dispatched before argparse sees the optional
        # GAME positional: otherwise `apm3 run <folder>` would take "run" as
        # the game path and then complain that <folder> is not a command.
        if raw[0] in COMMANDS:
            args = build_parser(with_game=False).parse_args(raw)
            return _run_command(args)
        if raw[0] in ("-h", "--help", "--version"):
            build_parser(with_game=True).parse_args(raw)
            return 0
        args = build_parser(with_game=True).parse_args(raw)
        if args.cmd:
            print(
                "apm3: use either a game path or a subcommand, not both",
                file=sys.stderr,
            )
            return 2
        return launch_gui(args.game_path)
    except (RuntimeError, FileNotFoundError, ValueError, OSError) as exc:
        print(f"Error: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
