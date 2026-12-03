# Third-party components

This repository is GPL-3.0-or-later. It does not contain game data, game
executables, Sega's `apm_x86.dll`/`apm.dll`/`amdaemon`, keychip keys or ALL.Net
certificates.

## Bundled in the Flatpak (prebuilt, not modified)

The Flatpak includes the official Wine and DXVK release archives. The manifest
pins their URL and SHA-256; `flatpak-builder` downloads and verifies them at
build time, and they are installed read-only under `/app/share/apm3/`. The app
has no network permission and no runtime updater: a new version means a new
Flatpak build.

| Component | Version | License | Use |
| --- | --- | --- | --- |
| [Wine](https://www.winehq.org/) (Kron4ek `Wine-Builds`, vanilla amd64-wow64) | 11.23 | LGPL-2.1-or-later | runs 32-bit and 64-bit games, `/app/share/apm3/wine/bin/wine` |
| [DXVK](https://github.com/doitsujin/dxvk) | 3.2 | zlib | Direct3D 9 -> Vulkan, copied into the prefix when a Vulkan ICD exists |
| Wine Gecko / Wine Mono | — | — | **not** bundled: the game needs neither, and `mscoree`/`mshtml` are disabled so no installer dialog appears |

The license texts are installed beside them: `/app/share/apm3/wine/LICENSE`
(LGPL-2.1) and `/app/share/apm3/dxvk/LICENSE` (zlib).

## Provided by the runtime (not vendored)

| Component | License | Use |
| --- | --- | --- |
| [org.gnome.Platform](https://flathub.org/apps/org.gnome.Platform) 51 | LGPL-2.1-or-later and others | GTK 4, PyGObject, Python 3, SDL3, GStreamer, Mesa |
| `org.freedesktop.Platform.GL.default` | Mesa licenses | OpenGL/EGL/Vulkan drivers |

## Code reused

| Component | License | Use |
| --- | --- | --- |
| [`wal-protocol`](https://github.com/nicobm/windowsarcadeloader) (`crates/protocol`) | GPL-3.0-or-later | wire format between this host and the payload, reimplemented in Python in `python/apm3_core.py` (fork of [aderumier/windowsarcadeloader](https://github.com/aderumier/windowsarcadeloader)) |
| [`payload-apm3`](https://github.com/nicobm/windowsarcadeloader) (`crates/payload-apm3`) | GPL-3.0-or-later | the `apm_x86.dll`/`apm.dll` replacement, built from that fork and installed into the game |

The Python host reimplements the `wal-protocol` wire format; the payload is a build artifact
of the same upstream project. Keep the copyright notice and the GPL-3.0-or-later terms.

## Rust crates

Only the payload is Rust now; its crates come from crates.io in the payload repository
(`Cargo.lock` there is the source of truth), mostly MIT/Apache-2.0 (`windows-sys`,
`miniz_oxide`, `aes`, ...). The Linux host uses only the Python standard library and the
GNOME runtime (GTK4/PyGObject/SDL3), so this repository vendors no crates.

## Optional runtimes of the CLI (host use)

Outside the Flatpak the CLI can use another Wine if the bundled Wine is not available
(a development run outside the sandbox):

| Component | License | Use |
| --- | --- | --- |
| [org.winehq.Wine](https://flathub.org/apps/org.winehq.Wine) | LGPL-2.1-or-later | `--runtime flatpak-wine` |
| [umu-launcher](https://github.com/Open-Wine-Components/umu-launcher) | GPL-3.0 | `--runtime umu` (Proton) |

The Flatpak itself never calls `flatpak run`: it uses the bundled Wine, and only
falls back to `flatpak-wine`/`umu` when run outside the sandbox.

## Game data

APM3 games, their executables, data files and Sega's system software are proprietary. The
user supplies their own dump. This project does not distribute, download or link to game
data.
