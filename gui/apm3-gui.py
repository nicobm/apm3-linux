#!/usr/bin/env python3
# APM3 Games: one bar (path, folder, play) and a library of known games below.
# libadwaita follows the system color scheme (light/dark) on its own.
import ctypes
import hashlib
import json
import os
import platform
import re
import shutil
import signal
import subprocess
import sys
import threading
import tomllib
import zipfile

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Gdk", "4.0")
gi.require_version("Adw", "1")
from gi.repository import Adw, Gdk, Gio, GLib, Gtk, Pango  # noqa: E402

# GLib.unix_signal_add is deprecated; GLibUnix.signal_add is the current call
try:
    gi.require_version("GLibUnix", "2.0")
    from gi.repository import GLibUnix  # noqa: E402

    def signal_add(callback):
        return GLibUnix.signal_add(GLib.PRIORITY_DEFAULT, signal.SIGINT, callback)
except (ImportError, ValueError):
    def signal_add(callback):
        return GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, signal.SIGINT, callback)


def in_virtual_machine():
    """virtio/virgl and friends have no Vulkan device: keep GTK off it (EGL fails)."""
    try:
        with open("/proc/cpuinfo") as info:
            return any(
                "hypervisor" in line.split()
                for line in info
                if line.startswith("flags")
            )
    except OSError:
        return False


if in_virtual_machine():
    os.environ.setdefault("GSK_RENDERER", "cairo")

APP_ID = "io.github.nicobm.Apm3Linux"
CLI = "/app/bin/apm3"
WINE = "/app/bin/wine"
EMBEDDED = "/app/share/apm3/game"
PROFILES = "/app/share/apm3/profiles/apm3"
TMP_ROOT = "/tmp/apm3"
MIN_FREE = 64 << 20  # keep 64 MiB free


def data_root():
    base = os.environ.get("XDG_DATA_HOME") or os.path.expanduser("~/.local/share")
    return os.path.join(base, "apm3", "games")


def zip_size(path):
    with zipfile.ZipFile(path) as archive:
        return sum(info.file_size for info in archive.infolist())


def safe_extract(zip_path, dest, progress):
    with zipfile.ZipFile(zip_path) as archive:
        members = archive.infolist()
        total = sum(m.file_size for m in members) or 1
        done = 0
        for info in members:
            name = info.filename.replace("\\", "/")
            if name.startswith("/") or ".." in name.split("/"):
                continue
            archive.extract(info, dest)
            done += info.file_size
            GLib.idle_add(progress.set_fraction, min(done / total, 1.0))
            GLib.idle_add(progress.set_text, f"{done >> 20} / {total >> 20} MiB")
    return dest


def game_dir(dest):
    """The folder that holds the .exe: a single top-level folder if there is one."""
    entries = [e for e in os.listdir(dest) if not e.startswith(".")]
    if len(entries) == 1 and os.path.isdir(os.path.join(dest, entries[0])):
        return os.path.join(dest, entries[0])
    return dest


def load_profiles():
    profiles = []
    try:
        names = sorted(os.listdir(PROFILES))
    except OSError:
        return profiles
    for name in names:
        if not name.endswith(".toml"):
            continue
        try:
            with open(os.path.join(PROFILES, name), "rb") as stream:
                data = tomllib.load(stream)
        except (OSError, tomllib.TOMLDecodeError):
            continue
        if data.get("exe"):
            profiles.append(data)
    return profiles


def sha256_of(path):
    digest = hashlib.sha256()
    with open(path, "rb") as stream:
        for chunk in iter(lambda: stream.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def identify(folder):
    """The profile whose executable (and hash, when it has one) is in the folder."""
    for profile in load_profiles():
        exe = profile["exe"]
        candidates = [os.path.join(folder, exe)]
        try:
            for entry in os.listdir(folder):
                sub = os.path.join(folder, entry)
                if os.path.isdir(sub):
                    candidates.append(os.path.join(sub, exe))
        except OSError:
            return None
        for candidate in candidates:
            if not os.path.isfile(candidate):
                continue
            want = profile.get("sha256")
            if want and sha256_of(candidate) != want:
                continue
            return profile
    return None


def library_file():
    base = os.environ.get("XDG_DATA_HOME") or os.path.expanduser("~/.local/share")
    directory = os.path.join(base, "apm3")
    os.makedirs(directory, exist_ok=True)
    return os.path.join(directory, "library.json")


def load_library():
    try:
        with open(library_file()) as stream:
            entries = json.load(stream)
    except (OSError, ValueError):
        return []
    kept = []
    for entry in entries:
        if not isinstance(entry, dict):
            continue
        # the unpacked copy may live in /tmp (tmpfs): keep the entry while its
        # source .zip is still there, and unpack it again when played
        if os.path.isdir(entry.get("path", "")):
            kept.append(entry)
        elif entry.get("source") and os.path.isfile(entry["source"]):
            kept.append(entry)
    return kept


def save_library(entries):
    try:
        with open(library_file(), "w") as stream:
            json.dump(entries, stream, indent=1)
    except OSError:
        pass


def flatpak_runtime():
    try:
        with open("/.flatpak-info") as info:
            for line in info:
                if line.startswith("runtime="):
                    return line.split("=", 1)[1].strip().removeprefix("runtime/")
    except OSError:
        pass
    return "unknown"


def wine_version():
    try:
        out = subprocess.run([WINE, "--version"], capture_output=True, text=True, timeout=5)
        return (out.stdout or out.stderr).strip() or "unknown"
    except (OSError, subprocess.SubprocessError):
        return "unknown"


def dxvk_version():
    try:
        with open("/app/share/apm3/dxvk/VERSION") as version:
            return version.read().strip()
    except OSError:
        return "unknown"


def sdl_version():
    """SDL_GetVersion needs an initialized SDL; the revision string always works."""
    try:
        lib = ctypes.CDLL("libSDL3.so.0")
        lib.SDL_GetRevision.restype = ctypes.c_char_p
        revision = lib.SDL_GetRevision().decode("ascii", "replace")
        match = re.search(r"SDL-(\d+\.\d+\.\d+)", revision)
        if match:
            return match.group(1)
    except (OSError, AttributeError, ValueError):
        pass
    try:
        soname = os.readlink("/usr/lib/x86_64-linux-gnu/libSDL3.so.0")
        match = re.search(r"\.so\.0\.(\d+\.\d+)$", soname)
        if match:
            return f"3.{match.group(1)}"
    except OSError:
        pass
    return "unknown"


def dependencies():
    return [
        ("Flatpak runtime", flatpak_runtime()),
        ("Wine", wine_version()),
        ("DXVK", dxvk_version()),
        ("SDL3", sdl_version()),
        ("GTK", f"{Gtk.get_major_version()}.{Gtk.get_minor_version()}.{Gtk.get_micro_version()}"),
        ("PyGObject", gi.__version__),
        ("Python", platform.python_version()),
    ]


class Dependencies(Adw.Window):
    """The hamburger menu's Dependencies: what the Flatpak ships and its version."""

    def __init__(self, parent):
        super().__init__(transient_for=parent, modal=True, title="Dependencies")
        self.set_default_size(380, 420)

        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        box.append(Adw.HeaderBar())

        list_box = Gtk.ListBox()
        list_box.set_selection_mode(Gtk.SelectionMode.NONE)
        list_box.add_css_class("boxed-list")
        list_box.set_margin_top(12)
        list_box.set_margin_bottom(12)
        list_box.set_margin_start(12)
        list_box.set_margin_end(12)
        for name, version in dependencies():
            list_box.append(Adw.ActionRow(title=name, subtitle=version))

        scroller = Gtk.ScrolledWindow()
        scroller.set_vexpand(True)
        scroller.set_child(list_box)
        box.append(scroller)
        self.set_content(box)


class Window(Adw.ApplicationWindow):
    def __init__(self, app):
        super().__init__(application=app, title="APM3")
        self.set_default_size(840, 520)

        toolbar = Adw.ToolbarView()
        header = Adw.HeaderBar()
        menu = Gio.Menu()
        menu.append("Dependencies", "app.dependencies")
        menu_button = Gtk.MenuButton(icon_name="open-menu-symbolic", menu_model=menu)
        menu_button.set_tooltip_text("Menu")
        header.pack_end(menu_button)
        toolbar.add_top_bar(header)

        self.entry = Gtk.Entry()
        self.entry.set_placeholder_text("Game folder or .zip")
        self.entry.set_hexpand(True)
        self.entry.connect("activate", lambda *_: self.play())

        folder = Gtk.Button(icon_name="folder-open-symbolic")
        folder.set_tooltip_text("Open a game folder or .zip")
        folder.add_css_class("flat")
        folder.connect("clicked", self.browse)

        play = Gtk.Button(icon_name="media-playback-start-symbolic")
        play.set_tooltip_text("Play")
        play.add_css_class("suggested-action")
        play.connect("clicked", lambda *_: self.play())

        bar = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        bar.add_css_class("card")
        bar.set_margin_top(6)
        bar.set_margin_bottom(6)
        bar.set_margin_start(6)
        bar.set_margin_end(6)
        bar.append(self.entry)
        bar.append(folder)
        bar.append(play)

        self.progress = Gtk.ProgressBar()
        self.progress.set_show_text(True)
        self.progress.set_visible(False)

        # the library: one row per known game, with its own play button
        self.library = load_library()
        self.library_title = Gtk.Label(label="Library", xalign=0.0)
        self.library_title.add_css_class("heading")
        self.library_list = Gtk.ListBox()
        self.library_list.set_selection_mode(Gtk.SelectionMode.NONE)
        self.library_list.add_css_class("boxed-list")
        self.library_list.set_valign(Gtk.Align.START)
        self.library_scroller = Gtk.ScrolledWindow()
        self.library_scroller.set_vexpand(True)
        self.library_scroller.set_child(self.library_list)

        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
        box.set_margin_top(10)
        box.set_margin_bottom(10)
        box.set_margin_start(18)
        box.set_margin_end(18)
        box.append(bar)
        box.append(self.progress)
        box.append(self.library_title)
        box.append(self.library_scroller)

        clamp = Adw.Clamp()
        clamp.set_maximum_size(720)
        clamp.set_child(box)
        toolbar.set_content(clamp)
        self.set_content(toolbar)
        self.refresh_library()

    def browse(self, _button):
        dialog = Gtk.FileDialog()
        dialog.set_title("Find a game")
        filters = Gio.ListStore.new(Gtk.FileFilter)
        every = Gtk.FileFilter()
        every.set_name("Game folder or .zip")
        every.add_pattern("*.zip")
        filters.append(every)
        dialog.set_filters(filters)
        dialog.open(self, None, self._picked)

    def _picked(self, dialog, result):
        try:
            file = dialog.open_finish(result)
        except GLib.Error:
            return
        if file is not None:
            self.entry.set_text(file.get_path() or "")

    def open(self, path, source=None):
        if path and os.path.isdir(path):
            self.entry.set_text(path)
            self.play()
        elif source:
            self.entry.set_text(source)
            self.play()

    def refresh_library(self):
        while (child := self.library_list.get_first_child()) is not None:
            self.library_list.remove(child)
        visible = bool(self.library)
        self.library_title.set_visible(visible)
        self.library_scroller.set_visible(visible)
        for entry in self.library:
            path = entry.get("path", "")
            source = entry.get("source")
            subtitle = path if os.path.isdir(path) else (source or path)
            row = Adw.ActionRow(title=entry.get("name", "game"), subtitle=subtitle)
            row.set_activatable(True)
            row.connect("activated", lambda _r, p=path, s=source: self.open(p, s))
            button = Gtk.Button(icon_name="media-playback-start-symbolic")
            button.set_valign(Gtk.Align.CENTER)
            button.set_tooltip_text("Play")
            button.add_css_class("flat")
            button.connect("clicked", lambda _b, p=path, s=source: self.open(p, s))
            row.add_suffix(button)
            self.library_list.append(row)

    def remember(self, folder, source=None):
        profile = identify(folder)
        if not profile:
            return
        path = os.path.abspath(folder)
        entry = {
            "id": profile.get("id", profile.get("name", "game")),
            "name": profile.get("name", "game"),
            "path": path,
        }
        if source:
            entry["source"] = os.path.abspath(source)
        self.library = [
            e for e in self.library if e.get("path") != path and e.get("id") != entry["id"]
        ]
        self.library.insert(0, entry)
        save_library(self.library)
        self.refresh_library()

    def error(self, message):
        dialog = Adw.MessageDialog(transient_for=self, heading="APM3", body=message)
        dialog.add_response("close", "Close")
        dialog.present()

    def play(self):
        path = self.entry.get_text().strip().strip("'\"")
        if not path:
            self.error("Paste the game folder or a .zip first.")
            return
        path = os.path.expanduser(path)
        if not os.path.exists(path):
            self.error(f"Not found: {path}")
            return
        if os.path.isdir(path):
            self.launch(path)
            return
        if not zipfile.is_zipfile(path):
            self.error("That file is not a .zip. Unpack it and use the folder.")
            return
        self.progress.set_visible(True)
        self.progress.set_fraction(0)
        threading.Thread(target=self._unzip, args=(path,), daemon=True).start()

    def _unzip(self, path):
        stem = os.path.splitext(os.path.basename(path))[0] or "game"
        try:
            size = zip_size(path)
            free = shutil.disk_usage(TMP_ROOT if os.path.isdir(TMP_ROOT) else "/tmp").free
            if size + MIN_FREE <= free:
                dest = os.path.join(TMP_ROOT, stem)
            else:
                dest = os.path.join(data_root(), stem)
            if os.path.isdir(dest):
                shutil.rmtree(dest)
            os.makedirs(dest, exist_ok=True)
            safe_extract(path, dest, self.progress)
        except Exception as exc:  # noqa: BLE001 - shown to the player
            GLib.idle_add(self._failed, str(exc))
            return
        GLib.idle_add(self._unzipped, game_dir(dest), path)

    def _failed(self, message):
        self.progress.set_visible(False)
        self.error(f"Could not unpack the .zip: {message}")

    def _unzipped(self, folder, source=None):
        self.progress.set_visible(False)
        self.launch(folder, source)

    def launch(self, folder, source=None):
        self.remember(folder, source)
        try:
            child = subprocess.Popen([CLI, "run", folder], close_fds=True)
        except OSError as exc:
            self.error(f"Could not start apm3: {exc}")
            return
        # reap the game when it exits (ESC closes it) instead of leaving a zombie
        GLib.child_watch_add(child.pid, lambda _pid, _status: GLib.SOURCE_REMOVE)


class App(Adw.Application):
    def __init__(self, initial=None):
        super().__init__(application_id=APP_ID, flags=Gio.ApplicationFlags.DEFAULT_FLAGS)
        self.initial = initial
        action = Gio.SimpleAction.new("dependencies", None)
        action.connect("activate", self.show_dependencies)
        self.add_action(action)

    def show_dependencies(self, _action, _param):
        parent = self.props.active_window
        if parent is not None:
            Dependencies(parent).present()

    def do_startup(self):
        Adw.Application.do_startup(self)
        # Ctrl+C in the terminal quits the launcher cleanly: GLib takes the
        # signal from Python, so no KeyboardInterrupt traceback.
        signal_add(self._sigint)

    def _sigint(self, *_args):
        self.quit()
        return GLib.SOURCE_REMOVE

    def do_activate(self):
        Gtk.Window.set_default_icon_name(APP_ID)
        window = self.props.active_window or Window(self)
        window.present()
        if self.initial:
            window.entry.set_text(self.initial)
            self.initial = None
            GLib.idle_add(window.play)
        elif not window.entry.get_text() and os.path.isdir(EMBEDDED):
            window.entry.set_text(EMBEDDED)


def main():
    initial = sys.argv[1] if len(sys.argv) > 1 else None
    return App(initial).run([sys.argv[0]])


if __name__ == "__main__":
    os.makedirs(TMP_ROOT, exist_ok=True) if os.access("/tmp", os.W_OK) else None
    sys.exit(main())
