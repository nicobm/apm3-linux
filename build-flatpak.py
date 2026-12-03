#!/usr/bin/env python3
"""Build and install apm3-linux as a self-contained Flatpak.

    ./build-flatpak.py [--verbose] [--clean] [--debug]

The script:
  1. installs flatpak / flatpak-builder if missing;
  2. adds the system Flathub remote if needed (GNOME/polkit password dialog)
     and installs the freedesktop base, GL extension and GNOME runtime/SDK 51
     into the system installation;
  3. builds the APM3 payload (x86 and x64) from the windowsarcadeloader
     checkout (or clones nicobm/windowsarcadeloader into the user cache), or
     uses APM3_PAYLOAD / APM3_PAYLOAD_X64;
  4. runs flatpak-builder and installs the app per-user from a local remote.

No game is embedded: the Flatpak is a general APM3 loader, and the launcher
finds the games in ~/Downloads / ~/Documents (or a path) and plays them.

By default it prints one short line per finished phase (1/8 ... 8/8); the
tools' output goes to a tmpfs file (XDG_RUNTIME_DIR) that is deleted on exit.
--verbose streams the whole build output instead.

--clean ignores the module cache (a full rebuild).
--debug also installs the .Debug runtime (gdb symbols); not needed to play.

Any Wayland desktop with Flatpak works. On Fedora Silverblue/Kinoite the
script re-executes itself inside a toolbox when flatpak-builder is missing.
"""

from __future__ import annotations

import atexit
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

APP_ID = "io.github.nicobm.Apm3Linux"
MANIFEST = f"{APP_ID}.yml"
# GNOME 51 is based on freedesktop 26.08 (base runtime, SDK and GL extension).
RUNTIME_VERSION = "51"
FREEDESKTOP_VERSION = "26.08"
LOCAL_REMOTE = "apm3-local"
PAYLOAD_URL = "https://github.com/nicobm/windowsarcadeloader"
PAYLOAD_REV = "abd24890e9cbb287090ded4da8c58b3fb6624264"

VERBOSE = False
CLEAN = False
DEBUG = False
STEP = 0
STEPS = 8
LOG = Path(
    os.environ.get("XDG_RUNTIME_DIR") or "/dev/shm"
) / "apm3-build.log"


def say(message: str = "") -> None:
    print(message, file=sys.stderr)


def done_step(message: str) -> None:
    global STEP
    STEP += 1
    if sys.stderr.isatty():
        # clear the in-place build progress line, then print the check
        print("\r\033[K", end="", file=sys.stderr)
        print(
            f"  \033[32m\u2713\033[0m {STEP}/{STEPS}  {message}",
            file=sys.stderr,
        )
    else:
        print(f"  ok  {STEP}/{STEPS}  {message}", file=sys.stderr)


def tail_log(lines: int) -> None:
    try:
        text = LOG.read_text(errors="replace").splitlines()
    except OSError:
        return
    for line in text[-lines:]:
        print(line, file=sys.stderr)


def run_quiet(args: list[str], cwd: Path | None = None) -> int:
    """Run a command quietly (append to LOG), or visibly with --verbose."""
    if VERBOSE:
        try:
            return subprocess.run(args, cwd=cwd).returncode
        except FileNotFoundError:
            say(f"command not found: {args[0]}")
            return 127
    try:
        with LOG.open("a") as log:
            return subprocess.run(
                args, cwd=cwd, stdout=log, stderr=subprocess.STDOUT
            ).returncode
    except FileNotFoundError:
        say(f"command not found: {args[0]}")
        return 127


def run_or_fail(args: list[str]) -> None:
    status = run_quiet(args)
    if status != 0:
        say(f"command failed: {' '.join(args)}")
        say("last lines of the build log:")
        tail_log(30)
        raise SystemExit(status)


def run_checked(args: list[str]) -> None:
    """Run a visible command (system Flatpak operations) and stop on failure."""
    try:
        status = subprocess.run(args).returncode
    except FileNotFoundError:
        say(f"command not found: {args[0]}")
        raise SystemExit(127)
    if status != 0:
        raise SystemExit(status)


def which(name: str) -> bool:
    return shutil.which(name) is not None


def flatpak_remotes(show_disabled: bool = False) -> list[str]:
    args = ["flatpak", "remotes", "--system", "--columns=name"]
    if show_disabled:
        args.insert(2, "--show-disabled")
    try:
        result = subprocess.run(
            args, capture_output=True, text=True, check=False
        )
    except OSError:
        return []
    return result.stdout.splitlines()


def install_ref(ref: str) -> None:
    try:
        installed = subprocess.run(
            ["flatpak", "info", "--system", ref],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            check=False,
        ).returncode == 0
    except OSError:
        installed = False
    if installed:
        return
    say(f"installing {ref} into the system Flatpak installation...")
    run_checked(["flatpak", "install", "--system", "-y", "flathub", ref])


def pkg_hint(*packages: str) -> str:
    names = " ".join(packages)
    if which("dnf"):
        return f"sudo dnf install -y {names}"
    if which("apt"):
        return f"sudo apt install -y {names}"
    if which("pacman"):
        return f"sudo pacman -S {names}"
    if which("zypper"):
        return f"sudo zypper install {names}"
    if which("apk"):
        return f"sudo apk add {names}"
    if which("xbps-install"):
        return f"sudo xbps-install -S {names}"
    if which("rpm-ostree"):
        return (
            "run this inside a toolbox: "
            f"toolbox run -c apm3-build -- {Path(__file__).resolve()}"
        )
    return "install flatpak-builder with your package manager"


def parse_args(argv: list[str]) -> int:
    global VERBOSE, CLEAN, DEBUG
    for arg in argv:
        if arg in ("--verbose", "-v"):
            VERBOSE = True
        elif arg == "--clean":
            CLEAN = True
        elif arg == "--debug":
            DEBUG = True
        elif arg in ("-h", "--help"):
            print(__doc__.strip())
            return 0
        elif arg.startswith("-"):
            say(f"unknown argument: {arg} (see --help)")
            return 2
        else:
            say(f"unexpected argument: {arg} (see --help)")
            return 2
    return -1


def toolbox_reexec(argv: list[str]) -> None:
    if not which("rpm-ostree") or Path("/run/.toolboxenv").exists():
        return
    if which("flatpak-builder") or not which("toolbox"):
        return
    try:
        listing = subprocess.run(
            ["toolbox", "list", "--containers"],
            capture_output=True,
            text=True,
            check=False,
        ).stdout
    except OSError:
        listing = ""
    if not re.search(r"\bapm3-build\b", listing):
        say("creating the apm3-build toolbox...")
        run_checked(["toolbox", "create", "--assumeyes", "apm3-build"])
    say("re-executing inside the apm3-build toolbox...")
    script = str(Path(__file__).resolve())
    os.execvp(
        "toolbox",
        ["toolbox", "run", "-c", "apm3-build", "--", "python3", script, *argv],
    )


def ensure_tools() -> None:
    if not which("flatpak"):
        say(f"error: flatpak is not installed: {pkg_hint('flatpak', 'flatpak-builder')}")
        raise SystemExit(1)
    if which("flatpak-builder"):
        return
    if (
        Path("/run/.toolboxenv").exists()
        and which("sudo")
        and which("dnf")
    ):
        say("installing flatpak and flatpak-builder in the toolbox...")
        run_checked(["sudo", "dnf", "install", "-y", "flatpak", "flatpak-builder"])
        return
    say(f"error: flatpak-builder is not installed: {pkg_hint('flatpak-builder')}")
    raise SystemExit(1)


def ensure_system_flathub() -> None:
    enabled = flatpak_remotes()
    disabled = flatpak_remotes(show_disabled=True)
    if "flathub" in enabled:
        return
    if "flathub" in disabled:
        say("enabling the system Flathub remote (GNOME may ask for the password)...")
        run_checked(["flatpak", "remote-modify", "--system", "--enable", "flathub"])
        return
    say("adding the system Flathub remote (GNOME may ask for the password)...")
    run_checked(
        [
            "flatpak",
            "remote-add",
            "--if-not-exists",
            "--system",
            "flathub",
            "https://flathub.org/repo/flathub.flatpakrepo",
        ]
    )


def prepare_payload() -> None:
    payload_repo = Path(os.environ.get("APM3_PAYLOAD_REPO", "../windowsarcadeloader"))
    payload_url = os.environ.get("APM3_PAYLOAD_URL", PAYLOAD_URL)
    payload_rev = os.environ.get("APM3_PAYLOAD_REV", PAYLOAD_REV)
    payload_override = os.environ.get("APM3_PAYLOAD")
    Path("flatpak").mkdir(exist_ok=True)

    if not payload_override and not (payload_repo / "Cargo.toml").is_file():
        cache = Path(
            os.environ.get("XDG_CACHE_HOME") or (Path.home() / ".cache")
        ) / "apm3-linux" / "payload-src"
        payload_repo = cache
        payload_repo.parent.mkdir(parents=True, exist_ok=True)
        if not (payload_repo / "Cargo.toml").is_file():
            say(f"cloning the payload repository ({payload_url})...")
            status = run_quiet(
                ["git", "clone", "-q", payload_url, str(payload_repo)]
            )
            if status != 0:
                say(f"warning: could not clone {payload_url}")
        if (payload_repo / "Cargo.toml").is_file():
            if run_quiet(
                ["git", "-C", str(payload_repo), "cat-file", "-e", f"{payload_rev}:README.md"]
            ) != 0:
                run_quiet(["git", "-C", str(payload_repo), "fetch", "-q", "origin"])
            if run_quiet(
                ["git", "-C", str(payload_repo), "checkout", "-q", "--detach", payload_rev]
            ) != 0:
                say(f"warning: no revision {payload_rev} in the payload clone; using origin/master")
                run_quiet(
                    ["git", "-C", str(payload_repo), "checkout", "-q", "--detach", "origin/master"]
                )

    if payload_override:
        try:
            shutil.copy2(payload_override, "flatpak/wal_apm3.dll")
            payload_x64 = os.environ.get("APM3_PAYLOAD_X64")
            if payload_x64:
                shutil.copy2(payload_x64, "flatpak/wal_apm3_x64.dll")
            elif not Path("flatpak/wal_apm3_x64.dll").is_file():
                say("error: APM3_PAYLOAD is set without APM3_PAYLOAD_X64 (the Flatpak ships both)")
                raise SystemExit(1)
        except OSError as exc:
            say(f"error: copying the payload: {exc}")
            raise SystemExit(1)
        return

    if (payload_repo / "Cargo.toml").is_file():
        if not which("i686-w64-mingw32-gcc") or not which("x86_64-w64-mingw32-gcc"):
            say(
                "error: mingw is missing: "
                f"{pkg_hint('mingw32-gcc', 'mingw32-binutils', 'mingw64-gcc', 'mingw64-binutils')}"
            )
            raise SystemExit(1)
        for target in ("i686-pc-windows-gnu", "x86_64-pc-windows-gnu"):
            args = [
                "cargo",
                "build",
                "--release",
                "--target",
                target,
                "-p",
                "wal-payload-apm3",
            ]
            if VERBOSE:
                status = run_quiet(args, cwd=payload_repo)
            else:
                try:
                    with LOG.open("a") as log:
                        status = subprocess.run(
                            args,
                            cwd=payload_repo,
                            stdout=log,
                            stderr=subprocess.STDOUT,
                        ).returncode
                except OSError as exc:
                    status = 1
                    say(f"payload build ({target}) could not start: {exc}")
            if status != 0:
                if VERBOSE:
                    say(f"payload build ({target}) failed")
                else:
                    say(f"payload build ({target}) failed; last lines of the build log:")
                    tail_log(30)
                raise SystemExit(1)
        try:
            shutil.copy2(
                payload_repo / "target" / "i686-pc-windows-gnu" / "release" / "wal_apm3.dll",
                "flatpak/wal_apm3.dll",
            )
            shutil.copy2(
                payload_repo / "target" / "x86_64-pc-windows-gnu" / "release" / "wal_apm3.dll",
                "flatpak/wal_apm3_x64.dll",
            )
        except OSError as exc:
            say(f"error: copying the built payload: {exc}")
            raise SystemExit(1)
        return

    if Path("flatpak/wal_apm3.dll").is_file() and Path("flatpak/wal_apm3_x64.dll").is_file():
        say("using the existing flatpak/wal_apm3*.dll (no payload repository beside this one)")
        return
    say(f"error: payload repository not found at {payload_repo}")
    say("  set APM3_PAYLOAD=/path/to/wal_apm3.dll (and APM3_PAYLOAD_X64) or APM3_PAYLOAD_REPO")
    raise SystemExit(1)


def manifest_modules() -> list[str]:
    try:
        lines = Path(MANIFEST).read_text(errors="replace").splitlines()
    except OSError:
        return []
    modules = []
    for line in lines:
        match = re.match(r"^  - name:\s*(\S+)", line)
        if match:
            modules.append(match.group(1))
    return modules


def build_flatpak(on_module=None) -> None:
    clean = ["--force-clean"]
    if CLEAN:
        clean.append("--disable-cache")
    command = [
        "flatpak-builder",
        *clean,
        "--disable-rofiles-fuse",
        "--ccache",
        f"--repo={Path('repo').resolve()}",
        "build-dir",
        MANIFEST,
    ]

    if VERBOSE:
        say(f"building {APP_ID} (apm3 + payload)...")
        run_checked(command)
        if on_module:
            on_module("wine", "dxvk")
            on_module("dxvk", None)
        return

    modules = manifest_modules()
    total = len(modules)
    with LOG.open("a") as log:
        process = subprocess.Popen(
            command, stdout=log, stderr=subprocess.STDOUT
        )
        last_module = ""
        if sys.stderr.isatty():
            start = time.monotonic()
            while process.poll() is None:
                module = ""
                try:
                    text = LOG.read_text(errors="replace")
                    matches = re.findall(r"Building module ([^ \n]+)", text)
                    if matches:
                        module = matches[-1]
                except OSError:
                    pass
                if module and module != last_module:
                    if last_module and on_module:
                        on_module(last_module, module)
                    last_module = module
                index = modules.index(module) + 1 if module in modules else 0
                elapsed = int(time.monotonic() - start)
                print(
                    f"\r\033[K  [{elapsed // 60:02d}:{elapsed % 60:02d}] "
                    f"module {index}/{total}: {module or 'starting'}",
                    end="",
                    file=sys.stderr,
                    flush=True,
                )
                time.sleep(2)
            print("\r\033[K", end="", file=sys.stderr)
            sys.stderr.flush()
        status = process.wait()
        if status == 0 and on_module and last_module:
            on_module(last_module, None)
    if status != 0:
        say("build failed; last 40 lines of the build log:")
        tail_log(40)
        raise SystemExit(status)


def install_flatpak() -> None:
    repo_uri = Path("repo").resolve().as_uri()
    run_or_fail(
        [
            "flatpak",
            "remote-add",
            "--user",
            "--if-not-exists",
            "--no-gpg-verify",
            "--no-use-for-deps",
            LOCAL_REMOTE,
            repo_uri,
        ]
    )
    run_quiet(["flatpak", "remote-modify", "--user", "--enable", LOCAL_REMOTE])
    run_or_fail(
        [
            "flatpak",
            "install",
            "--user",
            "--reinstall",
            "--noninteractive",
            "--no-deps",
            LOCAL_REMOTE,
            f"{APP_ID}//stable",
        ]
    )
    run_quiet(["flatpak", "remote-modify", "--user", "--disable", LOCAL_REMOTE])

    exports = (
        Path(os.environ.get("XDG_DATA_HOME") or (Path.home() / ".local" / "share"))
        / "flatpak"
        / "exports"
    )
    entry = exports / "share" / "applications" / f"{APP_ID}.desktop"
    icon = exports / "share" / "icons" / "hicolor" / "scalable" / "apps" / f"{APP_ID}.svg"
    if entry.is_file() and icon.is_file():
        if which("update-desktop-database"):
            subprocess.run(
                ["update-desktop-database", str(exports / "share" / "applications")],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                check=False,
            )
        if which("gtk-update-icon-cache"):
            subprocess.run(
                ["gtk-update-icon-cache", "-q", "-t", str(exports / "share" / "icons" / "hicolor")],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                check=False,
            )
    else:
        say(f"warning: Flatpak did not export {APP_ID}.desktop / {APP_ID}.svg")
    if DEBUG:
        run_quiet(
            [
                "flatpak",
                "install",
                "--user",
                "--reinstall",
                "--noninteractive",
                "--no-deps",
                LOCAL_REMOTE,
                f"{APP_ID}.Debug//stable",
            ]
        )


def main(argv: list[str]) -> int:
    global LOG
    parsed = parse_args(argv)
    if parsed >= 0:
        return parsed
    os.chdir(Path(__file__).resolve().parent)
    os.environ["PATH"] = f"{Path.home() / '.cargo' / 'bin'}:{os.environ.get('PATH', '')}"
    os.environ["APM3_VERBOSE"] = "1" if VERBOSE else "0"
    os.environ["GIT_CONFIG_COUNT"] = "1"
    os.environ["GIT_CONFIG_KEY_0"] = "advice.defaultBranchName"
    os.environ["GIT_CONFIG_VALUE_0"] = "false"

    try:
        LOG.write_text("")
    except OSError:
        LOG = Path("/tmp/apm3-build.log")
        try:
            LOG.write_text("")
        except OSError:
            pass
    atexit.register(lambda: LOG.unlink(missing_ok=True))

    toolbox_reexec(argv)
    ensure_tools()
    done_step("Flatpak tools ready (flatpak, flatpak-builder)")

    ensure_system_flathub()
    done_step("System Flathub remote ready")
    for ref in (
        f"org.freedesktop.Platform//{FREEDESKTOP_VERSION}",
        f"org.freedesktop.Sdk//{FREEDESKTOP_VERSION}",
        f"org.freedesktop.Platform.GL.default//{FREEDESKTOP_VERSION}",
        f"org.gnome.Platform//{RUNTIME_VERSION}",
        f"org.gnome.Sdk//{RUNTIME_VERSION}",
        f"org.freedesktop.Sdk.Extension.rust-stable//{FREEDESKTOP_VERSION}",
    ):
        install_ref(ref)
    done_step("GNOME runtime and SDK ready")

    prepare_payload()
    done_step("APM3 payload built (the DLL the game loads)")

    seen = {"wine": False}

    def module_done(previous, _current) -> None:
        # Wine is the module just before DXVK: print it as soon as it is done.
        if previous == "wine" and not seen["wine"]:
            done_step("Wine ready")
            seen["wine"] = True

    build_flatpak(module_done)
    if not seen["wine"]:
        done_step("Wine ready")
    done_step("DXVK ready")
    done_step("Flatpak built")
    install_flatpak()
    done_step(f"Flatpak installed ({APP_ID})")
    say()
    say("start the launcher inside the sandbox:")
    say(f"  flatpak run {APP_ID}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
