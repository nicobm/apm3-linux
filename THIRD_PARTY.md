# Third-party components

This repository is GPL-3.0-or-later. It does not contain game data, game executables, Sega's
`apm_x86.dll`/`amdaemon`, keychip keys or ALL.Net certificates.

## Runtime dependencies (not vendored)

| Component | License | Use |
| --- | --- | --- |
| [org.winehq.Wine](https://flathub.org/apps/org.winehq.Wine) | LGPL-2.1-or-later | Wine runtime from Flathub (`flatpak run`), the default |
| [umu-launcher](https://github.com/Open-Wine-Components/umu-launcher) | GPL-3.0 | alternative runtime (Proton/DXVK/VKD3D), invoked as `umu-run` |
| [Proton / GE-Proton](https://github.com/ValveSoftware/Proton) | mixed (see upstream) | Wine + DXVK + VKD3D, downloaded by umu |
| [Wine](https://www.winehq.org/) | LGPL-2.1-or-later | fallback runtime, `wine` in `PATH` |
| DXVK / VKD3D-Proton | zlib / LGPL | Direct3D -> Vulkan, installed by `winetricks dxvk` or shipped by Proton |

## Code reused

| Component | License | Use |
| --- | --- | --- |
| [`wal-protocol`](https://github.com/aderumier/windowsarcadeloader) (`crates/protocol`) | GPL-3.0-or-later | wire format between this host and the payload |
| [`payload-apm3`](https://github.com/aderumier/windowsarcadeloader) (`crates/payload-apm3`) | GPL-3.0-or-later | the `apm_x86.dll` replacement, built from its repository and installed into the game |

`wal-protocol` is consumed as a pinned git dependency (see `Cargo.toml`); the payload is a
build artifact of the same upstream project. If a crate is copied into this repository, keep
its copyright notice and the GPL-3.0-or-later terms.

## Game data

APM3 games, their executables, data files and Sega's system software are proprietary. The
user supplies their own dump. This project does not distribute, download or link to game
data.
