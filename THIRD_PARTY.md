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
| [librashader](https://github.com/SnowflakePowered/librashader/releases/tag/v0.12.1) | 0.12.1 | MPL-2.0 OR GPL-3.0-only | RetroArch **Slang** preset runtime linked by the payload (Direct3D 9); F7 applies it to the playfield |
| [libretro/slang-shaders](https://github.com/libretro/slang-shaders/blob/5abc83746610d90cced73d6fbe66538a2335fee1/crt/crt-easymode.slangp) (`crt/crt-easymode`, upstream `5abc837`) | GPL (by EasyMode) | the CRT preset and its `.slang` source, vendored in `src/apm3/shaders` and installed under `/app/share/apm3/shaders` |
| Wine Gecko / Wine Mono | — | — | **not** bundled: the game needs neither, and `mscoree`/`mshtml` are disabled so no installer dialog appears |

All license texts are collected in [`LICENSE.md`](LICENSE.md) and installed
once at `/app/share/apm3/LICENSE.md`.

## Provided by the runtime (not vendored)

| Component | License | Use |
| --- | --- | --- |
| [org.gnome.Platform](https://flathub.org/apps/org.gnome.Platform) 51 | LGPL-2.1-or-later and others | GTK 4, PyGObject, Python 3, SDL3, GStreamer, Mesa |
| `org.freedesktop.Platform.GL.default` | Mesa licenses | OpenGL/EGL/Vulkan drivers |

## Code reused

| Component | License | Use |
| --- | --- | --- |
| [`wal-protocol`](src/apm3/payload/crates/protocol) (`src/apm3/payload/crates/protocol`) | GPL-3.0-or-later | wire format between this host and the payload, reimplemented in Python in `src/wrapper/cli/apm3_core.py` (fork of [aderumier/windowsarcadeloader](https://github.com/aderumier/windowsarcadeloader)) |
| [`payload-apm3`](src/apm3/payload/crates/payload-apm3) (`src/apm3/payload/crates/payload-apm3`, `src/apm3/payload/crates/payload-common`) | GPL-3.0-or-later | the `apm_x86.dll`/`apm.dll` replacement, built from `src/apm3/payload/` (fork of [aderumier/windowsarcadeloader](https://github.com/aderumier/windowsarcadeloader)) and installed into the game |

`src/apm3/payload/` is the canonical APM3 source, kept in this repository so the
Flatpak build is self-contained. It came from
[nicobm/windowsarcadeloader](https://github.com/nicobm/windowsarcadeloader)
(fork of [aderumier/windowsarcadeloader](https://github.com/aderumier/windowsarcadeloader));
the fork and upstream are attribution/history and are not needed to build (the
fork may be removed). The modifications here are the CRT Slang shader
(librashader D3D9), the COM refcount fix and the D3D9 state-block restore
([`docs/shader-crash.md`](docs/shader-crash.md)).

The Python host reimplements the `wal-protocol` wire format; the payload is a build artifact
of the same upstream project. Keep the copyright notice and the GPL-3.0-or-later terms.

## Rust crates

The payload is Rust; its crates come from crates.io in `src/apm3/payload/`
(`src/apm3/payload/Cargo.lock` is the source of truth). Most are MIT/Apache-2.0
(`windows`, `windows-sys`, `miniz_oxide`, `aes`, ...); the Slang runtime is
[librashader 0.12.1](https://github.com/SnowflakePowered/librashader/releases/tag/v0.12.1)
(MPL-2.0 OR GPL-3.0-only), which pulls the preprocessor/compiler crates
`glslang` ([KhronosGroup/glslang](https://github.com/KhronosGroup/glslang)) and
`spirv-cross2` ([KhronosGroup/SPIRV-Cross](https://github.com/KhronosGroup/SPIRV-Cross));
their C/C++ sources carry their own licenses. The payload
vendors `librashader-runtime-d3d9` 0.12.1 in
[`src/deps/librashader-runtime-d3d9`](src/deps/librashader-runtime-d3d9) with
one change: its D3DX import is
`D3DX9_36` instead of `D3DX9_43`, because Wine implements
`D3DXGetShaderConstantTable` only in the former; it keeps the upstream license.
The runtime's D3D9 state block (save/apply around each filtered frame) is
upstream code; an earlier local build had it disabled while debugging, which
left the game's render target, viewport, shaders and textures overwritten (the
playfield went black and F8's original bezel never drew). It is restored.
The Linux host uses only the Python standard library and the GNOME runtime
(GTK4/PyGObject/SDL3), so this repository vendors no crates.

## Build-time toolchains (not shipped)

| Component | License | Use |
| --- | --- | --- |
| [MinGW-w64 SDK extension](https://flathub.org/apps/org.freedesktop.Sdk.Extension.mingw-w64) or the host's `mingw32-gcc-c++`/`mingw64-gcc-c++` packages | ZPL-2.1 and GPL-3.0-or-later/LGPL-3.0-or-later | C/C++ cross compiler for the Windows payload; librashader's `glslang` and `SPIRV-Cross` are C++ |
| Rust `i686-pc-windows-gnu` / `x86_64-pc-windows-gnu` standard libraries (`rustup target add ...`) | MIT OR Apache-2.0 | the Windows targets of the payload; the Flatpak Rust SDK extension only ships the Linux targets |

These are only needed while building; the installed Flatpak contains the
compiled payload DLLs.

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
