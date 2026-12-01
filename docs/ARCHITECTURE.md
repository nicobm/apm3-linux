# Architecture

```
┌─ Flatpak io.github.nicobm.Apm3Linux ──────────────────────┐
│  apm3-gui (Python/GTK4)  path + folder + play             │
│  apm3 (Rust)             run dir, payload, env, launch    │
│  input server            evdev -> wal-protocol (loopback) │
│  Wine 11.23 (prebuilt)   /app/bin/wine                    │
│  DXVK 3.2 (prebuilt)     /app/share/apm3/dxvk             │
│  payload (x86 / x64)     /app/share/apm3/wal_apm3*.dll    │
└───────────────────────────────────────────────────────────┘
        game dump: /app/share/apm3/game (read-only)
```

## One Flatpak, no compilation of the stack

`org.winehq.Wine` is a Flatpak **app**, and a Flatpak app cannot depend on
another app. Building Wine from source was the first answer, but it made every
build 20–40 minutes long and pulled a long list of build dependencies. Instead
this Flatpak bundles a **prebuilt vanilla Wine** (Kron4ek `11.23`, wow64) and the
**DXVK 3.2 release**, and takes SDL3, GTK4 and PyGObject from the
`org.gnome.Platform` 51 runtime. Nothing C is compiled: the build only compiles
the Rust code of this repository (the CLI) and of the payload.

`apm3` runs `wine` directly from `/app/bin`; it never calls `flatpak run`.

## Launcher and CLI

`flatpak run io.github.nicobm.Apm3Linux` runs `apm3` with no arguments, which
execs `apm3-gui`. The launcher is a square GTK4 window with one bar: a path
entry, a folder button (opens a `.zip` through the portal) and a play button. A
path given on the command line fills the entry and starts immediately.

The CLI keeps the terminal workflow: `run [GAME]`, `doctor`, `list`, `serve`.

## Network

The manifest uses `--unshare=network`: the app has no outside network. The
sandbox still has its own loopback interface (`bwrap` brings `lo` up), so the
input server and the payload talk over `127.0.0.1:33700` **inside** the sandbox.

Because there is no network, DXVK cannot be downloaded at runtime: it is a
module of the Flatpak and `apm3` copies its DLLs into the prefix before
launching (only for the Vulkan renderer).

## Filesystem

No `host`, no `home`, no game folder. The build embeds the dump read-only at
`/app/share/apm3/game`. Two exceptions, both read-only:

- `--filesystem=xdg-download:ro` and `xdg-documents:ro`: a `.zip` in `~/Downloads`
  or `~/Documents` can be passed on the command line.
- the document portal: `flatpak run --file-forwarding io… @@ path @@` exposes the
  file the player picked.

The writable run directory (symlinks, saves) lives in the app's own data
directory:

```
~/.var/app/io.github.nicobm.Apm3Linux/data/apm3/games/<id>/
  senxin_aleste_apm3.exe -> /app/share/apm3/game/...
  windata/               -> /app/share/apm3/game/windata
  apm_x86.dll            (copied payload)
  backup/  apms/         (writable saves)
```

## Renderer

When a Vulkan ICD exists (bare metal, or Mesa's `llvmpipe` in a virtual machine)
`apm3` installs **DXVK** and forces the D3D DLLs native. In a VM the Vulkan
loader is pinned to the `llvmpipe` ICD so the broken host drivers are not probed.
Only without any ICD it falls back to **wined3d on OpenGL**. `APM3_RENDERER` overrides the choice.
wined3d/OpenGL showed a black picture in a VM, so Vulkan (software or not) is
preferred; the GTK launcher uses `GSK_RENDERER=cairo` in a VM.

## Input

The payload implements the APM3 **API**, not the physical input: on a cabinet
`amdaemon` reads the I/O board and answers. Here the native `apm3` reads the
devices and sends the virtual arcade stick over the `wal-protocol` wire format.

Keyboard: evdev when readable, plus the payload's own `GetAsyncKeyState` fallback
(F11/F8, arrows/WASD, ZXCV/JKLI). Gamepads: SDL3 from the runtime, which needs
`--device=all` (already granted). Both are OR-ed into player 1.

## Build

A single script, `build-flatpak.sh`:

1. installs `flatpak`/`flatpak-builder`;
2. adds Flathub, installs `org.gnome.Platform`/`org.gnome.Sdk` 51 and the
   `rust-stable`/`mingw-w64` extensions (branch 26.08);
3. `cargo vendor` (the Flatpak build has no network);
4. builds the payload for x86 and x86_64 from the payload checkout (or uses
   `APM3_PAYLOAD`/`APM3_PAYLOAD_X64`); the CLI installs `wal_apm3.dll` as
   `apm_x86.dll` for a 32-bit game and `wal_apm3_x64.dll` as `apm.dll` for a
   64-bit one;
5. `flatpak-builder`, export to `repo/`, install from the local `apm3-local`
   remote (enabled for the install, disabled afterwards).

## Sandbox summary

| Permission | Why |
| --- | --- |
| `--socket=wayland` | Wayland only; `DISPLAY` unset for the game |
| `--socket=pulseaudio` | audio |
| `--share=ipc` | Wine |
| `--unshare=network` | no outside network (loopback kept) |
| `--device=all` | keyboard, gamepad and `/dev/dri` |
| `--allow=multiarch` | 32-bit PE execution (WoW64) |
| `--filesystem=xdg-download:ro` | read a `.zip` from `~/Downloads` |
| `--filesystem=xdg-documents:ro` | read a `.zip` from `~/Documents` |
