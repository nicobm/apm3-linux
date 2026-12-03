# Security

## Threat model

The game and its dump are the untrusted part. The payload, the launcher and
`apm3-hostd` are built from this repository and run inside the Flatpak
sandbox, which has:

- **no network permission** (`--share=network` is not granted; only the
  sandbox's own loopback exists);
- **no filesystem permission**: a game enters only through the document portal
  (the file/folder picker, or `flatpak run --file-forwarding … @@ path @@`);
- only `--device=input` (keyboard and gamepads) and `--device=dri` (GPU):
  **no `/dev/kvm`, no USB, no host home**;
- the Wayland and PulseAudio sockets.

No `input` group membership is required: the payload reads the focused
window's keyboard and `apm3-hostd` opens the controller through SDL3 inside the
sandbox. `--device=all` (which Steam uses for USB/VR) is deliberately not
granted.

The sandbox limits what a compromised game or payload can reach. It does not
protect against kernel or driver bugs, and it does not make a malicious game
safe; use dumps you trust.

## The payload

`wal_apm3.dll` / `wal_apm3_x64.dll` replaces Sega's `apm_x86.dll`/`apm.dll`, so
it hooks the game on purpose:

- DNS, `connect` and WinINet are redirected to `127.0.0.1`, where the payload
  implements the APM3 title servers;
- game memory is read and written for the per-profile patches;
- `unsafe` FFI is used for the Windows APIs, COM, Direct3D 9 and the hooks.

That is the product, not hidden behaviour: the source is in
[`src/apm3/payload/`](src/apm3/payload/). The debug hooks
(`WAL_APM3_PEEK`, `WAL_APM3_TRACE_PINVOKE`, `WAL_APM3_TRACE_CALLERS`) are
opt-in environment variables.

## Build

`build.py` runs `podman`/`toolbox`/`distrobox`, `flatpak-builder`, the
distribution package manager (only when you choose to install toolbox or
distrobox) and mingw `dlltool` (to generate the 32-bit D3DX9 import library
from a committed `.def` file). It never downloads a script and pipes it to a
shell. `build.rs` only emits linker flags; it does not execute processes.

Cargo dependencies are pinned by the committed `Cargo.lock`; Wine and DXVK are
pinned by URL and SHA-256 in the manifest. `apm3-hostd` runs the runtime's
`ffmpeg` to decode the game's xWMA buffers over loopback, and has no crate
dependencies.

## Network indicators

These are the only hosts/URLs in the source. None is contacted by the
installed app: the Flatpak has no network permission, and the payload resolves
the game's DNS to loopback.

| String | Where | What it is |
| --- | --- | --- |
| `registry.fedoraproject.org/fedora-toolbox:45` | `build.py` | base image pulled by `podman` at build time |
| `https://flathub.org/repo/flathub.flatpakrepo` | `build.py` | Flathub remote used to install the runtime/SDK at build time |
| any hostname the game asks for | payload | the DNS hook resolves it to `127.0.0.1`; the connection stays on loopback (the app has no network) |

An entropy scanner may flag the image reference and the URLs as "high-entropy
strings". They are ordinary Fedora, Flathub and distrobox identifiers, not
encoded data.

## Verifying

```sh
flatpak info --show-permissions io.github.nicobm.Apm3Linux   # no filesystems=, no share=network
flatpak run --command=sh io.github.nicobm.Apm3Linux -c 'ls /dev/kvm /dev/bus/usb'  # both fail
rg unsafe src/apm3                                         # the FFI/hook inventory
cd src/apm3/payload && cargo audit                         # dependency advisories
```

Build the Flatpak yourself with `python3 build.py`; the release tarball is
source, not a prebuilt binary.

## Reporting

Open a private security advisory on GitHub for anything sensitive. For normal
reports, use the issue tracker. Do not attach game dumps.
