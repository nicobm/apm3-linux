"""Core of the APM3 Linux host.

Everything here is Python: the launcher, the run directory, the payload
install, the Wine call and the input server. The only native piece is the
payload DLL, which is a Windows library loaded inside the game.
"""

from __future__ import annotations

import ctypes
import fcntl
import os
import re
import shutil
import socket
import struct
import subprocess
import sys
import threading
import time
import tomllib
from dataclasses import dataclass, field
from pathlib import Path

APP_ID = "io.github.nicobm.Apm3Linux"
DEFAULT_PORT = 33700
MAX_PLAYERS = 4
AXES = 6
STICK_SIZE = 4 + 2 * AXES
FRAME_SIZE = STICK_SIZE * MAX_PLAYERS

# Virtual stick bits (wal-protocol).
BUTTON = {
    "UP": 1 << 0,
    "DOWN": 1 << 1,
    "LEFT": 1 << 2,
    "RIGHT": 1 << 3,
    "B1": 1 << 4,
    "B2": 1 << 5,
    "B3": 1 << 6,
    "B4": 1 << 7,
    "START": 1 << 12,
    "COIN": 1 << 13,
    "SERVICE": 1 << 14,
    "TEST": 1 << 15,
}

WAL_VERSION = 1
KIND_HELLO = 1
KIND_INPUT = 2


# --- paths -----------------------------------------------------------------


def data_dir() -> Path:
    """$XDG_DATA_HOME (the Flatpak app data) or ~/.local/share."""
    value = os.environ.get("XDG_DATA_HOME")
    return Path(value) if value else Path.home() / ".local/share"


def components_dir() -> Path:
    return data_dir() / "apm3" / "components"


def version_key(name: str) -> tuple[int, ...]:
    return tuple(int(part) for part in re.findall(r"\d+", name))


def component_versions(kind: str) -> list[str]:
    directory = components_dir() / kind
    try:
        names = os.listdir(directory)
    except OSError:
        return []
    return sorted(
        (
            name
            for name in names
            if name[:1].isdigit() and (directory / name).is_dir()
        ),
        key=version_key,
    )


def installed_component(kind: str) -> str | None:
    versions = component_versions(kind)
    return versions[-1] if versions else None


def installed_component_name(kind: str) -> str | None:
    return installed_component(kind)


def newest_component(kind: str) -> Path | None:
    version = installed_component(kind)
    return components_dir() / kind / version if version else None


def wine_binary() -> Path | None:
    root = newest_component("wine")
    if root is None:
        return None
    binary = root / "bin" / "wine"
    return binary if binary.is_file() else None


def wineboot_binary() -> Path | None:
    root = newest_component("wine")
    if root is None:
        return None
    binary = root / "bin" / "wineboot"
    return binary if binary.is_file() else None


def dxvk_dir() -> Path | None:
    root = newest_component("dxvk")
    if root is None:
        return None
    return root if (root / "x32").is_dir() else None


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
    for candidate in (
        Path("profiles/apm3"),
        Path("/app/share/apm3/profiles/apm3"),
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
    candidates = (
        Path("/app/bin/apm3-hostd"),
        here.parent.parent / "host" / "apm3-hostd" / "target" / "release" / "apm3-hostd",
        Path("host/apm3-hostd/target/release/apm3-hostd"),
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
    candidates = (
        Path("dist/payloads") / name,
        Path("../windowsarcadeloader/dist/payloads") / name,
        data_dir() / "apm3" / name,
        Path("/app/share/apm3") / name,
    )
    for candidate in candidates:
        if candidate.is_file():
            return candidate.resolve()
    raise FileNotFoundError(
        f"payload {name} not found: pass --payload, set {env_name}, "
        "or build the payload in the payload repository"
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


def renderer_overrides(renderer: str) -> str:
    d3d = "n" if renderer == VULKAN else "b"
    return (
        f"d3d8,d3d9,d3d10core,d3d11,dxgi={d3d};"
        "apm_x86=n;apm=n;mscoree,mshtml="
    )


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
            "warning: DXVK is not downloaded; using wined3d/OpenGL "
            "(launcher: Components)",
            file=sys.stderr,
        )
        return OPENGL
    return renderer


# --- runtime ---------------------------------------------------------------


FLATPAK_WINE = "flatpak-wine"
UMU = "umu"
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
    if which("umu-run"):
        return UMU
    return WINE


def runtime_name(runtime: str) -> str:
    return {
        FLATPAK_WINE: "flatpak org.winehq.Wine",
        UMU: "umu-run",
        WINE: "wine",
    }[runtime]


def runtime_hint(runtime: str) -> str:
    return {
        FLATPAK_WINE: " (run: flatpak install flathub org.winehq.Wine)",
        UMU: " (install umu-launcher, or use --runtime flatpak-wine)",
        WINE: " (download Wine in the launcher: Components)",
    }[runtime]


def runtime_available(runtime: str) -> bool:
    if runtime == FLATPAK_WINE:
        return flatpak_wine_installed()
    if runtime == UMU:
        return which("umu-run")
    return wine_binary() is not None or which("wine")


# --- Wine prefix -----------------------------------------------------------


def _empty_dir(path: Path) -> bool:
    try:
        return next(path.iterdir(), None) is None
    except OSError:
        return True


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


# --- input wire format -----------------------------------------------------


def input_frame(buttons: int) -> bytes:
    """One InputFrame: player 1 buttons, every axis and player 2-4 zero."""
    return (
        struct.pack("<I", buttons)
        + bytes(2 * AXES)
        + bytes(STICK_SIZE * (MAX_PLAYERS - 1))
    )


def encode_message(kind: int, payload: bytes) -> bytes:
    return struct.pack("<BBH", kind, 0, len(payload)) + payload


def hello_message(name: str = "apm3") -> bytes:
    return encode_message(
        KIND_HELLO, struct.pack("<H", WAL_VERSION) + name.encode()
    )


def input_message(buttons: int) -> bytes:
    return encode_message(KIND_INPUT, input_frame(buttons))


class InputServer:
    """TCP server the payload connects to (127.0.0.1 only)."""

    def __init__(self, port: int = DEFAULT_PORT):
        self.port = port
        self._clients: list[socket.socket] = []
        self._lock = threading.Lock()
        self._last = 0
        self._closed = False
        self._listener = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self._listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        try:
            self._listener.bind(("127.0.0.1", port))
        except OSError as exc:
            self._listener.close()
            raise RuntimeError(
                f"binding 127.0.0.1:{port} (is another launcher running?)"
            ) from exc
        self._listener.listen(8)
        threading.Thread(target=self._accept, daemon=True).start()

    def _accept(self) -> None:
        while not self._closed:
            try:
                client, _address = self._listener.accept()
            except OSError:
                break
            client.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
            with self._lock:
                buttons = self._last
            try:
                client.sendall(
                    hello_message() + input_message(buttons)
                )
            except OSError:
                client.close()
                continue
            with self._lock:
                self._clients.append(client)
            threading.Thread(
                target=self._read_client, args=(client,), daemon=True
            ).start()

    def _read_client(self, client: socket.socket) -> None:
        while True:
            try:
                data = client.recv(4096)
            except OSError:
                break
            if not data:
                break
        with self._lock:
            if client in self._clients:
                self._clients.remove(client)
        try:
            client.close()
        except OSError:
            pass
        print("input: payload disconnected", file=sys.stderr)

    def broadcast(self, buttons: int) -> None:
        self._last = buttons
        message = input_message(buttons)
        with self._lock:
            clients = list(self._clients)
        dead = []
        for client in clients:
            try:
                client.sendall(message)
            except OSError:
                dead.append(client)
        if dead:
            with self._lock:
                for client in dead:
                    if client in self._clients:
                        self._clients.remove(client)

    def clients(self) -> int:
        with self._lock:
            return len(self._clients)

    def close(self) -> None:
        self._closed = True
        try:
            self._listener.close()
        except OSError:
            pass
        with self._lock:
            clients = list(self._clients)
            self._clients.clear()
        for client in clients:
            try:
                client.close()
            except OSError:
                pass


# --- audio decoding --------------------------------------------------------

DECODER_PORT_OFFSET = 1
DECODER_MAGIC = 0x314D5844  # "DXM1"


def _xwma_container(fmt: bytes, cumulative: bytes, data: bytes) -> bytes:
    """A RIFF/XWMA file: fmt, dpds (decoded packet sizes) and data."""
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
        + b"dpds" + struct.pack("<I", len(cumulative)) + cumulative
        + (b"\0" if len(cumulative) % 2 else b"")
        + b"data" + struct.pack("<I", len(data)) + data + (b"\0" if len(data) % 2 else b"")
    )
    return b"RIFF" + struct.pack("<I", 4 + len(chunks)) + b"XWMA" + chunks


def _recv_exact(sock: socket.socket, size: int) -> bytes | None:
    chunks = []
    while size > 0:
        chunk = sock.recv(size)
        if not chunk:
            return None
        chunks.append(chunk)
        size -= len(chunk)
    return b"".join(chunks)


class DecoderServer:
    """Decodes the game's xWMA buffers with the runtime's FFmpeg (loopback).

    The payload sends `[magic][fmt_len][cum_len][data_len]` and the blobs; the
    answer is `[status][pcm_len][pcm]` (s16le). Wine never decodes WMA.
    """

    def __init__(self, port: int = DEFAULT_PORT + DECODER_PORT_OFFSET):
        self.port = port
        self._cache: dict[bytes, bytes] = {}
        self._cache_lock = threading.Lock()
        self._warned = False
        self._closed = False
        self._listener = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self._listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        try:
            self._listener.bind(("127.0.0.1", port))
        except OSError as exc:
            self._listener.close()
            raise RuntimeError(f"binding 127.0.0.1:{port} (decoder)") from exc
        self._listener.listen(4)
        threading.Thread(target=self._accept, daemon=True).start()

    def _accept(self) -> None:
        while not self._closed:
            try:
                client, _ = self._listener.accept()
            except OSError:
                break
            threading.Thread(target=self._client, args=(client,), daemon=True).start()

    def _client(self, client: socket.socket) -> None:
        try:
            header = _recv_exact(client, 16)
            if header is None:
                return
            magic, fmt_len, cum_len, data_len = struct.unpack("<IIII", header)
            if magic != DECODER_MAGIC or fmt_len > 4096 or data_len > 8 * 1024 * 1024:
                return
            fmt = _recv_exact(client, fmt_len)
            cumulative = _recv_exact(client, cum_len)
            data = _recv_exact(client, data_len)
            if fmt is None or cumulative is None or data is None:
                return
            pcm = self._decode(fmt, cumulative, data)
            if pcm is None:
                client.sendall(struct.pack("<II", 1, 0))
            else:
                client.sendall(struct.pack("<II", 0, len(pcm)) + pcm)
        except OSError:
            pass
        finally:
            try:
                client.close()
            except OSError:
                pass

    def _decode(self, fmt: bytes, cumulative: bytes, data: bytes) -> bytes | None:
        import hashlib
        import tempfile

        key = hashlib.sha256(fmt + cumulative + data).digest()
        with self._cache_lock:
            cached = self._cache.get(key)
        if cached is not None:
            return cached
        handle = None
        try:
            handle = tempfile.NamedTemporaryFile(suffix=".xwma", delete=False)
            handle.write(_xwma_container(fmt, cumulative, data))
            handle.close()
            result = subprocess.run(
                [
                    "ffmpeg", "-hide_banner", "-loglevel", "error", "-y",
                    "-f", "xwma", "-i", handle.name,
                    "-f", "s16le", "-acodec", "pcm_s16le", "-",
                ],
                capture_output=True,
                timeout=8,
            )
            if result.returncode != 0 or not result.stdout:
                if not self._warned:
                    self._warned = True
                    print(f"decoder: ffmpeg failed: {result.stderr[:200]!r}", file=sys.stderr)
                return None
            pcm = result.stdout
        except (OSError, subprocess.SubprocessError) as exc:
            if not self._warned:
                self._warned = True
                print(f"decoder: ffmpeg not available: {exc}", file=sys.stderr)
            return None
        finally:
            if handle is not None:
                try:
                    os.unlink(handle.name)
                except OSError:
                    pass
        with self._cache_lock:
            if len(self._cache) > 64:
                self._cache.clear()
            self._cache[key] = pcm
        return pcm

    def close(self) -> None:
        self._closed = True
        try:
            self._listener.close()
        except OSError:
            pass


# --- keyboard (evdev) ------------------------------------------------------


KEY_UP = 103
KEY_DOWN = 108
KEY_LEFT = 105
KEY_RIGHT = 106
KEY_W = 17
KEY_S = 31
KEY_A = 30
KEY_D = 32
KEY_Z = 44
KEY_J = 36
KEY_X = 45
KEY_K = 37
KEY_C = 46
KEY_L = 38
KEY_V = 47
KEY_I = 23
KEY_ENTER = 28
KEY_5 = 6
KEY_6 = 7
KEY_TAB = 15
KEY_SPACE = 57
KEY_MAX = 0x2FF
EV_KEY = 1

KEY_BITS = {
    KEY_UP: BUTTON["UP"],
    KEY_W: BUTTON["UP"],
    KEY_DOWN: BUTTON["DOWN"],
    KEY_S: BUTTON["DOWN"],
    KEY_LEFT: BUTTON["LEFT"],
    KEY_A: BUTTON["LEFT"],
    KEY_RIGHT: BUTTON["RIGHT"],
    KEY_D: BUTTON["RIGHT"],
    KEY_Z: BUTTON["B1"],
    KEY_J: BUTTON["B1"],
    KEY_X: BUTTON["B2"],
    KEY_K: BUTTON["B2"],
    KEY_C: BUTTON["B3"],
    KEY_L: BUTTON["B3"],
    KEY_V: BUTTON["B4"],
    KEY_I: BUTTON["B4"],
    KEY_ENTER: BUTTON["START"],
    KEY_5: BUTTON["COIN"],
    KEY_6: BUTTON["SERVICE"],
    KEY_TAB: BUTTON["TEST"],
}

EVENT = struct.Struct("<qqHHi")
KEY_BYTES = (KEY_MAX + 8) // 8


def _eviocgbit(event: int, length: int) -> int:
    # _IOC(_IOC_READ, 'E', 0x20 + event, length)
    return (2 << 30) | (length << 16) | (ord("E") << 8) | (0x20 + event)


def _has_key(buffer: bytes, code: int) -> bool:
    index = code // 8
    return index < len(buffer) and bool(buffer[index] & (1 << (code % 8)))


class Keyboard:
    def __init__(self, path: Path, fd: int):
        self.path = path
        self._fd = fd
        self._buffer = b""

    @classmethod
    def open(cls, path: str | Path | None = None) -> "Keyboard":
        if path is not None:
            return cls._open_path(Path(path))
        candidates = sorted(Path("/dev/input").glob("event*"))
        for candidate in candidates:
            try:
                keyboard = cls._open_path(candidate, probe=True)
            except (OSError, RuntimeError):
                continue
            return keyboard
        raise RuntimeError(
            "no readable keyboard under /dev/input "
            "(add your user to the 'input' group and log in again)"
        )

    @classmethod
    def _open_path(cls, path: Path, probe: bool = False) -> "Keyboard":
        try:
            fd = os.open(path, os.O_RDONLY | os.O_NONBLOCK)
        except OSError as exc:
            raise RuntimeError(
                f"opening {path} (add your user to the 'input' group and "
                "log in again)"
            ) from exc
        if probe:
            try:
                keys = fcntl.ioctl(
                    fd, _eviocgbit(EV_KEY, KEY_BYTES), bytes(KEY_BYTES)
                )
            except OSError:
                os.close(fd)
                raise RuntimeError("not a keyboard")
            if not (
                _has_key(keys, KEY_ENTER)
                and (_has_key(keys, KEY_Z) or _has_key(keys, KEY_SPACE))
            ):
                os.close(fd)
                raise RuntimeError("not a keyboard")
        return cls(path, fd)

    def poll(self, buttons: int) -> int:
        try:
            data = os.read(self._fd, 4096)
        except BlockingIOError:
            return buttons
        except OSError:
            return buttons
        if not data:
            return buttons
        self._buffer += data
        while len(self._buffer) >= EVENT.size:
            _seconds, _micros, event_type, code, value = EVENT.unpack_from(
                self._buffer
            )
            self._buffer = self._buffer[EVENT.size :]
            if event_type != EV_KEY:
                continue
            bit = KEY_BITS.get(code)
            if bit is None:
                continue
            if value:
                buttons |= bit
            else:
                buttons &= ~bit
        return buttons

    def close(self) -> None:
        try:
            os.close(self._fd)
        except OSError:
            pass


# --- gamepads (SDL3) -------------------------------------------------------

SDL_INIT_GAMEPAD = 0x00002000
SDL_INIT_EVENTS = 0x00004000

SDL_GAMEPAD_BUTTON = {
    0: BUTTON["B1"],   # south
    1: BUTTON["B2"],   # east
    2: BUTTON["B3"],   # west
    3: BUTTON["B4"],   # north
    4: BUTTON["COIN"],  # back
    5: BUTTON["TEST"],  # guide
    6: BUTTON["START"],
    9: 1 << 8,   # left shoulder: B5
    10: 1 << 9,  # right shoulder: B6
    11: BUTTON["UP"],
    12: BUTTON["DOWN"],
    13: BUTTON["LEFT"],
    14: BUTTON["RIGHT"],
}

SDL_AXIS_LEFT_X = 0
SDL_AXIS_LEFT_Y = 1
DEADZONE = 16000


class Gamepads:
    def __init__(self):
        try:
            self._lib = ctypes.CDLL("libSDL3.so.0")
        except OSError as exc:
            raise RuntimeError("SDL3 is not available") from exc
        lib = self._lib
        lib.SDL_Init.argtypes = [ctypes.c_uint32]
        lib.SDL_Init.restype = ctypes.c_bool
        lib.SDL_Quit.argtypes = []
        lib.SDL_GetError.argtypes = []
        lib.SDL_GetError.restype = ctypes.c_char_p
        lib.SDL_GetGamepads.argtypes = [ctypes.POINTER(ctypes.c_int)]
        lib.SDL_GetGamepads.restype = ctypes.POINTER(ctypes.c_uint32)
        lib.SDL_OpenGamepad.argtypes = [ctypes.c_uint32]
        lib.SDL_OpenGamepad.restype = ctypes.c_void_p
        lib.SDL_CloseGamepad.argtypes = [ctypes.c_void_p]
        lib.SDL_GetGamepadButton.argtypes = [ctypes.c_void_p, ctypes.c_int]
        lib.SDL_GetGamepadButton.restype = ctypes.c_bool
        lib.SDL_GetGamepadAxis.argtypes = [ctypes.c_void_p, ctypes.c_int]
        lib.SDL_GetGamepadAxis.restype = ctypes.c_int16
        lib.SDL_UpdateGamepads.argtypes = []
        lib.SDL_free.argtypes = [ctypes.c_void_p]
        if not lib.SDL_Init(SDL_INIT_GAMEPAD | SDL_INIT_EVENTS):
            message = lib.SDL_GetError()
            raise RuntimeError(
                "SDL3 init: "
                + (message.decode("utf-8", "replace") if message else "failed")
            )
        self._gamepads: dict[int, int] = {}
        self._next_scan = 0.0
        self._scan()

    def _scan(self) -> None:
        lib = self._lib
        count = ctypes.c_int(0)
        pointer = lib.SDL_GetGamepads(ctypes.byref(count))
        ids = [pointer[index] for index in range(count.value)] if pointer else []
        if pointer:
            lib.SDL_free(pointer)
        for gamepad_id in ids:
            if gamepad_id not in self._gamepads:
                gamepad = lib.SDL_OpenGamepad(gamepad_id)
                if gamepad:
                    self._gamepads[gamepad_id] = gamepad
        for gamepad_id in list(self._gamepads):
            if gamepad_id not in ids:
                lib.SDL_CloseGamepad(self._gamepads.pop(gamepad_id))
        self._next_scan = time.monotonic() + 0.5

    def poll(self, buttons: int) -> int:
        lib = self._lib
        lib.SDL_UpdateGamepads()
        if time.monotonic() >= self._next_scan:
            self._scan()
        for gamepad in self._gamepads.values():
            for index, bit in SDL_GAMEPAD_BUTTON.items():
                if lib.SDL_GetGamepadButton(gamepad, index):
                    buttons |= bit
            left_x = lib.SDL_GetGamepadAxis(gamepad, SDL_AXIS_LEFT_X)
            left_y = lib.SDL_GetGamepadAxis(gamepad, SDL_AXIS_LEFT_Y)
            if left_x < -DEADZONE:
                buttons |= BUTTON["LEFT"]
                buttons &= ~BUTTON["RIGHT"]
            elif left_x > DEADZONE:
                buttons |= BUTTON["RIGHT"]
                buttons &= ~BUTTON["LEFT"]
            else:
                buttons &= ~BUTTON["LEFT"]
                buttons &= ~BUTTON["RIGHT"]
            if left_y < -DEADZONE:
                buttons |= BUTTON["UP"]
                buttons &= ~BUTTON["DOWN"]
            elif left_y > DEADZONE:
                buttons |= BUTTON["DOWN"]
                buttons &= ~BUTTON["UP"]
            else:
                buttons &= ~BUTTON["UP"]
                buttons &= ~BUTTON["DOWN"]
        return buttons

    def close(self) -> None:
        for gamepad in self._gamepads.values():
            self._lib.SDL_CloseGamepad(gamepad)
        self._gamepads.clear()
        self._lib.SDL_Quit()


# --- running ---------------------------------------------------------------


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
    overrides = renderer_overrides(renderer)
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

    program = (
        str(wine_binary() or "wine") if runtime == WINE else "umu-run"
    )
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


def _open_inputs(device: str | None = None):
    keyboard = None
    gamepads = None
    try:
        keyboard = Keyboard.open(device)
        print(f"input: keyboard {keyboard.path}")
    except Exception as exc:  # noqa: BLE001 - reported to the player
        print(f"input: keyboard: {exc}", file=sys.stderr)
    try:
        gamepads = Gamepads()
        print("input: SDL3 gamepads")
    except Exception as exc:  # noqa: BLE001 - reported to the player
        print(f"input: gamepads: {exc}", file=sys.stderr)
    if keyboard is None and gamepads is None:
        print(
            "input: no input device; the game gets no buttons",
            file=sys.stderr,
        )
    return keyboard, gamepads


def _run_loop(
    child: subprocess.Popen,
    server: InputServer,
    keyboard: Keyboard | None,
    gamepads: Gamepads | None,
) -> int:
    keyboard_buttons = 0
    gamepad_buttons = 0
    while child.poll() is None:
        if keyboard is not None:
            keyboard_buttons = keyboard.poll(keyboard_buttons)
        if gamepads is not None:
            gamepad_buttons = gamepads.poll(gamepad_buttons)
        server.broadcast(keyboard_buttons | gamepad_buttons)
        time.sleep(0.008)
    return child.returncode or 0


def run_game(options: RunOptions) -> int:
    if options.game is None:
        raise RuntimeError("run needs a game folder")
    requested = Path(options.game)
    game = requested.resolve()
    if not game.is_dir():
        raise FileNotFoundError(f"game folder not found: {requested}")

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
    elif runtime not in (FLATPAK_WINE, UMU, WINE):
        raise ValueError(
            f"unknown runtime {runtime!r} (auto, flatpak-wine, umu, wine)"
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

    if options.dry_run:
        print()
        _print_command(command)
        return 0

    hostd = hostd_binary()
    if hostd is not None:
        # input + decoder live in the Rust daemon; Python only launches and
        # reaps. The test harness selects its scripted stick through
        # APM3_HOSTD_SCRIPT.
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
            # A daemon that cannot load (a missing SDL3 in the runtime) must
            # not take the game down: the Python servers below take over.
            print(
                f"apm3-hostd: could not start ({error}); "
                "using the Python input and decoder servers",
                file=sys.stderr,
            )
        else:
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

    server = InputServer(options.port)
    decoder = DecoderServer(options.port + DECODER_PORT_OFFSET)
    if options.no_input:
        try:
            child = subprocess.Popen(
                command.argv, cwd=command.cwd, env=command.env
            )
            return child.wait()
        finally:
            decoder.close()

    keyboard, gamepads = _open_inputs()
    try:
        child = subprocess.Popen(
            command.argv, cwd=command.cwd, env=command.env
        )
        return _run_loop(child, server, keyboard, gamepads)
    except KeyboardInterrupt:
        try:
            child.terminate()
        except Exception:  # noqa: BLE001
            pass
        return 1
    finally:
        if keyboard is not None:
            keyboard.close()
        if gamepads is not None:
            gamepads.close()
        server.close()
        decoder.close()


def serve(port: int = DEFAULT_PORT, device: str | None = None, no_input: bool = False) -> int:
    server = InputServer(port)
    print(f"input server: 127.0.0.1:{port}")
    print(
        f"set WAL_PORT={port} and WINEDLLOVERRIDES=apm_x86=n "
        "in the game's prefix"
    )
    if no_input:
        print("no input device: serving empty frames")
        try:
            while True:
                time.sleep(3600)
        except KeyboardInterrupt:
            return 0
    keyboard, gamepads = _open_inputs(device)
    if keyboard is None and gamepads is None:
        print("input: no input device; serving empty frames", file=sys.stderr)
    keyboard_buttons = 0
    gamepad_buttons = 0
    clients = 0
    try:
        while True:
            if keyboard is not None:
                keyboard_buttons = keyboard.poll(keyboard_buttons)
            if gamepads is not None:
                gamepad_buttons = gamepads.poll(gamepad_buttons)
            server.broadcast(keyboard_buttons | gamepad_buttons)
            if server.clients() != clients:
                clients = server.clients()
                print(f"payload(s) connected: {clients}")
            time.sleep(0.008)
    except KeyboardInterrupt:
        return 0
    finally:
        if keyboard is not None:
            keyboard.close()
        if gamepads is not None:
            gamepads.close()
        server.close()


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
    elif which("umu-run"):
        runtime = "umu-run"
    elif wine_binary() is not None:
        runtime = f"wine (component {installed_component_name('wine') or ''})"
    elif which("wine"):
        runtime = "wine (system)"
    else:
        runtime = None
    rows.append(
        (
            runtime is not None,
            "runtime",
            runtime
            or "none: open the launcher and download Wine in Components",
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
            "wine (component)",
            str(binary)
            if binary
            else "not downloaded: use Components in the launcher",
        )
    )
    dxvk = dxvk_dir()
    rows.append(
        (
            dxvk is not None,
            "dxvk (component)",
            str(dxvk)
            if dxvk
            else "not downloaded: use Components in the launcher",
        )
    )

    try:
        keyboard = Keyboard.open()
        rows.append((True, "input", str(keyboard.path)))
        keyboard.close()
    except Exception as exc:  # noqa: BLE001 - shown as a failed row
        rows.append((False, "input", str(exc)))

    prefix = Path(
        os.environ.get("APM3_PREFIX") or (data_dir() / "apm3" / "prefix")
    )
    rows.append((True, "prefix", str(prefix)))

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
