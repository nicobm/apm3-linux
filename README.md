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

> One-page version of this workflow: [index.html](index.html).

## Status

Working: Flatpak packaging, run directory, payload install, Wine launch,
keyboard and SDL3 gamepad input, DXVK install into the prefix. Pending: more
profiles.

## Workflow (from zero)

1. Install the builder (once):

   ```sh
   sudo dnf install -y flatpak-builder
   ```

2. Build and install the Flatpak:

   ```sh
   ./build-flatpak.sh
   ```

   The first run downloads the Flathub runtime/SDK and the Wine/DXVK sources and
   compiles Wine: expect ~1–2 GB and 30–60 minutes. Re-run it to update.

3. Put your dump under `/games/<name>/` (read-only for the app):

   ```
   /games/SenjinAleste/
     senxin_aleste_apm3.exe
     windata/
   ```

4. Check the sandbox:

   ```sh
   flatpak run io.github.nicobm.Apm3Linux doctor
   ```

5. Play:

   ```sh
   flatpak run io.github.nicobm.Apm3Linux run /games/SenjinAleste
   ```

On the first `run`, `apm3` creates the Wine prefix (`wineboot`), installs the
bundled DXVK into it, then launches the game. Later runs reuse the prefix.

## Build

The repository has a single script:

```sh
sudo dnf install -y flatpak-builder
./build-flatpak.sh
```

It installs Flathub and the Freedesktop runtime/SDK 26.08 (plus the
`rust-stable` and `mingw-w64` extensions), vendors the Rust crates, builds the
payload from the `windowsarcadeloader` checkout (or uses `APM3_PAYLOAD`), runs
`flatpak-builder`, and installs from a local remote (`apm3-local`, disabled
afterwards). The build needs network to fetch the Wine/DXVK sources; the app
itself runs with no network.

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
`WINEDLLOVERRIDES=d3d8,d3d9,d3d10core,d3d11,dxgi=n;apm_x86=n` (DXVK native).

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

Gamepads are read with **SDL3**: D-pad or left stick moves, South/East/West/North
map to buttons 1-4, LB/RB to 5/6, Start to start, Back to coin.

The keyboard stays on evdev: SDL3 only delivers keyboard events to a focused
window, and during play the game owns the focus. Both sources are OR-ed into
player 1. Reading `/dev/input` requires `--device=all` (already granted).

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

- More APM3 profiles, per-game patches and options.
- A portal-based game folder picker (instead of `/games`).
- Self-hosted OSTree repository for Silverblue.

## Troubleshooting

- **`doctor` says `runtime: FAIL`** — the Flatpak should contain Wine; if it
  does not, the build did not finish. Re-run `./build-flatpak.sh`.
- **Black screen / no Vulkan** — check `flatpak run io.github.nicobm.Apm3Linux
  doctor`; the `vulkan` row must list at least one ICD. DXVK is installed on the
  first `run`.
- **No input** — the input server needs `/dev/input`; the manifest grants
  `--device=all`. Without a readable keyboard, the game boots but receives no
  buttons.
- **`/games` is empty from inside the app** — the manifest grants `/games`
  read-only; the dump must be a real directory there, not a symlink outside it.

## Legal

The code is GPL-3.0-or-later. APM3 games, their data and Sega's
`apm_x86.dll`/`amdaemon` are proprietary and are **not** part of this project:
bring your own dump. See [THIRD_PARTY.md](THIRD_PARTY.md).
