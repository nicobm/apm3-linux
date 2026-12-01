#!/bin/sh
# Build apm3 and the APM3 payload into dist/.
#
#   ./build.sh
#
# Output:
#   dist/apm3            our CLI (native)
#   dist/wal_apm3.dll    the payload, installed in the game as apm_x86.dll
#
# The payload is built from the windowsarcadeloader checkout (mingw required):
# set APM3_PAYLOAD_REPO to its path (default: ../windowsarcadeloader), or point
# APM3_PAYLOAD at an already built wal_apm3.dll.
set -eu

cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PATH"

PROFILE=${PROFILE:-release}
if [ "$PROFILE" = release ]; then
    cargo build --release
    BIN=target/release/apm3
else
    cargo build
    BIN=target/debug/apm3
fi

mkdir -p dist
cp "$BIN" dist/apm3.tmp && mv -f dist/apm3.tmp dist/apm3

if [ -n "${APM3_PAYLOAD:-}" ]; then
    cp "$APM3_PAYLOAD" dist/wal_apm3.dll
else
    PAYLOAD_REPO=${APM3_PAYLOAD_REPO:-../windowsarcadeloader}
    if [ -x "$PAYLOAD_REPO/tools/build-apm3-fedora.sh" ]; then
        "$PAYLOAD_REPO/tools/build-apm3-fedora.sh"
        cp "$PAYLOAD_REPO/dist/payloads/wal_apm3.dll" dist/wal_apm3.dll
    elif [ -f "$PAYLOAD_REPO/dist/payloads/wal_apm3.dll" ]; then
        cp "$PAYLOAD_REPO/dist/payloads/wal_apm3.dll" dist/wal_apm3.dll
    else
        echo "warning: payload not found (set APM3_PAYLOAD or APM3_PAYLOAD_REPO)" >&2
    fi
fi

echo
ls -l dist
