#!/bin/sh
# Build and install apm3-linux as a self-contained Flatpak.
#
#   ./build-flatpak.sh [--debug]
#
# The Flatpak contains Wine (the same modules as org.winehq.Wine), apm3 and the
# APM3 payload. The game is NOT included: the user supplies it and it is
# exposed read-only at /games inside the sandbox.
#
# What it does, in order:
#   1. installs flatpak / flatpak-builder if missing (toolbox on Atomic hosts);
#   2. adds Flathub and installs the Freedesktop runtime/SDK 26.08 and the
#      rust-stable and mingw-w64 SDK extensions;
#   3. vendors the Rust crates (the Flatpak build has no network) and builds
#      wal_apm3.dll if it is not in dist/ yet;
#   4. flatpak-builder --repo=repo, then installs from a local remote.
#
# --debug also installs the .Debug runtime (gdb symbols); not needed to play.
#
# On Fedora Silverblue/Kinoite, run this inside a toolbox:
#   toolbox create --distro fedora --release 45 apm3-build
#   toolbox run -c apm3-build -- ./build-flatpak.sh
set -eu

cd "$(dirname "$0")"

APP_ID=io.github.nicobm.Apm3Linux
MANIFEST=flatpak/$APP_ID.yml
RUNTIME_VERSION=26.08
LOCAL_REMOTE=apm3-local
DEBUG=0
for arg in "$@"; do
    case "$arg" in
        --debug) DEBUG=1 ;;
        -h|--help) sed -n '2,27p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "unknown argument: $arg (see --help)" >&2; exit 2 ;;
    esac
done

say() { printf '%s\n' "$*" >&2; }

# --- 1. Flatpak tooling ----------------------------------------------------
if command -v rpm-ostree >/dev/null 2>&1 && [ ! -f /run/.toolboxenv ] && ! command -v flatpak-builder >/dev/null 2>&1; then
    say "note: rpm-ostree host without flatpak-builder: run this inside a toolbox."
    say "  toolbox create --distro fedora --release 45 apm3-build"
    say "  toolbox run -c apm3-build -- $0"
fi

if ! command -v flatpak >/dev/null 2>&1; then
    say "error: flatpak is not installed."
    say "  sudo dnf install -y flatpak flatpak-builder"
    exit 1
fi
if ! command -v flatpak-builder >/dev/null 2>&1; then
    if [ -f /run/.toolboxenv ] && command -v sudo >/dev/null 2>&1; then
        say "installing flatpak-builder in the toolbox..."
        sudo dnf install -y flatpak flatpak-builder
    else
        say "error: flatpak-builder is not installed."
        say "  sudo dnf install -y flatpak-builder"
        exit 1
    fi
fi

# --- 2. Flathub, runtime, SDK and extensions ------------------------------
flatpak_has_remote() {
    flatpak remotes --user --show-disabled --columns=name 2>/dev/null | grep -qx flathub ||
        flatpak remotes --user --columns=name 2>/dev/null | grep -qx flathub
}
if ! flatpak_has_remote; then
    say "adding the Flathub remote (user)..."
    flatpak remote-add --if-not-exists --user flathub \
        https://flathub.org/repo/flathub.flatpakrepo
fi

install_ref() {
    ref="$1"
    if flatpak info --user "$ref" >/dev/null 2>&1 || flatpak info "$ref" >/dev/null 2>&1; then
        return 0
    fi
    say "installing $ref..."
    flatpak install -y --noninteractive --user flathub "$ref" ||
        flatpak install -y --noninteractive flathub "$ref"
}

install_ref "org.freedesktop.Platform//$RUNTIME_VERSION"
install_ref "org.freedesktop.Sdk//$RUNTIME_VERSION"
install_ref "org.freedesktop.Sdk.Extension.rust-stable//$RUNTIME_VERSION"
install_ref "org.freedesktop.Sdk.Extension.mingw-w64//$RUNTIME_VERSION"

# --- 3. Offline cargo sources and the payload -----------------------------
if [ ! -d vendor ]; then
    say "vendoring the Rust crates (the Flatpak build has no network)..."
    mkdir -p .cargo
    cargo vendor vendor > .cargo/config.toml
fi
if [ ! -f flatpak/wal_apm3.dll ]; then
    if [ ! -f dist/wal_apm3.dll ]; then
        say "building apm3 and the payload first (./build.sh)..."
        ./build.sh
    fi
    cp dist/wal_apm3.dll flatpak/wal_apm3.dll
fi

# --- 4. Build, export and install -----------------------------------------
say "building $APP_ID (Wine + apm3; this takes a while)..."
flatpak-builder --user --force-clean --disable-rofiles-fuse \
    --install-deps-from=flathub \
    --repo="$PWD/repo" build-dir "$MANIFEST"

repo_uri=$(python3 -c 'import pathlib, sys
print(pathlib.Path(sys.argv[1]).as_uri())' "$PWD/repo")

flatpak remote-add --user --if-not-exists --no-gpg-verify --no-use-for-deps \
    "$LOCAL_REMOTE" "$repo_uri"
flatpak install --user --reinstall --noninteractive "$LOCAL_REMOTE" \
    "$APP_ID//stable"
flatpak remote-modify --user --disable "$LOCAL_REMOTE"

if [ "$DEBUG" = 1 ]; then
    flatpak install --user --reinstall --noninteractive "$LOCAL_REMOTE" \
        "$APP_ID.Debug//stable" || true
fi

say ""
say "installed: $APP_ID//stable"
say "run it inside the sandbox:"
say "  flatpak run $APP_ID doctor"
say "  flatpak run $APP_ID run /games/SenjinAleste"
say ""
say "the game folder must be under /games (the manifest grants it read-only)."
