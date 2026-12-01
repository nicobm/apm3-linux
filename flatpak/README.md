# Flatpak (self-contained)

`../io.github.nicobm.Apm3Linux.yml` (at the repository root) builds **one** Flatpak with everything inside:

- Wine 11 (the build modules of the Flathub `org.winehq.Wine` manifest),
- `apm3` (this repository, compiled with the `rust-stable` SDK extension),
- the APM3 payload, installed at `/app/share/apm3/wal_apm3.dll`.

The game is **not** included. The manifest grants `/games` read-only; put your
dump there:

```
/games/SenjinAleste/
  senxin_aleste_apm3.exe
  windata/
```

`apm3` creates the writable run directory (symlinks + saves) in the app's own
data directory (`~/.var/app/io.github.nicobm.Apm3Linux/data/apm3/`).

## Build

One-time, install `flatpak-builder` with your distribution's package manager
(Fedora Workstation: `sudo dnf install flatpak-builder`; Debian/Ubuntu:
`sudo apt install flatpak-builder`; Arch: `sudo pacman -S flatpak-builder`).
On Fedora Silverblue/Kinoite, the script re-executes itself in a toolbox.

Then:

```sh
./build-flatpak.sh
```

The script adds Flathub, installs the Freedesktop runtime/SDK 26.08 and the
`rust-stable`/`mingw-w64` extensions, vendors the Rust crates (the build has no
network), builds the payload if `dist/wal_apm3.dll` is missing, runs
`flatpak-builder`, and installs from a local remote (`apm3-local`, disabled
afterwards). Re-run it to update.

On Fedora Silverblue/Kinoite, run it in a toolbox:

```sh
toolbox create --distro fedora --release 45 apm3-build
toolbox run -c apm3-build -- ./build-flatpak.sh
```

## Run (inside the sandbox)

```sh
flatpak run io.github.nicobm.Apm3Linux doctor
flatpak run io.github.nicobm.Apm3Linux run /games/SenjinAleste
```

DXVK is not part of Wine: install it once in the prefix, inside the sandbox:

```sh
flatpak run --command=winetricks io.github.nicobm.Apm3Linux -q dxvk
```

## Permissions

| Permission | Why |
| --- | --- |
| `--socket=wayland` | Wayland only; `apm3` unsets `DISPLAY` for the game |
| `--socket=pulseaudio` | audio |
| `--share=ipc` | Wine |
| `--share=network` | input server (`127.0.0.1:33700`) and winetricks/DXVK |
| `--device=all` | keyboard/gamepad input (host daemon + Unix socket is the planned replacement) |
| `--allow=multiarch` | 32-bit Wine |
| `--filesystem=/games:ro` | the user's game dump |

No `home`, no `host`.

## Provenance

The Wine modules (`krb5`, `unixodbc`, `opencl`, `samba`, `wine`, `winetricks`,
`wine-gecko`, `wine-mono`) are adapted from the Flathub
[`org.winehq.Wine`](https://github.com/flathub/org.winehq.Wine) manifest
(Wine is LGPL-2.1-or-later). `apm3` and the payload are GPL-3.0-or-later.
