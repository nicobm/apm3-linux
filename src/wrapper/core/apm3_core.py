"""Core of the APM3 Linux host.

Everything in this file is Python: the launcher, the run directory, the
payload install and the Wine call. The input server and the xWMA decoder are
the Rust `apm3-hostd` daemon; the game loads the Rust payload DLL.
"""

from __future__ import annotations

import glob
import struct
import os
import re
import shutil
import subprocess
import sys
import tomllib
from dataclasses import dataclass, field
from pathlib import Path

APP_ID = "io.github.nicobm.Apm3Linux"
DEFAULT_PORT = 33700
DECODER_PORT_OFFSET = 1


# --- paths -----------------------------------------------------------------


def data_dir() -> Path:
    """$XDG_DATA_HOME (the Flatpak app data) or ~/.local/share."""
    value = os.environ.get("XDG_DATA_HOME")
    return Path(value) if value else Path.home() / ".local/share"


# Bundled in the Flatpak: no runtime download and no network permission.
BUNDLED_WINE = Path("/app/share/apm3/wine")
BUNDLED_DXVK = Path("/app/share/apm3/dxvk")


def bundled_version(path: Path) -> str | None:
    try:
        return path.joinpath("VERSION").read_text().strip() or None
    except OSError:
        return None


def wine_binary() -> Path | None:
    binary = BUNDLED_WINE / "bin" / "wine"
    return binary if binary.is_file() else None


def wineboot_binary() -> Path | None:
    binary = BUNDLED_WINE / "bin" / "wineboot"
    return binary if binary.is_file() else None


def dxvk_dir() -> Path | None:
    return BUNDLED_DXVK if (BUNDLED_DXVK / "x32").is_dir() else None


def dxvk_path() -> Path:
    value = os.environ.get("APM3_DXVK_DIR")
    if value:
        return Path(value)
    return dxvk_dir() or Path("/app/share/apm3/dxvk")


def dxvk_available() -> bool:
    return (dxvk_path() / "x32").is_dir()


# --- profiles --------------------------------------------------------------


def profiles_dir() -> Path | None:
    value = os.environ.get("APM3_PROFILES")
    if value:
        return Path(value)
    here = Path(__file__).resolve()
    repo = here.parents[3] if len(here.parents) > 3 else here.parent
    for candidate in (
        Path("profiles"),
        repo / "src" / "apm3" / "profiles",
        Path("/app/share/apm3/profiles"),
    ):
        if candidate.is_dir():
            return candidate
    return None


def load_profile(path: Path | str) -> dict:
    with open(path, "rb") as stream:
        data = tomllib.load(stream)
    return {
        "id": data.get("id"),
        "name": data.get("name"),
        "exe": data.get("exe"),
        "args": list(data.get("args") or []),
        "env": dict(data.get("env") or {}),
        "install_as": data.get("install_as"),
    }


def find_profile_for_exe(exe: str) -> dict | None:
    directory = profiles_dir()
    if directory is None:
        return None
    for path in sorted(directory.glob("*.toml")):
        profile = load_profile(path)
        if profile["exe"] and profile["exe"].lower() == exe.lower():
            return profile
    return None


def list_profiles() -> list[tuple[str, str]]:
    directory = profiles_dir()
    if directory is None:
        return []
    rows = []
    for path in sorted(directory.glob("*.toml")):
        profile = load_profile(path)
        profile_id = profile["id"] or path.stem
        rows.append((profile_id, profile["name"] or ""))
    return rows


# --- game folder / payload -------------------------------------------------


def pe_machine(exe: Path) -> int | None:
    try:
        with open(exe, "rb") as stream:
            dos = stream.read(0x40)
            if len(dos) < 0x40 or dos[:2] != b"MZ":
                return None
            offset = struct.unpack_from("<I", dos, 0x3C)[0]
            stream.seek(offset)
            header = stream.read(6)
    except OSError:
        return None
    if len(header) < 6 or header[:4] != b"PE\0\0":
        return None
    return struct.unpack_from("<H", header, 4)[0]


def slugify(text: str) -> str:
    out = []
    for char in text:
        if char.isascii() and char.isalnum():
            out.append(char.lower())
        elif not out or out[-1] != "-":
            out.append("-")
    return "".join(out).strip("-")


def hostd_binary() -> Path | None:
    """The Rust host daemon (input + decoder), when the build installed it."""
    here = Path(__file__).resolve()
    repo = here.parents[3] if len(here.parents) > 3 else here.parent
    candidates = (
        Path("/app/bin/apm3-hostd"),
        repo / "src" / "apm3" / "hostd" / "target" / "release" / "apm3-hostd",
        Path("src/apm3/hostd/target/release/apm3-hostd"),
    )
    for candidate in candidates:
        if candidate.is_file():
            return candidate
    return None


def find_payload(explicit: str | Path | None, x64: bool) -> Path:
    if explicit:
        path = Path(explicit)
        if not path.is_file():
            raise FileNotFoundError(f"payload not found: {path}")
        return path.resolve()

    env_name = "APM3_PAYLOAD_X64" if x64 else "APM3_PAYLOAD"
    value = os.environ.get(env_name)
    if value:
        path = Path(value)
        if not path.is_file():
            raise FileNotFoundError(f"{env_name} not found: {path}")
        return path.resolve()

    name = "wal_apm3_x64.dll" if x64 else "wal_apm3.dll"
    here = Path(__file__).resolve()
    repo = here.parents[3] if len(here.parents) > 3 else here.parent
    candidates = (
        repo / "src" / "apm3" / "payload" / "dist" / name,
        Path("src/apm3/payload/dist") / name,
        data_dir() / "apm3" / name,
        Path("/app/share/apm3") / name,
    )
    for candidate in candidates:
        if candidate.is_file():
            return candidate.resolve()
    raise FileNotFoundError(
        f"payload {name} not found: pass --payload, set {env_name}, "
        "or run build.py (it fills src/apm3/payload/dist/)"
    )


def prepare_run_dir(
    game: Path, payload: Path, slug: str, install_as: str
) -> Path:
    run_dir = data_dir() / "apm3" / "games" / slug
    run_dir.mkdir(parents=True, exist_ok=True)
    skip = {"apm_x86.dll", "apm.dll", "apm_x86.sega.dll"}
    for entry in game.iterdir():
        if entry.name.lower() in skip:
            continue
        destination = run_dir / entry.name
        if destination.is_symlink():
            destination.unlink()
        elif destination.exists():
            continue
        os.symlink(entry.resolve(), destination)
    shutil.copyfile(payload, run_dir / install_as)
    return run_dir


# --- renderer --------------------------------------------------------------


VULKAN = "vulkan"
OPENGL = "opengl"

VULKAN_DIRS = (
    "/usr/share/vulkan/icd.d",
    "/usr/lib/x86_64-linux-gnu/GL/vulkan/icd.d",
    "/usr/lib/i386-linux-gnu/GL/vulkan/icd.d",
    "/app/share/vulkan/icd.d",
    "/run/host/usr/share/vulkan/icd.d",
)


def renderer_name(renderer: str) -> str:
    if renderer == VULKAN:
        return "vulkan (DXVK)"
    return "opengl (wined3d; no Vulkan ICD, or APM3_RENDERER=opengl)"


def renderer_overrides(renderer: str, xinput_stub: bool = False) -> str:
    d3d = "n" if renderer == VULKAN else "b"
    overrides = (
        f"d3d8,d3d9,d3d10core,d3d11,dxgi={d3d};"
        "apm_x86=n;apm=n;mscoree,mshtml="
    )
    if xinput_stub:
        # Wine's XInput makes the game switch to a gamepad mode where it
        # ignores the keyboard and the APM3 switches, and does not deliver
        # the controller either. The stub DLL reports no controller.
        overrides += ";xinput1_3,xinput9_1_0,xinput1_4=n"
    return overrides


def vulkan_available() -> bool:
    if os.environ.get("VK_ICD_FILENAMES") or os.environ.get("VK_DRIVER_FILES"):
        return True
    for directory in VULKAN_DIRS:
        try:
            if any(Path(directory).glob("*.json")):
                return True
        except OSError:
            continue
    return False


def vulkan_icds() -> list[str]:
    directory = Path("/usr/share/vulkan/icd.d")
    try:
        return sorted(path.stem for path in directory.glob("*.json"))
    except OSError:
        return []


def in_virtual_machine() -> bool:
    try:
        lines = Path("/proc/cpuinfo").read_text().splitlines()
    except OSError:
        return False
    return any(
        "hypervisor" in line.split()
        for line in lines
        if line.startswith("flags")
    )


def software_vulkan() -> str | None:
    forced = os.environ.get("APM3_VULKAN_ICD")
    if forced:
        return forced
    if not in_virtual_machine():
        return None
    for candidate in (
        "/usr/share/vulkan/icd.d/lvp_icd.x86_64.json",
        "/usr/lib/x86_64-linux-gnu/GL/vulkan/icd.d/lvp_icd.x86_64.json",
    ):
        if Path(candidate).is_file():
            return candidate
    return None


def select_renderer() -> str:
    forced = os.environ.get("APM3_RENDERER")
    if forced == "vulkan":
        return VULKAN
    if forced == "opengl":
        return OPENGL
    return VULKAN if vulkan_available() else OPENGL


def effective_renderer() -> str:
    renderer = select_renderer()
    if renderer == VULKAN and not dxvk_available():
        print(
            "warning: DXVK is not bundled; using wined3d/OpenGL",
            file=sys.stderr,
        )
        return OPENGL
    return renderer


# --- runtime ---------------------------------------------------------------


FLATPAK_WINE = "flatpak-wine"
WINE = "wine"


def which(name: str) -> bool:
    return shutil.which(name) is not None


def flatpak_wine_installed() -> bool:
    try:
        result = subprocess.run(
            ["flatpak", "info", "org.winehq.Wine"],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
    except OSError:
        return False
    return result.returncode == 0


def detect_runtime() -> str:
    if flatpak_wine_installed():
        return FLATPAK_WINE
    return WINE


def runtime_name(runtime: str) -> str:
    return {
        FLATPAK_WINE: "flatpak org.winehq.Wine",
        WINE: "wine",
    }[runtime]


def runtime_hint(runtime: str) -> str:
    return {
        FLATPAK_WINE: " (run: flatpak install flathub org.winehq.Wine)",
        WINE: " (Wine is not bundled)",
    }[runtime]


def runtime_available(runtime: str) -> bool:
    if runtime == FLATPAK_WINE:
        return flatpak_wine_installed()
    return wine_binary() is not None or which("wine")


# --- Wine prefix -----------------------------------------------------------


def _empty_dir(path: Path) -> bool:
    try:
        return next(path.iterdir(), None) is None
    except OSError:
        return True


# --- XInput ----------------------------------------------------------------


XINPUT_STUB = "stub"
XINPUT_NATIVE = "native"
# The game imports XINPUT1_3; these are its siblings in newer/older builds.
XINPUT_DLL_NAMES = ("XINPUT1_3.dll", "xinput9_1_0.dll", "xinput1_4.dll")


def xinput_mode() -> str:
    value = os.environ.get("APM3_XINPUT", XINPUT_STUB).strip().lower()
    if value in ("native", "builtin", "off", "0", "none"):
        return XINPUT_NATIVE
    return XINPUT_STUB


def xinput_stub_files() -> tuple[Path, Path] | None:
    """The 32-bit and 64-bit XInput stubs (installed Flatpak or repo dist)."""
    here = Path(__file__).resolve()
    repo = here.parents[3] if len(here.parents) > 3 else here.parent
    for directory in (
        Path("/app/share/apm3/xinput"),
        repo / "src" / "apm3" / "xinput-stub" / "dist",
        Path("src/apm3/xinput-stub/dist"),
    ):
        x86 = directory / "x86" / "XINPUT1_3.dll"
        x64 = directory / "x64" / "XINPUT1_3.dll"
        if not x86.is_file():
            x86 = directory / "XINPUT1_3_x86.dll"
            x64 = directory / "XINPUT1_3_x64.dll"
        if x86.is_file() and x64.is_file():
            return x86, x64
    return None


def xinput_system_dir(prefix: Path) -> Path:
    """Where the 32-bit DLLs of this prefix live (syswow64 in a win64 prefix)."""
    windows = prefix / "drive_c" / "windows"
    syswow64 = windows / "syswow64"
    return syswow64 if syswow64.is_dir() else windows / "system32"


def xinput_stub_installed(prefix: Path) -> bool:
    if xinput_mode() != XINPUT_STUB:
        return False
    return (xinput_system_dir(prefix) / "XINPUT1_3.dll").is_file()


def install_xinput_stub(prefix: Path) -> None:
    """Copy the stubs into the prefix when APM3_XINPUT=stub (the default).

    The game imports XINPUT1_3.dll and, when Wine reports a controller,
    switches to a gamepad mode where neither the keyboard nor the APM3
    switches work. The stub reports no controller, so the APM3 path (the
    payload's keyboard and hostd's gamepad) stays in charge. APM3_XINPUT=
    native keeps Wine's own XInput.
    """
    if xinput_mode() != XINPUT_STUB:
        return
    files = xinput_stub_files()
    if files is None:
        print(
            "warning: the XInput stub is not built; using Wine's XInput "
            "(a connected controller may disable the keyboard)",
            file=sys.stderr,
        )
        return
    x86, x64 = files
    windows = prefix / "drive_c" / "windows"
    system32 = windows / "system32"
    syswow64 = windows / "syswow64"
    if syswow64.is_dir():
        targets = ((x86, syswow64), (x64, system32))
    else:
        targets = ((x86, system32),)
    for source, directory in targets:
        directory.mkdir(parents=True, exist_ok=True)
        for name in XINPUT_DLL_NAMES:
            try:
                shutil.copyfile(source, directory / name)
            except OSError as exc:
                print(f"warning: installing the XInput stub: {exc}", file=sys.stderr)


WINEBUS_KEY = r"HKLM\System\CurrentControlSet\Services\WineBus"
WINEBUS_VALUES = (
    ("Enable SDL", "0"),
    ("DisableHidraw", "1"),
    ("DisableInput", "1"),
    ("DisableUdevd", "1"),
)


def winebus_hidden(prefix: Path) -> bool:
    """Whether the prefix already disables WineBus' controller backends."""
    try:
        text = (prefix / "system.reg").read_text(errors="replace").lower()
    except OSError:
        return False
    return (
        "services\\\\winebus" in text
        and '"enable sdl"=dword:00000000' in text
        and '"disablehidraw"=dword:00000001' in text
        and '"disableinput"=dword:00000001' in text
        and '"disableudevd"=dword:00000001' in text
    )


def hide_wine_controllers(prefix: Path) -> None:
    """Hide game controllers from Wine's XInput, DirectInput and raw input.

    hostd reads the controller outside Wine and sends it as APM3 switches, so
    Wine does not need the device. The game also enumerates raw input devices,
    which the XInput stub alone does not hide: WineBus is the single place
    where Wine learns about the pad. Disabling its controller backends keeps
    the game on the APM3 input path even when it enumerates devices itself.
    """
    if xinput_mode() != XINPUT_STUB or winebus_hidden(prefix):
        return
    wine = wine_binary() or (Path("wine") if which("wine") else None)
    if wine is None:
        return
    env = dict(os.environ)
    env.pop("DISPLAY", None)
    env["WINEPREFIX"] = str(prefix)
    env["WINEDEBUG"] = "-all"
    env["WINEDLLOVERRIDES"] = "mscoree,mshtml="
    for name, value in WINEBUS_VALUES:
        result = subprocess.run(
            [
                str(wine),
                "reg",
                "add",
                WINEBUS_KEY,
                "/v",
                name,
                "/t",
                "REG_DWORD",
                "/d",
                value,
                "/f",
            ],
            env=env,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        if result.returncode != 0:
            print(
                f"warning: hiding Wine controllers (reg add {name}) failed",
                file=sys.stderr,
            )
    # The driver reads these values when WineBus starts. `wine reg add` has
    # already started a wineserver with the old values, so stop it: the game
    # starts a fresh one that sees the new registry.
    wineserver = wine.with_name("wineserver")
    if wineserver.is_file():
        subprocess.run(
            [str(wineserver), "-k"],
            env=env,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )


def prepare_prefix(prefix: Path, renderer: str) -> None:
    install_dxvk = renderer == VULKAN and (dxvk_path() / "x32").is_dir()
    syswow64 = prefix / "drive_c" / "windows" / "syswow64"
    half_prefix = (
        not (prefix / "drive_c").is_dir()
        or not syswow64.is_dir()
        or _empty_dir(syswow64)
    )
    if half_prefix:
        wineboot = wineboot_binary() or (
            Path("wineboot") if which("wineboot") else None
        )
        if wineboot is None:
            raise RuntimeError(
                "prefix is not initialized and wineboot is not available "
                "(download Wine in the launcher)"
            )
        env = dict(os.environ)
        env.pop("DISPLAY", None)
        env["WINEPREFIX"] = str(prefix)
        env["WINEDLLOVERRIDES"] = "mscoree,mshtml="
        env["WINEDEBUG"] = "-all"
        icd = software_vulkan()
        if icd:
            env["VK_ICD_FILENAMES"] = icd
            env["VK_DRIVER_FILES"] = icd
        result = subprocess.run([str(wineboot), "-u"], env=env)
        if result.returncode != 0:
            raise RuntimeError("wineboot failed")
    install_xinput_stub(prefix)
    hide_wine_controllers(prefix)
    if not install_dxvk:
        return
    system32 = prefix / "drive_c" / "windows" / "system32"
    for source, destination in (
        (dxvk_path() / "x32", syswow64),
        (dxvk_path() / "x64", system32),
    ):
        if not source.is_dir():
            continue
        destination.mkdir(parents=True, exist_ok=True)
        for entry in source.iterdir():
            if entry.is_file() and entry.suffix.lower() == ".dll":
                shutil.copy2(entry, destination / entry.name)


# --- command ---------------------------------------------------------------


@dataclass
class Command:
    argv: list[str]
    cwd: Path | None = None
    env: dict[str, str] = field(default_factory=dict)
    unset: list[str] = field(default_factory=list)
    shown: dict[str, str] = field(default_factory=dict)


@dataclass
class RunOptions:
    game: str | None
    exe: str | None = None
    payload: str | None = None
    profile: str | None = None
    args: list[str] = field(default_factory=list)
    runtime: str = "auto"
    port: int = DEFAULT_PORT
    no_input: bool = False
    dry_run: bool = False


def _command(
    options: RunOptions,
    run_dir: Path,
    prefix: Path,
    renderer: str,
    runtime: str,
    exe: str,
    game_args: list[str],
    profile_env: dict[str, str],
) -> Command:
    overrides = renderer_overrides(renderer, xinput_stub_installed(prefix))
    icd = software_vulkan()
    if runtime == FLATPAK_WINE:
        argv = [
            "flatpak",
            "run",
            f"--cwd={run_dir}",
            f"--filesystem={run_dir}:rw",
            f"--filesystem={prefix}:rw",
            "--share=network",
            "--socket=wayland",
            "--unset-env=DISPLAY",
            f"--env=WINEPREFIX={prefix}",
            f"--env=WINEDLLOVERRIDES={overrides}",
            f"--env=WAL_PORT={options.port}",
            f"--env=WAL_DECODER_PORT={options.port + DECODER_PORT_OFFSET}",
            "--env=WAL_APM3_ONLINE=0",
        ]
        for key, value in profile_env.items():
            argv.append(f"--env={key}={value}")
        if icd:
            argv.append(f"--env=VK_ICD_FILENAMES={icd}")
            argv.append(f"--env=VK_DRIVER_FILES={icd}")
        argv.extend(["org.winehq.Wine", exe, *game_args])
        return Command(argv, env=dict(os.environ))

    program = str(wine_binary() or "wine")
    env = dict(os.environ)
    env.pop("DISPLAY", None)
    env["WINEPREFIX"] = str(prefix)
    env["WINEDLLOVERRIDES"] = overrides
    env["WAL_PORT"] = str(options.port)
    env["WAL_DECODER_PORT"] = str(options.port + DECODER_PORT_OFFSET)
    env["WAL_APM3_ONLINE"] = "0"
    shown = {
        "WINEPREFIX": str(prefix),
        "WINEDLLOVERRIDES": overrides,
        "WAL_PORT": str(options.port),
        "WAL_DECODER_PORT": str(options.port + DECODER_PORT_OFFSET),
        "WAL_APM3_ONLINE": "0",
    }
    if "GAMEID" not in env:
        env["GAMEID"] = "0"
        shown["GAMEID"] = "0"
    env.update(profile_env)
    shown.update(profile_env)
    if icd:
        env["VK_ICD_FILENAMES"] = icd
        env["VK_DRIVER_FILES"] = icd
        shown["VK_ICD_FILENAMES"] = icd
        shown["VK_DRIVER_FILES"] = icd
    return Command(
        [program, exe, *game_args],
        cwd=run_dir,
        env=env,
        unset=["DISPLAY"],
        shown=shown,
    )


def _print_command(command: Command) -> None:
    import shlex

    prefix = ""
    if command.cwd is not None:
        prefix = f"cd {shlex.quote(str(command.cwd))} && "
    unsets = "".join(f"-u {shlex.quote(name)} " for name in command.unset)
    env_prefix = f"env {unsets}" if unsets else ""
    parts = [shlex.quote(part) for part in command.argv]
    print(f"command: {prefix}{env_prefix}{' '.join(parts)}")
    for name in command.unset:
        print(f"  {name} (unset)")
    for name, value in sorted(command.shown.items()):
        print(f'  {name}="{value}"')


def _openable(path: Path) -> bool:
    try:
        handle = os.open(path, os.O_RDONLY | os.O_NONBLOCK)
    except OSError:
        return False
    os.close(handle)
    return True


def keyboard_devices() -> list[Path]:
    """The event devices that are keyboards (by-id/by-path, then sysfs)."""
    names = sorted(
        set(
            glob.glob("/dev/input/by-id/*-event-kbd")
            + glob.glob("/dev/input/by-path/*-event-kbd")
        )
    )
    if names:
        return [Path(name) for name in names]
    keyboards = []
    for device in sorted(Path("/dev/input").glob("event*")):
        caps = Path("/sys/class/input") / device.name / "device/capabilities/key"
        try:
            words = caps.read_text().split()
            bits = int(words[0], 16) if words else 0
        except (OSError, ValueError):
            continue
        # KEY_A (30) and KEY_SPACE (57) in the first 64-bit word
        if bits & (1 << 30) and bits & (1 << 57):
            keyboards.append(device)
    return keyboards


def gamepad_devices() -> list[Path]:
    names = sorted(
        set(
            glob.glob("/dev/input/by-id/*-event-joystick")
            + glob.glob("/dev/input/by-path/*-event-joystick")
        )
    )
    return [Path(name) for name in names]


def input_readable() -> bool:
    return any(_openable(device) for device in keyboard_devices())


def run_game(options: RunOptions) -> int:
    if options.game is None:
        raise RuntimeError("run needs a game folder")
    requested = Path(options.game)
    game = requested.resolve()
    if not game.is_dir():
        message = f"game folder not found: {requested}"
        if Path("/.flatpak-info").exists():
            message += (
                "\nif this is a path on the host, pass it through the portal:\n"
                "  flatpak run --file-forwarding io.github.nicobm.Apm3Linux "
                f"@@ {requested} @@"
            )
        raise FileNotFoundError(message)

    profile = load_profile(options.profile) if options.profile else None
    exe = options.exe or (profile["exe"] if profile else None)
    if exe is None:
        exes = sorted(
            entry.name
            for entry in game.iterdir()
            if entry.name.lower().endswith(".exe")
        )
        if not exes:
            raise FileNotFoundError(f"no .exe in {game}")
        exe = exes[0]
    if not (game / exe).is_file():
        raise FileNotFoundError(f"{exe} not found in {game}")

    if profile is None:
        profile = find_profile_for_exe(exe)
    if profile and profile["name"]:
        print(f"profile: {profile['id'] or '?'} ({profile['name']})")

    x64 = pe_machine(game / exe) == 0x8664
    payload = find_payload(options.payload, x64)
    slug = slugify(
        (profile["id"] if profile and profile["id"] else game.name) or "game"
    )
    install_as = (profile["install_as"] if profile else None) or (
        "apm.dll" if x64 else "apm_x86.dll"
    )
    run_dir = prepare_run_dir(game, payload, slug, install_as)

    game_args = options.args or (
        profile["args"] if profile else []
    )
    profile_env = profile["env"] if profile else {}

    prefix = Path(
        os.environ.get("APM3_PREFIX") or (data_dir() / "apm3" / "prefix")
    )
    prefix.mkdir(parents=True, exist_ok=True)
    renderer = effective_renderer()
    try:
        prepare_prefix(prefix, renderer)
    except Exception as exc:  # noqa: BLE001 - the game may still start
        print(f"warning: {exc}", file=sys.stderr)

    runtime = options.runtime
    if runtime == "auto":
        runtime = detect_runtime()
    elif runtime not in (FLATPAK_WINE, WINE):
        raise ValueError(
            f"unknown runtime {runtime!r} (auto, flatpak-wine, wine)"
        )
    if not runtime_available(runtime):
        message = (
            f"runtime {runtime_name(runtime)} not found"
            f"{runtime_hint(runtime)}"
        )
        if not options.dry_run:
            raise RuntimeError(message)
        print(f"warning: {message}; the command below would fail", file=sys.stderr)

    command = _command(
        options,
        run_dir,
        prefix,
        renderer,
        runtime,
        exe,
        game_args,
        profile_env,
    )

    print(f"run dir: {run_dir}")
    print(f"payload: {payload} -> {install_as}")
    print(f"runtime:  {runtime_name(runtime)}")
    print(f"renderer: {renderer_name(renderer)}")
    if xinput_stub_installed(prefix):
        print("xinput:   stub (controller input goes through apm3-hostd)")
    else:
        print("xinput:   native (Wine's XInput)")
    if xinput_mode() == XINPUT_STUB:
        print("winebus:  controllers hidden from Wine")

    if options.dry_run:
        print()
        _print_command(command)
        return 0

    hostd = hostd_binary()
    if hostd is None:
        print(
            "apm3-hostd not found: build it with "
            "`cargo build --release --manifest-path src/apm3/hostd/Cargo.toml` "
            "or install the Flatpak",
            file=sys.stderr,
        )
        return 1
    # input + decoder live in the Rust daemon; Python only launches and reaps.
    # The test harness selects its scripted stick through APM3_HOSTD_SCRIPT.
    hostd_argv = [
        str(hostd),
        "--input-port",
        str(options.port),
        "--decoder-port",
        str(options.port + DECODER_PORT_OFFSET),
    ]
    if options.no_input:
        hostd_argv.append("--no-input")
    script = os.environ.get("APM3_HOSTD_SCRIPT", "").strip()
    if script:
        hostd_argv += ["--script", script]
    try:
        hostd_process = subprocess.Popen(hostd_argv)
    except OSError as error:
        print(f"apm3-hostd: could not start ({error})", file=sys.stderr)
        return 1
    try:
        child = subprocess.Popen(
            command.argv, cwd=command.cwd, env=command.env
        )
        return child.wait()
    finally:
        hostd_process.terminate()
        try:
            hostd_process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            hostd_process.kill()


def doctor() -> int:
    rows: list[tuple[bool, str, str]] = []
    wayland = os.environ.get("WAYLAND_DISPLAY")
    rows.append((bool(wayland), "wayland", wayland or "WAYLAND_DISPLAY not set"))
    display = os.environ.get("DISPLAY")
    rows.append(
        (
            not display,
            "no XWayland",
            "DISPLAY is set: Wine may use X11" if display else "DISPLAY unset",
        )
    )
    icds = vulkan_icds()
    rows.append(
        (
            bool(icds),
            "vulkan",
            f"{len(icds)} ICD(s): {', '.join(icds)}" if icds else "no Vulkan ICD found",
        )
    )
    renderer = effective_renderer()
    rows.append((True, "renderer", renderer_name(renderer)))

    if flatpak_wine_installed():
        runtime = "flatpak org.winehq.Wine"
    elif wine_binary() is not None:
        version = bundled_version(BUNDLED_WINE)
        runtime = f"wine (bundled {version})" if version else "wine (bundled)"
    elif which("wine"):
        runtime = "wine (system)"
    else:
        runtime = None
    rows.append(
        (
            runtime is not None,
            "runtime",
            runtime
            or "none: Wine is not bundled",
        )
    )

    for x64, label in ((False, "payload x86"), (True, "payload x64")):
        try:
            rows.append((True, label, str(find_payload(None, x64))))
        except Exception as exc:  # noqa: BLE001 - shown as a failed row
            rows.append((False, label, str(exc)))
    binary = wine_binary()
    rows.append(
        (
            binary is not None,
            "wine",
            str(binary) if binary else "not bundled",
        )
    )
    dxvk = dxvk_dir()
    rows.append(
        (
            dxvk is not None,
            "dxvk",
            str(dxvk) if dxvk else "not bundled",
        )
    )
    if xinput_mode() == XINPUT_NATIVE:
        rows.append((True, "xinput", "native (Wine's XInput)"))
    elif xinput_stub_files() is None:
        rows.append((False, "xinput", "stub requested but not built"))
    else:
        rows.append((True, "xinput", "stub (the controller goes through apm3-hostd)"))

    hostd = hostd_binary()
    rows.append(
        (
            hostd is not None,
            "apm3-hostd",
            str(hostd) if hostd is not None else "not built or installed",
        )
    )

    keyboards = keyboard_devices()
    readable_keyboards = [device for device in keyboards if _openable(device)]
    if readable_keyboards:
        rows.append(
            (
                True,
                "input keyboard",
                ", ".join(str(device) for device in readable_keyboards[:3]),
            )
        )
    elif keyboards:
        rows.append(
            (
                True,
                "input keyboard",
                "not readable; the payload reads the window keyboard "
                "(the input group only enables the evdev fallback)",
            )
        )
    else:
        rows.append(
            (
                True,
                "input keyboard",
                "no /dev/input keyboard; the payload reads the window keyboard",
            )
        )

    gamepads = gamepad_devices()
    if gamepads:
        readable_gamepads = [device for device in gamepads if _openable(device)]
        rows.append(
            (
                True,
                "input gamepad",
                ", ".join(str(device) for device in readable_gamepads[:3])
                if readable_gamepads
                else "found; SDL3 may still open it (hostd logs 'gamepads: opened id N')",
            )
        )

    prefix = Path(
        os.environ.get("APM3_PREFIX") or (data_dir() / "apm3" / "prefix")
    )
    rows.append((True, "prefix", str(prefix)))
    if xinput_mode() == XINPUT_NATIVE:
        rows.append((True, "winebus", "Wine controllers enabled (APM3_XINPUT=native)"))
    elif winebus_hidden(prefix):
        rows.append((True, "winebus", "controllers hidden from Wine (hostd reads them)"))
    else:
        rows.append((True, "winebus", "controllers visible until the next run sets the registry"))

    for ok, label, detail in rows:
        print(f"{'ok  ' if ok else 'FAIL'} {label:<12} {detail}")
    failed = sum(1 for ok, _label, _detail in rows if not ok)
    if failed:
        print(f"\n{failed} check(s) failed.")
    return 0


def print_profiles() -> int:
    profiles = list_profiles()
    if not profiles:
        print("no profiles found")
        return 0
    for profile_id, name in profiles:
        print(f"{profile_id:<24} {name}")
    return 0


def launch_gui(game: str | None = None) -> int:
    argv = ["apm3-gui"]
    if game:
        argv.append(str(game))
    try:
        os.execvp(argv[0], argv)
    except OSError as exc:
        raise RuntimeError("launching apm3-gui (is the launcher installed?)") from exc
    return 0
