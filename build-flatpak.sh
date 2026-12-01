#!/bin/sh
# Build and install apm3-linux as a self-contained Flatpak.
#
#   ./build-flatpak.sh [--verbose] [--clean] [--debug] [/path/to/dump-or-archive]
#
# This is the only script of the repository. It:
#   1. installs flatpak / flatpak-builder if missing;
#   2. adds Flathub and installs the Freedesktop runtime/SDK 26.08, the
#      rust-stable and mingw-w64 SDK extensions;
#   3. vendors the Rust crates (the Flatpak build has no network);
#   4. builds the APM3 payload (wal_apm3.dll) from the windowsarcadeloader
#      checkout, or uses APM3_PAYLOAD;
#   5. finds the Senxin Aleste dump (an argument, APM3_GAME, or the XDG
#      Downloads and Documents folders), checks senxin_aleste_apm3.exe against
#      its known SHA-256 and normalizes it into game/;
#   6. runs flatpak-builder and installs from a local remote.
#
# The Flatpak contains Wine 11, DXVK 3.2, apm3, the payload and the user's dump.
# The repository never contains game data: game/ is generated and ignored.
#
# --clean ignores the module cache (full rebuild, Wine included). By default
# --force-clean clears the app dir but the module cache is reused.
#
# --verbose streams the whole flatpak-builder output; by default it goes to
# a tmpfs file (XDG_RUNTIME_DIR) and only the last lines are shown on failure;
# it is deleted on exit, so it never uses disk or stays behind.
#
# --debug also installs the .Debug runtime (gdb symbols); not needed to play.
#
# Any Wayland desktop with Flatpak works. On Fedora Silverblue/Kinoite the
# script re-executes itself inside a toolbox when flatpak-builder is missing.
set -eu

cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PATH"

APP_ID=io.github.nicobm.Apm3Linux
MANIFEST=$APP_ID.yml
RUNTIME_VERSION=51
SDK_EXT_VERSION=26.08
LOCAL_REMOTE=apm3-local
DEBUG=0
VERBOSE=0
CLEAN=0
GAME_INPUT=${APM3_GAME:-}
for arg in "$@"; do
    case "$arg" in
        --verbose|-v) VERBOSE=1 ;;
        --clean) CLEAN=1 ;;
        --debug) DEBUG=1 ;;
        -h|--help) sed -n '2,34p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        -*) echo "unknown argument: $arg (see --help)" >&2; exit 2 ;;
        *) GAME_INPUT=$arg ;;
    esac
done

say() { printf '%s\n' "$*" >&2; }

clean_flag="--force-clean"
[ "$CLEAN" = 1 ] && clean_flag="--force-clean --disable-cache"

LOG=${XDG_RUNTIME_DIR:-/dev/shm}/apm3-build.log
: > "$LOG"
trap 'rm -f "$LOG"' EXIT
export APM3_VERBOSE=$VERBOSE

run_quiet() {
    if [ "$VERBOSE" = 1 ]; then
        "$@"
    else
        "$@" >>"$LOG" 2>&1
    fi
}

run_or_fail() {
    if run_quiet "$@"; then
        return 0
    fi
    status=$?
    say "command failed: $*"
    say "last lines of $LOG:"
    tail -n 30 "$LOG" >&2
    exit "$status"
}
# flatpak-builder's source git repos print the default-branch hint; silence it.
export GIT_CONFIG_COUNT=1
export GIT_CONFIG_KEY_0=advice.defaultBranchName
export GIT_CONFIG_VALUE_0=false

# --- 1. Flatpak tooling ----------------------------------------------------
pkg_hint() {
    if command -v dnf >/dev/null 2>&1; then
        echo "sudo dnf install -y $*"
    elif command -v apt >/dev/null 2>&1; then
        echo "sudo apt install -y $*"
    elif command -v pacman >/dev/null 2>&1; then
        echo "sudo pacman -S $*"
    elif command -v zypper >/dev/null 2>&1; then
        echo "sudo zypper install $*"
    elif command -v apk >/dev/null 2>&1; then
        echo "sudo apk add $*"
    elif command -v xbps-install >/dev/null 2>&1; then
        echo "sudo xbps-install -S $*"
    elif command -v rpm-ostree >/dev/null 2>&1; then
        echo "run this inside a toolbox: toolbox run -c apm3-build -- $0"
    else
        echo "install flatpak-builder with your package manager"
    fi
}

# Fedora Atomic hosts: flatpak-builder lives in a toolbox. Re-exec there.
if command -v rpm-ostree >/dev/null 2>&1 && [ ! -f /run/.toolboxenv ] && ! command -v flatpak-builder >/dev/null 2>&1; then
    if command -v toolbox >/dev/null 2>&1; then
        if ! toolbox list --containers 2>/dev/null | awk '{print $2}' | grep -qx apm3-build; then
            say "creating the apm3-build toolbox..."
            toolbox create --assumeyes apm3-build
        fi
        say "re-executing inside the apm3-build toolbox..."
        exec toolbox run -c apm3-build -- "$(cd "$(dirname "$0")" && pwd)/$(basename "$0")" "$@"
    fi
fi

if ! command -v flatpak >/dev/null 2>&1; then
    say "error: flatpak is not installed: $(pkg_hint flatpak flatpak-builder)"
    exit 1
fi
if ! command -v flatpak-builder >/dev/null 2>&1; then
    if [ -f /run/.toolboxenv ] && command -v sudo >/dev/null 2>&1 && command -v dnf >/dev/null 2>&1; then
        say "installing flatpak and flatpak-builder in the toolbox..."
        sudo dnf install -y flatpak flatpak-builder
    else
        say "error: flatpak-builder is not installed: $(pkg_hint flatpak-builder)"
        exit 1
    fi
fi

# --- 2. Flathub, runtime, SDK and extensions ------------------------------
flatpak_has_remote() {
    flatpak remotes --user --show-disabled --columns=name 2>/dev/null | grep -qx flathub ||
        flatpak remotes --user --columns=name 2>/dev/null | grep -qx flathub
}
if ! flatpak_has_remote; then
    run_or_fail flatpak remote-add --if-not-exists --user flathub \
        https://flathub.org/repo/flathub.flatpakrepo
fi

install_ref() {
    ref="$1"
    if flatpak info --user "$ref" >/dev/null 2>&1 || flatpak info "$ref" >/dev/null 2>&1; then
        return 0
    fi
    say "installing $ref"
    if ! run_quiet flatpak install -y --noninteractive --user flathub "$ref"; then
        run_or_fail flatpak install -y --noninteractive flathub "$ref"
    fi
}

install_ref "org.gnome.Platform//$RUNTIME_VERSION"
install_ref "org.gnome.Sdk//$RUNTIME_VERSION"
install_ref "org.freedesktop.Sdk.Extension.rust-stable//$SDK_EXT_VERSION"
install_ref "org.freedesktop.Sdk.Extension.mingw-w64//$SDK_EXT_VERSION"

# --- 3. Offline cargo sources ---------------------------------------------
if [ ! -d vendor ] || [ ! -f .cargo/config.toml ] || [ Cargo.lock -nt .cargo/config.toml ]; then
    say "vendoring the Rust crates (the Flatpak build has no network)..."
    mkdir -p .cargo
    cargo vendor vendor > .cargo/config.toml 2>>"$LOG"
fi

# --- 4. The APM3 payload ---------------------------------------------------
# Rebuilt every run when the payload repository is beside this one: a stale
# flatpak/wal_apm3*.dll silently keeps an old payload in the Flatpak. Both PE
# architectures are shipped: 32-bit games load apm_x86.dll, 64-bit ones apm.dll.
PAYLOAD_REPO=${APM3_PAYLOAD_REPO:-../windowsarcadeloader}
if [ -n "${APM3_PAYLOAD:-}" ]; then
    cp "$APM3_PAYLOAD" flatpak/wal_apm3.dll
    if [ -n "${APM3_PAYLOAD_X64:-}" ]; then
        cp "$APM3_PAYLOAD_X64" flatpak/wal_apm3_x64.dll
    elif [ ! -f flatpak/wal_apm3_x64.dll ]; then
        say "error: APM3_PAYLOAD is set without APM3_PAYLOAD_X64 (the Flatpak ships both)"
        exit 1
    fi
elif [ -f "$PAYLOAD_REPO/Cargo.toml" ]; then
    if ! command -v i686-w64-mingw32-gcc >/dev/null 2>&1 || ! command -v x86_64-w64-mingw32-gcc >/dev/null 2>&1; then
        say "error: mingw is missing: $(pkg_hint mingw32-gcc mingw32-binutils mingw64-gcc mingw64-binutils)"
        exit 1
    fi
    say "building the payload (x86 and x64) from $PAYLOAD_REPO..."
    for target in i686-pc-windows-gnu x86_64-pc-windows-gnu; do
        if [ "$VERBOSE" = 1 ]; then
            ( cd "$PAYLOAD_REPO" && cargo build --release --target "$target" -p wal-payload-apm3 )
        elif ! ( cd "$PAYLOAD_REPO" && cargo build --release --target "$target" -p wal-payload-apm3 ) >>"$LOG" 2>&1; then
            say "payload build ($target) failed; last lines of $LOG:"
            tail -n 30 "$LOG" >&2
            exit 1
        fi
    done
    cp "$PAYLOAD_REPO/target/i686-pc-windows-gnu/release/wal_apm3.dll" flatpak/wal_apm3.dll
    cp "$PAYLOAD_REPO/target/x86_64-pc-windows-gnu/release/wal_apm3.dll" flatpak/wal_apm3_x64.dll
elif [ -f flatpak/wal_apm3.dll ] && [ -f flatpak/wal_apm3_x64.dll ]; then
    say "using the existing flatpak/wal_apm3*.dll (no payload repository beside this one)"
else
    say "error: payload repository not found at $PAYLOAD_REPO"
    say "  set APM3_PAYLOAD=/path/to/wal_apm3.dll (and APM3_PAYLOAD_X64) or APM3_PAYLOAD_REPO"
    exit 1
fi

# --- 5. The game dump ------------------------------------------------------
say "looking for the Senxin Aleste dump..."
python3 - "$GAME_INPUT" <<'PY'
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
OUT = Path("game")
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

# --- 6. Build, export and install -----------------------------------------
if [ "$VERBOSE" = 1 ]; then
    say "building $APP_ID (Wine + DXVK + apm3 + the game)..."
    flatpak-builder --user $clean_flag --disable-rofiles-fuse --ccache \
        --install-deps-from=flathub \
        --repo="$PWD/repo" build-dir "$MANIFEST"
else
    say "building $APP_ID (log: $LOG; --verbose streams it)..."
    # Snapshot the module list: editing the manifest during the build must not
    # change the progress line.
    module_list=$(grep '^  - name:' "$MANIFEST" 2>/dev/null | sed 's/.*name: //')
    total=$(printf '%s\n' "$module_list" | grep -c . || true)
    flatpak-builder --user $clean_flag --disable-rofiles-fuse --ccache \
        --install-deps-from=flathub \
        --repo="$PWD/repo" build-dir "$MANIFEST" >>"$LOG" 2>&1 &
    pid=$!
    if [ -t 2 ]; then
        start=$(date +%s)
        start=$(date +%s)
        while kill -0 "$pid" 2>/dev/null; do
            module=$(grep -a 'Building module ' "$LOG" 2>/dev/null | tail -n1 |
                sed -E 's/.*Building module ([^ ]+).*/\1/')
            index=0
            if [ -n "$module" ]; then
                index=$(printf '%s\n' "$module_list" |
                    grep -n -x -F "$module" | cut -d: -f1)
            fi
            elapsed=$(( $(date +%s) - start ))
            printf '\r\033[K  [%02d:%02d] %s/%s %s' \
                $((elapsed / 60)) $((elapsed % 60)) "${index:-0}" "$total" "${module:-starting}" >&2
            sleep 2
        done
        printf '\r\033[K' >&2
    fi
    if ! wait "$pid"; then
        status=$?
        say "build failed; last 40 lines of $LOG:"
        tail -n 40 "$LOG" >&2
        exit "$status"
    fi
fi

repo_uri=$(python3 -c 'import pathlib, sys
print(pathlib.Path(sys.argv[1]).as_uri())' "$PWD/repo")

run_or_fail flatpak remote-add --user --if-not-exists --no-gpg-verify --no-use-for-deps \
    "$LOCAL_REMOTE" "$repo_uri"
# a previous run disables it again: remote-add alone does not re-enable it
run_quiet flatpak remote-modify --user --enable "$LOCAL_REMOTE" || true
run_or_fail flatpak install --user --reinstall --noninteractive "$LOCAL_REMOTE" \
    "$APP_ID//stable"
run_quiet flatpak remote-modify --user --disable "$LOCAL_REMOTE"

if [ "$DEBUG" = 1 ]; then
    run_quiet flatpak install --user --reinstall --noninteractive "$LOCAL_REMOTE" \
        "$APP_ID.Debug//stable" || true
fi

say ""
say "installed: $APP_ID//stable"
say "start the launcher inside the sandbox:"
say "  flatpak run $APP_ID"
say "or play a folder from the terminal:"
say "  flatpak run $APP_ID run <folder>"
