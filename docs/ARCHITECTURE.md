# Architecture

```
┌─ Flatpak io.github.nicobm.Apm3Linux ──────────────────────┐
│  apm3-gui (Python/GTK4)  path + folder + play             │
│  apm3 (Python)           run dir, payload, env, launch    │
│  apm3-hostd (Rust)       evdev/SDL3 stick + xWMA decoder  │
│  payload (x86 / x64)     /app/share/apm3/wal_apm3*.dll    │
└───────────────────────────────────────────────────────────┘
   components (downloaded): data/apm3/components/{wine,dxvk}
   games (unpacked):        data/apm3/library/<id>
```

## One Flatpak, no compilation of the stack

`org.winehq.Wine` is a Flatpak **app**, and a Flatpak app cannot depend on
another app. Building Wine from source makes every build 20–40 minutes long and
pulls a long list of build dependencies. Instead, Wine and DXVK are
**components**: the launcher downloads prebuilt releases into the app data on
first run and can update them later (the Bottles model). The Flatpak itself only
contains this repository's code and the payload; SDL3, GTK4, PyGObject and
FFmpeg come from the `org.gnome.Platform` 51 runtime. The Linux host is
**Python** (CLI and GNOME launcher) plus one **Rust** daemon, `apm3-hostd`
(input server and xWMA decoder); the only code inside the game is the payload, a
Windows DLL written in Rust. Its source stays in the payload fork and is not
copied into this repository; only the compiled DLLs are used. No C is compiled:
the Rust payload is built from the fork and copied in, and `apm3-hostd` is built
inside the Flatpak SDK (std only, no crates).

`apm3` runs the newest `wine` from `data/apm3/components/wine/<version>/bin/wine`;
it never calls `flatpak run`.

## Components

| Component | Source | Installed as |
| --- | --- | --- |
| Wine | `Kron4ek/Wine-Builds` release, `wine-<version>-amd64-wow64.tar.xz` | `components/wine/<version>/` |
| DXVK | `doitsujin/dxvk` release, `dxvk-<version>.tar.gz` | `components/dxvk/<version>/` (`x32/`, `x64/`) |

- On startup, if Wine or DXVK is missing, the launcher opens **Components**
  automatically and downloads the missing components one after the other, with
  a progress bar and the component/version/asset name.
- On later startups it checks the GitHub API once. If a newer release exists it
  shows an `Adw.AlertDialog` (`Later` / `Open Components`); it never downloads
  an update by itself.
- The **Components** window has a refresh button. It spins a loader beside each
  row while checking, then shows a bottom toast (`Up to date`,
  `Update available` or `Connection error`). Rows show `up to date` or
  `needs update to <version>` as text, the release URL, and a
  **Download**/**Update** button only when there is an action.
- The version comes from `GET /releases/latest` (a published stable release),
  never from a tag or a commit.
- Downloads stream to a temporary file with a progress bar; the asset's
  SHA-256 (GitHub's `digest`, or `sha256sums.txt` for Wine) is verified before
  the tarball is unpacked.
- Versions are directories, so an update never overwrites the Wine a prefix was
  made with; `apm3` and `doctor` pick the newest.
- `Dependencies` shows the installed Wine and DXVK, the runtime and the library
  versions.
- The app must have network for this; the game does not need it.

## Launcher and CLI

`flatpak run io.github.nicobm.Apm3Linux` runs `apm3` with no arguments, which
execs `apm3-gui`. The launcher is a GTK4 window (840×520) with one bar: a path
entry, a folder button (opens a folder or an archive through the portal) and a
play button. Below it is the **Library**: one card per known game, each with a
play button and a three-dot drag handle to reorder the list. A path given on the
command line fills the entry and starts immediately.

The CLI keeps the terminal workflow: `run [GAME]`, `doctor`, `list`, `serve`.

## Network

The manifest uses `--share=network`: the launcher needs it to download and
update Wine/DXVK from GitHub. The sandbox also has its own loopback interface
(`bwrap` brings `lo` up), so the input server and the payload talk over
`127.0.0.1:33700` **inside** the sandbox.

`apm3` copies the installed DXVK DLLs into the prefix before launching (only for
the Vulkan renderer); if DXVK is not downloaded it falls back to wined3d/OpenGL.

## Filesystem

No `host`, no `home`, no game folder. The Flatpak ships no game data and no
Wine/DXVK. Two exceptions, both read-only:

- `--filesystem=xdg-download:ro` and `xdg-documents:ro`: a `.zip` in `~/Downloads`
  or `~/Documents` can be passed on the command line.
- the document portal: `flatpak run --file-forwarding io… @@ path @@` exposes the
  file the player picked.

The app data directory holds everything writable:

```
~/.var/app/io.github.nicobm.Apm3Linux/data/apm3/
  components/wine/<version>/        downloaded Wine
  components/dxvk/<version>/        downloaded DXVK (x32, x64)
  library/<id>/                     unpacked game (persistent, not RAM)
  library.json                      library entries + hidden (deleted) games
  games/<id>/                       run directory: symlinks, payload, saves
  prefix/                           the Wine prefix
```

The run directory links the game into a writable place:

```
games/<id>/
  senxin_aleste_apm3.exe -> ../../library/<id>/senxin_aleste_apm3.exe
  windata/               -> ../../library/<id>/windata
  apm_x86.dll            (copied payload)
  backup/  apms/         (writable saves)
```

## Renderer

When a Vulkan ICD exists (bare metal, or Mesa's `llvmpipe` in a virtual machine)
`apm3` copies the downloaded **DXVK** into the prefix and forces the D3D DLLs native. In a VM the Vulkan
loader is pinned to the `llvmpipe` ICD so the broken host drivers are not probed.
Only without any ICD it falls back to **wined3d on OpenGL**. `APM3_RENDERER` overrides the choice.
wined3d/OpenGL showed a black picture in a VM, so Vulkan (software or not) is
preferred; the GTK launcher uses `GSK_RENDERER=cairo` in a VM.

## Input

The payload implements the APM3 **API**, not the physical input: on a cabinet
`amdaemon` reads the I/O board and answers. Here `apm3-hostd` (Rust) reads the
devices and sends the virtual arcade stick over the `wal-protocol` wire format;
when the daemon is not installed, the Python `InputServer`/`DecoderServer` serve
the same protocols.

Keyboard: evdev when readable, plus the payload's own `GetAsyncKeyState` fallback
(F11/F8, arrows/WASD, ZXCV/JKLI). Gamepads: SDL3 from the runtime, which needs
`--device=all` (already granted). Both are OR-ed into player 1.

## Build

A single Python script, `build-flatpak.py`:

```sh
python3 build-flatpak.py
```

1. installs `flatpak`/`flatpak-builder`;
2. uses the **system** Flatpak installation for the freedesktop base, SDK,
   GL extension and the GNOME runtime/SDK 51: if the system Flathub remote does
   not exist it creates it with
   `flatpak remote-add --system flathub …` (GNOME/polkit password dialog) and
   installs those refs system-wide; the app itself stays per-user
   (`apm3-local`, disabled afterwards);
3. builds the payload for x86 and x86_64 from the payload checkout (or uses
   `APM3_PAYLOAD`/`APM3_PAYLOAD_X64`); the Python CLI installs `wal_apm3.dll`
   as `apm_x86.dll` for a 32-bit game and `wal_apm3_x64.dll` as `apm.dll` for a
   64-bit one;
4. `flatpak-builder`, export to `repo/`, install the app per-user from the
   local `apm3-local` remote with `--no-deps` (enabled for the install,
   disabled afterwards), so the runtime/SDK remain system-wide. The SDK's
   `rust-stable` extension compiles `apm3-hostd` (`--offline`, no crates).

Wine and DXVK are not part of the build: the launcher downloads them on first
run.

## Sandbox summary

| Permission | Why |
| --- | --- |
| `--socket=wayland` | Wayland only; `DISPLAY` unset for the game |
| `--socket=pulseaudio` | audio |
| `--share=ipc` | Wine |
| `--share=network` | download/update Wine and DXVK (loopback still used for input) |
| `--device=all` | keyboard, gamepad and `/dev/dri` |
| `--allow=multiarch` | 32-bit PE execution (WoW64) |
| `--filesystem=xdg-download:ro` | read a `.zip` from `~/Downloads` |
| `--filesystem=xdg-documents:ro` | read a `.zip` from `~/Documents` |
