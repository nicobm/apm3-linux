# apm3-linux

Run Sega **APM3** ("ALL.Net P-ras MULTI Version 3") arcade games on Linux, natively on
Wayland and Vulkan, without a hardware emulator.

APM3 games are 32-bit Windows programs that import `apm_x86.dll`, the client library of the
cabinet's APM3 system. This project replaces that library with an open-source payload and
runs the game through Wine/Proton:

```
apm3 (this CLI)
 ├─ input server          evdev/SDL3 -> virtual arcade stick (wal-protocol)
 ├─ run directory         symlinks to your game, payload installed as apm_x86.dll
 └─ umu-run / wine        Proton + DXVK/VKD3D -> Vulkan -> Wayland
```

The payload itself lives in
[windowsarcadeloader](https://github.com/aderumier/windowsarcadeloader)
(`crates/payload-apm3`, GPL-3.0-or-later). This repository is the host: the CLI, the input
server, the profiles and (later) the Flatpak.

## Status

Early. The CLI can prepare a run directory, install the payload, serve the keyboard as
player 1's arcade stick and launch the game through `org.winehq.Wine` (Flathub),
`umu-run` or `wine`. `apm3 serve` runs the input server alone, for a game started by
Bottles or a plain Wine prefix. Gamepad support, more profiles, a host input daemon and the
Flatpak are next.

## Requirements

- Linux with Wayland and a Vulkan driver (DXVK does the Direct3D -> Vulkan translation).
- A Wine runtime, in this order of preference:
  - **Wine from Flathub** (recommended):

    ```sh
    flatpak install flathub org.winehq.Wine
    ```

  - [umu-launcher](https://github.com/Open-Wine-Components/umu-launcher) (`umu-run` in `PATH`);
  - a Wine build in `PATH` (`wine`).

  `apm3 run` detects the first one available; force one with `--runtime flatpak-wine`, `--runtime umu` or `--runtime wine`.
- The APM3 payload, `wal_apm3.dll`, built from
  [windowsarcadeloader](https://github.com/aderumier/windowsarcadeloader):

  ```sh
  # in that repository
  sudo dnf install -y mingw32-gcc mingw32-binutils mingw64-gcc
  rustup target add i686-pc-windows-gnu
  cargo build --release --target i686-pc-windows-gnu -p wal-payload-apm3
  # target/i686-pc-windows-gnu/release/wal_apm3.dll
  ```

- Your own game dump. No game data, keys or `amdaemon` is distributed here.

## Build

```sh
cargo build --release
```

## Use

```sh
# tell apm3 where the payload is (or copy it to ~/.local/share/apm3/wal_apm3.dll)
export APM3_PAYLOAD=/path/to/wal_apm3.dll

./target/release/apm3 doctor          # Wayland, Vulkan, runtime, payload, input
./target/release/apm3 list            # bundled profiles
./target/release/apm3 run /games/SenjinAleste --dry-run   # show the command and env
./target/release/apm3 run /games/SenjinAleste
```

`run` builds `~/.local/share/apm3/games/<id>/` with symlinks to the game, installs the
payload as `apm_x86.dll`, starts the input server on `127.0.0.1:33700`, and runs the game
through the detected runtime.

With `org.winehq.Wine` the command is `flatpak run` with the run directory and the prefix
granted read-write, `--socket=wayland`, `DISPLAY` unset, and the payload's environment
(`WINEDLLOVERRIDES=apm_x86=n`, `WAL_PORT=33700`, `WAL_APM3_*`):

```sh
flatpak run --cwd=~/.local/share/apm3/games/senxin-aleste \
  --filesystem=~/.local/share/apm3/games/senxin-aleste:rw \
  --filesystem=~/.local/share/apm3/prefix:rw \
  --share=network --socket=wayland --unset-env=DISPLAY \
  --env=WINEPREFIX=~/.local/share/apm3/prefix \
  --env=WINEDLLOVERRIDES=apm_x86=n --env=WAL_PORT=33700 \
  org.winehq.Wine senxin_aleste_apm3.exe -a
```

`org.winehq.Wine` does not ship DXVK: install it once in the prefix (it needs network)
so Direct3D 9 goes to Vulkan:

```sh
flatpak run --command=winetricks \
  --filesystem=~/.local/share/apm3/prefix:rw \
  --env=WINEPREFIX=~/.local/share/apm3/prefix \
  org.winehq.Wine -q dxvk
```

`WINEPREFIX` defaults to `~/.local/share/apm3/prefix` (override with `APM3_PREFIX`).

## Input

For now the keyboard drives player 1:

| Action | Keys |
| --- | --- |
| Move | arrows or W A S D |
| Buttons 1-4 | Z X C V (or J K L I) |
| Start | Enter |
| Coin | 5 |
| Service | 6 |
| Test | Tab |

Reading `/dev/input` needs permission. If `apm3 doctor` reports `input: FAIL`, add your user
to the `input` group and log in again:

```sh
sudo usermod -aG input "$USER"
```

### Optional: manual Wine prefix (Bottles, plain Wine)

This is **not** the main path — that is `apm3 run`, and later the Flatpak. It is for a game
already managed by Bottles or a plain Wine prefix. `apm3 serve` runs the input server alone:

```sh
apm3 serve --port 33700
```

Then, in the bottle or prefix:

1. copy `wal_apm3.dll` as `apm_x86.dll` next to the game's `.exe` (64-bit games: `apm.dll`);
2. set `WINEDLLOVERRIDES=apm_x86=n` and `WAL_PORT=33700`;
3. start the executable (`senxin_aleste_apm3.exe -a` for Senxin Aleste).

The payload retries the connection every 500 ms until the server is up. `apm3 serve
--no-input` keeps the port open without reading a device: the game boots, without input.

## Roadmap

- Gamepad (and arcade encoders) in `apm3-input`.
- A host input daemon and a Unix socket transport (`WAL_SOCKET`) for sandboxed Flatpak
  builds.
- More APM3 profiles, per-game patches and options.
- Flatpak manifest (umu + payload bundled, game supplied by the user).
- Silverblue: the same Flatpak, no system packages.

## Legal

The code is GPL-3.0-or-later. APM3 games, their data and Sega's `apm_x86.dll`/`amdaemon` are
proprietary and are **not** part of this project: bring your own dump. See
[THIRD_PARTY.md](THIRD_PARTY.md).
