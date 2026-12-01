# Architecture

```
┌─ apm3 (Rust, native Linux) ─────────────────────────────┐
│  profiles/            per-game TOML                      │
│  crates/apm3-cli      run dir, env, launch                │
│  crates/apm3-input    evdev -> wal-protocol server        │
└───────────────┬─────────────────────────────────────────┘
                │ TCP 127.0.0.1:33700 (Input frames)
                ▼
┌─ Wine/Proton (umu-run) ─────────────────────────────────┐
│  game.exe  ──imports──>  apm_x86.dll (payload)           │
│                              │                           │
│                              └─ APM3 API, offline        │
└─────────────────────────────────────────────────────────┘
```

## Why the input server exists

The payload implements the APM3 **API**, not the physical input. On a real cabinet
`amdaemon` reads the I/O board and answers; here the native host does that job and sends the
virtual arcade stick to the payload over the `wal-protocol` wire format (the same protocol
`windowsarcadeloader` uses).

The payload is 32-bit Windows code inside Wine: reading Linux devices from there is not
practical, and the payload deliberately filters the game's own DirectInput/raw input so the
game only sees the cabinet stick. The host is the right place for device capture, mapping
and profiles.

## Runtime choice

`apm3` does not bundle a Wine build. It picks the first available of:

1. **`org.winehq.Wine` from Flathub** (`flatpak run`), the default when installed;
2. `umu-run` (Proton + DXVK/VKD3D, downloads Proton on first use);
3. `wine` in `PATH`.

The runtime is an external process in every case; none of its code is mixed into this
repository. `--runtime flatpak-wine|umu|wine` forces one.

With `org.winehq.Wine`, `apm3` passes the run directory and the prefix as narrow
`--filesystem` grants, `--socket=wayland`, `--unset-env=DISPLAY` and the payload's
environment through `--env`. DXVK is not part of that Flatpak: install it once with
`winetricks dxvk` (see the README).

This keeps the loader independent from the Wine distribution and makes Fedora Silverblue
feasible: the Wine runtime comes from Flathub, `apm3` is a single native binary, and no
system Wine, multilib or layered packages are needed.

## Run directory

The game folder is never modified. `apm3` creates
`~/.local/share/apm3/games/<id>/` with symlinks to the game's files, then copies the payload
as `apm_x86.dll`. Saves written by the payload (`backup/`, `apms/`) land in that run
directory.

## Transport

Today: TCP `127.0.0.1:33700` (`WAL_PORT`). The payload retries every 500 ms until the server
is up.

Planned: a Unix socket transport (`WAL_SOCKET`) so the Flatpak can run with
`--unshare=network` and no host filesystem access beyond the game folder and the socket
directory. The payload needs a small change (`TcpStream` -> transport enum); `wal-protocol`
already carries the frames.

## Flatpak

Planned layout:

- runtime `org.freedesktop.Platform`, `--socket=wayland`, `--device=dri`;
- `umu-launcher` as a build module, or `--share=network` so it downloads Proton on first run;
- `apm3` and `wal_apm3.dll` inside the app;
- the game supplied by the user (portal or a narrow `--filesystem`), never inside the
  package;
- input through a host daemon and a Unix socket (to avoid `--device=all`), or `--device=all`
  as a first, Steam-like compromise.

Flathub may reject a DRM-circumvention loader; a self-hosted OSTree repository is the
fallback for Silverblue.
