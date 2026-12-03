#!/usr/bin/env python3
"""Build and install apm3-linux as a self-contained Flatpak.

    ./build.py [--verbose] [--clean] [--debug] [--toolbox|--distrobox]

The script:
  1. installs flatpak / flatpak-builder if missing;
  2. prefers the system Flathub remote and installs the freedesktop base,
     GL extension and GNOME runtime/SDK 51 into the system installation
     (user only when there is no system remote);
  3. builds the APM3 payload (x86 and x64) from the Rust source in
     src/apm3/payload/ (in this repository; APM3_PAYLOAD_REPO points at a live
     fork checkout while developing), or uses APM3_PAYLOAD / APM3_PAYLOAD_X64;
  4. runs flatpak-builder and installs the app per-user from a local remote.

No game is embedded: the Flatpak is a general APM3 loader, and the launcher
finds the games in ~/Downloads / ~/Documents (or a path) and plays them.

By default it prints one short line per finished phase (1/8 ... 8/8); the
tools' output goes to a tmpfs file (XDG_RUNTIME_DIR) that is deleted on exit.
--verbose streams the whole build output instead.

--clean ignores the module cache (a full rebuild).
--debug also installs the .Debug runtime (gdb symbols); not needed to play.

Any Wayland desktop with Flatpak works. The build runs in a rootless
`fedora-apm3-build` container (Fedora 45): Fedora atomic editions (Silverblue,
Kinoite, Bazzite) always use toolbox; on Fedora Workstation and any other
distribution it uses whichever of toolbox/distrobox is installed, asks when
both are, and offers to install one with the distribution's package manager
when neither is. `--toolbox`/`--distrobox` (or APM3_BUILD_BACKEND) force the
choice, and APM3_BUILD_BACKEND=native uses the host toolchain.
"""

from __future__ import annotations

import atexit
import os
import re
import shlex
import shutil
import subprocess
import sys
import time
from pathlib import Path

APP_ID = "io.github.nicobm.Apm3Linux"
MANIFEST = f"{APP_ID}.yml"
# Build-time endpoint only (the app has no network permission): the Flathub
# repository, used to install the runtime/SDK at build time.
FLATHUB_REPO = "https://flathub.org/repo/flathub.flatpakrepo"
# GNOME 51 is based on freedesktop 26.08 (base runtime, SDK and GL extension).
RUNTIME_VERSION = "51"
FREEDESKTOP_VERSION = "26.08"
LOCAL_REMOTE = "apm3-local"

VERBOSE = False
CLEAN = False
DEBUG = False
STEP = 0
STEPS = 8
LOG = Path(
    os.environ.get("XDG_RUNTIME_DIR") or "/dev/shm"
) / "fedora-apm3-build.log"

# Refs flatpak-builder needs, installed in the system Flatpak installation
# (user installation only when no system remote exists).
# (~/.local/share/flatpak, shared by the host and the build container).
BUILD_REFS = (
    f"org.freedesktop.Platform//{FREEDESKTOP_VERSION}",
    f"org.freedesktop.Sdk//{FREEDESKTOP_VERSION}",
    f"org.freedesktop.Platform.GL.default//{FREEDESKTOP_VERSION}",
    f"org.gnome.Platform//{RUNTIME_VERSION}",
    f"org.gnome.Sdk//{RUNTIME_VERSION}",
    f"org.freedesktop.Sdk.Extension.rust-stable//{FREEDESKTOP_VERSION}",
)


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


def run_quiet(
    args: list[str], cwd: Path | None = None, env: dict[str, str] | None = None
) -> int:
    """Run a command quietly (append to LOG), or visibly with --verbose."""
    if VERBOSE:
        try:
            return subprocess.run(args, cwd=cwd, env=env).returncode
        except FileNotFoundError:
            say(f"command not found: {args[0]}")
            return 127
    try:
        with LOG.open("a") as log:
            return subprocess.run(
                args, cwd=cwd, env=env, stdout=log, stderr=subprocess.STDOUT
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


def run_checked(args: list[str], env: dict[str, str] | None = None) -> None:
    """Run a visible command (Flatpak operations) and stop on failure."""
    try:
        status = subprocess.run(args, env=env).returncode
    except FileNotFoundError:
        say(f"command not found: {args[0]}")
        raise SystemExit(127)
    if status != 0:
        raise SystemExit(status)


def which(name: str) -> bool:
    return shutil.which(name) is not None


def system_flatpak_cmd(*args: str) -> list[str]:
    """A system Flathub operation; inside a container it runs through sudo."""
    command = ["flatpak", *args]
    if in_container() and which("sudo"):
        return ["sudo", *command]
    return command


def flatpak_remotes(user: bool = True, show_disabled: bool = False) -> list[str]:
    args = ["flatpak", "remotes"]
    args.append("--user" if user else "--system")
    args.append("--columns=name")
    if show_disabled:
        args.insert(2, "--show-disabled")
    try:
        result = subprocess.run(
            args, capture_output=True, text=True, check=False
        )
    except OSError:
        return []
    return result.stdout.splitlines()


def _flatpak_installed(ref: str, scope: str) -> bool:
    args = ["flatpak", "info", scope, ref] if scope else ["flatpak", "info", ref]
    try:
        return subprocess.run(
            args, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=False
        ).returncode == 0
    except OSError:
        return False


def install_ref(ref: str) -> None:
    # Prefer the system installation (the system Flathub remote on Silverblue).
    # A ref already present in the user installation must not stop a system
    # install: the user copy may come from an older build.
    if _flatpak_installed(ref, "--system"):
        return
    if "flathub" in flatpak_remotes(user=False):
        say(f"installing {ref} into the system Flatpak installation...")
        status = run_quiet(
            system_flatpak_cmd("install", "--system", "-y", "flathub", ref)
        )
        if status == 0:
            if _flatpak_installed(ref, "--user"):
                say(
                    f"note: {ref} also exists in the user installation; "
                    f"remove the old copy with: flatpak uninstall --user {ref}"
                )
            return
        say(f"error: {ref} could not be installed in the system installation")
        say("  the system Flathub remote is present; not falling back to a user remote")
        tail_log(30)
        raise SystemExit(1)
    if _flatpak_installed(ref, "--user"):
        return
    ensure_user_flathub()
    say(f"installing {ref} into the user Flatpak installation...")
    run_checked(["flatpak", "install", "--user", "-y", "flathub", ref])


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
            f"toolbox run -c fedora-apm3-build -- {Path(__file__).resolve()}"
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
        elif arg in ("--toolbox", "--distrobox"):
            os.environ["APM3_BUILD_BACKEND"] = arg[2:]
        elif arg.startswith("--backend="):
            value = arg.split("=", 1)[1].strip().lower()
            if value not in ("toolbox", "distrobox", "native"):
                say(f"unknown backend: {value} (use toolbox, distrobox or native)")
                return 2
            os.environ["APM3_BUILD_BACKEND"] = value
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


BASE_IMAGE = "registry.fedoraproject.org/fedora-toolbox:45"
BUILD_IMAGE = "fedora-apm3-build"


def in_toolbox() -> bool:
    return Path("/run/.toolboxenv").exists()


def in_container() -> bool:
    return (
        in_toolbox()
        or os.environ.get("APM3_BUILD_CONTAINER") in ("toolbox", "distrobox")
        or Path("/run/.containerenv").exists()
    )


def is_fedora() -> bool:
    if Path("/etc/fedora-release").exists():
        return True
    try:
        for line in Path("/etc/os-release").read_text().splitlines():
            if line.strip() == "ID=fedora":
                return True
    except OSError:
        pass
    return False


def is_fedora_atomic() -> bool:
    """Silverblue, Kinoite, Bazzite and other rpm-ostree Fedora editions."""
    if not is_fedora():
        return False
    if Path("/run/ostree-booted").exists():
        return True
    try:
        for line in Path("/etc/os-release").read_text().splitlines():
            if line.startswith("VARIANT_ID="):
                variant = line.split("=", 1)[1].strip().strip('"')
                return variant in (
                    "silverblue",
                    "kinoite",
                    "sericea",
                    "onyx",
                    "bazzite",
                )
    except OSError:
        pass
    return False


def sudo_cmd() -> list[str]:
    if os.geteuid() == 0 or not which("sudo"):
        return []
    return ["sudo"]


def package_manager() -> list[str] | None:
    if which("dnf"):
        return ["dnf", "install", "-y"]
    if which("apt"):
        return ["apt", "install", "-y"]
    if which("pacman"):
        return ["pacman", "-S", "--noconfirm"]
    if which("zypper"):
        return ["zypper", "install", "-y"]
    if which("apk"):
        return ["apk", "add"]
    if which("xbps-install"):
        return ["xbps-install", "-Sy"]
    return None


def toolbox_install_command() -> list[str]:
    if which("rpm-ostree"):
        # Fedora atomic: packages are layered into the deployment (reboot).
        return [*sudo_cmd(), "rpm-ostree", "install", "toolbox"]
    manager = package_manager() or ["dnf", "install", "-y"]
    return [*sudo_cmd(), *manager, "toolbox", "podman"]


def distrobox_install_command() -> list[str] | None:
    manager = package_manager()
    if manager:
        return [*sudo_cmd(), *manager, "distrobox", "podman"]
    return None


def prompt_choice(
    title: str, options: list[tuple[str, str]], default: int = 1
) -> int:
    """Print a numbered menu and return the 1-based choice."""
    print()
    print(title)
    for index, (label, detail) in enumerate(options, 1):
        suffix = f"  -- {detail}" if detail else ""
        marker = "  (default)" if index == default else ""
        print(f"  {index}) {label}{suffix}{marker}")
    while True:
        try:
            answer = input(f"Select 1-{len(options)} [{default}]: ").strip()
        except EOFError:
            print()
            return default
        if not answer:
            return default
        if answer.isdigit() and 1 <= int(answer) <= len(options):
            return int(answer)
        print(f"  enter a number from 1 to {len(options)}")


def install_backend() -> str:
    """Offer to install toolbox or distrobox with the distro's package manager."""
    options: list[tuple[str, str, str | None, list[str] | None, bool]] = []
    # (label, detail, backend, command, needs_reboot)

    if is_fedora_atomic():
        cmd = toolbox_install_command()
        options.append(
            (
                "toolbox",
                f"{shlex.join(cmd)}  (reboot required)",
                "toolbox",
                cmd,
                True,
            )
        )
    elif is_fedora():
        cmd = toolbox_install_command()
        options.append(("toolbox", shlex.join(cmd), "toolbox", cmd, False))
        cmd = distrobox_install_command()
        if cmd:
            options.append(("distrobox", shlex.join(cmd), "distrobox", cmd, False))
    else:
        cmd = distrobox_install_command()
        if cmd:
            options.append(("distrobox", shlex.join(cmd), "distrobox", cmd, False))
        else:
            say("no supported package manager found.")
            say("install distrobox manually and put it on PATH")
            say("put it on PATH and run build.py again, or use APM3_BUILD_BACKEND=native.")
            raise SystemExit(1)

    options.append(("quit", "", None, None, False))

    say("neither toolbox nor distrobox is installed.")
    if not sys.stdin.isatty():
        say("install one of these and run build.py again, or use the host toolchain:")
        for label, detail, backend, _cmd, _reboot in options:
            if backend:
                say(f"  {label}: {detail}")
        say("  APM3_BUILD_BACKEND=native python3 build.py")
        raise SystemExit(1)

    choice = prompt_choice(
        "Which environment should build.py install?",
        [(label, detail) for label, detail, _backend, _cmd, _reboot in options],
        default=1,
    )
    label, _detail, backend, cmd, reboot = options[choice - 1]
    if backend is None or cmd is None:
        say("aborted.")
        raise SystemExit(1)

    say(f"installing {label} with the system package manager...")
    run_checked(cmd)
    if reboot:
        say("toolbox was layered into the system; reboot and run build.py again.")
        raise SystemExit(0)
    if not which(backend):
        say(f"error: {backend} is still not on PATH after the install")
        raise SystemExit(1)
    return backend


def build_backend() -> str:
    requested = os.environ.get("APM3_BUILD_BACKEND", "auto").strip().lower()
    if requested in ("toolbox", "distrobox", "native"):
        return requested

    # Atomic Fedora always uses toolbox: it is the supported way to get a
    # mutable Fedora 45 toolchain without layering packages on the host.
    if is_fedora_atomic():
        if which("toolbox"):
            return "toolbox"
        return install_backend()

    has_toolbox = which("toolbox")
    has_distrobox = which("distrobox")
    if has_toolbox and has_distrobox:
        default = 1 if is_fedora() else 2
        options = [
            ("toolbox", "Fedora build container"),
            ("distrobox", "rootless Fedora 45 container"),
        ]
        if sys.stdin.isatty():
            choice = prompt_choice(
                "Both toolbox and distrobox are installed:", options, default
            )
            return "toolbox" if choice == 1 else "distrobox"
        backend = "toolbox" if default == 1 else "distrobox"
        say(
            f"note: both toolbox and distrobox are installed; using {backend} "
            "(set APM3_BUILD_BACKEND or pass --toolbox/--distrobox to change it)"
        )
        return backend
    if has_toolbox:
        return "toolbox"
    if has_distrobox:
        return "distrobox"
    return install_backend()


def ensure_build_image() -> None:
    """Tag the Fedora 45 base image as fedora-apm3-build for toolbox/distrobox."""
    try:
        exists = subprocess.run(
            ["podman", "image", "exists", BUILD_IMAGE],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            check=False,
        ).returncode == 0
    except OSError:
        exists = False
    if exists:
        return
    say(f"preparing the {BUILD_IMAGE} image from {BASE_IMAGE}...")
    status = run_quiet(["podman", "pull", BASE_IMAGE])
    if status != 0:
        say(f"error: could not pull {BASE_IMAGE}")
        raise SystemExit(1)
    status = run_quiet(["podman", "tag", BASE_IMAGE, BUILD_IMAGE])
    if status != 0:
        say(f"error: could not tag the image as {BUILD_IMAGE}")
        raise SystemExit(1)


def ensure_host_system_refs() -> None:
    """Install the runtimes/SDK on the host before entering the container.

    On Silverblue the toolbox sees the host's /var/lib/flatpak but its rootless
    sudo cannot write there; the host can (polkit/root), and the refs are then
    visible to the container.
    """
    if not which("flatpak"):
        return
    if "flathub" not in flatpak_remotes(user=False):
        return
    for ref in BUILD_REFS:
        if _flatpak_installed(ref, "--system"):
            continue
        say(f"installing {ref} into the host system Flatpak installation...")
        run_checked(["flatpak", "install", "--system", "-y", "flathub", ref])


def toolbox_reexec(argv: list[str]) -> None:
    # The build runs inside a rootless container (toolbox or distrobox), both
    # from the same fedora-apm3-build image; build_backend() picks it.
    if in_container():
        return
    backend = build_backend()
    if backend in ("toolbox", "distrobox"):
        ensure_host_system_refs()
    if backend == "toolbox":
        if not which("toolbox"):
            say("error: the toolbox backend was selected but toolbox is not installed")
            say(f"  {pkg_hint('toolbox')}")
            raise SystemExit(1)
        try:
            listing = subprocess.run(
                ["toolbox", "list", "--containers"],
                capture_output=True,
                text=True,
                check=False,
            ).stdout
        except OSError:
            listing = ""
        if not re.search(r"\bfedora-apm3-build\b", listing):
            ensure_build_image()
            say("creating the fedora-apm3-build toolbox...")
            run_checked(
                [
                    "toolbox",
                    "create",
                    "--assumeyes",
                    "--image",
                    BUILD_IMAGE,
                    "fedora-apm3-build",
                ]
            )
        say("re-executing inside the fedora-apm3-build toolbox...")
        script = str(Path(__file__).resolve())
        os.environ["APM3_BUILD_CONTAINER"] = "toolbox"
        os.execvp(
            "toolbox",
            ["toolbox", "run", "-c", "fedora-apm3-build", "--", "python3", script, *argv],
        )
    if backend == "distrobox":
        if not which("distrobox"):
            say("error: the distrobox backend was selected but distrobox is not installed")
            say("  install it, pass --toolbox, or use APM3_BUILD_BACKEND=auto")
            say("  install distrobox, or pass --toolbox if toolbox is available")
            raise SystemExit(1)
        try:
            listing = subprocess.run(
                ["distrobox", "list"], capture_output=True, text=True, check=False
            ).stdout
        except OSError:
            listing = ""
        if not re.search(r"\bfedora-apm3-build\b", listing):
            ensure_build_image()
            say(f"creating the fedora-apm3-build distrobox ({BUILD_IMAGE})...")
            args = [
                "distrobox",
                "create",
                "--name",
                "fedora-apm3-build",
                "--image",
                os.environ.get("APM3_BUILD_IMAGE", BUILD_IMAGE),
                "--yes",
            ]
            status = run_quiet(args)
            if status != 0:
                # The Fedora toolbox image can report an rpm transaction error
                # during its own setup while still creating a usable container.
                exists = False
                for _ in range(10):
                    exists = subprocess.run(
                        ["podman", "container", "exists", "fedora-apm3-build"],
                        stdout=subprocess.DEVNULL,
                        stderr=subprocess.DEVNULL,
                        check=False,
                    ).returncode == 0
                    if exists:
                        break
                    time.sleep(1)
                if not exists:
                    check = subprocess.run(
                        ["distrobox", "list"],
                        capture_output=True,
                        text=True,
                        check=False,
                    ).stdout
                    exists = bool(re.search(r"\bfedora-apm3-build\b", check))
                if not exists:
                    say("error: distrobox could not create fedora-apm3-build")
                    raise SystemExit(1)
                say("warning: distrobox create reported an error; using the existing container")
        say("re-executing inside the fedora-apm3-build distrobox...")
        script = str(Path(__file__).resolve())
        os.environ["APM3_BUILD_CONTAINER"] = "distrobox"
        os.execvp(
            "distrobox",
            [
                "distrobox",
                "enter",
                "fedora-apm3-build",
                "--",
                "env",
                "APM3_BUILD_CONTAINER=distrobox",
                "python3",
                script,
                *argv,
            ],
        )
    # native: use the host toolchain; ensure_tools() reports what is missing.


def ensure_tools() -> None:
    if which("flatpak") and which("flatpak-builder"):
        return
    if in_container() and which("sudo") and which("dnf"):
        say("installing flatpak and flatpak-builder in the toolbox...")
        run_checked(["sudo", "dnf", "install", "-y", "flatpak", "flatpak-builder"])
        return
    if not which("flatpak"):
        say(f"error: flatpak is not installed: {pkg_hint('flatpak', 'flatpak-builder')}")
        raise SystemExit(1)
    say(f"error: flatpak-builder is not installed: {pkg_hint('flatpak-builder')}")
    raise SystemExit(1)


RUST_TARGETS = ("i686-pc-windows-gnu", "x86_64-pc-windows-gnu")


def ensure_rust_targets() -> None:
    """The host's Rust can build the payload; make sure the Windows targets exist."""
    if not which("rustup"):
        return
    try:
        installed = subprocess.run(
            ["rustup", "target", "list", "--installed"],
            capture_output=True,
            text=True,
            check=False,
        ).stdout.split()
    except OSError:
        return
    missing = [target for target in RUST_TARGETS if target not in installed]
    if missing:
        say(f"adding the Rust targets {', '.join(missing)}...")
        run_checked(["rustup", "target", "add", *missing])


def rust_targets_installed() -> bool:
    if not which("rustc"):
        return False
    try:
        sysroot = subprocess.run(
            ["rustc", "--print", "sysroot"],
            capture_output=True,
            text=True,
            check=False,
        ).stdout.strip()
    except OSError:
        return False
    if not sysroot:
        return False
    base = Path(sysroot) / "lib" / "rustlib"
    return all((base / target).is_dir() for target in RUST_TARGETS)


def install_rust() -> None:
    """Install Rust/Cargo and the Windows targets inside the container."""
    say("installing Rust/Cargo and the Windows GNU targets in the container...")
    # Fedora ships cargo, rustc and both Windows GNU standard libraries:
    # no rustup download and no host ~/.cargo/~/.rustup change.
    if which("sudo") and which("dnf"):
        status = run_quiet(
            [
                "sudo",
                "dnf",
                "install",
                "-y",
                "cargo",
                "rust",
                "rust-std-static-i686-pc-windows-gnu",
                "rust-std-static-x86_64-pc-windows-gnu",
            ]
        )
        if status == 0 and which("cargo") and rust_targets_installed():
            return

    # Other images: rustup in the container, with the toolchain under /var/tmp.
    if not which("rustup"):
        if not (which("sudo") and which("dnf")):
            say("error: Rust/Cargo is not available and dnf cannot install it")
            say("  install Rust/rustup with the i686-pc-windows-gnu and x86_64-pc-windows-gnu targets")
            raise SystemExit(1)
        run_checked(["sudo", "dnf", "install", "-y", "rustup"])
    if not which("rustup"):
        say("error: the rustup package did not provide the rustup command")
        raise SystemExit(1)

    rustup_home = Path("/var/tmp/apm3-rustup")
    cargo_home = Path("/var/tmp/apm3-cargo")
    env = dict(os.environ)
    env["RUSTUP_HOME"] = str(rustup_home)
    env["CARGO_HOME"] = str(cargo_home)
    env["PATH"] = f"{cargo_home / 'bin'}:{env.get('PATH', '')}"
    run_checked(
        ["rustup", "toolchain", "install", "stable", "--profile", "minimal", "--no-self-update"],
        env=env,
    )
    run_checked(["rustup", "default", "stable"], env=env)
    run_checked(["rustup", "target", "add", *RUST_TARGETS], env=env)
    os.environ.update(
        {
            "RUSTUP_HOME": str(rustup_home),
            "CARGO_HOME": str(cargo_home),
            "PATH": env["PATH"],
        }
    )


def ensure_payload_tools() -> None:
    """flatpak-builder and the mingw-w64 C/C++ payload toolchain (in a toolbox)."""
    if not in_container():
        return
    cargo_bin = Path.home() / ".cargo" / "bin"
    if (cargo_bin / "cargo").is_file() and str(cargo_bin) not in os.environ.get("PATH", "").split(":"):
        os.environ["PATH"] = f"{cargo_bin}:{os.environ.get('PATH', '')}"
    missing = [
        tool
        for tool in (
            "i686-w64-mingw32-gcc",
            "i686-w64-mingw32-g++",
            "x86_64-w64-mingw32-gcc",
            "x86_64-w64-mingw32-g++",
        )
        if not which(tool)
    ]
    # Rust build scripts and proc-macros are linked for the host too.
    if not which("cc") and not which("gcc"):
        missing.append("cc")
    if missing and which("sudo") and which("dnf"):
        say("installing the mingw-w64 and host build toolchain in the toolbox...")
        run_checked(
            [
                "sudo",
                "dnf",
                "install",
                "-y",
                "gcc",
                "gcc-c++",
                "make",
                "mingw32-gcc",
                "mingw32-gcc-c++",
                "mingw32-binutils",
                "mingw64-gcc",
                "mingw64-gcc-c++",
                "mingw64-binutils",
            ]
        )
    if which("cargo"):
        ensure_rust_targets()
    else:
        install_rust()


def ensure_system_flathub() -> bool:
    """Prefer the system Flathub remote (Silverblue's), adding/enabling it."""
    if "flathub" in flatpak_remotes(user=False):
        return True
    if "flathub" in flatpak_remotes(user=False, show_disabled=True):
        say("enabling the system Flathub remote...")
        status = run_quiet(
            system_flatpak_cmd("remote-modify", "--system", "--enable", "flathub")
        )
        return status == 0
    say("adding the system Flathub remote...")
    status = run_quiet(
        system_flatpak_cmd(
            "remote-add",
            "--if-not-exists",
            "--system",
            "flathub",
            FLATHUB_REPO,
        )
    )
    return status == 0


def ensure_user_flathub() -> None:
    enabled = flatpak_remotes(user=True)
    disabled = flatpak_remotes(user=True, show_disabled=True)
    if "flathub" in enabled:
        return
    if "flathub" in disabled:
        say("enabling the user Flathub remote...")
        run_checked(["flatpak", "remote-modify", "--user", "--enable", "flathub"])
        return
    say("adding the user Flathub remote...")
    run_checked(
        [
            "flatpak",
            "remote-add",
            "--user",
            "--if-not-exists",
            "flathub",
            FLATHUB_REPO,
        ]
    )


def ensure_flathub_remote() -> None:
    # On Silverblue the system Flathub remote is the host's: use it for the
    # runtimes/SDK. Only fall back to the user installation when there is no
    # usable system remote.
    if not ensure_system_flathub():
        say("warning: no system Flathub remote; using the user installation")
        ensure_user_flathub()


def prepare_payload() -> None:
    # The Rust payload is part of this repository (src/apm3/payload/). It is
    # based on aderumier/windowsarcadeloader (attribution only; not needed to
    # build). APM3_PAYLOAD_REPO points at a live fork checkout while
    # developing, and APM3_PAYLOAD / APM3_PAYLOAD_X64 skip the build.
    root = Path(__file__).resolve().parent
    payload_repo = Path(
        os.environ.get(
            "APM3_PAYLOAD_REPO",
            root / "src" / "apm3" / "payload",
        )
    )
    payload_override = os.environ.get("APM3_PAYLOAD")
    dist_dir = root / "src" / "apm3" / "payload" / "dist"
    dist_dir.mkdir(parents=True, exist_ok=True)

    if payload_override:
        try:
            source = Path(payload_override).resolve()
            destination = (dist_dir / "wal_apm3.dll").resolve()
            if source != destination:
                shutil.copy2(source, destination)
            payload_x64 = os.environ.get("APM3_PAYLOAD_X64")
            if payload_x64:
                source_x64 = Path(payload_x64).resolve()
                destination_x64 = (dist_dir / "wal_apm3_x64.dll").resolve()
                if source_x64 != destination_x64:
                    shutil.copy2(source_x64, destination_x64)
            elif not (dist_dir / "wal_apm3_x64.dll").is_file():
                say("error: APM3_PAYLOAD is set without APM3_PAYLOAD_X64 (the Flatpak ships both)")
                raise SystemExit(1)
        except OSError as exc:
            say(f"error: copying the payload: {exc}")
            raise SystemExit(1)
        return

    if (payload_repo / "Cargo.toml").is_file():
        if (
            not which("i686-w64-mingw32-gcc")
            or not which("x86_64-w64-mingw32-gcc")
            or not which("i686-w64-mingw32-g++")
            or not which("x86_64-w64-mingw32-g++")
            or not which("i686-w64-mingw32-dlltool")
        ):
            say(
                "error: the mingw-w64 C and C++ compilers are missing: "
                f"{pkg_hint('mingw32-gcc', 'mingw32-gcc-c++', 'mingw32-binutils', 'mingw64-gcc', 'mingw64-gcc-c++', 'mingw64-binutils')}"
            )
            raise SystemExit(1)
        # The 32-bit D3DX9 import library is generated here, not from build.rs:
        # the build script only links it, so the payload build has no process
        # execution of its own. Wine's @8 alias is a stub; the .def maps the
        # decorated symbols to the undecorated exports of d3dx9_36.dll.
        d3dx_def = payload_repo / "crates" / "payload-apm3" / "d3dx9_36.def"
        d3dx_dir = payload_repo / "target" / "d3dx9_36"
        d3dx_dir.mkdir(parents=True, exist_ok=True)
        d3dx_lib = d3dx_dir / "libwal_d3dx9_36.a"
        if not d3dx_def.is_file():
            say(f"error: missing {d3dx_def}")
            raise SystemExit(1)
        if (
            not d3dx_lib.is_file()
            or d3dx_def.stat().st_mtime_ns > d3dx_lib.stat().st_mtime_ns
        ):
            status = run_quiet(
                [
                    "i686-w64-mingw32-dlltool",
                    "-k",
                    "-d",
                    str(d3dx_def),
                    "-l",
                    str(d3dx_lib),
                ]
            )
            if status != 0:
                say("error: could not generate the 32-bit D3DX9 import library")
                raise SystemExit(1)
        linker = root / "src" / "tools" / "mingw-static-link.py"
        say("building the APM3 payload (the first build compiles librashader's C++ shader compiler)...")
        for target in ("i686-pc-windows-gnu", "x86_64-pc-windows-gnu"):
            # librashader's C++ runtime (glslang/SPIRV-Cross) is linked statically:
            # no libstdc++-6.dll has to be shipped beside the payload.
            env = dict(os.environ)
            env["WAL_D3DX9_IMPORT_LIB"] = str(d3dx_lib)
            env["WAL_MINGW_CC"] = (
                "i686-w64-mingw32-gcc"
                if target.startswith("i686")
                else "x86_64-w64-mingw32-gcc"
            )
            env[
                f"CARGO_TARGET_{target.upper().replace('-', '_')}_LINKER"
            ] = str(linker)
            args = [
                "cargo",
                "build",
                "--release",
                "--jobs",
                os.environ.get("APM3_BUILD_JOBS", "2"),
                "--target",
                target,
                "-p",
                "wal-payload-apm3",
            ]
            say(f"  {target}...")
            status = run_quiet(args, cwd=payload_repo, env=env)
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
                dist_dir / "wal_apm3.dll",
            )
            shutil.copy2(
                payload_repo / "target" / "x86_64-pc-windows-gnu" / "release" / "wal_apm3.dll",
                dist_dir / "wal_apm3_x64.dll",
            )
        except OSError as exc:
            say(f"error: copying the built payload: {exc}")
            raise SystemExit(1)
        return

    if (dist_dir / "wal_apm3.dll").is_file() and (dist_dir / "wal_apm3_x64.dll").is_file():
        say("using the existing src/apm3/payload/dist/wal_apm3*.dll (payload source not found)")
        return
    say(f"error: payload source not found at {payload_repo}")
    say("  restore src/apm3/payload/ or set APM3_PAYLOAD=/path/to/wal_apm3.dll (and APM3_PAYLOAD_X64)")
    raise SystemExit(1)


def prepare_xinput_stub() -> None:
    """Build the XInput stub the Flatpak installs (x86 and x64).

    The game imports XINPUT1_3.dll; Wine's XInput makes it switch to a
    gamepad mode in which it ignores the keyboard and the APM3 switches.
    The stub reports no controller, so the APM3 path (keyboard + hostd's
    gamepad) stays in charge. It is a no_std Rust cdylib, built with the same
    Windows targets as the payload.
    """
    root = Path(__file__).resolve().parent
    crate = root / "src" / "apm3" / "xinput-stub"
    dist = crate / "dist"
    dist.mkdir(parents=True, exist_ok=True)
    definition = crate / "XINPUT1_3.def"
    source = crate / "src" / "lib.rs"
    outputs = {
        "i686-pc-windows-gnu": dist / "XINPUT1_3_x86.dll",
        "x86_64-pc-windows-gnu": dist / "XINPUT1_3_x64.dll",
    }
    try:
        stamp = max(source.stat().st_mtime_ns, definition.stat().st_mtime_ns)
        if all(
            output.is_file() and output.stat().st_mtime_ns >= stamp
            for output in outputs.values()
        ):
            return
    except OSError:
        pass
    if not which("cargo"):
        say("error: cargo is needed to build the XInput stub (set APM3_PAYLOAD?)")
        raise SystemExit(1)
    # Cargo does not track the .def file (it only sees its path in RUSTFLAGS),
    # so a changed ordinal table would reuse the old DLL. The crate has no
    # dependencies; rebuilding it is a fraction of a second.
    shutil.rmtree(crate / "target", ignore_errors=True)
    for target, output in outputs.items():
        env = dict(os.environ)
        flags = env.get("RUSTFLAGS", "").strip()
        # Pin XInputGetStateEx (the guide-button variant) at ordinal 100, as
        # the real xinput1_3 does; some games import it by ordinal.
        env["RUSTFLAGS"] = f"{flags} -C link-arg={definition}".strip()
        args = [
            "cargo",
            "build",
            "--release",
            "--offline",
            "--manifest-path",
            str(crate / "Cargo.toml"),
            "--target",
            target,
        ]
        if run_quiet(args, env=env) != 0:
            say(f"error: could not build the XInput stub for {target}")
            raise SystemExit(1)
        try:
            shutil.copy2(
                crate / "target" / target / "release" / "xinput_stub.dll",
                output,
            )
        except OSError as exc:
            say(f"error: copying the XInput stub: {exc}")
            raise SystemExit(1)


def build_flatpak(on_module=None) -> None:
    # flatpak-builder calls every module a "build"; Wine and DXVK are just
    # downloaded and unpacked, and the shader preset is embedded from the
    # manifest. Show what each module really does in the progress line.
    module_progress = {
        "apm3-hostd": "building apm3-hostd",
        "apm3": "installing the Python host",
        "apm3-gui": "installing the GTK4 launcher",
        "apm3-payload": "installing the payload DLLs",
        "apm3-shaders": "installing the CRT shader",
        "wine": "installing Wine",
        "dxvk": "installing DXVK",
    }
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

    build_env = dict(os.environ)
    build_env["LC_ALL"] = "C"
    build_env["LANG"] = "C"
    if VERBOSE:
        say("building the Flatpak (Wine and DXVK are installed)...")
        run_checked(command, env=build_env)
        if on_module:
            on_module("wine", "dxvk")
            on_module("dxvk", None)
        return

    say("building the Flatpak (the first build downloads Wine/DXVK and builds apm3-hostd)...")
    with LOG.open("a") as log:
        process = subprocess.Popen(
            command, stdout=log, stderr=subprocess.STDOUT, env=build_env
        )
        last_module = ""
        if sys.stderr.isatty():
            start = time.monotonic()
            while process.poll() is None:
                module = ""
                last_line = ""
                try:
                    text = LOG.read_text(errors="replace")
                    matches = re.findall(r"Building module ([^ \n]+)", text)
                    if matches:
                        module = matches[-1]
                    lines = [line.strip() for line in text.splitlines() if line.strip()]
                    if lines:
                        last_line = lines[-1]
                except OSError:
                    pass
                if module and module != last_module:
                    if last_module and on_module:
                        on_module(last_module, module)
                    last_module = module
                elapsed = int(time.monotonic() - start)
                activity = module_progress.get(
                    module,
                    f"building {module}" if module else "preparing the Flatpak",
                )
                if not module and last_line:
                    activity = f"{activity}: {last_line[-90:]}"
                print(
                    f"\r\033[K  [{elapsed // 60:02d}:{elapsed % 60:02d}] "
                    f"{activity}",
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
        LOG = Path("/tmp/fedora-apm3-build.log")
        try:
            LOG.write_text("")
        except OSError:
            pass
    atexit.register(lambda: LOG.unlink(missing_ok=True))

    toolbox_reexec(argv)
    ensure_tools()
    ensure_payload_tools()
    done_step("Flatpak tools ready (flatpak, flatpak-builder)")

    ensure_flathub_remote()
    done_step("Flathub remote ready")
    for ref in BUILD_REFS:
        install_ref(ref)
    done_step("GNOME runtime and SDK ready")

    prepare_payload()
    prepare_xinput_stub()
    done_step("APM3 payload and XInput stub built")

    seen = {"wine": False}

    def module_done(previous, _current) -> None:
        # Wine is the module just before DXVK: print it as soon as it is done.
        if previous == "wine" and not seen["wine"]:
            done_step("Wine installed")
            seen["wine"] = True

    build_flatpak(module_done)
    if not seen["wine"]:
        done_step("Wine installed")
    done_step("DXVK installed")
    done_step("Flatpak built")
    install_flatpak()
    done_step(f"Flatpak installed ({APP_ID})")
    say()
    say("start the launcher inside the sandbox:")
    say(f"  flatpak run {APP_ID}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
