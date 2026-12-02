# flatpak/

`wal_apm3.dll` (32-bit) and `wal_apm3_x64.dll` (64-bit) are **build
artifacts**, not source. `build-flatpak.py` builds them from the separate
payload repository
[nicobm/windowsarcadeloader](https://github.com/nicobm/windowsarcadeloader)
(a fork of [aderumier's](https://github.com/aderumier/windowsarcadeloader)), or
copies them from `APM3_PAYLOAD` / `APM3_PAYLOAD_X64`.

They are compiled Windows DLLs and are ignored by git. The Flatpak manifest
installs them in `/app/share/apm3/`; `apm3` copies the right one next to the
game as `apm_x86.dll` or `apm.dll`.

The Rust payload source does **not** live in this repository. The Linux host
(launcher, CLI, input server, Wine/DXVK manager) is Python under `../python/`
and `../gui/`; no Rust sources from this repository are built.
