# apm3-linux

Run Sega APM3 arcade games on Linux as a Flatpak, with an open-source payload and arcade input.

Run Sega **APM3** (*ALL.Net P-ras MULTI Version 3*) arcade games on Linux as a Flatpak: the open-source APM3 payload, Wine, and DXVK inside one sandbox. Wayland only, no host/home filesystem access, and **no network access at all** — written in **100% Rust** (host launcher, CLI, daemon, Windows payload DLLs, and developer tools).

The repository is named `apm3-linux` and is a Cargo workspace; the main host crates are `apm3-core`, `apm3`, `apm3-gui`, `apm3-hostd`, and `apm3-tools`.

## Table of Contents

- [Background](#background)
- [Install](#install)
- [Usage](#usage)
- [Games and Profiles](#games-and-profiles)
- [Sandbox, Renderer and Sound](#sandbox-renderer-and-sound)
- [No Game Data](#no-game-data)
- [Project Layout](#project-layout)
- [Troubleshooting](#troubleshooting)
- [Maintainers](#maintainers)
- [Thanks](#thanks)
- [Contributing](#contributing)
- [License](#license)

## Background

Most APM3 games are 32-bit Windows programs that import `apm_x86.dll`; some 64-bit titles import `apm.dll`. This project ships an open-source Rust payload that replaces it, plus a native Rust Linux host (`apm3-gui`, `apm3` CLI, and `apm3-hostd` daemon) that runs the game under Wine + DXVK inside a networkless Wayland Flatpak sandbox.

```text
┌─ Flatpak (io.github.nicobm.Apm3Linux) ───────────────────┐
│  apm3-gui (Rust/GTK4)  launcher: path, library, play     │
│  apm3 (Rust)           CLI: run dir, payload, launch     │
│  apm3-hostd (Rust)     evdev stick + xWMA decoder        │
│  Wine + DXVK           in-app: Direct3D -> Vulkan / GL   │
│  apm payload (Rust)    wal_apm3.dll / wal_apm3_x64.dll   │
└──────────────────────────────────────────────────────────┘
         games: provided at run time (no game data inside)
```

### Status

- Flatpak packaging, GTK4/libadwaita launcher (portal pickers, archive unpacking, library, game removal), run directory, x86/x64 payload install, Wine 11.23 + DXVK 3.2 launch, scan-code keyboard, and direct evdev gamepad input are working.
- Renderer is selected automatically: DXVK/Vulkan whenever a Vulkan ICD exists (bare metal, or `llvmpipe` in a VM); wined3d/OpenGL only when none exists.
- **Senxin Aleste works 100%** (boot, coin and start, gameplay, shots and explosions, music, F11, and **F8** view cycling: original bezel → scaled playfield → scaled playfield with the CRT shader).

---

### Technologies Used

- **Language:** 100% Rust across the Linux host (`apm3-core`, `apm3`, `apm3-gui`, `apm3-hostd`), developer tools (`apm3-tools`), and Windows payload DLLs (`payload-apm3`, `xinput-stub`). The only C++ is `librashader`'s third-party Slang shader compiler (`glslang`/`SPIRV-Cross`) compiled into the payload by Cargo.
- **GUI:** GTK4 + libadwaita (`gtk4-rs`, `libadwaita`).
- **Windows Compatibility & Graphics:** Wine (`amd64-wow64`, 11.23) + DXVK (3.2) + `librashader-runtime-d3d9` (0.12.1) with `crt-easymode.slangp` CRT shader.
- **Audio:** Wine ADPCM + host-side `apm3-hostd` xWMA decoder via runtime FFmpeg (`WAL_APM3_HOST_AUDIO=1` and `WAL_APM3_COMMIT_NOW=1`).
- **Packaging:** Flatpak (`org.gnome.Platform//51`, `org.gnome.Sdk//51`, `org.freedesktop.Sdk.Extension.rust-stable`).

---

## Install

### Dependencies

- **Play (Flatpak):** `flatpak`, a Wayland compositor, PipeWire or PulseAudio, and ideally a Vulkan ICD (gamepad optional; no X11, no network).
- **Build:** `flatpak-builder`, `org.gnome.Platform//51`, `org.gnome.Sdk//51`, `org.freedesktop.Sdk.Extension.rust-stable`, `gcc`/`g++`/`make`, `mingw-w64` (`i686` and `x86_64`), and Rust/Cargo with `i686-pc-windows-gnu` and `x86_64-pc-windows-gnu` targets (~2.5 GB disk space).

---

### Build

First build the Windows payload DLLs (`i686-pc-windows-gnu` and `x86_64-pc-windows-gnu`) into `src/payload/dist/` and `src/xinput-stub/dist/`, then build and install the Flatpak:

```bash
cargo build --release --manifest-path src/payload/Cargo.toml --target i686-pc-windows-gnu
cargo build --release --manifest-path src/payload/Cargo.toml --target x86_64-pc-windows-gnu
flatpak-builder --user --install --force-clean build-dir flatpak/io.github.nicobm.Apm3Linux.yml
flatpak run io.github.nicobm.Apm3Linux
```

## Usage

### Launcher & CLI

```bash
flatpak run io.github.nicobm.Apm3Linux
flatpak run --file-forwarding io.github.nicobm.Apm3Linux @@ ~/Downloads/game.zip @@
flatpak run io.github.nicobm.Apm3Linux doctor
flatpak run io.github.nicobm.Apm3Linux list
flatpak run --file-forwarding io.github.nicobm.Apm3Linux run @@ /path/to/game-folder @@
```

### Controls

- **In-game keyboard:** physical scan codes are read by the payload's low-level hook (`P`/Pause → `Enter`, `F8` cycles bezel / playfield / playfield + CRT shader, `F11` toggles fullscreen, `Esc` closes).
- **Gamepads:** read directly from `/dev/input/event*` by `apm3-hostd` (`APM3_HOSTD_SDL_GAMEPAD=1` opts into SDL3). An XInput stub (`APM3_XINPUT=stub`, default) and WineBus registry hiding keep Wine from hijacking keyboard/APM3 switches.

---

## Games and Profiles

Per-game profiles live in [`profiles/`](profiles/) (`senxin-aleste.toml`, `nosferatu-lilinor.toml`). Upstream [windowsarcadeloader](https://github.com/aderumier/windowsarcadeloader/tree/master/systemprofiles/apm3) documents 23 APM3 titles whose settings can be adapted to this TOML format.

---

## Sandbox, Renderer and Sound

- **Sandbox:** `--socket=wayland`, `--socket=pulseaudio`, `--device=dri`, `--device=input`, `--allow=multiarch`. No `--share=network`, no `host`/`home` access; file picking uses the Flatpak portal.
- **Renderer:** DXVK/Vulkan when any Vulkan ICD is available (including `llvmpipe` in VMs); `wined3d`/OpenGL otherwise (`APM3_RENDERER=vulkan|opengl` overrides).
- **Sound:** `WAL_APM3_HOST_AUDIO=1` routes xWMA buffers over loopback to `apm3-hostd` (which decodes via FFmpeg and caches PCM).

---

## No Game Data

> **This project does not provide any game files, game data, assets, artwork, or other copyrighted content.** It contains only the loader, the payload, the Flatpak definition, per-game profiles, and the `crt-easymode` shader preset. You must supply your own legally obtained game dump; nothing is downloaded or bundled at run time.

---

## Project Layout

```text
apm3-linux/
├── Cargo.toml                         # Workspace for Linux host crates and tools
├── Cargo.lock                         # Pinned dependency lockfile
├── LICENSE                            # GPL-3.0-or-later license
├── SECURITY.md                        # Threat model and verification notes
├── THIRD_PARTY.md                     # Third-party notices
├── docs/
│   ├── architecture.md                # Design notes
│   ├── flatpak.md                     # Manifest, modules, sandbox, installed layout
│   └── shader-crash.md                # D3D9 shader state block & COM refcount notes
├── flatpak/
│   ├── io.github.nicobm.Apm3Linux.yml # Flatpak manifest
│   ├── apm3-gui.desktop
│   └── io.github.nicobm.Apm3Linux.svg
├── profiles/                          # Per-game TOML profiles (Senxin Aleste, Nosferatu Lilinor)
├── tools/                             # Pure-Rust developer & test helpers (apm3-tools)
│   ├── Cargo.toml
│   └── src/bin/
│       ├── apm3_harness.rs            # Scripted virtual stick runner inside Flatpak
│       ├── apm3_playtest.rs           # Audio capture, scripted stick, hang detector
│       ├── apm3_volume.rs             # Mute/restore game BGM for audio tests
│       ├── apm3_wma_decode.rs         # RIFF/XWMA container builder & FFmpeg check
│       └── mingw_static_link.rs       # MinGW static libstdc++/libwinpthread wrapper
└── src/
    ├── core/                          # apm3-core: profiles, run dir, payload, Wine/DXVK
    ├── cli/                           # apm3: CLI (`run`, `doctor`, `list`)
    ├── gui/                           # apm3-gui: GTK4/libadwaita launcher
    ├── hostd/                         # apm3-hostd: evdev/SDL3 stick + xWMA decoder
    ├── payload/                       # Windows DLL workspace (i686/x86_64-pc-windows-gnu)
    ├── xinput-stub/                   # no_std XInput stub DLL
    └── deps/                          # Vendored librashader-runtime-d3d9 0.12.1 patch
```

---

## Troubleshooting

- **`doctor` says `runtime: FAIL`:** Bundled Wine is missing; reinstall the Flatpak.
- **Black screen / no Vulkan:** Run `flatpak run io.github.nicobm.Apm3Linux doctor` and verify at least one Vulkan ICD is listed.
- **Keyboard works only after unplugging controller:** Ensure `APM3_XINPUT=native` is not set so `xinput: stub` remains active.
- **Controller does nothing:** Check `--device=input` permission and `doctor` `input gamepad` output; try `APM3_HOSTD_SDL_GAMEPAD=1`.

---

## Maintainers

- [nicobm](https://github.com/nicobm)

## Thanks

- **[aderumier/windowsarcadeloader](https://github.com/aderumier/windowsarcadeloader)** for the upstream APM3 Rust payload.
- **Kron4ek/Wine-Builds**, **doitsujin/dxvk**, **SnowflakePowered/librashader**, and **EasyMode** (`crt-easymode`).
- Developed with AI assistance from DeepSeek V4.1 Flash 1017, DeepSeek V4 Pro, and Hy4 Flash using OpenCode.

## Contributing

Questions and bug reports are welcome in [GitHub Issues](https://github.com/nicobm/apm3-linux/issues). Pull requests are accepted; please keep changes focused and make sure `cargo fmt`, `cargo clippy`, and the workspace tests pass before opening one.

## License

Released under **GPL-3.0-or-later** ([`LICENSE`](LICENSE), © 2026 nicobm). See [`THIRD_PARTY.md`](THIRD_PARTY.md) and [`SECURITY.md`](SECURITY.md).
