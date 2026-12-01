#!/bin/sh
# Install apm3 (native) and run the game with the official Wine Flatpak.
#
#   ./build-flatpak.sh [--verbose] [/path/to/dump-or-archive]
#
# This is the only script of the repository. It:
#   1. installs the official org.winehq.Wine Flatpak from Flathub (no Wine build);
#   2. builds apm3 and installs it in ~/.local/bin;
#   3. finds the Senxin Aleste dump (argument, APM3_GAME, or XDG Downloads and
#      Documents), checks senxin_aleste_apm3.exe against its known SHA-256 and
#      copies it to ~/.local/share/apm3/game;
#   4. downloads DXVK 3.2 to ~/.local/share/apm3/dxvk (no compile).
#
# No Wine is compiled and no Flatpak is built. apm3 runs the game with
# `flatpak run org.winehq.Wine`.
set -eu

cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PATH"

WINE_APP=org.winehq.Wine
DATA=${XDG_DATA_HOME:-$HOME/.local/share}/apm3
BIN=${XDG_BIN_HOME:-$HOME/.local/bin}
GAME_DIR=$DATA/game
DXVK_DIR=$DATA/dxvk
DXVK_URL=https://github.com/doitsujin/dxvk/releases/download/v3.2/dxvk-3.2.tar.gz
DXVK_SHA=17449ed21602377971289eb2984750699825ac1bac3bbfa2426b2bba0f355692

VERBOSE=0
GAME_INPUT=${APM3_GAME:-}
for arg in "$@"; do
    case "$arg" in
        --verbose|-v) VERBOSE=1 ;;
        -h|--help) sed -n '2,22p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        -*) echo "unknown argument: $arg (see --help)" >&2; exit 2 ;;
        *) GAME_INPUT=$arg ;;
    esac
done

say() { printf '%s\n' "$*" >&2; }
LOG=$PWD/build.log
: > "$LOG"

run_quiet() {
    if [ "$VERBOSE" = 1 ]; then "$@"; else "$@" >>"$LOG" 2>&1; fi
}
run_or_fail() {
    if run_quiet "$@"; then return 0; fi
    status=$?
    say "command failed: $*"
    tail -n 30 "$LOG" >&2
    exit "$status"
}

# --- 1. Flatpak and the official Wine app ---------------------------------
if ! command -v flatpak >/dev/null 2>&1; then
    say "error: flatpak is not installed: sudo dnf install -y flatpak"
    exit 1
fi
if ! flatpak remotes --user --show-disabled --columns=name 2>/dev/null | grep -qx flathub; then
    run_or_fail flatpak remote-add --if-not-exists --user flathub \
        https://flathub.org/repo/flathub.flatpakrepo
fi
if ! flatpak info --user "$WINE_APP" >/dev/null 2>&1 && ! flatpak info "$WINE_APP" >/dev/null 2>&1; then
    say "installing $WINE_APP from Flathub (no build)..."
    if ! run_quiet flatpak install -y --noninteractive --user flathub "$WINE_APP"; then
        run_or_fail flatpak install -y --noninteractive flathub "$WINE_APP"
    fi
fi

# --- 2. apm3 (native) ------------------------------------------------------
say "building apm3..."
if [ "$VERBOSE" = 1 ]; then
    cargo build --release
else
    if ! cargo build --release >>"$LOG" 2>&1; then
        say "cargo build failed; last lines of $LOG:"
        tail -n 30 "$LOG" >&2
        exit 1
    fi
fi
mkdir -p "$BIN"
install -Dm755 target/release/apm3 "$BIN/apm3"

# --- 3. The game dump ------------------------------------------------------
mkdir -p "$DATA"
say "looking for the Senxin Aleste dump..."
python3 - "$GAME_INPUT" "$GAME_DIR" <<'PY'
import hashlib
import os
import posixpath
import shutil
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

EXE = "senxin_aleste_apm3.exe"
DATA = "windata"
EXPECTED = "1c5b3e9e1ebbaa1fde9370386cb7a064b03829b4a03a754ec5a7f3c4c5deac10"
ALLOW_ANY = os.environ.get("APM3_ALLOW_ANY_DUMP") == "1"
VERBOSE = os.environ.get("APM3_VERBOSE") == "1"
ARCHIVES = (".zip", ".rar", ".7z", ".tar", ".tar.gz", ".tgz", ".tar.xz", ".txz", ".tar.zst", ".tar.bz2")
OUT = Path(sys.argv[2])
CHUNK = 1 << 20


def fail(message):
    print("error: %s" % message, file=sys.stderr)
    raise SystemExit(1)


def digest_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as stream:
        for chunk in iter(lambda: stream.read(CHUNK), b""):
            h.update(chunk)
    return h.hexdigest()


def sha_stream(stream):
    h = hashlib.sha256()
    for chunk in iter(lambda: stream.read(CHUNK), b""):
        h.update(chunk)
    return h.hexdigest()


def clean_entry(name):
    name = name.replace("\\", "/")
    while name.startswith("./"):
        name = name[2:]
    return name


def entry_basename(name):
    return clean_entry(name).rstrip("/").rsplit("/", 1)[-1].lower()


def hash_entry(archive, entry):
    """Hashes one entry without extracting the archive."""
    if archive.name.lower().endswith(".zip"):
        try:
            with zipfile.ZipFile(archive) as z:
                for info in z.infolist():
                    if info.filename == entry:
                        with z.open(info) as stream:
                            return sha_stream(stream)
        except (OSError, zipfile.BadZipFile):
            return None
        return None
    for cmd in (["bsdtar", "-xOf", str(archive), entry],
                ["unrar", "p", "-inul", str(archive), entry],
                ["7z", "x", "-so", str(archive), entry],
                ["7zz", "x", "-so", str(archive), entry]):
        if shutil.which(cmd[0]):
            out = subprocess.run(cmd, capture_output=True)
            if out.returncode == 0:
                return hashlib.sha256(out.stdout).hexdigest()
    return None


def inspect_archive(archive):
    names = archive_names(archive)
    if names is None:
        return None
    entry = next((n for n in names if entry_basename(n) == EXE), None)
    if entry is None:
        return None
    root = posixpath.dirname(clean_entry(entry))
    if root == ".":
        root = ""
    prefix = (root + "/" if root else "") + DATA + "/"
    has_data = any(clean_entry(n).startswith(prefix) for n in names)
    digest = hash_entry(archive, entry)
    if digest is None:
        return None
    return entry, root, digest, has_data


def find_exe(folder):
    direct = folder / EXE
    if direct.is_file():
        return direct
    for depth in (1, 2, 3):
        for path in folder.glob("*/" * depth + EXE):
            if path.is_file():
                return path
    return None


def find_data(folder):
    for entry in folder.iterdir():
        if entry.is_dir() and entry.name.lower() == DATA:
            return entry
    return None


def valid(root):
    exe = find_exe(root)
    if exe is None:
        return None
    data = find_data(exe.parent)
    if data is None:
        return None
    got = digest_file(exe)
    if got != EXPECTED:
        if ALLOW_ANY:
            print("  warning: %s (APM3_ALLOW_ANY_DUMP=1)" % got, file=sys.stderr)
        else:
            print("  %s: sha256 %s (not the known dump; set APM3_ALLOW_ANY_DUMP=1 to accept it)"
                  % (exe, got), file=sys.stderr)
            return None
    return exe, data


def xdg_dirs():
    dirs = []
    for key, fallback in (("DOWNLOAD", "Downloads"), ("DOCUMENTS", "Documents")):
        try:
            out = subprocess.run(["xdg-user-dir", key], capture_output=True, text=True, check=True)
            path = Path(out.stdout.strip())
            if str(path) and path.is_dir():
                dirs.append(path)
                continue
        except (OSError, subprocess.CalledProcessError):
            pass
        path = Path.home() / fallback
        if path.is_dir():
            dirs.append(path)
    return dirs


def walk(root, max_depth=4):
    root = Path(root)
    for dirpath, dirnames, filenames in os.walk(root):
        rel = Path(dirpath).relative_to(root)
        depth = 0 if rel == Path(".") else len(rel.parts)
        if depth >= max_depth:
            dirnames[:] = []
        else:
            dirnames[:] = sorted(d for d in dirnames if not d.startswith("."))
        for name in filenames:
            yield Path(dirpath) / name


def archive_names(archive):
    """Lists an archive cheaply, without extracting it."""
    if archive.name.lower().endswith(".zip"):
        try:
            with zipfile.ZipFile(archive) as z:
                return z.namelist()
        except (OSError, zipfile.BadZipFile):
            return None
    for cmd in (["bsdtar", "-tf", str(archive)], ["unrar", "lb", str(archive)]):
        if shutil.which(cmd[0]):
            out = subprocess.run(cmd, capture_output=True, text=True)
            if out.returncode == 0:
                return out.stdout.splitlines()
    for tool in ("7z", "7zz"):
        if shutil.which(tool):
            out = subprocess.run([tool, "l", "-ba", "-slt", str(archive)],
                                 capture_output=True, text=True)
            if out.returncode == 0:
                return [line.split("=", 1)[1].strip()
                        for line in out.stdout.splitlines() if line.startswith("Path = ")]
    return None


def has_exe(archive):
    names = archive_names(archive)
    if names is None:
        return True  # cannot list: let the extraction decide
    return any(entry_basename(name) == EXE for name in names)


def candidates(paths):
    found = []
    seen = set()
    for root in paths:
        if root.is_file():
            if any(root.name.lower().endswith(suffix) for suffix in ARCHIVES):
                found.append(root)
            continue
        if find_exe(root):
            found.append(root)
        for path in walk(root):
            if any(path.name.lower().endswith(suffix) for suffix in ARCHIVES):
                key = str(path)
                if key not in seen:
                    seen.add(key)
                    found.append(path)
    def order(path):
        name = str(path).lower()
        hint = 0 if ("senjin" in name or "senxin" in name) else 1
        try:
            modified = -path.stat().st_mtime
        except OSError:
            modified = 0
        return (hint, modified, name)
    return sorted(found, key=order)


def extract(archive, dest):
    name = archive.name.lower()
    if name.endswith(".zip"):
        with zipfile.ZipFile(archive) as z:
            z.extractall(dest)
        return True
    for cmd in (["bsdtar", "-xf", str(archive), "-C", str(dest)],
                ["7z", "x", "-y", "-o" + str(dest), str(archive)],
                ["7zz", "x", "-y", "-o" + str(dest), str(archive)],
                ["unrar", "x", "-o+", "-idq", str(archive), str(dest) + os.sep]):
        if shutil.which(cmd[0]):
            if subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).returncode == 0:
                return True
    return False


def install(exe, data):
    shutil.rmtree(OUT, ignore_errors=True)
    OUT.mkdir()
    shutil.copy2(exe, OUT / EXE)
    shutil.copytree(data, OUT / data.name)
    print("  dump: %s" % exe.parent)
    print("  sha256: %s" % EXPECTED)


# Reuse a valid game/ from an earlier run.
if (OUT / EXE).is_file() and digest_file(OUT / EXE) == EXPECTED and find_data(OUT):
    print("  reusing game/")
    raise SystemExit(0)

paths = []
input_path = Path(sys.argv[1]) if len(sys.argv) > 1 and sys.argv[1] else None
if input_path is not None:
    if not input_path.exists():
        fail("dump not found: %s" % input_path)
    if input_path.is_file() and input_path.name.lower() == EXE:
        paths = [input_path.parent]
    else:
        paths = [input_path]
else:
    paths = xdg_dirs()
    if not paths:
        fail("no XDG Downloads/Documents folder; pass the dump as an argument")

for candidate in candidates(paths):
    if candidate.is_dir():
        found = valid(candidate)
        if found:
            install(*found)
            raise SystemExit(0)
        print("  no %s + %s/ in %s" % (EXE, DATA, candidate), file=sys.stderr)
        continue

    info = inspect_archive(candidate)
    if info is None:
        print("  no %s in %s" % (EXE, candidate.name), file=sys.stderr)
        continue
    _entry, _root, digest, has_data = info
    if digest != EXPECTED and not ALLOW_ANY:
        print("  %s: sha256 %s (not the known dump; set APM3_ALLOW_ANY_DUMP=1 to accept it)"
              % (candidate.name, digest), file=sys.stderr)
        continue
    if not has_data:
        print("  %s: no %s/" % (candidate.name, DATA), file=sys.stderr)
        continue
    if digest != EXPECTED:
        print("  warning: %s (APM3_ALLOW_ANY_DUMP=1)" % digest, file=sys.stderr)

    with tempfile.TemporaryDirectory(prefix="apm3-game-") as tmp:
        if VERBOSE:
            print("  extracting %s" % candidate.name, file=sys.stderr)
        if not extract(candidate, tmp):
            print("  cannot extract %s (install bsdtar, 7z or unrar)" % candidate, file=sys.stderr)
            continue
        found = valid(Path(tmp))
        if found:
            install(*found)
            raise SystemExit(0)
        print("  extraction did not produce %s + %s/" % (EXE, DATA), file=sys.stderr)

fail("no dump with %s (sha256 %s) and %s/ found in %s"
     % (EXE, EXPECTED, DATA, ", ".join(str(p) for p in paths)))
PY

# --- 4. DXVK (prebuilt, no compile) ---------------------------------------
if [ ! -d "$DXVK_DIR/x32" ]; then
    say "downloading DXVK 3.2..."
    mkdir -p "$DXVK_DIR"
    tmp=$DATA/dxvk.tar.gz
    if command -v curl >/dev/null 2>&1; then
        run_quiet curl -fL --retry 3 -o "$tmp" "$DXVK_URL"
    elif command -v wget >/dev/null 2>&1; then
        run_quiet wget -O "$tmp" "$DXVK_URL"
    else
        say "warning: no curl/wget; skipping DXVK"
    fi
    if [ -f "$tmp" ]; then
        if [ "$(sha256sum "$tmp" | cut -d' ' -f1)" != "$DXVK_SHA" ]; then
            say "error: wrong DXVK sha256"
            exit 1
        fi
        tar -xzf "$tmp" -C "$DXVK_DIR" --strip-components=1
        rm -f "$tmp"
    fi
fi

say ""
say "installed: $BIN/apm3"
say "wine:      $WINE_APP (Flathub)"
say "game:      $GAME_DIR"
say "dxvk:      $DXVK_DIR"
say ""
say "run:"
say "  $BIN/apm3 run"
