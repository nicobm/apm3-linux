# Architecture

```
┌─ Flatpak io.github.nicobm.Apm3Linux ──────────────────────┐
│  apm3-gui (Python/GTK4)  path + folder + play             │
│  apm3 (Python)           run dir, payload, env, launch    │
│  apm3-hostd (Rust)       evdev/SDL3 stick + xWMA decoder  │
│  payload (Rust, src/apm3/payload/)  apm3 DLLs            │
└───────────────────────────────────────────────────────────┘
   Wine / DXVK (bundled):    /app/share/apm3/{wine,dxvk}
   games (unpacked):        data/apm3/library/<id>
```

The wrapper (CLI, launcher, host daemon glue) is **100% Python**; everything
that runs inside the game is the Rust payload. The payload source is in
`src/apm3/payload/`, the canonical APM3 subset of
[aderumier/windowsarcadeloader](https://github.com/aderumier/windowsarcadeloader).
The upstream is attribution/history; the build does not need it. The vendored
librashader Direct3D 9 runtime lives in
`src/deps/librashader-runtime-d3d9`.

## One Flatpak, no compilation of the stack

`org.winehq.Wine` is a Flatpak **app**, and a Flatpak app cannot depend on
another app. Building Wine from source makes every build 20–40 minutes long and
pulls a long list of build dependencies. Instead, the official prebuilt Wine and
DXVK release archives are **bundled at build time**: the manifest pins their URL
and SHA-256, `flatpak-builder` downloads and verifies them, and they are
installed read-only under `/app/share/apm3/`. The app itself has **no network
permission** and no runtime downloader. SDL3, GTK4, PyGObject and FFmpeg come
from the `org.gnome.Platform` 51 runtime. The Linux host is **Python** (CLI and
GNOME launcher) plus one **Rust** daemon, `apm3-hostd` (input server and xWMA
decoder); the only code inside the game is the payload, a Windows DLL written in
Rust. Its source is `src/apm3/payload/` in this repository (the APM3 subset of
`aderumier/windowsarcadeloader`); `build.py` cross-compiles it with
Cargo + mingw to a 32-bit **Windows PE DLL** (`i686-pc-windows-gnu`) and
installs it. A Linux `.so` cannot be loaded by the game inside Wine. No C is
compiled by this project: the payload is Rust, and `apm3-hostd` is built inside
the Flatpak SDK (std only, no crates).
librashader's third-party C++ shader compiler (glslang/SPIRV-Cross) is built by
Cargo into the payload as a dependency; see `docs/shader-crash.md`.

`apm3` runs `/app/share/apm3/wine/bin/wine`; it never calls `flatpak run`.

## Bundled Wine and DXVK

Wine 11.23 and DXVK 3.2 are official release archives pinned by URL and SHA-256
in the manifest. `flatpak-builder` downloads and verifies them at build time and
installs them read-only under `/app/share/apm3/{wine,dxvk}`; they are part of the
app. There is no runtime downloader, Components window or update check: a new
Wine or DXVK means a new Flatpak build. `Dependencies` shows the bundled
versions.

On the first play `apm3` creates the prefix with the bundled Wine and copies
DXVK into it.

## Launcher and CLI

`flatpak run io.github.nicobm.Apm3Linux` runs `apm3` with no arguments, which
execs `apm3-gui`. The launcher is a GTK4 window (840×520) with one bar: the
chosen path, a folder button (archive picker) and a play button; **Menu → Add
game folder…** opens the folder picker. Both pickers use the document portal.
Below it is the **Library**: one card per known game, each with a play button
and a three-dot drag handle to reorder the list. A path given on the command
line (through `--file-forwarding`) fills the entry and starts immediately.

The CLI keeps the terminal workflow: `run [GAME]`, `doctor`, `list`.

## Network

The Flatpak has **no network permission**: `--share=network` is not granted, so
the app cannot reach any network (Wine and DXVK are downloaded at build time).
The sandbox still has its own loopback interface (`bwrap` brings `lo` up), so
the input server and the payload talk over `127.0.0.1:33700` **inside** the
sandbox; nothing leaves it.

`apm3` copies the installed DXVK DLLs into the prefix before launching (only for
the Vulkan renderer); if DXVK is not found it falls back to wined3d/OpenGL.

## Filesystem

No `host`, no `home`, no game folder and no `--filesystem` permission. The only
way a game enters the sandbox is the document portal:

- the GTK file/folder picker (`org.freedesktop.portal.FileChooser`) runs outside
  the sandbox and returns a path under `/run/user/…/doc/…` for the chosen file
  or folder;
- `flatpak run --file-forwarding io… @@ path @@` does the same from the CLI.

The app data directory holds everything writable:

```
~/.var/app/io.github.nicobm.Apm3Linux/data/apm3/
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
`apm3` copies the bundled **DXVK** into the prefix and forces the D3D DLLs native. In a VM the Vulkan
loader is pinned to the `llvmpipe` ICD so the broken host drivers are not probed.
Only without any ICD it falls back to **wined3d on OpenGL**. `APM3_RENDERER` overrides the choice.
wined3d/OpenGL showed a black picture in a VM, so Vulkan (software or not) is
preferred; the GTK launcher uses `GSK_RENDERER=cairo` in a VM.

## Input

The payload implements the APM3 **API**, not the physical input: on a cabinet
`amdaemon` reads the I/O board and answers. Here `apm3-hostd` (Rust) reads the
devices and sends the virtual arcade stick over the `wal-protocol` wire format;
`apm3-hostd` is required: the input server and the xWMA decoder live there, not in Python.

Keyboard: evdev when readable, plus the payload's own `GetAsyncKeyState` fallback
(F11/F8, arrows/WASD, ZXCV/JKLI). The payload also installs a low-level keyboard
hook and reads the physical scan codes: Wine's Wayland driver can fail to map a
non-US layout to virtual keys, and the scan codes are layout-independent. It
also restores the game window's focus at startup. Gamepads: SDL3 from the
runtime, which needs `--device=input` (already granted). Both are OR-ed into
player 1.

The game imports XInput and DirectInput and enumerates raw input devices; when
Wine reports a controller it switches to a gamepad mode where it ignores both
the keyboard and the APM3 switches. The Flatpak hides the controller from
Wine in two layers: a small `no_std` Rust XInput stub installed in the prefix
(`xinput1_3,xinput9_1_0,xinput1_4=n`) and WineBus' controller backends off
(`Enable SDL=0`, `DisableHidraw=1`, `DisableInput=1`, `DisableUdevd=1`).
DirectInput and raw input then see only the keyboard and mouse, never the pad.
The controller is still read by `apm3-hostd` through SDL and delivered as APM3
switches. `APM3_XINPUT=native` uses Wine's own XInput instead.

## Build

A single Python script, `build.py`:

```sh
python3 build.py
```

1. picks a rootless build container: Fedora atomic editions (Silverblue,
   Kinoite, Bazzite) always use a `fedora-apm3-build` **toolbox**; Fedora
   Workstation and other distributions use whichever of `toolbox`/`distrobox`
   is installed, ask with a `1) toolbox  2) distrobox` menu when both are, and
   offer to install one with the distro's package manager when neither is.
   Both containers run the local `fedora-apm3-build` image, tagged from Fedora
   45 (`registry.fedoraproject.org/fedora-toolbox:45`), and re-execute
   `build.py` inside it. It installs `flatpak-builder`, `gcc`/`g++`/`make` and
   the mingw-w64 C/C++ payload toolchain there, so nothing is installed
   natively; `--toolbox`/`--distrobox`/`APM3_BUILD_BACKEND` force the choice
   and `native` uses the host toolchain;
2. before entering the container, installs the missing refs in the host's
   **system** Flathub installation when there is one (Silverblue), because the
   rootless container cannot write `/var/lib/flatpak`; inside it prefers the
   **system** Flathub remote (Silverblue's) and installs the
   freedesktop base, SDK, GL extension and the GNOME runtime/SDK 51 in the
   system Flatpak installation; the user installation is the fallback when
   there is no system remote. The app itself is installed per-user from the
   local `apm3-local` remote;
3. builds the payload for x86 and x86_64 from `src/apm3/payload/` (the Rust workspace in
   this repository; `APM3_PAYLOAD_REPO` points it at a fork checkout instead,
   and `APM3_PAYLOAD`/`APM3_PAYLOAD_X64` skip the build); the Python CLI
   installs `wal_apm3.dll` as `apm_x86.dll` for a 32-bit game and
   `wal_apm3_x64.dll` as `apm.dll` for a 64-bit one;
4. `flatpak-builder`, export to `repo/`,
   install the app per-user from the local `apm3-local` remote with `--no-deps`
   (enabled for the install, disabled afterwards; `--no-gpg-verify`). The SDK's `rust-stable`
   extension compiles `apm3-hostd` (`--offline`, no crates).

Wine and DXVK are part of the build: `flatpak-builder` downloads and verifies
the pinned archives.

## Sandbox summary

| Permission | Why |
| --- | --- |
| `--socket=wayland` | Wayland only; `DISPLAY` unset for the game |
| `--socket=pulseaudio` | audio |
| `--share=network` (not granted) | **none**: the Flatpak cannot reach any network |
| `--device=input` | keyboard and gamepad (`/dev/input`) |
| `--device=dri` | GPU (`/dev/dri`) |
| `--allow=multiarch` | 32-bit PE execution (WoW64) |

No `host`, no `home`, no network and no `--filesystem` rule: the pickers and
`--file-forwarding` go through the document portal, which exposes only the
chosen path.
