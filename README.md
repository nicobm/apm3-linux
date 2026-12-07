# apm3-linux

Run Sega **APM3** (*ALL.Net P-ras MULTI Version 3*) arcade games on Linux as a
Flatpak: the open-source APM3 payload, Wine and DXVK inside one sandbox. Wayland
only, no host/home filesystem access, and **no network access at all**.

Build and install it with one command:

```sh
python3 build.py
flatpak run io.github.nicobm.Apm3Linux
```

## Index

1. [Build and play](#1-build-and-play)
2. [No game data](#2-no-game-data)
3. [What it is and how it works](#3-what-it-is-and-how-it-works)
4. [Using it](#4-using-it)
5. [Controls and display](#5-controls-and-display)
6. [Games and profiles](#6-games-and-profiles)
7. [Dependencies](#7-dependencies)
8. [Sandbox, renderer and sound](#8-sandbox-renderer-and-sound)
9. [Development](#9-development)
10. [Troubleshooting](#10-troubleshooting)
11. [Legal](#11-legal)
12. [Built with](#12-built-with)

## 1. Build and play

### 1.1 What you need

If the host already has `flatpak-builder`, `build.py` uses that binary and
builds natively. Otherwise it runs inside a rootless podman container, so the
host needs the container tool, Python and Flatpak:

| Dependency | Why |
| --- | --- |
| `flatpak-builder` | native route: when present, `build.py` uses this binary directly |
| `podman` | runs the build container, rootless (no root, no daemon) |
| `toolbox` or `distrobox` | creates the `fedora-apm3-build` environment from Fedora 45 when the host has no `flatpak-builder` (1.2 explains how the choice is made) |
| `python3` | runs `build.py` |
| `flatpak` | runs the installed app on the host (the container installs its own copy to build) |
| ~2.5 GB of disk and network access | GNOME runtime/SDK plus the Wine/DXVK sources of the first build |

In a container, `build.py` installs `flatpak-builder`, `gcc`, `g++`, `make`,
the mingw-w64 C/C++ toolchain (`i686` and `x86_64`), **Rust/Cargo** and Fedora's
`rust-std-static-*-windows-gnu` targets **inside the container** by itself;
none of those are host packages. A native build uses the host's
`gcc`/`g++`/`make`, mingw-w64 and Rust/Cargo; if one is missing, `build.py`
prints the exact package command. If the host already has a `~/.cargo`
toolchain, the container reuses it and adds the Windows targets with rustup. On a non-Fedora host, install the container tool
once (podman is required by both):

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

Or install distrobox manually and put the binary on your `PATH`;
`build.py` never runs a downloaded script.

To **play** you also need Flatpak, a Wayland compositor, PipeWire or PulseAudio,
and ideally a Vulkan ICD; a gamepad is optional. There is no X11 and no network.
Section [7. Dependencies](#7-dependencies) lists every piece.

### 1.2 Build

`build.py` is the only entry point:

```sh
python3 build.py
```

It picks the build environment in this order:

1. **`flatpak-builder` on the host**: if the binary exists, it is used
   directly. The build runs natively with the host toolchain (no podman), the
   fastest route.
2. **toolbox**: without a host `flatpak-builder`, it uses the
   `fedora-apm3-build` **toolbox**, created (or reused) automatically.
3. **distrobox**: if toolbox is not installed either but distrobox is, it uses
   the `fedora-apm3-build` **distrobox**, which installs its own
   `flatpak-builder` inside.
4. **Neither `flatpak-builder` nor `toolbox`**: it tells you to install
   `flatpak-builder` with your distribution's package manager (`dnf`, `apt`,
   `pacman`, `zypper`, `apk` or `xbps`) **or** to install distrobox, and shows
   both exact commands. On Fedora atomic the native option is
   `rpm-ostree install flatpak-builder` and asks for a reboot. With a terminal
   it offers to run either command:

   ```
   1) flatpak-builder  -- sudo dnf install -y flatpak-builder
   2) distrobox        -- sudo dnf install -y distrobox podman
   3) quit
   ```

   Without a terminal (CI, scripts) it prints both commands and stops; it
   never pipes a downloaded script into a shell.
5. **Explicit choice**: `--toolbox` / `--distrobox` (or
   `APM3_BUILD_BACKEND=native|toolbox|distrobox`) skip the detection.
   The container options are **rootless**: they create podman containers as
   your user, with no system installation and no root.

**System refs.** `build.py` uses only the **system** Flathub remote (Silverblue's):
if it is disabled, it says so in the terminal and GNOME asks for your administrator
password (PolicyKit) to enable it; there is no user Flathub fallback. It installs
the missing runtimes/SDK there **before** entering the container, using the host's
Flatpak/PolicyKit (the rootless toolbox cannot write `/var/lib/flatpak`). The
container then uses those refs and the app is installed per-user from `apm3-local`.

**The image.** Both container backends run the same image. On first use `build.py` pulls
`registry.fedoraproject.org/fedora-toolbox:45` with `podman` and tags it
locally as **`fedora-apm3-build`**; the toolbox and the distrobox are both
named `fedora-apm3-build` too. The image matches the host Fedora 45 toolchain
(gcc, glibc, mingw-w64). `APM3_BUILD_IMAGE` points at another base image
(useful for testing a newer Fedora); it is still tagged as
`fedora-apm3-build`. To force a container to be recreated after an image
change, remove it with `toolbox rm fedora-apm3-build` or
`distrobox rm fedora-apm3-build`.

**What it does.** In a container it first installs `flatpak-builder`,
`gcc`/`g++`/`make`, the mingw-w64 toolchain and Rust/Cargo with the Windows
targets; a native build uses the equivalent host packages. Then it:

1. uses only the **system** Flathub remote (the one Silverblue ships): if it is
   disabled, build.py reports it in the terminal and GNOME asks for the
   administrator password (PolicyKit) to enable it; there is no user fallback;
2. installs the freedesktop base, SDK, GL extension and GNOME runtime/SDK 51 in
   the **system** Flatpak installation from that remote. A ref left in the user
   installation by an older build does not prevent the system install; build.py
   prints the `flatpak uninstall --user REF` command to remove the duplicate;
3. builds the APM3 payload for x86 and x64 from
   [`src/apm3/payload/`](src/apm3/payload/) with Cargo + mingw (the first
   build compiles librashader's C++ shader compiler and can take several
   minutes; `APM3_BUILD_JOBS` controls cargo parallelism), and the small
   `no_std` XInput stub from
   [`src/apm3/xinput-stub/`](src/apm3/xinput-stub/) (see
   [5.1](#51-keyboard-and-gamepads));
4. runs `flatpak-builder`, then installs the app per-user from the local
   `apm3-local` remote (disabled afterwards).

The app itself is always installed **per-user** from the local `apm3-local`
remote (`--no-gpg-verify`, disabled afterwards, so it only shows up with
`flatpak remotes --show-disabled`). The runtime/SDK live in the system
installation, which the per-user app can use.

**Caching.** Cargo keeps `src/apm3/payload/target`, so only changed payload
crates rebuild. `flatpak-builder` requires `--force-clean` and re-extracts its
modules every run, but the Wine/DXVK archives are cached (`.flatpak-builder`
and `~/.cache/flatpak-builder`) and are not downloaded again; the progress line
says "installing" for that reason. `--clean` disables the source cache for a
full rebuild. The first build is the only one that downloads Wine/DXVK and
compiles every payload crate.

It prints one line per finished phase (`✓ 1/8 … ✓ 8/8`); `--verbose` streams
the whole build output. `--clean` ignores the module cache (full rebuild) and
`--debug` also installs the `.Debug` runtime (gdb symbols; not needed to play).
Some distrobox versions print an rpm transaction error while setting up the
Fedora toolbox image; if the `fedora-apm3-build` container exists, `build.py`
continues and installs the missing packages inside it.

### 1.3 Play

Start the launcher:

```sh
flatpak run io.github.nicobm.Apm3Linux
```

Pick the game with **Menu → Add game folder…** or the folder button for an
archive (`.zip`, `.rar`, `.7z`, `.tar.*`), then press **Play**. Both dialogs go
through the Flatpak portal. From a terminal, pass the path through the portal
too:

```sh
flatpak run --file-forwarding io.github.nicobm.Apm3Linux @@ ~/Downloads/game.zip @@
flatpak run --file-forwarding io.github.nicobm.Apm3Linux @@ ~/Downloads/game-folder @@
```

The launcher is in the app menu as **APM3 Games**. On the first play `apm3`
creates the Wine prefix with the bundled Wine and copies DXVK into it; later
runs reuse it. Section [4. Using it](#4-using-it) covers the launcher, the CLI
and the files it creates.

## 2. No game data

> **This project does not provide any game files, game data, assets, artwork or
> other copyrighted content.** It contains only the loader, the payload, the
> Flatpak definition and the CRT shader preset. You must supply your own
> legally obtained game dump; nothing is downloaded or bundled at run time.

What the repository ships:

- the Linux host: the Python launcher/CLI, the Rust `apm3-hostd` daemon and the
  Flatpak manifest;
- the APM3 payload source (Rust), built by `build.py`; the Flatpak ships the
  compiled DLLs;
- the per-game profiles (TOML: executable, arguments, environment, patches);
- the `crt-easymode` shader preset, embedded in the manifest.

What it never ships: Sega's `apm_x86.dll`/`apm.dll`, `amdaemon`, the games,
their data, artwork or audio. The Flatpak has no network permission, so it
cannot fetch any of it either. APM3 games and their data are proprietary; see
[11. Legal](#11-legal).

## 3. What it is and how it works

Most APM3 games are 32-bit Windows programs that import `apm_x86.dll`; some
64-bit titles import `apm.dll`. That is the client library of the cabinet's APM3
system. This project ships an open-source payload that replaces it, plus the
loader that runs the game.

The Linux host is **Python** (launcher, CLI, Wine/DXVK manager) plus a small
**Rust** daemon, `apm3-hostd`, for the input server and the xWMA decoder. The
payload is the only piece inside the game: a Windows DLL written in Rust. Its
source lives in [`src/apm3/payload/`](src/apm3/payload/) in this repository,
the APM3 subset of
[aderumier/windowsarcadeloader](https://github.com/aderumier/windowsarcadeloader)
with the CRT Slang shader (librashader, Direct3D 9) added here. The wrapper is
**100% Python** and the payload **100% Rust**; the only C++ is librashader's
third-party shader compiler (glslang/SPIRV-Cross), built into the payload by
Cargo. It opens with a small GTK4 launcher: pick the game folder or an archive
(`.zip`, `.rar`, `.7z`, `.tar.*`) and press play.

```
┌─ Flatpak (io.github.nicobm.Apm3Linux) ───────────────────┐
│  apm3-gui             GTK4 launcher: path, search, play  │
│  apm3                 CLI: run dir, payload, launch      │
│  apm3-hostd (Rust)    evdev stick + xWMA decoder         │
│  Wine + DXVK          in-app: Direct3D -> Vulkan / GL    │
│  apm payload          apm_x86.dll / apm.dll              │
└──────────────────────────────────────────────────────────┘
         games: provided at run time (no game data inside)
```

### 3.1 Status

Working: Flatpak packaging, GTK4 launcher (portal pickers, unpack archives,
library, delete games), run directory, payload install (x86
and x64), Wine launch, scan-code keyboard and direct evdev gamepad input. Wine 11.23 and DXVK 3.2
are bundled. The renderer is picked automatically: DXVK/Vulkan whenever a
Vulkan ICD exists (bare metal, or `llvmpipe` in a VM); wined3d/OpenGL only when
there is none. **Senxin Aleste works 100%** (user-verified: boot, coin and
start, gameplay, shots and explosions, music, F11). **F8** cycles the three
views: original bezel → scaled playfield → scaled playfield with the CRT
shader. Pending: more profiles; the host-side xWMA decoder verified on more
titles.

### 3.2 Why not Bottles?

Bottles can run these games: create a bottle, install the game, copy the payload
as `apm_x86.dll` (or `apm.dll` for a 64-bit game), and it boots. That is fine
for a one-off. What it does not give you is a repeatable setup, and that is what
this project adds:

| | Bottles | apm3-linux |
| --- | --- | --- |
| Start | create a bottle, install, copy the DLL, set the overrides | `flatpak run io…` |
| Payload install | by hand, every bottle | on every run |
| Wine / DXVK | whatever the bottle has | bundled at build (Wine 11.23, DXVK 3.2), pinned by SHA-256 |
| Per-game args, patches, test mode | by hand | profile TOML, matched by executable |
| Input | host setup | in-game scan-code keyboard + direct evdev gamepads, served as APM3 switches |
| Renderer | manual | DXVK/Vulkan with any ICD (`llvmpipe` in a VM); wined3d only without one |
| Sandbox | the bottle | no `host`/`home`, Wayland only, **no network** |
| Reproducible | depends on the machine | same artifact anywhere |

Bottles is still the fastest way to experiment with a new title; once it works,
the steps become a profile here.

## 4. Using it

### 4.1 Launcher (GTK4)

`flatpak run io.github.nicobm.Apm3Linux` with no arguments opens the launcher
(also in the app menu as *APM3 Games*, with its APM3 icon). **ESC** closes it
(or the open dialog). A window with one bar:

```
[ chosen game folder or archive ]  [ archive picker ]  [ play ]
```

- On start it lists the games you added before, from
  `~/.var/app/io…/data/apm3/library.json`.
- Pick an archive (`.zip`, `.rar`, `.7z`, `.tar.*`) with the folder button, or
  a folder with **Menu → Add game folder…**. Both use the system file chooser
  **portal**: the sandbox does not need access to `~/Downloads`, `~/Documents`
  or the rest of your home; it only sees the path you picked.
- Drag a library card by its three-dot handle to reorder the list; only its
  **Play** button starts the game.
- **Play** runs the folder, or unpacks the archive first into
  `~/.var/app/io…/data/apm3/library/<id>` (persistent, not RAM); `.zip` is read
  by Python, the others by `bsdtar`. A progress bar appears while unpacking. The
  library records each entry in `~/.var/app/io…/data/apm3/library.json`.
- The hamburger menu has **Add game folder…**, **Delete games**,
  **Dependencies**, **Keyboard Shortcuts** and **About APM3 Games**.
- With no games, a status page offers **Add a game**. With keyboard focus on a
  card's Play button, **Alt+↑/↓** moves that card up or down.
- **Delete games**: select all or tick games one by one; a confirmation says
  the original files you picked are untouched. Only the copies inside the app
  data are deleted.
- **Dependencies** shows the bundled Wine and DXVK versions, the runtime and
  the ICDs found.
- Both pickers go through the portal; the sandbox sees only what you chose,
  never all of `/home`.
- The window uses libadwaita, so it follows the system light/dark setting with
  no extra configuration.

### 4.2 Command line

The subcommands stay for the terminal:

```sh
flatpak run io.github.nicobm.Apm3Linux            # launcher
flatpak run --file-forwarding io.github.nicobm.Apm3Linux @@ game.zip @@     # launcher, plays it
flatpak run --file-forwarding io.github.nicobm.Apm3Linux @@ game-folder @@  # launcher, plays it
flatpak run io.github.nicobm.Apm3Linux doctor
flatpak run io.github.nicobm.Apm3Linux list
```

The path can be a folder or an archive; the launcher opens with it filled in
and starts it. A raw host path (`flatpak run io… ~/Downloads/game.zip`) is not
visible inside the sandbox: `--file-forwarding … @@ path @@` exports it through
the document portal. `doctor` reports the bundled Wine, the payloads,
`apm3-hostd`, the renderer, the Vulkan ICDs and whether `/dev/input` is
readable; `list` prints the known profiles. `flatpak run --command=apm3 …`
runs the CLI directly.

### 4.3 Files and run directory

The sandbox does not see the host home. A game is visible only after you pick
it with the portal (the file or folder chooser); the portal exports it under
`/run/user/…/doc/…` and the app can read it from there. Any other path can be
opened the same way from the terminal:

```sh
flatpak run --file-forwarding io.github.nicobm.Apm3Linux @@ /path/to/game.zip @@
```

`run` creates a writable run directory in the app's own data
(`~/.var/app/io.github.nicobm.Apm3Linux/data/apm3/games/<id>/`) with symlinks to
the game folder you give it, installs the payload as `apm_x86.dll` (32-bit) or
`apm.dll` (64-bit), starts the input server (`apm3-hostd`) on the sandbox
loopback (`127.0.0.1:33700`), and launches the game with Wine. With a Vulkan
ICD the overrides are `d3d8,d3d9,d3d10core,d3d11,dxgi=n` (DXVK native); only
without an ICD they are `=b` (wined3d/OpenGL); `xinput1_3,xinput9_1_0,
xinput1_4=n` loads the bundled XInput stub (see
[5.1](#51-keyboard-and-gamepads)); see [8.2 Renderer](#82-renderer).

## 5. Controls and display

### 5.1 Keyboard and gamepads

Player 1's arcade stick is fed by the input server. The keyboard mapping:

| Action | Keys |
| --- | --- |
| Move | arrows or W A S D |
| Buttons 1-4 | Z X C V (or J K L I) |
| Start | Enter |
| Coin | 5 |
| Service | 6 |
| Test | Tab |

Gamepads are read directly from `/dev/input/event*` (read-only, no grabs, no
SDL): D-pad or left stick moves, South/East/West/North map to buttons 1-4,
LB/RB to 5/6, **Left Trigger inserts a coin**, **Select/View is Enter** (to
advance the main menus) and **Start/Menu is the start/pause switch** (the same
APM3 input as keyboard Enter and P/Pause: it confirms in menus and pauses
in-game). SDL3 is kept only as an
opt-in comparison backend (`APM3_HOSTD_SDL_GAMEPAD=1`), because opening the
pad with SDL made the game stop answering both the keyboard and the stick.

The game itself imports XInput and DirectInput, and enumerates raw input
devices; when Wine reports a controller it switches to a gamepad mode where it
ignores the keyboard and the APM3 switches. The Flatpak hides the controller
from Wine in two layers: the XInput stub (`xinput: stub`) and WineBus'
controller backends off (`winebus: controllers hidden`). DirectInput and raw
input then see only the keyboard and mouse, never the pad. The controller is
still read by `apm3-hostd` from the kernel event ABI and delivered as APM3
switches.
`APM3_XINPUT=native` uses Wine's own XInput and leaves WineBus alone.

The gameplay switches come from a low-level keyboard hook that reads physical
scan codes. Wine's Wayland driver can fail to map a non-US layout (for example
the Latin American `latam`) to virtual keys, which is why special keys work and
the gameplay keys do not; scan codes are layout-independent, so the keyboard
works with `es_AR`/latam, US or any other layout. The desktop layout is never
changed. `GetAsyncKeyState` is kept only for the fixed virtual keys (F8/F11/ESC) and
the P/Pause → Enter helper. The payload also restores the game window's focus
at startup if a controller or another app takes it.

### 5.2 In-game keys

| Key | Action |
| --- | --- |
| **F8** | next view in the carousel: original bezel → scaled playfield → scaled playfield + CRT shader → back to bezel |
| **F7** | disabled (the shader is view 3 of F8) |
| **F11** | borderless fullscreen ↔ a 70 % 16:9 window, centered on the monitor (Unity titles: sends Alt+Enter, the game's own toggle) |
| **P / Pause** | the game's start/pause input (same as Enter) |
| **ESC** | closes the game |

The gameplay keyboard has one owner: the payload's scan-code hook, which needs
no extra group. `apm3-hostd --evdev-keyboard` re-enables the old `/dev/input`
keyboard as an opt-in fallback (readable event nodes, `--device=input` already
granted); it is off by default so the same switches are not driven twice.

No `input` group membership is needed for the controller either: `apm3-hostd`
reads `/dev/input/event*` inside the sandbox (it logs how many gamepad devices
it found), so this app keeps the narrower `--device=input` instead of Steam's
`--device=all`.

### 5.3 The F8 carousel (three views)

The display needs `WAL_APM3_NOBEZEL = "1"` in the profile. F8 always moves to
the next view and wraps from the last one back to the first:

1. **bezel** — the game exactly as it came out: original bezel art, no shader,
   no controls legend. This is where the game starts.
2. **playfield** — the 224×288 playfield stretched over the back buffer at full
   height, keeping its aspect ratio (black bars on the sides), no shader.
3. **playfield + shader** — the same scaled playfield with the CRT Slang
   preset over it.

**F7 does nothing.** The shader is no longer a separate toggle; it belongs to
view 3. `WAL_APM3_DISPLAY_START` can start in `bezel` (default), `playfield` or
`shader`; the Senxin profile leaves it unset. There is no `WAL_APM3_CONTROLS`
legend and no `WAL_APM3_SHADER_START`. The window keeps its title bar;
`WAL_APM3_F11_DECORATIONS = "0"` makes it borderless (a plain resize, no
window-manager animation).

### 5.4 CRT shader (view 3 of F8)

The shader preset comes from `WAL_APM3_SHADER` (the Senxin profile sets it to
the bundled `crt-easymode.slangp`). librashader's Direct3D 9 runtime compiles
the Slang passes on the game's own D3D9 device; the payload draws the result
only into the playfield rectangle, so the side bars and the game's bezel art
are never filtered. An empty `WAL_APM3_SHADER` leaves view 3 looking like view
2. D3D9 is librashader's Shader Model 3.0 backend, so a preset needing
Direct3D 10+ features logs its compile error and leaves the playfield
unfiltered.

The preset renders at the playfield size (`WAL_APM3_SHADER_SCALE`, default
`1`). Lower it to `0.5` or `0.25` if it is too slow on a software Vulkan
(`llvmpipe`) VM; the upscale is softer, so `1` is the quality setting.

librashader's D3D9 runtime saves the device state in a **D3D9 state block**
before each filtered frame and applies it afterwards, so the game's render
target, viewport, shaders, streams and textures are restored. That is what
keeps view 1 drawing after view 3 has been used. The runtime also reads the
compiled shader's constant table through `D3DXGetShaderConstantTable`; Wine
implements that in `d3dx9_36`, not in its `d3dx9_43` stub, so the payload
vendors [`librashader-runtime-d3d9`](src/deps/librashader-runtime-d3d9) with the
import changed to `D3DX9_36` (and the upstream state block); no Microsoft D3DX
DLL is needed. The two historical bugs are in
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

## 6. Games and profiles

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
which can be adapted to the `src/apm3/profiles/*.toml` format; Sega World
Drivers Championship and Sonic Wings Reunion may also need their own profile or
patches.

## 7. Dependencies

The loader draws from three places: the Flatpak image (Wine, DXVK, the payload,
`apm3-hostd` and the launcher), the GNOME runtime, and the host. Nothing is
downloaded at run time; the Flatpak has no network permission. The build-side
requirements are in [1.1 What you need](#11-what-you-need).

### 7.1 Bundled in the Flatpak (build time)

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
  draws them on the game's own D3D9 device. The F8 carousel turns it on in view
  3 only. It renders into the playfield rectangle only, so the black side bars
  and the game's bezel art are never filtered. The payload vendors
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

### 7.2 From the GNOME runtime (`org.gnome.Platform` 51)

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
- **SDL3** (3.4.14) — [libsdl.org](https://libsdl.org/) — available in the
  runtime but **not used by default**: it is an opt-in comparison backend
  (`APM3_HOSTD_SDL_GAMEPAD=1`). The gamepad is read from `/dev/input/event*`,
  and the keyboard by the payload in-game (evdev is an opt-in fallback).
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

### 7.3 Built into the Flatpak (this project)

- **`apm3` CLI** — [this repository](https://github.com/nicobm/apm3-linux) —
  Python; creates the run directory, installs the payload, starts the host
  daemon and launches Wine.
- **`apm3-hostd`** — this repository — Rust daemon: reads gamepads directly
  from `/dev/input/event*` into the virtual stick (`--sdl-gamepad` is an opt-in
  comparison backend, `--evdev-keyboard` an optional keyboard fallback) and
  decodes the game's xWMA buffers with the runtime's FFmpeg. No crate
  dependencies; built inside the Flatpak SDK.
- **`apm3-gui`** — [this repository](https://github.com/nicobm/apm3-linux) —
  Python/GTK4 launcher: library, archive extraction, delete games.
- **Payload (`wal_apm3.dll`, `wal_apm3_x64.dll`)** —
  [`src/apm3/payload/`](src/apm3/payload/), the APM3 subset of
  [aderumier's](https://github.com/aderumier/windowsarcadeloader) — replaces
  Sega's `apm_x86.dll`/`apm.dll`: implements the APM3 API, keyboard, test/coin,
  and talks to the input server. It links librashader's Direct3D 9 runtime
  (the CRT shader of F8 view 3) and the display carousel. Built by
  `build.py` from `src/apm3/payload/` (or a live fork checkout with
  `APM3_PAYLOAD_REPO`).
- **Profiles** — [this repository](https://github.com/nicobm/apm3-linux) — TOML
  per game: executable, arguments, environment and patches.

### 7.4 From the host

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

## 8. Sandbox, renderer and sound

### 8.1 Sandbox

| Permission | Why |
| --- | --- |
| `--socket=wayland` | Wayland only; `DISPLAY` is unset for the game |
| `--socket=pulseaudio` | audio |
| `--share=network` (not granted) | **none**: the Flatpak cannot reach any network |
| `--device=input` | keyboard and gamepad (`/dev/input`) |
| `--device=dri` | GPU (`/dev/dri`); no `/dev/kvm` or USB |
| `--allow=multiarch` | 32-bit PE execution (WoW64) |

No `host`, no `home`, no network and **no filesystem permissions**. The file
and folder pickers use the standard Flatpak **portal**, which exposes only the
path you chose (under `/run/user/…/doc/…`); the app cannot list `~/Downloads`,
`~/Documents` or any other host directory. The input server and the payload talk
over the sandbox's own loopback; nothing leaves the sandbox.

### 8.2 Renderer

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

### 8.3 Sound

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

### 8.4 Security notes

The payload is a Windows DLL that replaces Sega's `apm_x86.dll`, so it
necessarily uses `unsafe` FFI and hooks: it redirects the game's DNS/`connect`
to `127.0.0.1`, implements the title servers locally, reads and writes game
memory for the per-profile patches, and polls `GetModuleHandleA`. That is the
project's purpose, not hidden behaviour; all of it is in
[`src/apm3/payload/`](src/apm3/payload/).

At build time, `build.py` runs mingw's `dlltool` to turn
[`d3dx9_36.def`](src/apm3/payload/crates/payload-apm3/d3dx9_36.def) into the
32-bit D3DX9 import library; `build.rs` only emits linker flags. At run time,
`apm3-hostd` runs the runtime's `ffmpeg` to decode xWMA. `build.py` runs
`podman`/`toolbox`/`distrobox`, `flatpak-builder` and, only when you choose to
install one, the distribution's package manager. It does not download or
execute scripts.

The sandbox has no network, no filesystem permission (only the portal), and
only `/dev/input` and `/dev/dri`: `/dev/kvm`, USB and the host home are not
exposed. The game itself is the least trusted part; use dumps you trust and
keep backups. [`SECURITY.md`](SECURITY.md) has the full threat model and the
verification commands.

## 9. Development

### 9.1 Code layout

| Path | Language | What it is |
| --- | --- | --- |
| `src/wrapper/cli/apm3.py` | Python | the `apm3` entry point: `run`, `doctor`, `list` and the launcher |
| `src/wrapper/core/apm3_core.py` | Python | profiles, library, run directory, payload install and Wine command line; the input server and decoder are the Rust `apm3-hostd` |
| `src/wrapper/gui/apm3-gui.py` | Python + GTK4 | the launcher window: library, archive import, delete games |
| `src/apm3/hostd/` | Rust (std only) | `apm3-hostd`: direct `/dev/input` gamepads into the virtual stick (`--sdl-gamepad` and `--evdev-keyboard` are opt-in) and the xWMA decoder over loopback |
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
`apm_x86.dll`. A Linux `.so` cannot be loaded by the game.

### 9.2 Build internals

`build.py` builds two payloads from [`src/apm3/payload/`](src/apm3/payload/)
with Cargo + mingw, runs `flatpak-builder` and installs the app per-user. For
the 32-bit payload it first turns
[`d3dx9_36.def`](src/apm3/payload/crates/payload-apm3/d3dx9_36.def) into an
import library with mingw `dlltool`; `build.rs` only emits linker flags. A
standalone `cargo build --target i686-pc-windows-gnu` needs
`WAL_D3DX9_IMPORT_LIB` pointing at that `libwal_d3dx9_36.a`. The payload build
compiles librashader's C++ shader compiler (glslang and SPIRV-Cross), which is
memory-hungry: `build.py` passes `--jobs 2` to cargo by default (peak usage
stays low on a small VM); set `APM3_BUILD_JOBS=4` (or more) on a machine with
enough RAM to build faster.

Development overrides:

- `APM3_PAYLOAD` / `APM3_PAYLOAD_X64` skip the payload build and use the given
  DLLs;
- `APM3_PAYLOAD_REPO` points at a live fork checkout;
- `APM3_BUILD_BACKEND=native|toolbox|distrobox`, `APM3_BUILD_IMAGE`,
  `APM3_BUILD_JOBS` and `--verbose`/`--clean`/`--debug` tune the build.
- Runtime diagnostics (pass them with `flatpak run --env=KEY=1 io.github.nicobm.Apm3Linux`):
  `APM3_HOSTD_NO_INPUT=1` (hostd does not open any pad),
  `APM3_HOSTD_EVDEV_KEYBOARD=1` (opt-in evdev keyboard fallback),
  `APM3_HOSTD_SDL_GAMEPAD=1` (opt-in SDL gamepad backend),
  `APM3_HOSTD_PAD_TRACE=1` (log raw gamepad key/axis codes from hostd),
  `WAL_APM3_INPUT_TRACE=1` (log focus changes and switch bits in
  `wal-apm3.log`) and `WAL_APM3_FOCUS_KEEP=1` (keep restoring focus all session).

The DLLs the Flatpak manifest installs are build artifacts in
`src/apm3/payload/dist/` (git-ignored): `build.py` fills them from the payload
build, or from `APM3_PAYLOAD`/`APM3_PAYLOAD_X64`. If the payload source is
missing and those DLLs exist, the script uses them.

The build needs network for the runtime, the payload crates and the Wine/DXVK
sources; `flatpak-builder` verifies their SHA-256. The Python host is not
compiled; `apm3-hostd` is Linux Rust, built inside the Flatpak SDK, with no
crate dependencies. The build tools' output goes to a temporary log in
`$XDG_RUNTIME_DIR` (deleted on exit); pass `--verbose` to stream it, otherwise
only the last lines are shown on failure.

### 9.3 Payload source

The payload source is [`src/apm3/payload/`](src/apm3/payload/) in this
repository. It is the APM3 subset of
[aderumier/windowsarcadeloader](https://github.com/aderumier/windowsarcadeloader).
The upstream is kept for attribution and history, but the build does **not**
depend on it. Most of the upstream APM3 crate is byte-identical here (the 106
exports and all 106 ordinals in `apm_x86.def` are untouched); the local changes
are the CRT shader and F8 carousel, window handling, scan-code keyboard, host
audio, credit cap and the D3DX9/Wine build fix. These are the files it uses:

| File | What it does |
| --- | --- |
| [`lib.rs`](src/apm3/payload/crates/payload-apm3/src/lib.rs) | The APM3 API itself (`apm_x86.dll`/`apm.dll`), nearly identical to upstream: keychip and ALL.Net, credits, switches, `read_switches()` (virtual stick + scan-code keyboard) and the launcher handshake. |
| [`keyboard.rs`](src/apm3/payload/crates/payload-apm3/src/keyboard.rs) | The in-game keyboard: physical scan codes → gameplay switches, virtual keys only for F8/F11/ESC and P/Pause → Enter, plus F11 (fullscreen ↔ window) and ESC (close). |
| [`shader.rs`](src/apm3/payload/crates/payload-apm3/src/shader.rs) | librashader's Direct3D 9 runtime runs the Slang preset over the playfield (F8 view 3), into an offscreen target copied to the back buffer with `StretchRect`. |
| [`display.rs`](src/apm3/payload/crates/payload-apm3/src/display.rs) | F8 carousel: original bezel → scaled playfield → scaled playfield + shader, wrapping around. No controls legend. |
| [`joystick.rs`](src/apm3/payload/crates/payload-apm3/src/joystick.rs) | The cabinet controls as winmm joystick 0 (`WAL_APM3_JOYSTICK=1`), for games that poll `joyGetPosEx` instead of the switch API. |
| [`aime.rs`](src/apm3/payload/crates/payload-apm3/src/aime.rs) | The Aime card reader (`Aime_*`): puts the card on player 1's reader and returns the access code and Aime id. |
| [`apms.rs`](src/apm3/payload/crates/payload-apm3/src/apms.rs) | The `apms-api` title server: player data, rankings and collections; the game's DNS resolves locally to 127.0.0.1. |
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

There is no unit-test suite; the `src/tools/` scripts exercise a real game run.

### 9.4 Development tools

`src/tools/` has the Python helpers used to test the payload (no shell scripts):

- **`apm3_playtest.py`** — records the sink monitor, runs the game through the
  Flatpak with a test payload and the scripted stick, and stops the run when
  the payload reports a hang. `--shader PATH` sets `WAL_APM3_SHADER`,
  `--display-start shader` starts in the CRT view, and `--env KEY=VALUE`
  passes extra sandbox variables (repeatable), so the preset can be tested
  without touching the installed profile.
- **`apm3_harness.py`** — the scripted virtual stick; it runs inside the
  sandbox and loads `apm3_core.py`.
- **`apm3_volume.py`** — mutes or restores the game's BGM volume for audio
  tests, with a backup of the files.
- **`apm3_wma_decode.py`** — builds the `RIFF/XWMA` container from a dumped
  buffer and decodes it with FFmpeg.

The tool exposes only the files it needs, read-only
(`flatpak run --filesystem=<file>:ro`); the app manifest is untouched.

## 10. Troubleshooting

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
- **Keyboard works only after unplugging the controller** — the game imported
  XInput, saw a controller and switched to a gamepad mode where it ignores the
  keyboard and the APM3 switches. The Flatpak ships an XInput stub that reports
  no controller, so the run output says `xinput: stub` and the game stays on the
  APM3 path; the controller is read by `apm3-hostd` instead. If the output says
  `xinput: native`, `APM3_XINPUT=native` is set: unset it.
- **Special keys work but gameplay keys do not** — Wine's Wayland driver failed to map
  the desktop layout to virtual keys. The payload also reads the physical scan
  codes with a low-level hook, so this is fixed without changing the desktop
  layout; the payload log shows `keyboard: low-level hook installed`. If it
  still fails, check the `apm3: focus restored` lines: a controller or another
  app may take the focus from the game window.
- **The controller does nothing** — with `xinput: stub` the controller goes
  through `apm3-hostd`, not Wine. `doctor` has an `input gamepad` row and hostd
  logs `gamepads: reading /dev/input/event* directly (N device(s))`. If it says
  0 devices, check `--device=input` and the kernel driver; SDL can be tried with
  `APM3_HOSTD_SDL_GAMEPAD=1` (its log line is `gamepads: opened id N`).
- **The launcher lists no game** — add it with the folder button (archive) or
  **Menu → Add game folder…**; both go through the Flatpak portal. A game is
  added to the Library only when its executable matches a profile (name, and
  SHA-256 when the profile has one).

## 11. Legal

The code is GPL-3.0-or-later; the full text and the third-party licenses are
in [LICENSE.md](LICENSE.md). APM3 games, their data and Sega's
`apm_x86.dll`/`apm.dll`/`amdaemon` are proprietary and are **not** part of this
project: bring your own dump. See [THIRD_PARTY.md](THIRD_PARTY.md) and
[2. No game data](#2-no-game-data).

## 12. Built with

This project was developed with AI assistance from DeepSeek V4.1 Flash 1017,
DeepSeek V4 Pro and Hy4 Flash, using OpenCode.
