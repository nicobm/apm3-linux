# apm3-linux

Run Sega **APM3** ("ALL.Net P-ras MULTI Version 3") arcade games on Linux, as a
Flatpak: the APM3 payload and the launcher inside one sandbox, plus a component
manager that downloads Wine and DXVK the first time (the Bottles model). Wayland
only, no host/home filesystem access.

APM3 games are 32-bit Windows programs that import `apm_x86.dll`, the client
library of the cabinet's APM3 system. This project ships an open-source payload
that replaces it, plus the loader that runs the game. It opens with a small
GTK4 launcher: paste the game folder or an archive (`.zip`, `.rar`, `.7z`,
`.tar.*`) and press play.

```
┌─ Flatpak (io.github.nicobm.Apm3Linux) ───────────────────┐
│  apm3-gui             GTK4 launcher: path, search, play  │
│  apm3                 CLI: run dir, payload, launch      │
│  input server         evdev -> virtual arcade stick      │
│  Wine + DXVK          in-app: Direct3D -> Vulkan / GL    │
│  apm_x86.dll          the APM3 payload (this project)    │
└──────────────────────────────────────────────────────────┘
         games: provided at run time (no game data inside)
```

The payload lives in
[windowsarcadeloader](https://github.com/aderumier/windowsarcadeloader)
(`crates/payload-apm3`, GPL-3.0-or-later). This repository is the host: the CLI,
the input server, the profiles and the Flatpak.

> One-page version of this workflow: [index.html](index.html).

## Status

Working: Flatpak packaging, GTK4 launcher (scans `~/Downloads`/`~/Documents`,
unpacks archives, library, delete games, Components manager with progress and
update checks), run directory, payload install (x86 and x64), Wine launch,
keyboard and SDL3 gamepad input. No game data and no Wine/DXVK are bundled: the
launcher downloads the components and takes the games you provide. The renderer
is picked automatically: DXVK/Vulkan on bare metal, wined3d/OpenGL in a virtual
machine. Pending: more profiles; xWMA sound effects under Wine.

## Why not Bottles?

Bottles can run these games: create a bottle, install the game, copy the payload
as `apm_x86.dll`, and it boots. That is fine for a one-off. What it does not give
you is a repeatable setup, and that is what this project adds:

| | Bottles | apm3-linux |
| --- | --- | --- |
| Start | create a bottle, install, copy the DLL, set the overrides | `flatpak run io…` |
| Payload install | by hand, every bottle | on every run |
| Wine / DXVK | whatever the bottle has | downloaded in Components, SHA-256 checked, one click to update |
| Per-game args, patches, test mode | by hand | profile TOML, matched by executable |
| Input | host setup | evdev keyboard + SDL3 gamepads, served to the payload |
| Renderer | manual | DXVK on bare metal, wined3d in a VM |
| Sandbox | the bottle | no `host`/`home`, Wayland only; network only for components |
| Reproducible | depends on the machine | same artifact anywhere |

Bottles is still the fastest way to experiment with a new title; once it works,
the steps become a profile here.

## Dependencies

Everything the game needs comes from three places: the Flatpak (the CLI, the
launcher, the profiles and the payload), the GNOME runtime (SDL3, GTK4,
PyGObject), and the components the launcher downloads (the latest prebuilt
vanilla Wine and DXVK releases; 11.23 and 3.2 when this was written). The host
only provides Flatpak, a Wayland session and an audio server. No C library is
compiled; only the Rust CLI and the payload are built.

### To build (once)

| Dependency | Why |
| --- | --- |
| `flatpak` and `flatpak-builder` | build and install the app; the script adds the Flathub remote and installs the runtime/SDK it needs |
| `python3` | resolves the local repository path for the install step |
| Rust and Cargo (`~/.cargo/bin` on `PATH`) | builds `apm3` and `wal_apm3.dll`, the payload |
| `i686-w64-mingw32-gcc` and `x86_64-w64-mingw32-gcc` + binutils | link the 32-bit and 64-bit Windows payloads (`mingw32-*`, `mingw64-*`) |
| ~1.5 GB of disk and network access | GNOME runtime/SDK of the first build (a few minutes, nothing compiled) |

The script installs `org.gnome.Platform`/`org.gnome.Sdk` 51 and the
`org.freedesktop.Sdk.Extension.mingw-w64` and `rust-stable` extensions by itself;
only `flatpak-builder` (and `cargo` for the payload) have to be present already.

### To play

| Dependency | Why |
| --- | --- |
| Flatpak | runs the app |
| a Wayland compositor | the sandbox only gets `--socket=wayland`, no XWayland |
| PipeWire or PulseAudio | the sandbox only gets `--socket=pulseaudio` |
| network on first run | the launcher downloads Wine (~94 MiB) and DXVK (~18 MiB) from GitHub |
| a Vulkan driver (bare metal) | DXVK renders through Vulkan; in a VM the game uses OpenGL/wined3d and the guest's GL |
| a gamepad (optional) | read with SDL3; the keyboard always works |

No X11, no host `/home`. The sandbox has network only so the launcher can
download and update Wine/DXVK; the game itself needs no outside network.

## Games

APM3 titles known to run with this loader and payload. The payload is the same
for every APM3 title; per-game differences (arguments, resolution, test program,
patches, online flags) live in a profile.

**Profiles included:** Senxin Aleste (32-bit, the reference) and Nosferatu
Lilinor (Unity, 64-bit: the payload is installed as `apm.dll`). The launcher adds
any game whose executable matches a profile (name, and SHA-256 when the profile
has one).

**Other known APM3 titles:**

- Blade Strangers
- BlazBlue: Cross Tag Battle (2.0)
- Cotton Rock 'n' Roll
- Dead or Alive 6
- Dengeki Bunko: Fighting Climax Ignition
- Goonya Fighter APM3 Edition
- Guilty Gear -Strive-
- Guilty Gear Xrd REV 2
- Kasiori
- Koihime Enbu RyoRaiRai Version 3
- Milkchan
- Nosferatu Lilinor
- Otoshu DX
- Pengo! Online
- Puyo Puyo e-Sports
- Rolling Gunner
- Sega World Drivers Championship
- Shanghai IV Ryuumon Hiyaku
- Sonic Wings Reunion
- Tapping Skill Test
- Umihara Kawase Fresh! for AC
- Under Night In-Birth Exe:Late[cl-r]
- Virtua Fighter 3tb Online
- Virtua Fighter eSports

This repository ships the Senxin Aleste and Nosferatu Lilinor profiles. The
upstream project has profiles for 23 APM3 titles in
[`systemprofiles/apm3`](https://github.com/aderumier/windowsarcadeloader/tree/master/systemprofiles/apm3),
which can be adapted to the `profiles/apm3/*.toml` format; Sega World Drivers
Championship and Sonic Wings Reunion may also need their own profile or patches.

No game data is included: bring your own dump.

## Workflow (from zero)

1. Install `flatpak-builder` (once), with your distribution's package manager:

   | Distribution | Command |
   | --- | --- |
   | Fedora Workstation | `sudo dnf install flatpak-builder` |
   | Debian / Ubuntu | `sudo apt install flatpak-builder` |
   | Arch | `sudo pacman -S flatpak-builder` |
   | openSUSE | `sudo zypper install flatpak-builder` |
   | Alpine | `sudo apk add flatpak-builder` |

   Any Wayland desktop with Flatpak works; X11 is not required.

   Fedora Silverblue / Kinoite / Bazzite: run the script inside a toolbox; it
   re-executes itself there when `flatpak-builder` is missing:

   ```sh
   toolbox create --assumeyes apm3-build
   toolbox run -c apm3-build -- ./build-flatpak.sh
   ```

2. Build and install the Flatpak:

   ```sh
   ./build-flatpak.sh
   ```

   No game is embedded: the Flatpak is a general APM3 loader. The first build
   downloads the GNOME runtime/SDK (~1.5 GB, a few minutes); Wine and DXVK are
   downloaded by the launcher afterwards. Nothing C is compiled.

3. Check the sandbox:

   ```sh
   flatpak run io.github.nicobm.Apm3Linux doctor
   ```

4. Play:

   ```sh
   flatpak run io.github.nicobm.Apm3Linux
   ```

   The GTK4 launcher opens and scans `~/Downloads` and `~/Documents` for known
   games. Paste a folder or an archive, or use the folder button. The first time
   it opens **Components** and downloads Wine and DXVK.

On the first play `apm3` creates the Wine prefix (`wineboot`) with the
downloaded Wine and copies DXVK into it. Later runs reuse the prefix.

## Build

The repository has a single script:

```sh
./build-flatpak.sh
```

Install `flatpak-builder` first (see the workflow); on Fedora Workstation:

```sh
sudo dnf install -y flatpak-builder
```

It installs Flathub and the GNOME runtime/SDK 51 (plus the `rust-stable` and
`mingw-w64` extensions), vendors the Rust crates, builds the payload (x86 and
x64) from the `windowsarcadeloader` checkout (or uses `APM3_PAYLOAD` /
`APM3_PAYLOAD_X64`), runs `flatpak-builder`, and installs from a local remote
(`apm3-local`, disabled afterwards). It prints one line per finished phase
(`✓ 1/5 … ✓ 5/5`); `--verbose` streams the whole build output. The build
needs network to fetch the runtime and the SDK extensions; Wine and DXVK are
downloaded by the launcher, not by the build. Nothing C is compiled: the
downloaded Wine (Kron4ek vanilla) and DXVK are prebuilt, and SDL3/GTK4 come from
the runtime. The `flatpak-builder` output goes to `build.log` (git-ignored); pass
`--verbose` to stream it, otherwise only the last lines are shown on failure.

On Fedora Silverblue/Kinoite, run it inside a toolbox (the script does this
automatically when needed):

```sh
toolbox create --assumeyes apm3-build
toolbox run -c apm3-build -- ./build-flatpak.sh
```

The Flatpak contains `apm3`, the GTK4 launcher, the profiles and the payload. It
contains no game data and no Wine/DXVK: the launcher downloads the components
into its own data directory, and takes the games from `~/Downloads`/`~/Documents`
(or a path you paste), unpacking them into the same data directory.

## Run

`flatpak run io.github.nicobm.Apm3Linux` with no arguments opens the **GTK4
launcher** (also in the app menu as *APM3 Games*). The subcommands stay for the
terminal:

```sh
flatpak run io.github.nicobm.Apm3Linux            # launcher
flatpak run io.github.nicobm.Apm3Linux game.zip   # launcher, plays it
flatpak run io.github.nicobm.Apm3Linux <folder>   # launcher, plays it
flatpak run io.github.nicobm.Apm3Linux doctor
flatpak run io.github.nicobm.Apm3Linux list
```

A path on the command line can be a folder or an archive (`.zip`, `.rar`, `.7z`,
`.tar.*`); the launcher opens with it filled in and starts it. The sandbox does
not see the host home: files under `~/Downloads` or `~/Documents` are readable
(read-only mounts), and any other file can be opened through the document
portal:

```sh
flatpak run --file-forwarding io.github.nicobm.Apm3Linux @@ /path/to/game.zip @@
```

There is no host filesystem permission: a game outside the Flatpak is not
visible. Put it in `~/Downloads`/`~/Documents` (or use the portal) and open it
from the launcher.

`run` creates a writable run directory in the app's own data
(`~/.var/app/io.github.nicobm.Apm3Linux/data/apm3/games/<id>/`) with symlinks to
the game folder you give it, installs the payload as `apm_x86.dll`, starts the input
server on the sandbox loopback (`127.0.0.1:33700`), and launches the game with
Wine. On bare metal the overrides are `d3d8,d3d9,d3d10core,d3d11,dxgi=n` (DXVK
native); in a VM they are `=b` (wined3d/OpenGL), see [Renderer](#renderer).

## Launcher (GTK4)

A window with one bar:

```
[ game folder or .zip ]  [ find ]  [ play ]
```

- On start it scans `~/Downloads` and `~/Documents` for known games (executable
  name and, when the profile has one, SHA-256) and lists them in the **Library**
  below the bar, one row per game with its own play button.
- Paste a folder or an archive (`.zip`, `.rar`, `.7z`, `.tar.*`) or pick one
  with the folder button. A path given to `flatpak run io…` fills the entry and
  plays immediately.
- **Play** runs the folder, or unpacks the archive first into
  `~/.var/app/io…/data/apm3/library/<id>` (persistent, not RAM); `.zip` is read
  by Python, the others by `bsdtar`. A progress bar appears while unpacking. The
  library records each entry in `~/.var/app/io…/data/apm3/library.json`.
- The hamburger menu has **Components**, **Delete games** and **Dependencies**.
- **Delete games**: select all or pick games one by one (trash button); a
  confirmation says the originals in `~/Downloads`/`~/Documents` are untouched.
  Only the copies inside the app data are deleted, and the game stays hidden
  from the next scan.
- **Components** downloads and updates Wine and DXVK (see below).
- The launcher only reads the file you pick (the GTK file dialog goes through
  the portal); it never gets access to `/home`.
- The window uses libadwaita, so it follows the system light/dark setting with no
  extra configuration.

## Components (Wine and DXVK)

Wine and DXVK are not part of the Flatpak: the launcher manages them like
Bottles manages its runners.

```
~/.var/app/io.github.nicobm.Apm3Linux/data/apm3/components/
  wine/<version>/bin/wine             (Kron4ek vanilla amd64-wow64)
  dxvk/<version>/x32/*.dll  dxvk/<version>/x64/*.dll
```

- On the first launch, if Wine or DXVK is missing, **Components** opens
  automatically.
- Each row shows the installed version and the latest GitHub release; the
  button is **Download**, **Update** (installed version behind) or **Up to
  date**.
- Downloads show a progress bar (MiB and fraction); the SHA-256 published by
  GitHub for the asset is verified before installing, and a mismatch aborts.
- **Verify** re-hashes the installed files against the manifest recorded at
  install time. If anything is missing or changed it says so and offers
  **Reinstall**.
- `apm3` always runs the newest installed version; `Dependencies` shows what is
  installed. Nothing is written to `/app`: updates only add a version directory,
  so an older game prefix keeps working.
- The checks use the GitHub API (`Kron4ek/Wine-Builds` and `doitsujin/dxvk`);
  the sandbox has network only for this.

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

### In game

| Key | Action |
| --- | --- |
| **F8** | playfield only: the bezel is removed and the 224×288 playfield fills the screen (Senxin Aleste profile) |
| **F11** | borderless fullscreen ↔ a 70 % 16:9 window |

F8 needs `WAL_APM3_NOBEZEL = "1"` in the profile (the game itself starts with its
bezel); `WAL_APM3_NOBEZEL_START = "1"` also starts playfield-only. The window
keeps its title bar; `WAL_APM3_F11_DECORATIONS = "0"` makes it borderless (a
plain resize, no window-manager animation).

The game keeps resetting its device to fullscreen every frame. While F11 has it
in a window the payload turns those resets into windowed ones at the window size
(a fullscreen reset on a window that does not cover the monitor is
`D3DERR_INVALIDCALL`). That is also why the playfield reference is dropped
before every `Reset`: a live `DEFAULT` pool resource makes Direct3D refuse it.

The keyboard stays on evdev: SDL3 only delivers keyboard events to a focused
window, and during play the game owns the focus. Both sources are OR-ed into
player 1. Reading `/dev/input` requires `--device=all` (already granted).

## Sandbox

| Permission | Why |
| --- | --- |
| `--socket=wayland` | Wayland only; `DISPLAY` is unset for the game |
| `--socket=pulseaudio` | audio |
| `--share=ipc` | Wine |
| `--share=network` | the launcher downloads/updates Wine and DXVK; the input server still uses the sandbox loopback |
| `--device=all` | keyboard, gamepad and `/dev/dri` (3D) |
| `--allow=multiarch` | 32-bit PE execution (WoW64) |
| `--filesystem=xdg-download:ro` | read a `.zip` from `~/Downloads` |
| `--filesystem=xdg-documents:ro` | read a `.zip` from `~/Documents` |

No `host`, no `home`. The Flatpak ships no game data and no Wine/DXVK; only
`~/Downloads` and `~/Documents` are visible (read-only) and the portal for a file you pick with
`flatpak run --file-forwarding io… @@ path @@` (a `flatpak run` flag, not a
permission).

## Renderer

`apm3` picks the renderer at runtime:

| Environment | Renderer |
| --- | --- |
| any machine with a Vulkan ICD (bare metal, or `llvmpipe` in a VM) | **DXVK -> Vulkan** |
| no Vulkan ICD | **wined3d -> OpenGL** |

In a virtual machine the Vulkan loader is pinned to the `llvmpipe` ICD
(`VK_ICD_FILENAMES`), so it does not probe the host's broken drivers (and the
`radv`/`vdrm` Mesa noise is gone); `APM3_VULKAN_ICD` overrides the path.
`APM3_RENDERER=vulkan` or `APM3_RENDERER=opengl` forces one. The Vulkan device in
a VM without a real GPU is Mesa's `llvmpipe` (software rendering):
slow, but it renders. wined3d/OpenGL showed a black picture in that setup, so it
is only used when there is no Vulkan ICD. `doctor` reports the chosen renderer
and the ICDs it found. The GTK launcher uses `GSK_RENDERER=cairo` in a VM.

## Sound

Wine decodes the ADPCM music from the runtime. The sound effects of this game
are xWMA, which Wine's decoder can handle but with ~0.75 s of latency per voice;
the game creates one voice per shot and frees it in ~100 ms, so the shot is
dropped before it can be heard (and the music stalls while the decode blocks).

## Roadmap

- xWMA sound effects (see Sound): route them to a warm voice pool or drop the
  decoder latency in Wine.
- More APM3 profiles, per-game patches and options.
- Import several games from the launcher (today it plays one at a time).

## Troubleshooting

- **`doctor` says `runtime: FAIL`** — Wine is not downloaded yet. Open the
  launcher and use **Components** → **Download** (or let it open on first
  launch). `doctor` also lists the component paths.
- **Black screen / no Vulkan** — check `flatpak run io.github.nicobm.Apm3Linux
  doctor`; the `vulkan` row must list at least one ICD. In a VM the game uses
  OpenGL/wined3d instead (no DXVK install needed).
- **Vulkan warnings in a VM** (`radv ... failed to initialize`) — the launcher
  and the CLI avoid Vulkan in a VM; if you force `APM3_RENDERER=vulkan` in a
  guest without a GPU, DXVK falls back to `llvmpipe` on the CPU.
- **No input** — the input server needs `/dev/input`; the manifest grants
  `--device=all`. Without a readable keyboard, the game boots but receives no
  buttons.
- **The launcher lists no game** — put the archive or folder in `~/Downloads`
  or `~/Documents`, or paste its path in the entry. A game is added to the
  Library only when its executable matches a profile (name and SHA-256).

## Legal

The code is GPL-3.0-or-later. APM3 games, their data and Sega's
`apm_x86.dll`/`amdaemon` are proprietary and are **not** part of this project:
bring your own dump. See [THIRD_PARTY.md](THIRD_PARTY.md).
