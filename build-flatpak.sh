#!/bin/sh
# Build and install apm3-linux as a self-contained Flatpak.
#
#   ./build-flatpak.sh [--verbose] [--clean] [--debug]
#
# This is the only script of the repository. It:
#   1. installs flatpak / flatpak-builder if missing;
#   2. adds the system Flathub remote if needed and installs the GNOME
#      runtime/SDK 51 into the system installation;
#   3. builds the APM3 payload (x86 and x64) from the windowsarcadeloader
#      checkout (or clones nicobm/windowsarcadeloader into the user cache), or
#      uses APM3_PAYLOAD / APM3_PAYLOAD_X64;
#   4. runs flatpak-builder and installs from a local remote.
#
# No game is embedded: the Flatpak is a general APM3 loader, and the launcher
# finds the games in ~/Downloads / ~/Documents (or a path) and plays them.
#
# By default it prints one short line per finished phase (1/4 ... 4/4); the
# tools' output goes to a tmpfs file (XDG_RUNTIME_DIR) that is deleted on exit.
# --verbose streams the whole build output instead.
#
# --clean ignores the module cache (a full rebuild).
# --debug also installs the .Debug runtime (gdb symbols); not needed to play.
#
# Any Wayland desktop with Flatpak works. On Fedora Silverblue/Kinoite the
# script re-executes itself inside a toolbox when flatpak-builder is missing.
set -eu

cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PATH"

APP_ID=io.github.nicobm.Apm3Linux
MANIFEST=$APP_ID.yml
# GNOME 51 is based on freedesktop 26.08 (base runtime, SDK and GL extension).
RUNTIME_VERSION=51
FREEDESKTOP_VERSION=26.08
LOCAL_REMOTE=apm3-local
DEBUG=0
VERBOSE=0
CLEAN=0
for arg in "$@"; do
    case "$arg" in
        --verbose|-v) VERBOSE=1 ;;
        --clean) CLEAN=1 ;;
        --debug) DEBUG=1 ;;
        -h|--help) sed -n '2,/^set -eu/p' "$0" | sed '/^set -eu/d; s/^# \{0,1\}//'; exit 0 ;;
        -*) echo "unknown argument: $arg (see --help)" >&2; exit 2 ;;
        *) echo "unexpected argument: $arg (see --help)" >&2; exit 2 ;;
    esac
done

say() { printf '%s\n' "$*" >&2; }

# one short line per finished phase: "1/6 ...", "2/6 ..."
STEP=0
STEPS=4
done_step() {
    STEP=$((STEP + 1))
    if [ -t 2 ]; then
        # a green check (U+2713, not an emoji) when the terminal takes colors
        printf '  \033[32m✓\033[0m %s/%s  %s\n' "$STEP" "$STEPS" "$*" >&2
    else
        printf '  ok  %s/%s  %s\n' "$STEP" "$STEPS" "$*" >&2
    fi
}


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

done_step "Flatpak tools ready (flatpak, flatpak-builder)"

# SDK/runtime dependencies belong to the system installation. The app itself
# stays per-user (apm3-local), but the runtime and SDK are shared.
ensure_sudo() {
    if [ "$(id -u)" -eq 0 ]; then
        return 0
    fi
    if ! command -v sudo >/dev/null 2>&1; then
        say "error: sudo is required for the system Flatpak installation"
        exit 1
    fi
    # Ask on the terminal even when the script output is redirected.
    if ( : </dev/tty ) 2>/dev/null; then
        if ! sudo -v </dev/tty >/dev/tty 2>&1; then
            say "error: sudo authentication failed"
            exit 1
        fi
    elif ! sudo -n true >/dev/null 2>&1; then
        say "error: run as root, or from a terminal so sudo can ask the password"
        exit 1
    fi
}

run_root() {
    if [ "$(id -u)" -eq 0 ]; then
        "$@"
    else
        ensure_sudo
        sudo "$@"
    fi
}

if flatpak remotes --system --columns=name 2>/dev/null | grep -qx flathub; then
    :
elif flatpak remotes --system --show-disabled --columns=name 2>/dev/null | grep -qx flathub; then
    say "enabling the system Flathub remote..."
    run_root flatpak remote-modify --system --enable flathub
else
    say "adding the system Flathub remote (sudo password may be asked)..."
    run_root flatpak remote-add --if-not-exists --system flathub \
        https://flathub.org/repo/flathub.flatpakrepo
fi

install_ref() {
    ref="$1"
    if flatpak info --system "$ref" >/dev/null 2>&1; then
        return 0
    fi
    say "installing $ref into the system Flatpak installation..."
    run_root flatpak install --system -y --noninteractive flathub "$ref"
}

install_ref "org.freedesktop.Platform//$FREEDESKTOP_VERSION"
install_ref "org.freedesktop.Sdk//$FREEDESKTOP_VERSION"
install_ref "org.freedesktop.Platform.GL.default//$FREEDESKTOP_VERSION"
install_ref "org.gnome.Platform//$RUNTIME_VERSION"
install_ref "org.gnome.Sdk//$RUNTIME_VERSION"
done_step "GNOME runtime and SDK ready"

# Rebuilt every run when the payload repository is beside this one: a stale
# flatpak/wal_apm3*.dll silently keeps an old payload in the Flatpak. Both PE
# architectures are shipped: 32-bit games load apm_x86.dll, 64-bit ones apm.dll.
PAYLOAD_REPO=${APM3_PAYLOAD_REPO:-../windowsarcadeloader}
PAYLOAD_URL=${APM3_PAYLOAD_URL:-https://github.com/nicobm/windowsarcadeloader}
PAYLOAD_REV=${APM3_PAYLOAD_REV:-9eb5612ec7e06419c629130c57ef40d62abcc00d}
# the manifest reads flatpak/wal_apm3*.dll: create it on a fresh clone
mkdir -p flatpak
if [ -z "${APM3_PAYLOAD:-}" ] && [ ! -f "$PAYLOAD_REPO/Cargo.toml" ]; then
    # A fresh clone has no sibling checkout: get our fork at the pinned
    # revision, so the payload in the Flatpak matches this repository. Keep the
    # clone in the user cache, not inside this tree.
    PAYLOAD_REPO="${XDG_CACHE_HOME:-$HOME/.cache}/apm3-linux/payload-src"
    mkdir -p "$(dirname "$PAYLOAD_REPO")"
    if [ ! -f "$PAYLOAD_REPO/Cargo.toml" ]; then
        say "cloning the payload repository ($PAYLOAD_URL)..."
        if ! git clone -q "$PAYLOAD_URL" "$PAYLOAD_REPO" >>"$LOG" 2>&1; then
            say "warning: could not clone $PAYLOAD_URL"
        fi
    fi
    if [ -f "$PAYLOAD_REPO/Cargo.toml" ]; then
        if ! git -C "$PAYLOAD_REPO" cat-file -e "$PAYLOAD_REV:README.md" 2>/dev/null; then
            git -C "$PAYLOAD_REPO" fetch -q origin >>"$LOG" 2>&1 || true
        fi
        if ! git -C "$PAYLOAD_REPO" checkout -q --detach "$PAYLOAD_REV" >>"$LOG" 2>&1; then
            say "warning: no revision $PAYLOAD_REV in the payload clone; using origin/master"
            git -C "$PAYLOAD_REPO" checkout -q --detach origin/master >>"$LOG" 2>&1 || true
        fi
    fi
fi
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

done_step "APM3 payload built (the DLL the game loads)"


if [ "$VERBOSE" = 1 ]; then
    say "building $APP_ID (apm3 + payload)..."
    flatpak-builder $clean_flag --disable-rofiles-fuse --ccache \
        --repo="$PWD/repo" build-dir "$MANIFEST"
else
    # Snapshot the module list: editing the manifest during the build must not
    # change the progress line.
    module_list=$(grep '^  - name:' "$MANIFEST" 2>/dev/null | sed 's/.*name: //')
    total=$(printf '%s\n' "$module_list" | grep -c . || true)
    flatpak-builder $clean_flag --disable-rofiles-fuse --ccache \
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
            printf '\r\033[K  [%02d:%02d] module %s/%s: %s' \
                $((elapsed / 60)) $((elapsed % 60)) "${index:-0}" "$total" "${module:-starting}" >&2
            sleep 2
        done
        printf '\r\033[K' >&2
    fi
    if wait "$pid"; then
        :
    else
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
run_or_fail flatpak install --user --reinstall --noninteractive --no-deps \
    "$LOCAL_REMOTE" "$APP_ID//stable"
run_quiet flatpak remote-modify --user --disable "$LOCAL_REMOTE"

# Flatpak exports the launcher entry and the icon from the app. Refresh the
# desktop and icon caches so a menu that does not watch the export directory
# notices the new files immediately.
exports=${XDG_DATA_HOME:-$HOME/.local/share}/flatpak/exports
entry=$exports/share/applications/$APP_ID.desktop
icon=$exports/share/icons/hicolor/scalable/apps/$APP_ID.svg
if [ -f "$entry" ] && [ -f "$icon" ]; then
    if command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database "$exports/share/applications" >/dev/null 2>&1 || true
    fi
    if command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -q -t "$exports/share/icons/hicolor" >/dev/null 2>&1 || true
    fi
else
    say "warning: Flatpak did not export $APP_ID.desktop / $APP_ID.svg"
fi
done_step "Flatpak installed ($APP_ID)"

if [ "$DEBUG" = 1 ]; then
    run_quiet flatpak install --user --reinstall --noninteractive --no-deps \
        "$LOCAL_REMOTE" "$APP_ID.Debug//stable" || true
fi

say ""
say "start the launcher inside the sandbox:"
say "  flatpak run $APP_ID"
