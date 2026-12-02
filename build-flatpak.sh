#!/bin/sh
# Compatibility wrapper: the build script is build-flatpak.py.
exec python3 "$(dirname "$0")/build-flatpak.py" "$@"
