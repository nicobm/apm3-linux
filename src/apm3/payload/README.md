# APM3 payload (Rust)

`wal_apm3.dll` / `wal_apm3_x64.dll`: the replacement for Sega's
`apm_x86.dll` / `apm.dll`. It is loaded into the game and implements the APM3
API, the virtual stick, the coin/test switches, the Aime reader, the title
servers and the display/legend code.

This directory is the **APM3 subset** of
[nicobm/windowsarcadeloader](https://github.com/nicobm/windowsarcadeloader),
which is a fork of
[aderumier/windowsarcadeloader](https://github.com/aderumier/windowsarcadeloader).
This directory is the **canonical source** of the APM3 payload. It was copied
from the fork; the fork and the upstream project are kept for attribution and
history, but the build does not depend on either of them. The other payloads
(Nesica, Type X, etc.) stay upstream.

The upstream project is GPL-3.0-or-later; keep the copyright and license.

## What changed here

- **CRT Slang shader (F7)**: the payload links
  [librashader](https://github.com/SnowflakePowered/librashader) 0.12.1's
  Direct3D 9 runtime and applies a Slang preset (`crt-easymode`) to the
  playfield only. The offscreen target is copied to the back buffer with
  `StretchRect`. See [`../../../docs/shader-crash.md`](../../../docs/shader-crash.md).
- **COM refcount fix**: `shader::render` borrows the game's device, texture and
  surface through `ManuallyDrop`, so the windows-rs wrappers do not
  `Release()` objects the payload does not own.
- **D3D9 state block**: the vendored runtime restores the game's device state
  (`CreateStateBlock(D3DSBT_ALL)` + `Capture`/`Apply`) after every filtered
  frame; without it the game's render target, viewport and shaders stayed
  overwritten (black playfield, no F8 bezel).
- **D3DX import on `d3dx9_36`**: Wine implements
  `D3DXGetShaderConstantTable` there, not in its `d3dx9_43` stub. The vendored
  `librashader-runtime-d3d9` keeps the upstream state block.

## Layout

```
Cargo.toml                         trimmed workspace (protocol, payload-common, payload-apm3)
crates/protocol/                   TCP wire format shared with the Python host
crates/payload-common/             logging, launcher link, audio, screenshot, bezel/legend helpers
crates/payload-apm3/               the APM3 API and the D3D9 shader (shader.rs)
../../deps/librashader-runtime-d3d9/   librashader 0.12.1 D3D9 runtime (d3dx9_36 + state block)
tools/mingw-static-link.py         links glslang/SPIRV-Cross and libstdc++ statically
```

## Build

The payload is built by the Python `build-flatpak.py` from the repository root,
or by hand:

```sh
cd src/apm3/payload
export WAL_MINGW_CC=i686-w64-mingw32-gcc
export CARGO_TARGET_I686_PC_WINDOWS_GNU_LINKER="$PWD/tools/mingw-static-link.py"
cargo build --release --target i686-pc-windows-gnu -p wal-payload-apm3
```

The DLL lands in `target/i686-pc-windows-gnu/release/wal_apm3.dll`. The
64-bit target uses `x86_64-w64-mingw32-gcc` and the same wrapper. librashader's
glslang/SPIRV-Cross are C++; the wrapper links their runtime and `libstdc++`
statically so no `libstdc++-6.dll` is needed beside the payload.

`target/` is a build artifact and is git-ignored.
