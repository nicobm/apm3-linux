# apm3-linux

Run Sega **APM3** ("ALL.Net P-ras MULTI Version 3") arcade games on Linux, as a
self-contained Flatpak: Wine, DXVK and the APM3 payload inside one sandbox,
Wayland only, no network, no host/home filesystem access.

APM3 games are 32-bit Windows programs that import `apm_x86.dll`, the client
library of the cabinet's APM3 system. This project ships an open-source payload
that replaces it, plus the loader that runs the game:

```
┌─ Flatpak (io.github.nicobm.Apm3Linux) ───────────────────┐
│  apm3                 run dir, payload install, launch   │
│  input server         evdev -> virtual arcade stick      │
│  Wine 11 + DXVK 3.2   Direct3D -> Vulkan -> Wayland      │
│  apm_x86.dll          the APM3 payload (this project)    │
└──────────────────────────────────────────────────────────┘
         game dump: /games/<game>/ (read-only)
```

The payload lives in
[windowsarcadeloader](https://github.com/aderumier/windowsarcadeloader)
(`crates/payload-apm3`, GPL-3.0-or-later). This repository is the host: the CLI,
the input server, the profiles and the Flatpak.

## Status

Working: Flatpak packaging, run directory, payload install, Wine launch,
keyboard input. Pending: SDL3 gamepad input, DXVK install into the prefix on
first run, more profiles.

## Build

The repository has a single script:

```sh
sudo dnf install -y flatpak-builder
./build-flatpak.sh
```

It installs Flathub and the Freedesktop runtime/SDK 26.08 (plus the
`rust-stable` and `mingw-w64` extensions), vendors the Rust crates, builds the
payload if `dist/wal_apm3.dll` is missing, runs `flatpak-builder`, and installs
from a local remote (`apm3-local`, disabled afterwards). Re-run it to update.

On Fedora Silverblue/Kinoite, run it inside a toolbox:

```sh
toolbox create --distro fedora --release 45 apm3-build
toolbox run -c apm3-build -- ./build-flatpak.sh
```

The Flatpak contains Wine 11 (the `org.winehq.Wine` build modules), DXVK 3.2 and
`apm3`. The game is **not** packaged.

## Run

The game dump goes under `/games` (the manifest grants it read-only):

```
/games/SenjinAleste/
  senxin_aleste_apm3.exe
  windata/
```

```sh
flatpak run io.github.nicobm.Apm3Linux doctor
flatpak run io.github.nicobm.Apm3Linux list
flatpak run io.github.nicobm.Apm3Linux run /games/SenjinAleste
```

`run` creates a writable run directory in the app's own data
(`~/.var/app/io.github.nicobm.Apm3Linux/data/apm3/games/<id>/`) with symlinks to
the game, installs the payload as `apm_x86.dll`, starts the input server on the
sandbox loopback (`127.0.0.1:33700`), and launches the game with Wine and
`WINEDLLOVERRIDES=apm_x86=n`.

## Input

Player 1's arcade stick is fed by the input server. The keyboard mapping:

| Action | Keys |
| --- | --- |
| Move | arrows or W A S D |
| Buttons 1-4 | Z X C V (or J K L I) |
| Start | Enter |
| Coin | 5 |
| Service | 6 |
| Test | Tab |

Reading `/dev/input` requires `--device=all` (already granted). SDL3 gamepad
support is the next change to `apm3-input`.

## Sandbox

| Permission | Why |
| --- | --- |
| `--socket=wayland` | Wayland only; `DISPLAY` is unset for the game |
| `--socket=pulseaudio` | audio |
| `--share=ipc` | Wine |
| `--unshare=network` | no outside network; the sandbox keeps its own loopback for the input server |
| `--device=all` | keyboard and gamepad |
| `--allow=multiarch` | 32-bit Wine |
| `--filesystem=/games:ro` | the user's game dump |

No `host`, no `home`.

## Roadmap

- SDL3 gamepad input (`apm3-input`).
- Install the bundled DXVK into the prefix on first run.
- More APM3 profiles, per-game patches and options.
- A portal-based game folder picker (instead of `/games`).
- Self-hosted OSTree repository for Silverblue.

## Legal

The code is GPL-3.0-or-later. APM3 games, their data and Sega's
`apm_x86.dll`/`amdaemon` are proprietary and are **not** part of this project:
bring your own dump. See [THIRD_PARTY.md](THIRD_PARTY.md).
