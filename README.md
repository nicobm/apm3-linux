# apm3-linux

Build and install the Flatpak with one command:

```sh
python3 build.py
```

On Fedora it builds inside the `fedora-apm3-build` toolbox; on any other
distribution it uses the rootless `fedora-apm3-build` distrobox (Fedora 45).
Then start the launcher:

```sh
flatpak run io.github.nicobm.Apm3Linux
```

> **This project does not provide any game files, game data, assets, artwork or
> other copyrighted content.** It contains only the loader, the payload, the
> Flatpak definition and the CRT shader preset. You must supply your own
> legally obtained game dump; nothing is downloaded or bundled at run time.

Run Sega **APM3** ("ALL.Net P-ras MULTI Version 3") arcade games on Linux, as a
Flatpak: the APM3 payload, Wine and DXVK inside one sandbox. Wayland only, no
host/home filesystem access, and **no network access at all**: the Flatpak has
no network permission.

Most APM3 games are 32-bit Windows programs that import `apm_x86.dll`; some
64-bit titles import `apm.dll`. That is the client library of the cabinet's APM3
system. This project ships an open-source payload
that replaces it, plus the loader that runs the game. The Linux host is
**Python** (launcher, CLI, Wine/DXVK manager) plus a small **Rust** daemon,
`apm3-hostd`, for the input server and the xWMA decoder; the payload is the
only piece inside the game, a Windows DLL written in Rust. Its source lives in
[`src/apm3/payload/`](src/apm3/payload/) in this repository: the APM3 subset of
[aderumier/windowsarcadeloader](https://github.com/aderumier/windowsarcadeloader),
with the CRT Slang shader (librashader, Direct3D 9) added here. The wrapper is
**100% Python** and the payload **100% Rust**; the only C++ is librashader's
third-party shader compiler (glslang/SPIRV-Cross), built into the payload by
Cargo. It opens with a small GTK4 launcher: paste the game folder or an archive
(`.zip`, `.rar`, `.7z`, `.tar.*`) and press play.

```
┌─ Flatpak (io.github.nicobm.Apm3Linux) ───────────────────┐
│  apm3-gui             GTK4 launcher: path, search, play  │
│  apm3                 CLI: run dir, payload, launch      │
│  apm3-hostd (Rust)    evdev/SDL3 stick + xWMA decoder    │
│  Wine + DXVK          in-app: Direct3D -> Vulkan / GL    │
│  apm payload          apm_x86.dll / apm.dll              │
└──────────────────────────────────────────────────────────┘
         games: provided at run time (no game data inside)
```

The payload source is [`src/apm3/payload/`](src/apm3/payload/) in this repository (the APM3
subset of the fork; see [Payload source](#payload-source)). `build.py`
compiles it from there; the Flatpak ships the two DLLs. The wrapper stays
Python-only and the payload Rust-only.

## How to run

Build and install it once:

```sh
python3 build.py
```

Then start the launcher:

```sh
flatpak run io.github.nicobm.Apm3Linux
```

Paste the game folder (or an archive) and press **Play**. Wine and DXVK are
bundled in the Flatpak, so it works offline; the app has no network permission.
You can also pass the game directly:

```sh
flatpak run io.github.nicobm.Apm3Linux ~/Downloads/game.zip
flatpak run io.github.nicobm.Apm3Linux ~/Downloads/game-folder
```

The launcher is also in the app menu as **APM3 Games**.

## Status

Working: Flatpak packaging, GTK4 launcher (scans `~/Downloads`/`~/Documents`,
unpacks archives, library, delete games), run directory, payload install (x86
and x64), Wine launch, keyboard and SDL3 gamepad input. No game data is bundled;
Wine 11.23 and DXVK 3.2 are. The renderer is picked automatically:
DXVK/Vulkan whenever a Vulkan ICD exists (bare metal, or `llvmpipe` in a VM);
wined3d/OpenGL only when there is none. **Senxin Aleste works 100%**
(user-verified: boot, coin and start, gameplay, shots and explosions, music,
F11). **F7 enables a CRT Slang shader** (librashader's Direct3D 9 runtime,
`crt-easymode`) over the playfield only, and **F8** cycles the display modes
(playfield + controls legend, playfield alone, the game's original bezel).
Pending: more profiles; the host-side xWMA decoder verified on more titles.

## Code layout

| Path | Language | What it is |
| --- | --- | --- |
| `src/wrapper/cli/apm3.py` | Python | the `apm3` entry point: `run`, `doctor`, `list` and the launcher |
| `src/wrapper/core/apm3_core.py` | Python | profiles, library, run directory, payload install and Wine command line; the input server and decoder are the Rust `apm3-hostd` |
| `src/wrapper/gui/apm3-gui.py` | Python + GTK4 | the launcher window: library, archive import, delete games |
| `src/apm3/hostd/` | Rust (std only) | `apm3-hostd`: evdev keyboard and SDL3 gamepads into the virtual stick, and the xWMA decoder over loopback |
| `src/apm3/payload/` | Rust | the payload workspace (forked APM3 subset): `crates/payload-apm3`, `crates/payload-common` and `crates/protocol` |
| `src/deps/` | Rust (vendored) | third-party code kept separate: `librashader-runtime-d3d9` 0.12.1 (D3DX9_36 import + D3D9 state block) |
| `src/apm3/profiles/*.toml` | TOML | per-game executable, arguments, environment and memory patches |
| `build.py` | Python | builds the payload from `src/apm3/payload/` (x86/x64), builds the daemon in the SDK, runs `flatpak-builder` and installs the app |
| `src/tools/*.py` | Python | test helpers (play-test, scripted stick, BGM volume, xWMA check) and `mingw-static-link.py`, the payload linker wrapper |
| `docs/architecture.md` | Markdown | the design notes |
| `docs/flatpak.md` | Markdown | the manifest, modules, sandbox, build and installed layout |
| `docs/shader-crash.md` | Markdown | the two shader bugs (COM refcount and the D3D9 state block) and the fix |

The payload is the only **Windows binary** in the project: it is a PE DLL built
by `build.py` from `src/apm3/payload/` with mingw
(`i686-pc-windows-gnu`), because the game runs inside Wine and loads it as
`apm_x86.dll`. A Linux `.so` cannot be loaded by the game. There is no
unit-test suite; the `src/tools/` scripts exercise a real game run.

### Payload source

The payload source is [`src/apm3/payload/`](src/apm3/payload/) in this repository. It is the
APM3 subset of
[aderumier/windowsarcadeloader](https://github.com/aderumier/windowsarcadeloader).
The upstream is kept for attribution and history, but the build does **not**
depend on it. These are the files it uses:

| File | What it does |
| --- | --- |
| [`lib.rs`](src/apm3/payload/crates/payload-apm3/src/lib.rs) | The APM3 API itself (`apm_x86.dll`/`apm.dll`): keychip and ALL.Net, credits, switches, `read_switches()` (virtual stick + keyboard) and the launcher handshake. |
| [`keyboard.rs`](src/apm3/payload/crates/payload-apm3/src/keyboard.rs) | The Windows keyboard fallback (`GetAsyncKeyState` → APM3 switches), plus F11 (fullscreen ↔ window), F8 (display mode) and ESC (close). |
| [`shader.rs`](src/apm3/payload/crates/payload-apm3/src/shader.rs) | F7: librashader's Direct3D 9 runtime runs the Slang preset over the playfield, into an offscreen target copied to the back buffer with `StretchRect`. |
| [`display.rs`](src/apm3/payload/crates/payload-apm3/src/display.rs) | F8: the display modes (playfield + controls legend, playfield alone, the game's original bezel) and the legend overlay. |
| [`link.rs`](src/apm3/payload/crates/payload-apm3/src/link.rs) | `abaaslink.dll`, the in-store versus matching client; without `WAL_APM3_ABAAS_LINK` it reports the link as unavailable. |
| [`joystick.rs`](src/apm3/payload/crates/payload-apm3/src/joystick.rs) | The cabinet controls as winmm joystick 0 (`WAL_APM3_JOYSTICK=1`), for games that poll `joyGetPosEx` instead of the switch API. |
| [`aime.rs`](src/apm3/payload/crates/payload-apm3/src/aime.rs) | The Aime card reader (`Aime_*`): puts the card on player 1's reader and returns the access code and Aime id. |
| [`apms.rs`](src/apm3/payload/crates/payload-apm3/src/apms.rs) | The `apms-api` title server: player data, rankings and collections the game posts to `<keychip>.apm.sys-all.net`. |
| [`cts.rs`](src/apm3/payload/crates/payload-apm3/src/cts.rs) | SEGA's `libcts` wire format: 16-byte header, zlib-compressed MessagePack, AES-128-CBC; used by the title servers. |
| [`backup.rs`](src/apm3/payload/crates/payload-apm3/src/backup.rs) | `Backup_*`: the game memory blocks the cabinet persists (`backup/<n>.bin`). |
| [`bb.rs`](src/apm3/payload/crates/payload-apm3/src/bb.rs) | BlazBlue Cross Tag Battle's own game server (WinINet), routed to the payload's title server. |
| [`gs.rs`](src/apm3/payload/crates/payload-apm3/src/gs.rs) | The ABAAS game server ("GS") for Blade Strangers' player data, on the title server port. |
| [`tl.rs`](src/apm3/payload/crates/payload-apm3/src/tl.rs) | Guilty Gear -Strive-'s game server (`TLGameServerAPI`), routed to the payload's title server. |
| [`emoney.rs`](src/apm3/payload/crates/payload-apm3/src/emoney.rs) | The hidden `emoneyUI` window some games wait for at boot. |
| [`touch.rs`](src/apm3/payload/crates/payload-apm3/src/touch.rs) | Touch-screen games (`WAL_APM3_TOUCH=1`): touches as player 1's gun and trigger. |
| [`debug.rs`](src/apm3/payload/crates/payload-apm3/src/debug.rs) | Debug hooks: `WAL_APM3_TRACE_PINVOKE`, `WAL_APM3_PEEK` and `WAL_APM3_TRACE_CALLERS`. |

Shared audio code is in `payload-common`, used by the APM3 payload:

| File | What it does |
| --- | --- |
| [`xa2audio.rs`](src/apm3/payload/crates/payload-common/src/xa2audio.rs) | The xWMA fix: PCM pool, PCM shadow voices, per-voice callbacks and the `CommitChanges` answer. |
| [`wmadecode.rs`](src/apm3/payload/crates/payload-common/src/wmadecode.rs) | Sends each xWMA buffer to the host decoder over loopback and caches the decoded PCM. |

## Why not Bottles?

Bottles can run these games: create a bottle, install the game, copy the payload
as `apm_x86.dll` (or `apm.dll` for a 64-bit game), and it boots. That is fine
for a one-off. What it does not give
you is a repeatable setup, and that is what this project adds:

| | Bottles | apm3-linux |
| --- | --- | --- |
| Start | create a bottle, install, copy the DLL, set the overrides | `flatpak run io…` |
| Payload install | by hand, every bottle | on every run |
| Wine / DXVK | whatever the bottle has | bundled at build (Wine 11.23, DXVK 3.2), pinned by SHA-256 |
| Per-game args, patches, test mode | by hand | profile TOML, matched by executable |
| Input | host setup | evdev keyboard + SDL3 gamepads, served to the payload |
| Renderer | manual | DXVK/Vulkan with any ICD (`llvmpipe` in a VM); wined3d only without one |
| Sandbox | the bottle | no `host`/`home`, Wayland only, **no network** |
| Reproducible | depends on the machine | same artifact anywhere |

Bottles is still the fastest way to experiment with a new title; once it works,
the steps become a profile here.

## Dependencies

The loader draws from three places: the Flatpak image (Wine, DXVK, the payload,
`apm3-hostd` and the launcher), the GNOME runtime, and the host. Nothing is
downloaded at run time; the Flatpak has no network permission.

### Bundled in the Flatpak (build time)

Wine and DXVK are official release archives pinned by URL and SHA-256 in the
manifest. `flatpak-builder` downloads and verifies them **once, at build time**,
and installs them read-only under `/app/share/apm3/`; they are part of the app.
A new Wine or DXVK means a new Flatpak build (there is no runtime updater).

- **Wine** — [Kron4ek/Wine-Builds](https://github.com/Kron4ek/Wine-Builds)
  (vanilla `amd64-wow64` release, `wine-<version>-amd64-wow64.tar.xz`;
  [winehq.org](https://www.winehq.org/)) — runs the Windows game: loads the PE,
  provides WoW64 for 32-bit titles, the Win32 APIs, the virtual desktop and the
  audio/windowing glue. Installed in `/app/share/apm3/wine`; `apm3` runs its
  `bin/wine`. Without it `doctor` reports `runtime: FAIL` and the launcher
  cannot play. Download ~94 MiB (11.23).
- **DXVK** — [doitsujin/dxvk](https://github.com/doitsujin/dxvk)
  (`dxvk-<version>.tar.gz`) — translates Direct3D 9/10/11 to Vulkan. When a
  Vulkan ICD exists, `apm3` copies `x32/*.dll` and `x64/*.dll` into the Wine
  prefix and forces the D3D DLLs native. It is what makes the game render on
  bare metal and with `llvmpipe` in a VM; without DXVK, `apm3` falls back to
  Wine's wined3d/OpenGL. Installed in `/app/share/apm3/dxvk`. Download ~18 MiB
  (3.2).
- **librashader** — [SnowflakePowered/librashader v0.12.1](https://github.com/SnowflakePowered/librashader/releases/tag/v0.12.1)
  (MPL-2.0 OR GPL-3.0-only) — a Rust implementation of RetroArch's
  **Slang** shader system. The payload links its **Direct3D 9 runtime**: it
  preprocesses the preset, compiles its GLSL passes to Shader Model 3 HLSL and
  draws them on the game's own D3D9 device. F7 toggles the preset. It renders
  into the playfield rectangle only, so the black side bars, the controls
  legend and the game's bezel art are never filtered. The payload vendors
  [`librashader-runtime-d3d9` 0.12.1](https://crates.io/crates/librashader-runtime-d3d9/0.12.1)
  in [`src/deps/librashader-runtime-d3d9`](src/deps/librashader-runtime-d3d9)
  with its D3DX import on `d3dx9_36`; the runtime's D3D9 state block (save
  before and apply after each filtered frame) is the upstream behaviour that
  keeps the game's render target, viewport, shaders and textures intact.
  librashader is a Rust crate compiled **into the payload** when the DLL is
  built (`build.py` / `cargo`), not a Flatpak module: the manifest only
  downloads the preset files.
- **crt-easymode** (shader preset) —
  [`libretro/slang-shaders` @ `5abc837`, `crt/crt-easymode.slangp`](https://github.com/libretro/slang-shaders/blob/5abc83746610d90cced73d6fbe66538a2335fee1/crt/crt-easymode.slangp)
  and [`crt/shaders/crt-easymode.slang`](https://github.com/libretro/slang-shaders/blob/5abc83746610d90cced73d6fbe66538a2335fee1/crt/shaders/crt-easymode.slang)
  (GPL, by EasyMode) — the single-pass CRT the profile uses: scanlines, RGB
  mask and beam width, with no external LUTs. The Flatpak installs
  `crt-easymode.slangp` and `crt-easymode.slang` directly under
  `/app/share/apm3/shaders/` (the preset's `shader0` is the sibling `.slang`);
  the profile points `WAL_APM3_SHADER` at the preset. The preset is embedded
  inline in the manifest's `apm3-shaders` module; nothing is downloaded at
  run time.

The D3D9 path is librashader's secondary backend (Shader Model 3.0), so a
preset that needs Direct3D 10+ features will not compile; the loader logs the
error and leaves the playfield unfiltered.

Wine Gecko and Wine Mono are not bundled: the game needs neither, and
`mscoree`/`mshtml` are disabled so Wine never asks to install them.

### From the GNOME runtime (`org.gnome.Platform` 51)

These are mounted by Flatpak; the build does not compile or bundle them. The
versions are the ones in runtime 51 at the time of writing.

- **GTK 4** (4.24.1) — [gtk.org](https://www.gtk.org/) — widgets, the window,
  the file dialog and the event loop of the launcher (and the toolkit under
  libadwaita). Needed because the launcher is Python + GTK4.
- **libadwaita** (1.10.0) —
  [gnome.pages.gitlab.gnome.org/libadwaita](https://gnome.pages.gitlab.gnome.org/libadwaita/)
  — `Adw.ApplicationWindow`, header bar, `ActionRow`, `AlertDialog`, the
  hamburger menu and the automatic light/dark scheme. Gives the launcher its
  native GNOME look and follows the system theme.
- **GLib / GIO** (2.90.1) — [docs.gtk.org/glib](https://docs.gtk.org/glib/) —
  main loop, `Gio.Action`, `GLib.idle_add` for worker threads, file and signal
  helpers. Runs the background downloads and reaps the game process.
- **PyGObject** (3.58.1) — [pygobject.gnome.org](https://pygobject.gnome.org/)
  — Python bindings to GTK/GLib/GIO. Needed because the launcher is Python.
- **Python 3** (3.14.9) — [python.org](https://www.python.org/) — runs
  `apm3-gui`, reads profiles, inspects zips and drives the launcher.
- **SDL3** (3.4.14) — [libsdl.org](https://libsdl.org/) — reads gamepads
  (D-pad, sticks, buttons) for the input server. One API for every controller;
  the keyboard stays on evdev.
- **libarchive / `bsdtar`** (3.8.9) —
  [libarchive.org](https://www.libarchive.org/) — unpacks `.rar`, `.7z` and
  `.tar.*` games. `.zip` is handled by Python's `zipfile`; the other formats
  need libarchive.
- **FFmpeg** (from `org.gnome.Platform`) — [ffmpeg.org](https://ffmpeg.org/) —
  decodes the xWMA sound effects on the host side (`WAL_APM3_HOST_AUDIO`); the
  launcher calls the binary that the runtime ships, nothing is added to the
  manifest.
- **Mesa / Vulkan ICDs** — [mesa3d.org](https://www.mesa3d.org/) — the Vulkan
  and OpenGL drivers inside the sandbox (`radeon`, `intel`, `nouveau`, `virtio`
  and `llvmpipe` in a VM), from
  [org.freedesktop.Platform.GL.default](https://flathub.org/apps/org.freedesktop.Platform.GL.default).
  DXVK renders through Vulkan and, without an ICD, wined3d through OpenGL.

### Built into the Flatpak (this project)

- **`apm3` CLI** — [this repository](https://github.com/nicobm/apm3-linux) —
  Python; creates the run directory, installs the payload, starts the host
  daemon and launches Wine.
- **`apm3-hostd`** — this repository — Rust daemon: reads evdev keyboards and
  SDL3 gamepads into the virtual stick, and decodes the game's xWMA buffers
  with the runtime's FFmpeg. No crate dependencies; built inside the Flatpak
  SDK.
- **`apm3-gui`** — [this repository](https://github.com/nicobm/apm3-linux) —
  Python/GTK4 launcher: library, archive extraction, delete games.
- **Payload (`wal_apm3.dll`, `wal_apm3_x64.dll`)** —
  [`src/apm3/payload/`](src/apm3/payload/), the APM3 subset of
  [aderumier's](https://github.com/aderumier/windowsarcadeloader) — replaces
  Sega's `apm_x86.dll`/`apm.dll`: implements the APM3 API, keyboard, test/coin,
  and talks to the input server. It links librashader's Direct3D 9 runtime
  (the F7 CRT Slang shader) and the display/legend code (F8). Built by
  `build.py` from `src/apm3/payload/` (or a live fork checkout with
  `APM3_PAYLOAD_REPO`).
- **Profiles** — [this repository](https://github.com/nicobm/apm3-linux) — TOML
  per game: executable, arguments, environment and patches.

### From the host

- **Flatpak** — [flatpak.org](https://flatpak.org/) — runs the sandbox.
- **Wayland compositor** —
  [wayland.freedesktop.org](https://wayland.freedesktop.org/) — the only display
  path (`--socket=wayland`; no X11).
- **PipeWire / PulseAudio** — [pipewire.org](https://pipewire.org/) /
  [PulseAudio](https://www.freedesktop.org/wiki/Software/PulseAudio/) — audio
  through `--socket=pulseaudio`.
- **Kernel and GPU driver/firmware** — `/dev/dri`, `/dev/input` and the
  hardware side; the runtime carries Mesa, but the hardware driver/firmware is
  the host's.

### To build (once)

| Dependency | Why |
| --- | --- |
| `podman` | runs the toolbox/distrobox build container |
| `toolbox` (Fedora) or `distrobox` (any distro) | the reproducible `fedora-apm3-build` environment (Fedora 45) |
| `python3` | runs the build script |
| Rust and Cargo (`~/.cargo/bin` on `PATH`) + the `i686-pc-windows-gnu` and `x86_64-pc-windows-gnu` targets | builds the Windows payload DLLs; mounted into the container from the host |
| GNOME / polkit | not needed: the runtime, SDK and the app are installed in the user Flatpak installation (no password prompt) |
| ~2.5 GB of disk and network access | GNOME runtime/SDK plus the Wine/DXVK sources of the first build |

Inside the toolbox/distrobox, `build.py` installs `flatpak-builder`, `gcc`,
`g++`, `make` and the mingw-w64 C/C++ toolchain (`i686` and `x86_64`) by
itself, so they are not host packages. The native path
(`APM3_BUILD_BACKEND=native`) needs `flatpak`, `flatpak-builder`, both mingw
compilers and `i686-w64-mingw32-g++` on the host; the script prints the exact
package-manager command if they are missing.

The payload build compiles librashader's C++ shader compiler (glslang and
SPIRV-Cross), which is memory-hungry. `build.py` passes `--jobs 2` to
cargo by default (peak usage stays low on a small VM); set
`APM3_BUILD_JOBS=4` (or more) on a machine with enough RAM to build faster.

### To play

| Dependency | Why |
| --- | --- |
| Flatpak | runs the app |
| a Wayland compositor | the sandbox only gets `--socket=wayland`, no XWayland |
| PipeWire or PulseAudio | the sandbox only gets `--socket=pulseaudio` |
| `--share=network` (not granted) | **none**: the Flatpak cannot reach any network |
| a Vulkan ICD (bare metal, or Mesa `llvmpipe` in a VM) | DXVK renders through Vulkan; without any ICD, `apm3` falls back to wined3d/OpenGL |
| a gamepad (optional) | read with SDL3; the keyboard always works |

No X11, no host `/home` and **no network**: the Flatpak has no network permission
at all. The input server and the payload talk over the sandbox's own loopback;
nothing leaves the sandbox.

## Games

APM3 titles tracked for this loader and payload. The payload is the same for
every APM3 title; per-game differences (arguments, resolution, test program,
patches, online flags) live in a profile.

**Working:**

- **Senxin Aleste** — **100% works** (32-bit; user-verified: boot, coin and
  start, gameplay, shots and explosions, music, F11; the reference profile)

**In progress:**

- **Nosferatu Lilinor** — work in progress (Unity, 64-bit; the payload is
  installed as `apm.dll`)

The launcher adds any game whose executable matches a profile (name, and
SHA-256 when the profile has one).

**Other known APM3 titles (planned for testing):**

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
which can be adapted to the `src/apm3/profiles/*.toml` format; Sega World Drivers
Championship and Sonic Wings Reunion may also need their own profile or patches.

No game data is included: bring your own dump.

## Build

The repository has one build entry point, `build.py`:

```sh
python3 build.py
```

It picks the build environment for you:

- **Fedora** (Workstation, Silverblue, Kinoite and Bazzite): the script always
  creates (or reuses) a `fedora-apm3-build` **toolbox** and re-executes itself there.
  Nothing is installed natively on the host.
- **Any distribution, including Fedora**: `APM3_BUILD_BACKEND=distrobox` runs
  the build in a rootless **distrobox** named `fedora-apm3-build`, using the
  local `fedora-apm3-build` image (tagged from
  `registry.fedoraproject.org/fedora-toolbox:45`). On non-Fedora it is selected
  automatically when distrobox is installed. Like the toolbox, it installs the
  Flatpak runtime and SDK in the **user** installation
  (`~/.local/share/flatpak`, shared with the host) and the app there too, so
  no system package, runtime or password prompt is involved and the app runs
  outside the container.
- **Native toolchain**: `APM3_BUILD_BACKEND=native` (used only if you ask for
  it). If `flatpak`, `flatpak-builder` or the mingw-w64 compilers are missing,
  the script prints the exact package-manager command.

Some distrobox versions print an rpm transaction error while setting up the
Fedora toolbox image; if the `fedora-apm3-build` container exists, `build.py`
continues and installs the missing packages inside it.

#### The build image

Both backends run the same image. On first use `build.py` pulls
`registry.fedoraproject.org/fedora-toolbox:45` with `podman` and tags it
locally as **`fedora-apm3-build`**; the toolbox and the distrobox are both
named `fedora-apm3-build` too. `APM3_BUILD_IMAGE` points at another base image
(useful for testing a newer Fedora); it is still tagged as
`fedora-apm3-build`. To force the containers to be recreated after an image
change, remove them with `toolbox rm fedora-apm3-build` or
`distrobox rm fedora-apm3-build`.

Install the container tool once (`podman` is required by both):

```sh
# Fedora
sudo dnf install toolbox podman
# Debian / Ubuntu / Mint
sudo apt install distrobox podman
# Arch / Manjaro
sudo pacman -S distrobox podman
# openSUSE
sudo zypper install distrobox podman
```

Or use the upstream distrobox installer, which also installs podman if needed:

```sh
curl -s https://raw.githubusercontent.com/89luca89/distrobox/main/install | sh
```

On a non-Fedora host the distrobox is selected automatically. To use it on
Fedora as well, run `APM3_BUILD_BACKEND=distrobox python3 build.py`.

Inside the toolbox/distrobox, `build.py` installs `flatpak-builder`, `gcc`,
`g++`, `make` and the **mingw-w64** C/C++ toolchain (`i686` and `x86_64`)
automatically. Rust and Cargo come from the user's `~/.cargo`/`~/.rustup`
(mounted into the container), including the `i686-pc-windows-gnu` and
`x86_64-pc-windows-gnu` targets; install them with:

```sh
rustup target add i686-pc-windows-gnu x86_64-pc-windows-gnu
```

Then it builds the APM3 payload (x86 and x64) from
[`src/apm3/payload/`](src/apm3/payload/) with Cargo + mingw, runs
`flatpak-builder` and installs the app per-user from a local remote
(`apm3-local`, disabled afterwards). It prints one line per finished phase
(`✓ 1/8 … ✓ 8/8`); `--verbose` streams the whole build output.

The payload build needs **Rust + Cargo** and the **mingw-w64 C/C++**
cross-compilers (see the dependency table above); the rest of the stack is
prebuilt. Payload overrides for development: `APM3_PAYLOAD` /
`APM3_PAYLOAD_X64` skip the payload build, and `APM3_PAYLOAD_REPO` points at a
live fork checkout. The DLLs the Flatpak manifest installs are build artifacts
in `src/apm3/payload/dist/` (git-ignored): `build.py` fills them from the
payload build, or from `APM3_PAYLOAD`/`APM3_PAYLOAD_X64`. If the payload source
is missing and those DLLs exist, the script uses them.

The build needs network for the runtime, the payload crates and the Wine/DXVK
sources; `flatpak-builder` verifies their SHA-256. The Python host is not
compiled; `apm3-hostd` is Linux Rust, built inside the Flatpak SDK, with no
crate dependencies. The payload is the only Windows binary: it is
cross-compiled on Linux with mingw to a 32-bit **PE DLL** for the game's Wine
process (`i686-pc-windows-gnu`), not a Linux library. The bundled Wine/DXVK are
prebuilt. The build tools' output goes to a temporary log in
`$XDG_RUNTIME_DIR` (deleted on exit); pass `--verbose` to stream it, otherwise
only the last lines are shown on failure.

The Flatpak contains Wine, DXVK, `apm3-hostd`, `apm3`, the GTK4 launcher, the
profiles and the payload. It contains no game data: it takes the games from
`~/Downloads`/`~/Documents` (or a path you paste), unpacking them into its own
data directory.

## Run

`flatpak run io.github.nicobm.Apm3Linux` with no arguments opens the **GTK4
launcher** (also in the app menu as *APM3 Games*, with its APM3 icon). **ESC**
closes the launcher (or the open dialog). The subcommands stay for the terminal:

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
the game folder you give it, installs the payload as `apm_x86.dll` (32-bit) or
`apm.dll` (64-bit), starts the Rust input
server (`apm3-hostd`) on the sandbox loopback (`127.0.0.1:33700`), and launches the game with
Wine. With a Vulkan ICD (bare metal or `llvmpipe` in a VM) the overrides are
`d3d8,d3d9,d3d10core,d3d11,dxgi=n` (DXVK native); only without an ICD they are
`=b` (wined3d/OpenGL), see [Renderer](#renderer).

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
- Drag a library card by its three-dot handle to reorder the list; only its
  **Play** button starts the game.
- **Play** runs the folder, or unpacks the archive first into
  `~/.var/app/io…/data/apm3/library/<id>` (persistent, not RAM); `.zip` is read
  by Python, the others by `bsdtar`. A progress bar appears while unpacking. The
  library records each entry in `~/.var/app/io…/data/apm3/library.json`.
- The hamburger menu has **Delete games**, **Dependencies**, **Keyboard
  Shortcuts** and **About APM3 Games**.
- With no games, a status page offers **Add a game**. With keyboard focus on a
  card's Play button, **Alt+↑/↓** moves that card up or down.
- **Delete games**: select all or tick games one by one; a confirmation says
  the originals in `~/Downloads`/`~/Documents` are untouched. Only the copies
  inside the app data are deleted, and the game stays hidden from the next scan.
- **Dependencies** shows the bundled Wine and DXVK versions, the runtime and
  the ICDs found.
- The GTK file dialog goes through the portal; the sandbox only has read-only
  access to `~/Downloads` and `~/Documents`, never to all of `/home`.
- The window uses libadwaita, so it follows the system light/dark setting with no
  extra configuration.

## Bundled Wine and DXVK

Wine and DXVK are part of the Flatpak, installed read-only at build time:

```
/app/share/apm3/wine/bin/wine          (Kron4ek vanilla amd64-wow64, 11.23)
/app/share/apm3/dxvk/x32/*.dll  x64/*.dll   (DXVK 3.2)
```

`flatpak-builder` downloads the official release archives during the build and
verifies their SHA-256 (pinned in the manifest); nothing is downloaded at run
time. There is no runtime updater: updating Wine or DXVK means a new Flatpak
build.

On the first play `apm3` creates the Wine prefix (`wineboot`) with the bundled
Wine and copies DXVK into it. Later runs reuse the prefix.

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
map to buttons 1-4, LB/RB to 5/6, Start to start/pause, Back to coin.

### In game

| Key | Action |
| --- | --- |
| **F7** | on/off the CRT Slang preset (`crt-easymode`), applied to the playfield only |
| **F8** | next display mode: playfield with the controls legend, the playfield alone (its sides black), the game's original bezel |
| **F11** | borderless fullscreen ↔ a 70 % 16:9 window, centered on the monitor (Unity titles: sends Alt+Enter, the game's own toggle) |
| **P / Pause** | the game's start/pause input (same as Enter) |
| **ESC** | closes the game |

The display modes need `WAL_APM3_NOBEZEL = "1"` in the profile.
`WAL_APM3_NOBEZEL_START = "1"` starts on the controls legend; without it the
game's original bezel starts. `WAL_APM3_DISPLAY_START` picks the first mode
(`text`, `playfield` or `bezel`). The window keeps its title bar;
`WAL_APM3_F11_DECORATIONS = "0"` makes it borderless (a plain resize, no
window-manager animation).

The Senxin Aleste profile sets:

```toml
WAL_APM3_NOBEZEL_START = "1"
WAL_APM3_CONTROLS = "MOVE=ARROWS/WASD|D-PAD/STICK;SHOT=Z/J|A;POWER-UP=X/K|B;RAPID=C/L|X;BLOW=V/I|Y;START=ENTER/P|START;COIN=5|BACK"
```

The playfield is drawn at full height (840×1080, black bars on its sides) and
the legend is painted on the right bar with KEYBOARD and GAMEPAD columns (the
gamepad labels are the Xbox ones: A/B/X/Y are South/East/West/North on any
pad). `WAL_APM3_CONTROLS` is a `LABEL=KEYBOARD|GAMEPAD` list separated by `;`
(the gamepad part is optional); leave it empty for no legend. F8 then switches
between the legend, the plain playfield and the game's original bezel, wrapping
around.

### CRT shader (F7)

F7 toggles a **CRT Slang shader** over the playfield: the preset named by
`WAL_APM3_SHADER` (the Senxin profile sets it to the bundled
`crt-easymode.slangp`). librashader's Direct3D 9 runtime compiles the Slang
passes and runs them on the game's own D3D9 device, and the payload draws the
result only into the playfield rectangle: the side bars, the controls legend
and the game's bezel art are outside that rectangle and stay unfiltered. An
empty `WAL_APM3_SHADER` disables F7; `WAL_APM3_SHADER_START = "1"` starts with
the preset on. D3D9 is librashader's Shader Model 3.0 backend, so a preset that
needs Direct3D 10+ features logs its compile error and leaves the playfield
unfiltered.

librashader's D3D9 runtime saves the device state in a **D3D9 state block**
before each filtered frame and applies it afterwards, so the game's render
target, viewport, shaders, streams and textures are restored. That restore is
what makes F7 work from the first frame and keeps F8's original bezel mode
drawing after the shader was used. The runtime also reads the compiled shader's
constant table through `D3DXGetShaderConstantTable`; Wine implements that
function in `d3dx9_36`, not in its `d3dx9_43` stub, so the payload vendors
[`librashader-runtime-d3d9`](src/deps/librashader-runtime-d3d9)
with the import changed to `D3DX9_36` (and the upstream state block); no
Microsoft D3DX DLL is needed. The full story of the two bugs (the COM refcount
crash and the state-block black screen) is in
[`docs/shader-crash.md`](docs/shader-crash.md).

Unity games keep their own fullscreen state and reset any external window
resize (Nosferatu Lilinor). Their profile sets `WAL_APM3_F11 = "alt-enter"`:
F11 then sends Alt+Enter, Unity's own fullscreen toggle, and re-applies the
decorated 70% window when Unity returns to windowed mode.

The windowed side is a 70% 16:9 window centered on the monitor. Under a Wayland
session the compositor owns the window position (Wine's Wayland driver cannot
move a toplevel), so the window keeps the place the compositor gives it; it is
centered when Wine runs on X11/XWayland (a plain Wine prefix, Bottles).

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
| `--share=network` (not granted) | **none**: the Flatpak cannot reach any network |
| `--device=all` | keyboard, gamepad and `/dev/dri` (3D) |
| `--allow=multiarch` | 32-bit PE execution (WoW64) |
| `--filesystem=xdg-download:ro` | read a `.zip` from `~/Downloads` |
| `--filesystem=xdg-documents:ro` | read a `.zip` from `~/Documents` |

No `host`, no `home`, no network. The Flatpak ships Wine, DXVK and the payload;
only `~/Downloads` and `~/Documents` are visible (read-only) and the portal for a file you pick with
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

Wine decodes the ADPCM music. The effects are xWMA, and Wine's decoder is a
poor fit for them: every source voice builds its own GStreamer pipeline
(~0.75 s), the game creates a voice per shot, and Wine's `wmadec`
`ProcessMessage` is a stub, so the end of a stream is not handled.

The Senxin Aleste profile enables two payload options:

- **`WAL_APM3_HOST_AUDIO=1`** — the payload sends each xWMA buffer to the
  launcher over loopback. The launcher rebuilds the tiny `RIFF/XWMA` container
  (`fmt`, `dpds`, `data`) and decodes it with the FFmpeg that ships in the
  runtime, returning PCM. The payload plays it on a PCM pool and the game's own
  voice is created as PCM too (a shadow voice): Wine never builds a WMA
  decoder. Decoded buffers are cached, so repeated shots cost nothing after the
  first one.
- **`WAL_APM3_COMMIT_NOW=1`** — voice operations are issued with operation set
  0 (committed immediately) and `IXAudio2::CommitChanges` is answered in the
  payload. Without it this game spins inside FAudio's operation list when it
  shoots.

Both options are per profile; other titles keep Wine's own XAudio2 path.

## Roadmap

- Verify the host-side xWMA decoder on more titles (see Sound).
- More APM3 profiles, per-game patches and options.

## Development tools

`src/tools/` has the Python helpers used to test the payload (no shell scripts):

- **`apm3_playtest.py`** — records the sink monitor, runs the game through the
  Flatpak with a test payload and the scripted stick, and stops the run when
  the payload reports a hang. `--shader PATH` sets `WAL_APM3_SHADER`,
  `--shader-start` sets `WAL_APM3_SHADER_START=1`, and `--env KEY=VALUE`
  passes extra sandbox variables (repeatable), so the CRT preset can be tested
  without touching the installed profile.
- **`apm3_harness.py`** — the scripted virtual stick; it runs inside the
  sandbox and loads `apm3_core.py`.
- **`apm3_volume.py`** — mutes or restores the game's BGM volume for audio
  tests, with a backup of the files.
- **`apm3_wma_decode.py`** — builds the `RIFF/XWMA` container from a dumped
  buffer and decodes it with FFmpeg.

The tool exposes only the files it needs, read-only
(`flatpak run --filesystem=<file>:ro`); the app manifest is untouched.

## Troubleshooting

- **`doctor` says `runtime: FAIL`** — the bundled Wine is missing: the
  installation is incomplete, reinstall the Flatpak. `doctor` lists the bundle
  paths.
- **Black screen / no Vulkan** — check `flatpak run io.github.nicobm.Apm3Linux
  doctor`; the `vulkan` row must list at least one ICD. In a VM the game uses
  `llvmpipe`. If there is no ICD at all, `apm3` falls back to wined3d/OpenGL;
  in a VM Mesa `llvmpipe` normally provides Vulkan.
- **Vulkan warnings in a VM** (`radv ... failed to initialize`) — expected
  without a real GPU; `apm3` pins the `llvmpipe` ICD in a VM, and only without
  any ICD does it use wined3d/OpenGL.
- **No input** — the input server needs `/dev/input`; the manifest grants
  `--device=all`, but the host user must be able to read the device nodes.
  Check with `groups`: if `input` is not in the list, ask your system
  administrator (or use the desktop's user settings) to add your user to that
  group, then start a new session. Without it, the payload still receives keys
  through its Windows keyboard fallback, but gamepads and evdev input do not
  work.
- **The launcher lists no game** — put the archive or folder in `~/Downloads`
  or `~/Documents`, or paste its path in the entry. A game is added to the
  Library only when its executable matches a profile (name, and SHA-256 when
  the profile has one).

## Legal

The code is GPL-3.0-or-later; the full text and the third-party licenses are
in [LICENSE.md](LICENSE.md). APM3 games, their data and Sega's
`apm_x86.dll`/`apm.dll`/`amdaemon` are proprietary and are **not** part of this
project: bring your own dump. See [THIRD_PARTY.md](THIRD_PARTY.md).

## Built with

This project was developed with AI assistance from DeepSeek V4.1 Flash 1017
and DeepSeek V4 Pro, using OpenCode.
