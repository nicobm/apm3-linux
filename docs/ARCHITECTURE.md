# Architecture

```
┌─ Flatpak io.github.nicobm.Apm3Linux ─────────────────────┐
│  apm3 (Rust)          run dir, payload, env, launch       │
│  input server         evdev -> wal-protocol (loopback)    │
│  Wine 11              /app/bin/wine                       │
│  DXVK 3.2             /app/share/apm3/dxvk                │
│  apm_x86.dll          /app/share/apm3/wal_apm3.dll        │
└───────────────────────────────────────────────────────────┘
        game dump: /app/share/apm3/game (read-only)
```

## One Flatpak, not a Wine dependency

`org.winehq.Wine` is a Flatpak **app**, and a Flatpak app cannot depend on
another app. To keep everything in one box, this repository builds Wine from
the same modules as `org.winehq.Wine` (krb5, samba, wine, winetricks,
wine-gecko, wine-mono) plus `apm3`, DXVK and the payload.

`apm3` runs `wine` directly from `/app/bin`; it never calls `flatpak run`.

## Network

The manifest uses `--unshare=network`: the app has no outside network. The
sandbox still has its own loopback interface (`bwrap` brings `lo` up), so the
input server and the payload talk over `127.0.0.1:33700` **inside** the sandbox.

Because there is no network, `winetricks dxvk` cannot run at runtime: DXVK is a
module of the Flatpak and `apm3` installs its DLLs into the prefix before
launching.

## Filesystem

No `host`, no `home`, no game folder. The build embeds the dump read-only at
`/app/share/apm3/game`. The writable run directory (symlinks, saves) lives in
the app's own data directory:

```
~/.var/app/io.github.nicobm.Apm3Linux/data/apm3/games/<id>/
  senxin_aleste_apm3.exe -> /app/share/apm3/game/...
  windata/               -> /app/share/apm3/game/windata
  apm_x86.dll            (copied payload)
  backup/  apms/         (writable saves)
```

## Renderer

Vulkan when an ICD exists (bare metal, or GNOME Boxes with virtio-gpu/Venus):
DXVK is installed in the prefix and the D3D DLLs are native. Without a Vulkan
ICD (GNOME Boxes with virgl only) `apm3` skips DXVK, forces the D3D DLLs
builtin and Wine uses wined3d on OpenGL. `APM3_RENDERER` overrides the choice.

## Input

The payload implements the APM3 **API**, not the physical input: on a cabinet
`amdaemon` reads the I/O board and answers. Here the native `apm3` reads the
devices and sends the virtual arcade stick over the `wal-protocol` wire format.

Keyboard: evdev (SDL3 only delivers keyboard events to a focused window, and
the game owns the focus). Gamepads: SDL3, which needs `--device=all` (already
granted). Both are OR-ed into player 1.

## Build

A single script, `build-flatpak.sh`:

1. installs `flatpak`/`flatpak-builder`;
2. adds Flathub, installs runtime/SDK 26.08 and the `rust-stable`/`mingw-w64`
   extensions;
3. `cargo vendor` (the Flatpak build has no network);
4. builds `wal_apm3.dll` from the payload checkout (or uses `APM3_PAYLOAD`);
5. `flatpak-builder`, export to `repo/`, install from the local `apm3-local`
   remote, disable it.

## Sandbox summary

| Permission | Why |
| --- | --- |
| `--socket=wayland` | Wayland only; `DISPLAY` unset for the game |
| `--socket=pulseaudio` | audio |
| `--share=ipc` | Wine |
| `--unshare=network` | no outside network (loopback kept) |
| `--device=all` | keyboard/gamepad |
| `--allow=multiarch` | 32-bit Wine |
