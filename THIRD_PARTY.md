# Third-party components

This repository is GPL-3.0-or-later. It does not contain game data, game executables, Sega's
`apm_x86.dll`/`amdaemon`, keychip keys or ALL.Net certificates.

## Bundled by the Flatpak (prebuilt, not modified)

| Component | Version | License | Use |
| --- | --- | --- | --- |
| [Wine](https://www.winehq.org/) (Kron4ek `Wine-Builds`, vanilla amd64-wow64) | 11.23 | LGPL-2.1-or-later | runs the 32-bit game, `/app/bin/wine` |
| [DXVK](https://github.com/doitsujin/dxvk) | 3.2 | zlib | Direct3D 9 -> Vulkan, copied into the prefix on bare metal |
| Wine Gecko / Wine Mono | — | — | **not** bundled: the game needs neither, and `mscoree`/`mshtml` are disabled so no installer dialog appears |

## Provided by the runtime (not vendored)

| Component | License | Use |
| --- | --- | --- |
| [org.gnome.Platform](https://flathub.org/apps/org.gnome.Platform) 51 | LGPL-2.1-or-later and others | GTK 4, PyGObject, Python 3, SDL3, GStreamer, Mesa |
| `org.freedesktop.Platform.GL.default` | Mesa licenses | OpenGL/EGL/Vulkan drivers |

## Code reused

| Component | License | Use |
| --- | --- | --- |
| [`wal-protocol`](https://github.com/aderumier/windowsarcadeloader) (`crates/protocol`) | GPL-3.0-or-later | wire format between this host and the payload |
| [`payload-apm3`](https://github.com/aderumier/windowsarcadeloader) (`crates/payload-apm3`) | GPL-3.0-or-later | the `apm_x86.dll` replacement, built from its repository and installed into the game |

`wal-protocol` is consumed as a pinned git dependency (see `Cargo.toml`); the payload is a
build artifact of the same upstream project. If a crate is copied into this repository, keep
its copyright notice and the GPL-3.0-or-later terms.

## Rust crates

The CLI and the payload use crates from crates.io (vendored under `vendor/` for the offline
build), mostly MIT/Apache-2.0: `clap`, `anyhow`, `evdev`, `sdl3`, `serde`, `toml`,
`windows-sys`, `miniz_oxide`, `aes`. Their licenses ship with each crate in `vendor/`.

## Optional runtimes of the CLI (host use)

Outside the Flatpak the CLI can use another Wine if `wine` is not the bundled one:

| Component | License | Use |
| --- | --- | --- |
| [org.winehq.Wine](https://flathub.org/apps/org.winehq.Wine) | LGPL-2.1-or-later | `--runtime flatpak-wine` |
| [umu-launcher](https://github.com/Open-Wine-Components/umu-launcher) | GPL-3.0 | `--runtime umu` (Proton) |

The Flatpak itself never calls `flatpak run`: it uses its bundled Wine.

## Game data

APM3 games, their executables, data files and Sega's system software are proprietary. The
user supplies their own dump. This project does not distribute, download or link to game
data.
