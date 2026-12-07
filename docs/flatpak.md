# Flatpak packaging

The app is a single Flatpak, `io.github.nicobm.Apm3Linux`, built from the
manifest at the repository root (`io.github.nicobm.Apm3Linux.yml`). The wrapper
(Python + GTK4) and the Rust daemon are built/installed by the manifest; the
Rust payload and the small XInput stub are cross-compiled by `build.py` and
installed as prebuilt files.

## Modules

| Module | What it installs |
| --- | --- |
| `apm3-hostd` | `apm3-hostd` (Rust, built with the SDK's `rust-stable` extension, std only) in `/app/bin` |
| `apm3` | `apm3` and `apm3_core.py` in `/app/bin`, the TOML profiles in `/app/share/apm3/profiles`, and `LICENSE.md` in `/app/share/apm3/LICENSE.md` |
| `apm3-gui` | `apm3-gui` in `/app/bin`, the `.desktop` entry and the APM3 icon |
| `apm3-payload` | `wal_apm3.dll` / `wal_apm3_x64.dll` in `/app/share/apm3` (prebuilt by `build.py` from `src/apm3/payload`) and the XInput stub in `/app/share/apm3/xinput` (from `src/apm3/xinput-stub`) |
| `apm3-shaders` | the `crt-easymode` Slang preset and its `.slang` source in `/app/share/apm3/shaders` (inline sources in this manifest) |
| `wine` | the pinned Kron4ek Wine 11.23 `amd64-wow64` archive in `/app/share/apm3/wine` |
| `dxvk` | the pinned DXVK 3.2 `x32`/`x64` DLLs in `/app/share/apm3/dxvk` |

Wine and DXVK are official release archives pinned by URL **and SHA-256** in
the manifest; `flatpak-builder` downloads and verifies them at build time. The
app has no network permission and no runtime downloader: a new Wine, DXVK,
payload or shader means a new Flatpak build.

The shader preset is **inline in this manifest** (`apm3-shaders`), so the
manifest does not fetch `libretro/slang-shaders` at build time. The preset is
GPL, by EasyMode; see `LICENSE.md` and `docs/shader-crash.md`.

## Why librashader is built, not downloaded

librashader publishes some binaries (the `v0.12.0` release has Windows
x86_64 and macOS builds of the **C ABI**), but the APM3 payload needs:

- a **Windows i686** library (the game and `wal_apm3.dll` are 32-bit), and
- the **Rust API** used by `src/apm3/payload/crates/payload-apm3/src/shader.rs`,
  with the `D3DX9_36` import and the D3D9 state block.

No release asset matches that target or interface, so the payload compiles the
librashader crate for `i686-pc-windows-gnu` (glslang/SPIRV-Cross included) and
links it statically. The vendored D3D9 runtime is in
`src/deps/librashader-runtime-d3d9`; a prebuilt C-ABI DLL would require
rewriting the shader integration and rebuilding the DLL with the same
D3DX/state-block changes.

## Build and install

One entry point:

```sh
python3 build.py
```

The script:

1. picks the build environment: a `flatpak-builder` already present on the
   host is used directly, with the host toolchain. Otherwise it uses a rootless
   `fedora-apm3-build` container — **toolbox** when toolbox is installed, else
   **distrobox** — from the local `fedora-apm3-build` image, tagged from
   `registry.fedoraproject.org/fedora-toolbox:45`, and re-executes `build.py`
   inside it. The container installs `flatpak-builder`, `gcc`/`g++`/`make` and
   the mingw-w64 C/C++ payload toolchain there. When neither `flatpak-builder`
   nor `toolbox` exists, it tells you to install `flatpak-builder` with the
   distro's package manager or to install distrobox (and offers to run either
   command); `--toolbox`/`--distrobox`/`APM3_BUILD_BACKEND` force the choice
   and `native` uses the host toolchain;
2. uses only the **system** Flathub remote for the freedesktop base, SDK, GL
   extension and the GNOME runtime/SDK 51: if it is disabled, build.py reports
   it in the terminal and GNOME asks for the administrator password (PolicyKit)
   to enable it. There is no user Flathub fallback. The app itself is installed
   per-user from the local `apm3-local` remote (`--no-gpg-verify`);
3. builds the payload for x86 and x64 from `src/apm3/payload` with Cargo +
   mingw, and copies the DLLs to `src/apm3/payload/dist` (`APM3_PAYLOAD_REPO`,
   `APM3_PAYLOAD` and `APM3_PAYLOAD_X64` override it); it also builds the
   `no_std` XInput stub from `src/apm3/xinput-stub` for x86 and x64. The
   manifest installs those DLLs;
4. runs `flatpak-builder --repo=repo
   build-dir io.github.nicobm.Apm3Linux.yml`, exports to the local `repo/`, and
   installs the app **per-user** from the `apm3-local` remote with `--no-deps`
   (the remote is enabled for the install and disabled afterwards).

It prints `✓ 1/8 … ✓ 8/8`; `--verbose` streams the build. The Flatpak is
installed as `io.github.nicobm.Apm3Linux//stable`.

## Sandbox

`finish-args` grants only what the game needs:

| Permission | Why |
| --- | --- |
| `--socket=wayland` | the only display path (`DISPLAY` is unset; no X11/XWayland) |
| `--socket=pulseaudio` | audio |
| `--device=input` | keyboard and gamepads (`/dev/input`) |
| `--device=dri` | GPU (`/dev/dri`) |
| `--allow=multiarch` | 32-bit PE execution (WoW64) |

There is **no** `--share=network`, no `--filesystem` rule and no host home: the
file and folder pickers use the document portal, which exposes only the chosen
path. The sandbox still has its own loopback interface; the Rust input server
(`apm3-hostd`) and the payload talk over `127.0.0.1` inside the sandbox.

## Installed layout

```
/app/bin/apm3                 CLI / launcher entry point
/app/bin/apm3_core.py         profiles, library, run dir, Wine launch
/app/bin/apm3-gui             GTK4 launcher
/app/bin/apm3-hostd           input server + xWMA decoder
/app/share/apm3/wal_apm3.dll     32-bit payload
/app/share/apm3/wal_apm3_x64.dll 64-bit payload
/app/share/apm3/xinput/x86/      XInput stub (reports no controller)
/app/share/apm3/xinput/x64/
/app/share/apm3/shaders/         crt-easymode preset (F8 view 3)
/app/share/apm3/profiles/        TOML profiles (*.toml)
/app/share/apm3/wine/            bundled Wine 11.23
/app/share/apm3/dxvk/            bundled DXVK 3.2
/app/share/apm3/LICENSE.md       the project and third-party licenses
```

The game data lives outside the Flatpak, in the app's own data directory
(`~/.var/app/io.github.nicobm.Apm3Linux/data/apm3/library/<id>` and
`games/<id>`); see `docs/architecture.md`.

## Updating

- **Payload / shader**: change `src/apm3/payload` or the inline shader in the
  manifest, then run `build.py` again.
- **Wine / DXVK**: update the archive URL and SHA-256 in the manifest; a new
  version is a new Flatpak build.
- **Profiles**: `src/apm3/profiles/*.toml` (no extra subdirectory); they are
  installed to `/app/share/apm3/profiles`.
- **Licenses**: everything is collected in `LICENSE.md` and installed once at
  `/app/share/apm3/LICENSE.md`.
