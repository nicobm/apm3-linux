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

## 0. Where this starts

The starting point is deliberately small:

1. a **Python wrapper** that sets up the environment and starts the game;
2. a **game dump the user provides** (the Windows executable and its assets);
   this repository does not ship or distribute game data;
3. [`aderumier/windowsarcadeloader`](https://github.com/aderumier/windowsarcadeloader),
   the open-source project with an **APM3 payload written in Rust**; this repo
   keeps the APM3 subset it needs and cross-compiles it as the DLL the game
   loads;
4. a **Flatpak**, chosen as the delivery format, with **100% Wayland** and **no
   network permission**.

That combination is where the odyssey begins. On paper it is "a wrapper, a
dump and an open-source payload". In practice the dump expects Sega's APM3
board and `amdaemon`; Wine's Direct3D 9 is not DXVK; Wine's WMA decoder is a
stub; the game switches to its gamepad mode as soon as it sees a controller;
Wine's Wayland driver does not map some keyboard layouts; and a Flatpak cannot
install Wine, DXVK or FFmpeg at runtime. Every other section in this document
exists because that starting combination does not run as-is:

- the **payload** answers the APM3 API in-process (section 2.1);
- **`apm3-hostd`** bridges the Linux gamepad and the game's xWMA audio (2.2);
- the **Python wrapper** creates the prefix, installs DXVK/payload and applies
  the profiles (2.3);
- **Wine/DXVK/the Flatpak** are bundled instead of installed at runtime (2.4);
- the **XInput stub, WineBus settings, scan-code hook and focus recovery** keep
  the keyboard and the controller from cancelling each other (section 4).

## 1. What the game expects: the APM3 platform

The game is a 32-bit Windows PE built for Sega's **APM3** (ALLS) arcade
platform. It is not a normal PC game: it loads Sega's `apm_x86.dll` (the APM3
API) and calls it for the cabinet's I/O board, credits, the card reader, the
title servers and the system settings. On a real cabinet, that DLL talks to
`amdaemon` and the board; without a replacement the game does not run.

The payload in this repository **is that replacement**. `apm3` installs
`wal_apm3.dll` as `apm_x86.dll` next to the executable (as `apm.dll` for a
64-bit game), so the game's imports resolve to the payload instead of Sega's
DLL. The payload implements the subset the games use:

- `Input_isOn` / the APM3 switches (test, service, up/down/left/right, start,
  push01..push08, coin);
- the coin hook and the credit counter (`Credit_*`);
- the card reader (`Aime`, e-money), the keychip and board ids;
- the title/network servers (DNS and `connect` are redirected to `127.0.0.1`);
- `ApmSystemSetting_*`, `Error_*`, the exit request and the test program;
- the per-title memory patches (`WAL_PATCHES`) and the button defaults;
- the D3D9 overlay used by F7 (CRT shader) and F8 (bezel/legend);
- the keyboard, the gamepad-to-switch bridge and the window handling.

The game is the only code that runs the original rendering; the payload hooks
the game on purpose, in-process.

## 2. The pieces and why each one exists

| Piece | Runs where | What it does | Why it cannot be moved |
| --- | --- | --- | --- |
| `wal_apm3.dll` (payload) | inside the game, as `apm_x86.dll` | implements the APM3 API, patches, switches, shader, card/network, keyboard | the game calls these functions in-process; a Linux program cannot answer a Windows DLL import |
| `apm3-hostd` | native Linux, inside the Flatpak | reads gamepads with SDL3, serves the virtual stick over loopback, decodes the game's xWMA with FFmpeg | a 32-bit Windows DLL under Wine cannot cleanly use SDL3/evdev/FFmpeg; FFmpeg is a Linux library here |
| `apm3` / `apm3_core.py` | Python, inside the Flatpak | run directory, payload install, Wine prefix, DXVK copy, XInput/WineBus setup, profiles, env, launch | a DLL cannot create a Wine prefix, copy DXVK or start Wine |
| `apm3-gui` | Python/GTK4, inside the Flatpak | portal pickers, library, play button | optional; the CLI does the same |
| Wine + DXVK | bundled, `/app/share/apm3` | runs the Windows game and its Direct3D 9 | the game is a Windows PE; DXVK maps D3D9 to Vulkan |
| GNOME runtime | Flatpak runtime | GTK4, SDL3, FFmpeg, Python/PyGObject | no host packages, no network at runtime |
| profiles (`*.toml`) | installed data | per-game args, env, patches, shader, controls legend | data, not code; the wrapper passes them to the game |

### 2.1 The payload (inside the game)

The payload is Rust, cross-compiled for `i686-pc-windows-gnu` (and x86_64). It
is the only part that runs in the game's process. It provides:

- **APM3 API**: a Windows DLL with the `apm*` functions the game imports; the
  original `apm_x86.dll` is not needed.
- **Switches**: `Input_isOn(id)` asks for a bit. The bits come from three
  sources, OR-ed: the gamepad virtual stick received over the loopback
  (`wal-protocol`), the payload's own keyboard (`GetAsyncKeyState` and a
  low-level `WH_KEYBOARD_LL` hook that reads physical scan codes), and the
  profile's key mapping.
- **Credits/card/network**: coin edges, `Credit_*`, Aime/e-money, the local
  title server responses, DNS redirection.
- **Patches**: profile byte patches (for example the default BLOW button).
- **D3D9**: F7's CRT preset through librashader's D3D9 runtime, the bezel and
  the controls legend (F8), and the screenshot test hook.
- **Window**: F11/fullscreen, ESC to close, focus recovery at startup.
- **Keyboard**: the logical mapping (arrows/WASD, Z/X/C/V, Enter, 5, 6, Tab,
  P/Pause), P/Pause as a synthetic Enter, and the physical scan-code path.

### 2.2 `apm3-hostd` (native Linux)

A small Rust daemon (std only, no crates). It exists because two jobs need the
Linux side:

1. **Gamepads**: SDL3 reads the controller and `apm3-hostd` sends the virtual
   arcade stick over `127.0.0.1:33700` using the `wal-protocol` wire format
   (4 players, 16 bytes each: buttons, two sticks, pedals). The payload merges
   it with its own keyboard. The game only sees APM3 switches.
2. **xWMA audio**: the game asks the payload for samples; the payload forwards
   the format/cumulative/data buffers to `127.0.0.1:33701`; `apm3-hostd`
   decodes them with the runtime's FFmpeg and returns PCM, which the payload
   plays through Wine's audio. Wine's own WMA decoder is a stub (`wmadec`), so
   the game would be silent without this.

The daemon also reads `/dev/input` as an optional keyboard source. It is not
the only keyboard path: the payload reads the window keyboard and the physical
scan codes by itself, so the keyboard works even when `/dev/input` is not
readable (no `input` group). The controller is read by SDL3 inside the
sandbox; no `--device=all` is needed.

### 2.3 The wrapper and launcher

`apm3_core.py` is the host side in Python:

- profiles (`src/apm3/profiles/*.toml`), the library and the run directory;
- symlinks the game into `data/apm3/games/<id>/` and copies the payload as
  `apm_x86.dll`/`apm.dll`;
- creates the Wine prefix, installs the XInput stub, points WineBus away from
  controllers, copies DXVK for the Vulkan renderer, builds the environment and
  starts `apm3-hostd` and Wine;
- the doctor and the command-line interface.

`apm3-gui.py` is the GTK4 launcher: the file/folder pickers go through the
document portal, and the library starts a game. The CLI is the same core
without GTK.

### 2.4 Wine, DXVK and the Flatpak

Wine 11.23 and DXVK 3.2 are prebuilt release archives pinned by URL and
SHA-256 in the manifest; `flatpak-builder` downloads and verifies them at build
time. The app has no network permission and no runtime downloader: a new Wine
or DXVK means a new Flatpak build. This keeps the game runnable on Fedora
Silverblue/Workstation and other distributions without installing compilers,
Wine or DXVK on the host.

### 2.5 Profiles

A profile is data: the executable name, the game's arguments, the payload
install name, the environment (`WAL_*`), the controls legend, the shader preset
and the byte patches. Adding a game is adding a TOML file and, if the game has
a specific dump, its file name/hash. No code change per game.

## 3. Data flow

```
Corsair keyboard ── evdev/window ──┐
                                    ├─ payload: GetAsyncKeyState + WH_KEYBOARD_LL
Microsoft pad ── SDL3 (evdev) ── apm3-hostd ── 127.0.0.1:33700 ── payload
                                                              │
                                                     APM3 switches (bits)
                                                              │
                                                        the game
                                                              │
                                      apm_x86.dll calls (Input_isOn, Credit, ...)
                                                              │
                                                        the payload
                                                              │
                     xWMA buffers ── 127.0.0.1:33701 ── apm3-hostd ── FFmpeg PCM
                                                              │
                                                        Wine audio
```

The APM3 API is called by the game in its own process; the loopback protocol
is only the bridge to the Linux input/audio daemon. Nothing leaves the
sandbox: the servers bind `127.0.0.1` inside the Flatpak's network namespace.

## 4. The controller/keyboard problem (as far as we know)

This is the current debugging record; it is deliberately explicit so the next
change does not start from zero.

### 4.1 Symptoms

- With **no controller** the keyboard works: movement, Z/X/C/V, 5, Enter, F7,
  F8.
- With the **Microsoft controller connected**, neither the keyboard nor the
  controller works in the game. Unplugging the controller makes the keyboard
  work **instantly**, in the same running game.
- **F7 still works** with the controller connected, but the gameplay keys do
  not. F7 is polled by the payload with a fixed virtual key; the gameplay keys
  go through the same payload path.
- The problem happens on the host (Fedora Silverblue, GNOME/Wayland) but not
  in the GNOME Boxes VM, which has **no controller attached**.

### 4.2 What is confirmed

- The game imports `XINPUT1_3.dll` by **ordinal 2 and 3**
  (`XInputGetState`, `XInputSetState`), plus `DINPUT8.dll` and raw-input
  enumeration. When Wine reports a controller it switches to a gamepad mode
  where it ignores the keyboard and the APM3 switches. Wine's own XInput does
  not deliver this controller either (`winexinput` logs
  `pdo_pnp code 0xc, not implemented`), so both paths die.
- The Flatpak hides the controller from Wine in two layers:
  - the `no_std` Rust **XInput stub** (`src/apm3/xinput-stub`, installed as
    `XINPUT1_3.dll`, exports ordinals 2/3, always reports
    `ERROR_DEVICE_NOT_CONNECTED`);
  - **WineBus** controller backends off (`Enable SDL=0`, `DisableHidraw=1`,
    `DisableInput=1`, `DisableUdevd=1`) in the prefix.
- The keyboard works without the controller, so the game window, the payload
  and Wine's window keyboard are fine.
- Wine's **Wayland** driver fails to map the Latin American layout
  (`Failed to find Xkb layout for HKL 0x2c0a2c0a`) to virtual keys. With
  `LANG=en_US.UTF-8` the driver finds the layout, but that would change the
  game's keyboard layout; the user's desktop and game must stay `es_AR`/latam.
  The payload now installs a **low-level keyboard hook** (`WH_KEYBOARD_LL`) and
  maps the physical **scan codes** to APM3 switches, which are the same on every
  layout. A synthetic `5` (scan 0x06) is logged as `apm3: coin, 1 credit(s)`,
  proving this path reaches the game.
- The payload also restores the game window's focus at startup (a controller or
  a VM frontend can take it) and clears held scan codes when focus is lost.
- The host's keyboard is a **Corsair K63** (`event3`/`event4`/`event5`/`event6`,
  hidraw0/1). The controller, when connected, is `event10`/`js0`. The
  `ASRock LED Controller -> event10` symlink is **stale**: there is no
  `event10` device with the controller unplugged, and no ASRock in
  `/proc/bus/input/devices`. It is not the cause.

### 4.3 The remaining hypothesis

The controller's presence still kills the keyboard even when Wine does not see
it through XInput/DirectInput/raw input. The current suspect is `apm3-hostd`'s
**SDL3 HIDAPI backend**: it opens `/dev/hidraw` and can detach the kernel
driver of a composite HID device. The latest change disables the HIDAPI
gamepad backend (SDL uses evdev instead), logs the gamepad name when it opens
it, and ignores the motherboard's LED controller if it is ever exposed as a
joystick. The next test is with the controller connected: if the keyboard works
with `--no-input` (hostd does not open the pad) but not normally, the daemon is
the cause; if it also fails with `--no-input`, the controller's presence is
affecting Wine/compositor focus, and the next step is to read the pad with the
legacy `/dev/input/js0` API or `/dev/input/event*` without SDL.

## 5. Upstream, our additions, and the parts that became spaghetti

The upstream project is not just a payload. `crates/launcher` is a complete
Rust launcher with SDL3/evdev input, the TCP server, mapping/players/force
feedback, Wine setup, a GUI, profiles and even `--headless`/`--no-input`
test modes. `crates/payload-apm3` is the in-game DLL. Our starting point kept
the APM3 payload subset and replaced that launcher with a Python wrapper plus a
minimal `apm3-hostd`.

### 5.1 What upstream already gives us

- the APM3 API (`aime`, `apms`, `bb`, `cts`, `gs`, `tl`, `emoney`, joystick,
  touch, the input filter/DInput, the keyboard/joystick helpers);
- the bezel, window, screenshot and xa2 audio-pool helpers;
- the launcher: SDL3/evdev gamepads, keyboards, guns/wheels, the TCP input
  server, the virtual-stick mapping, players, force feedback, Wine setup and
  the GUI.

### 5.2 What we added, and whether it earns its place

| Addition | Where | Verdict |
| --- | --- | --- |
| F7 CRT shader + controls legend, F8 bezel/display | payload | keep: value-add, self-contained |
| keyboard layout/controls, fullscreen/windowed | payload | keep: value-add; mostly upstream helpers |
| host-side **xWMA decoder** (FFmpeg) | `apm3-hostd` | **keep**: Wine's `wmadec` is a stub; upstream only pools voices, it does not decode for the host |
| Flatpak + bundled Wine/DXVK | build | keep: the chosen Wayland/no-network delivery |
| Python wrapper/GTK GUI, portal/library, profiles | host | keep: the Flatpak UX |
| XInput stub + WineBus off | prefix | keep: the game enters gamepad mode and Wine's XInput cannot deliver the pad |
| scan-code keyboard hook + focus recovery | payload | keep for now: Wine's Wayland driver fails on `latam`; this could be upstreamed |
| `apm3-hostd` input server | host | **revisit**: upstream's launcher already has an input server; ours is a minimal reinvention |

### 5.3 What became spaghetti

- Two keyboard paths in the payload (`GetAsyncKeyState` and the
  `WH_KEYBOARD_LL` scan-code hook) plus `apm3-hostd`'s evdev keyboard: three
  sources for one set of switches, and only the payload's two are in the game.
- The controller path across `apm3-hostd` (SDL3), the XInput stub, WineBus, the
  focus watchdog and the DInput experiments. Some of these are necessary for
  Wine/Wayland; others (`WAL_DINPUT_DISABLE`, the fake DirectInput,
  `WAL_APM3_NO_XINPUT`, locale alignment) were tried and reverted. They should
  not creep back into the profiles.
- `apm3-hostd` grew script modes (`coins-fast`, `play`, ...) for tests; useful,
  but they live next to the production input loop.
- The input ownership is not obvious from the code: the payload reads the
  keyboard, hostd reads the gamepad, Wine must not see the gamepad, and the
  game may switch modes if it does.

### 5.4 The honest simplification

1. **One owner for input.** Use the upstream launcher (or vendor its
   `input.rs`/`server.rs`/`mapping.rs`/`players.rs`/`pad_layout.rs`/`focus.rs`
   subset) for gamepad + evdev; keep the payload for the in-game keyboard/API.
   Delete `hostd`'s input module, or delete `hostd` and keep only the xWMA
   decoder.
2. **One keyboard source.** The scan-code hook is layout-independent and works
   without the `input` group; use it as the keyboard source, with
   `GetAsyncKeyState` only for F7/F8/F11/ESC. Drop the hostd evdev keyboard or
   mark it as an optional fallback.
3. **One controller-hiding block.** The XInput stub + WineBus settings, in one
   documented function; no fake DInput, no `WAL_APM3_NO_XINPUT` in profiles.
4. **Keep the xWMA decoder.** It is the one host-side addition that is clearly
   worth a process. It can live in the upstream launcher or in a small
   `apm3-wmadec` daemon.
5. **Upstream first.** Any payload change that is not specific to this game
   should be a small patch that can go upstream; the per-game bytes, args and
   env are data (profiles).

The short answer to "do we need to modify the payload this much?" is **no**.
Most of the complexity is in the host input layer, not in the APM3 payload. The
payload should stay close to upstream plus the visible value-adds (shader,
bezels, keyboard/fullscreen) and the scan-code workaround; the gamepad input
server is the part worth replacing with the upstream design. The xWMA decoder
is a genuine addition that justifies a small daemon even if the input server
moves back to the upstream launcher.

### 5.5 Should the Python core be Rust?

`apm3_core.py` is not the game. It is host orchestration: profiles, run
directory, payload install, Wine prefix, DXVK copy, XInput/WineBus setup,
environment, command line, `apm3-hostd` lifecycle, `doctor` and the library.
The CLI (`apm3.py`) and the GTK GUI (`apm3-gui.py`) are presentation.

The core could be Rust:

- it is filesystem/process/registry logic, a natural fit for Rust and already
  the language of `apm3-hostd` and the payload;
- one static `apm3-core` binary would remove the Python runtime dependency from
  the core, share the `wal-protocol`/Wine/prefix code with `hostd`, and make the
  env/command construction typed and testable;
- the Python CLI could stay argparse and shell out to `apm3-core` (or use a
  PyO3 module); the GTK GUI could call the same binary with `--json` for
  status/logs, or a small PyO3 binding.

Costs: the GUI still needs Python/PyGObject (unless rewritten with gtk-rs); a
process boundary or PyO3 adds a small interface; the core is not
performance-critical and is easy to iterate in Python today. The upstream
`crates/launcher` is already a Rust core + GUI; a middle path is a small Rust
`apm3-core` (profiles/prefix/Wine/launch) while keeping the Python CLI and GTK
GUI. That would remove the most duplicated orchestration and shrink the runtime
dependency set without changing the UX.

## 6. Can this be one DLL plus my keyboard config and the shader?

**No, not for the current feature set.** The DLL is mandatory and already
contains the APM3 API, the keyboard mapping and the shader, but it cannot
replace the rest:

| If you remove… | You lose… | Why the DLL cannot do it |
| --- | --- | --- |
| `apm3-hostd` | the gamepad and the xWMA audio | a 32-bit Windows DLL inside Wine cannot use SDL3/evdev or the runtime's FFmpeg; the daemon is the Linux bridge |
| the Python wrapper | the Wine prefix, DXVK installation, payload install, profiles, run directory, launch | a DLL cannot create a prefix, copy DLLs or start Wine |
| the Flatpak/Wine/DXVK | the Windows runtime and the Vulkan renderer | the game is a Windows PE; these are the platform |
| the payload | everything: the game does not run | the game imports `apm_x86.dll`; the payload is that DLL |

A minimal keyboard-only setup is possible: the payload DLL, a Wine prefix with
DXVK, and a shell script that sets `WINEPREFIX`/`WINEDLLOVERRIDES` and starts
Wine. That drops the gamepad, the xWMA audio, the GUI, the library/profiles and
the Flatpak reproducibility. The shader and the keyboard mapping do not add a
component: the shader is in the payload, and the keyboard mapping is in the
payload plus the profile. The controller and the audio are the two features
that force a separate native daemon; the Flatpak and the profile management are
what force the Python wrapper.

## 7. One Flatpak, no compilation of the stack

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

## 8. Bundled Wine and DXVK

Wine 11.23 and DXVK 3.2 are official release archives pinned by URL and SHA-256
in the manifest. `flatpak-builder` downloads and verifies them at build time and
installs them read-only under `/app/share/apm3/{wine,dxvk}`; they are part of the
app. There is no runtime downloader, Components window or update check: a new
Wine or DXVK means a new Flatpak build. `Dependencies` shows the bundled
versions.

On the first play `apm3` creates the prefix with the bundled Wine and copies
DXVK into it.

## 9. Launcher and CLI

`flatpak run io.github.nicobm.Apm3Linux` runs `apm3` with no arguments, which
execs `apm3-gui`. The launcher is a GTK4 window (840×520) with one bar: the
chosen path, a folder button (archive picker) and a play button; **Menu → Add
game folder…** opens the folder picker. Both pickers use the document portal.
Below it is the **Library**: one card per known game, each with a play button
and a three-dot drag handle to reorder the list. A path given on the command
line (through `--file-forwarding`) fills the entry and starts immediately.

The CLI keeps the terminal workflow: `run [GAME]`, `doctor`, `list`.

## 10. Network

The Flatpak has **no network permission**: `--share=network` is not granted, so
the app cannot reach any network (Wine and DXVK are downloaded at build time).
The sandbox still has its own loopback interface (`bwrap` brings `lo` up), so
the input server and the payload talk over `127.0.0.1:33700` **inside** the
sandbox; nothing leaves it.

`apm3` copies the installed DXVK DLLs into the prefix before launching (only for
the Vulkan renderer); if DXVK is not found it falls back to wined3d/OpenGL.

## 11. Filesystem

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

## 12. Renderer

When a Vulkan ICD exists (bare metal, or Mesa's `llvmpipe` in a virtual machine)
`apm3` copies the bundled **DXVK** into the prefix and forces the D3D DLLs native.
In a VM the Vulkan loader is pinned to the `llvmpipe` ICD so the broken host
drivers are not probed. Only without any ICD it falls back to **wined3d on
OpenGL**. `APM3_RENDERER` overrides the choice. wined3d/OpenGL showed a black
picture in a VM, so Vulkan (software or not) is preferred; the GTK launcher uses
`GSK_RENDERER=cairo` in a VM.

## 13. Input

The payload implements the APM3 **API**, not the physical input: on a cabinet
`amdaemon` reads the I/O board and answers. Here `apm3-hostd` (Rust) reads the
devices and sends the virtual arcade stick over the `wal-protocol` wire format;
`apm3-hostd` is required for the gamepad and the xWMA decoder, not for the
keyboard.

Keyboard: the payload's own `GetAsyncKeyState` and a `WH_KEYBOARD_LL` hook that
reads the physical scan codes (the Wayland driver can fail to map a non-US
layout to virtual keys; the scan codes are layout-independent). The payload
also restores the game window's focus at startup. Gamepads: SDL3 in
`apm3-hostd`, which needs `--device=input` (already granted). Both are OR-ed
into player 1.

The game imports XInput and DirectInput and enumerates raw input devices; when
Wine reports a controller it switches to a gamepad mode where it ignores both
the keyboard and the APM3 switches. The Flatpak hides the controller from
Wine in two layers: a small `no_std` Rust XInput stub installed in the prefix
(`xinput1_3,xinput9_1_0,xinput1_4=n`) and WineBus' controller backends off
(`Enable SDL=0`, `DisableHidraw=1`, `DisableInput=1`, `DisableUdevd=1`).
DirectInput and raw input then see only the keyboard and mouse, never the pad.
The controller is still read by `apm3-hostd` through SDL3 and delivered as APM3
switches. `APM3_XINPUT=native` uses Wine's own XInput instead.

## 14. Build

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
3. builds the payload for x86 and x86_64 from `src/apm3/payload/` (the Rust
   workspace in this repository; `APM3_PAYLOAD_REPO` points it at a fork
   checkout instead, and `APM3_PAYLOAD`/`APM3_PAYLOAD_X64` skip the build); the
   Python CLI installs `wal_apm3.dll` as `apm_x86.dll` for a 32-bit game and
   `wal_apm3_x64.dll` as `apm.dll` for a 64-bit one;
4. `flatpak-builder`, export to `repo/`, install the app per-user from the
   local `apm3-local` remote with `--no-deps` (enabled for the install,
   disabled afterwards; `--no-gpg-verify`). The SDK's `rust-stable` extension
   compiles `apm3-hostd` (`--offline`, no crates).

Wine and DXVK are part of the build: `flatpak-builder` downloads and verifies
the pinned archives.

## 15. Sandbox summary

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
