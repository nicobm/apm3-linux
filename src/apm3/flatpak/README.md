# src/apm3/flatpak

`wal_apm3.dll` (32-bit) and `wal_apm3_x64.dll` (64-bit) are **build
artifacts**, not source. `build-flatpak.py` builds them from
[`../payload`](../payload) (the Rust workspace in this repository) or copies
them from `APM3_PAYLOAD` / `APM3_PAYLOAD_X64`.

They are compiled Windows DLLs and are ignored by git. The Flatpak manifest
installs them in `/app/share/apm3/`; `apm3` copies the right one next to the
game as `apm_x86.dll` or `apm.dll`.

The Rust payload source lives in [`../payload`](../payload); the Linux host is
Python under [`../../wrapper`](../../wrapper).
