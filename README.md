# apm3-linux

Run Sega APM3 arcade games on Linux as a Flatpak, with an open-source payload and arcade input.

Run Sega **APM3** (*ALL.Net P-ras MULTI Version 3*) games on Linux under Wine + DXVK inside a networkless, Wayland-only Flatpak, with a pure-Rust payload and host tools. The repository is a Cargo workspace (`apm3-core`, `apm3`, `apm3-gui`, `apm3-hostd`, `apm3-tools`).

## Background

Most APM3 games import 32-bit `apm_x86.dll` (some 64-bit titles import `apm.dll`). This project replaces it with an open-source Rust payload and adds a GTK4/libadwaita launcher, CLI, and gamepad/audio daemon. No game data is included.

## Install

Dependencies:

- Runtime: Flatpak, a Wayland compositor, PipeWire or PulseAudio, and a Vulkan ICD (recommended); gamepad optional.
- Build: `flatpak-builder`, GNOME 51 runtime/SDK, Rust extension, `gcc`/`g++`/`make`, `mingw-w64`, and the Rust targets `i686-pc-windows-gnu` and `x86_64-pc-windows-gnu`.

Build the Windows payloads and install the Flatpak:

```bash
cargo build --release --manifest-path src/payload/Cargo.toml --target i686-pc-windows-gnu
cargo build --release --manifest-path src/payload/Cargo.toml --target x86_64-pc-windows-gnu
flatpak-builder --user --install --force-clean build-dir flatpak/io.github.nicobm.Apm3Linux.yml
```

## Usage

```bash
flatpak run io.github.nicobm.Apm3Linux
flatpak run --file-forwarding io.github.nicobm.Apm3Linux @@ ~/Downloads/game.zip @@
flatpak run io.github.nicobm.Apm3Linux doctor
flatpak run --file-forwarding io.github.nicobm.Apm3Linux run @@ /path/to/game-dir @@
```

`P` pauses, `F8` cycles the view, `F11` toggles fullscreen, and `Esc` closes. Gamepads are read directly from `/dev/input/event*`.

## Technologies

- 100% Rust host/payload crates; the only C++ is `librashader`'s Slang compiler.
- GTK4 + libadwaita; Wine 11.23 + DXVK 3.2; `librashader` CRT shader.
- Flatpak sandbox: Wayland, PulseAudio, GPU, input; no network or host/home filesystem access.
- `apm3-hostd` decodes xWMA audio via runtime FFmpeg.

## Game Data

No game files or copyrighted assets are included; supply your own legally obtained dump. Per-game profiles live in `profiles/`.

## Thanks

- [aderumier/windowsarcadeloader](https://github.com/aderumier/windowsarcadeloader) for the upstream APM3 Rust payload.
- Kron4ek/Wine-Builds, doitsujin/dxvk, SnowflakePowered/librashader, and EasyMode (`crt-easymode`).
- Developed with AI assistance from DeepSeek and Hy4 using OpenCode.

## Contributing

Questions and pull requests are welcome in [GitHub Issues](https://github.com/nicobm/apm3-linux/issues). Run `cargo fmt`, `cargo clippy`, and the workspace tests before opening a PR.

## License

GPL-3.0-or-later. See [LICENSE](LICENSE), [THIRD_PARTY.md](THIRD_PARTY.md), and [SECURITY.md](SECURITY.md). © 2026 nicobm.
