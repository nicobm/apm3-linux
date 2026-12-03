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
import tarfile
import tempfile
import threading
import tomllib
import zipfile

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Gdk", "4.0")
gi.require_version("Adw", "1")
from gi.repository import Adw, Gdk, Gio, GLib, GObject, Gtk  # noqa: E402

# GLib.unix_signal_add is deprecated; GLibUnix.signal_add is the current call
try:
    gi.require_version("GLibUnix", "2.0")
    from gi.repository import GLibUnix  # noqa: E402

    def signal_add(callback):
        return GLibUnix.signal_add(GLib.PRIORITY_DEFAULT, signal.SIGINT, callback)
except (ImportError, ValueError):
    def signal_add(callback):
        return GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, signal.SIGINT, callback)


def escape_closes(window, callback):
    """ESC closes this window (the launcher quits, dialogs close)."""
    controller = Gtk.EventControllerKey()

    def on_key(_controller, keyval, _keycode, _state):
        if keyval == Gdk.KEY_Escape:
            callback()
            return True
        return False

    controller.connect("key-pressed", on_key)
    window.add_controller(controller)


_CSS_PROVIDER = None


def install_library_css():
    """Separate cards, with a transparent list: hiding a row shows the page."""
    global _CSS_PROVIDER
    if _CSS_PROVIDER is None:
        _CSS_PROVIDER = Gtk.CssProvider()
        _CSS_PROVIDER.load_from_data(
            b"""
            list.apm3-library {
              background: transparent;
            }
            list.apm3-library > row {
              background-color: @card_bg_color;
              border: 1px solid alpha(@window_fg_color, 0.14);
              border-radius: 12px;
              margin: 2px 0;
            }
            .apm3-dragging-card {
              background-color: @window_bg_color;
              border: 2px solid @accent_color;
              border-radius: 12px;
            }
            """
        )
    display = Gdk.Display.get_default()
    if display is not None:
        Gtk.StyleContext.add_provider_for_display(
            display, _CSS_PROVIDER, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION
        )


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
PROFILES = "/app/share/apm3/profiles/apm3"
def data_home():
    return os.environ.get("XDG_DATA_HOME") or os.path.expanduser("~/.local/share")


def data_root():
    return os.path.join(data_home(), "apm3", "games")


def library_root():
    return os.path.join(data_home(), "apm3", "library")


def special_dirs():
    dirs = []
    for kind in (
        GLib.UserDirectory.DIRECTORY_DOWNLOAD,
        GLib.UserDirectory.DIRECTORY_DOCUMENTS,
    ):
        path = GLib.get_user_special_dir(kind)
        if path and os.path.isdir(path):
            dirs.append(path)
    return dirs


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


ARCHIVES = (
    ".zip",
    ".rar",
    ".7z",
    ".tar",
    ".tar.gz",
    ".tgz",
    ".tar.xz",
    ".txz",
    ".tar.zst",
    ".tar.bz2",
)


def is_archive(path):
    lower = path.lower()
    return any(lower.endswith(suffix) for suffix in ARCHIVES)


def identify_zip(path):
    """The profile whose executable (and hash) is inside the .zip."""
    try:
        with zipfile.ZipFile(path) as archive:
            names = archive.namelist()
            for profile in load_profiles():
                exe = profile["exe"].lower()
                for name in names:
                    if name.lower().rsplit("/", 1)[-1] != exe:
                        continue
                    digest = hashlib.sha256()
                    with archive.open(name) as stream:
                        for chunk in iter(lambda: stream.read(1 << 20), b""):
                            digest.update(chunk)
                    want = profile.get("sha256")
                    if want and digest.hexdigest() != want:
                        continue
                    return profile
    except (OSError, zipfile.BadZipFile):
        return None
    return None


def scan_games():
    """Known games in the XDG Downloads and Documents folders."""
    found = []
    for directory in special_dirs():
        try:
            entries = sorted(os.listdir(directory))
        except OSError:
            continue
        for entry in entries:
            path = os.path.join(directory, entry)
            if os.path.isdir(path):
                profile = identify(path)
                if profile:
                    found.append((profile, path, None))
            elif entry.lower().endswith(".zip"):
                profile = identify_zip(path)
                if profile:
                    found.append((profile, None, path))
    return found


def library_file():
    base = os.environ.get("XDG_DATA_HOME") or os.path.expanduser("~/.local/share")
    directory = os.path.join(base, "apm3")
    os.makedirs(directory, exist_ok=True)
    return os.path.join(directory, "library.json")


def load_library():
    """The library entries and the games deleted from it (kept hidden)."""
    try:
        with open(library_file()) as stream:
            data = json.load(stream)
    except (OSError, ValueError):
        return [], set()
    if isinstance(data, list):
        entries, hidden = data, []
    else:
        entries, hidden = data.get("games", []), data.get("hidden", [])
    kept = []
    for entry in entries:
        if not isinstance(entry, dict):
            continue
        if os.path.isdir(entry.get("path", "")):
            kept.append(entry)
        elif entry.get("source") and os.path.isfile(entry["source"]):
            kept.append(entry)
    return kept, set(hidden)


def save_library(entries, hidden):
    try:
        with open(library_file(), "w") as stream:
            json.dump({"games": entries, "hidden": sorted(hidden)}, stream, indent=1)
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
    binary = wine_binary()
    if not binary:
        return "not installed"
    try:
        out = subprocess.run([binary, "--version"], capture_output=True, text=True, timeout=5)
        return (out.stdout or out.stderr).strip() or "unknown"
    except (OSError, subprocess.SubprocessError):
        return "unknown"


def dxvk_version():
    version = bundled_version(BUNDLED_DXVK)
    return f"{version} (bundled)" if version else "bundled"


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


BUNDLED_WINE = "/app/share/apm3/wine"
BUNDLED_DXVK = "/app/share/apm3/dxvk"


def bundled_components():
    return os.path.isfile(os.path.join(BUNDLED_WINE, "bin", "wine")) and os.path.isdir(
        os.path.join(BUNDLED_DXVK, "x32")
    )


def bundled_version(path):
    try:
        with open(os.path.join(path, "VERSION")) as handle:
            return handle.read().strip() or None
    except OSError:
        return None


def wine_binary():
    if bundled_components():
        return os.path.join(BUNDLED_WINE, "bin", "wine")
    return None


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
        escape_closes(self, self.close)


class Window(Adw.ApplicationWindow):
    def __init__(self, app):
        super().__init__(application=app, title="APM3 Games")
        self.set_default_size(840, 520)

        toolbar = Adw.ToolbarView()
        header = Adw.HeaderBar()
        menu = Gio.Menu()
        menu.append("Delete games", "app.delete-games")
        menu.append("Dependencies", "app.dependencies")
        menu.append("Keyboard Shortcuts", "app.shortcuts")
        menu.append("About APM3 Games", "app.about")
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
        self.library, self.hidden = load_library()
        self.library_title = Gtk.Label(label="Library", xalign=0.0)
        self.library_title.add_css_class("heading")
        install_library_css()
        self.library_list = Gtk.ListBox()
        self.library_list.set_selection_mode(Gtk.SelectionMode.NONE)
        self.library_list.add_css_class("apm3-library")
        self.library_list.set_show_separators(False)
        self.library_list.set_valign(Gtk.Align.START)
        self._library_order = []
        self._library_rows = {}
        self._animating_keys = set()
        self._animation_generation = 0
        self._dragging_key = None
        self._dragging_row = None
        self._drag_start_order = []
        self._drop_done = False
        self._drag_preview = None
        self._drag_preview_x = 0
        self._drag_hot_y = 0
        self._drag_timer = 0
        self.library_list.set_sort_func(self._sort_library_rows)
        self.library_scroller = Gtk.ScrolledWindow()
        self.library_scroller.set_vexpand(True)
        self.library_scroller.set_child(self.library_list)
        self.library_overlay = Gtk.Overlay()
        self.library_overlay.set_child(self.library_scroller)
        self.library_preview = Gtk.Fixed()
        self.library_preview.set_can_target(False)
        self.library_preview.set_hexpand(True)
        self.library_preview.set_vexpand(True)
        self.library_overlay.add_overlay(self.library_preview)
        self.drag_preview_layer = Gtk.Fixed()
        self.drag_preview_layer.set_can_target(False)
        self.drag_preview_layer.set_hexpand(True)
        self.drag_preview_layer.set_vexpand(True)
        self.library_overlay.add_overlay(self.drag_preview_layer)
        self.library_empty = Adw.StatusPage(
            icon_name="applications-games-symbolic",
            title="No games yet",
            description="Add a game folder or archive to start playing.",
        )
        self.library_empty.set_vexpand(True)
        add_game = Gtk.Button(label="Add a game")
        add_game.add_css_class("suggested-action")
        add_game.set_halign(Gtk.Align.CENTER)
        add_game.connect("clicked", self.browse)
        self.library_empty.set_child(add_game)
        self.library_empty.set_visible(False)

        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
        box.set_margin_top(10)
        box.set_margin_bottom(10)
        box.set_margin_start(18)
        box.set_margin_end(18)
        box.append(bar)
        box.append(self.progress)
        box.append(self.library_title)
        box.append(self.library_overlay)
        box.append(self.library_empty)

        clamp = Adw.Clamp()
        clamp.set_maximum_size(720)
        clamp.set_child(box)
        toolbar.set_content(clamp)
        self.set_content(toolbar)
        background_drop = Gtk.DropTarget.new(
            GObject.TYPE_STRING, Gdk.DragAction.MOVE
        )
        background_drop.connect(
            "motion",
            lambda *_args: Gdk.DragAction.MOVE
            if self._dragging_key
            else Gdk.DragAction.NONE,
        )
        background_drop.connect("drop", self._background_drop)
        self.add_controller(background_drop)
        self.refresh_library()
        escape_closes(self, lambda: self.get_application().quit())
        GLib.idle_add(self.scan_sources)

    def browse(self, _button):
        dialog = Gtk.FileDialog()
        dialog.set_title("Find a game")
        dirs = special_dirs()
        if dirs:
            dialog.set_initial_folder(Gio.File.new_for_path(dirs[0]))
        filters = Gio.ListStore.new(Gtk.FileFilter)
        every = Gtk.FileFilter()
        every.set_name("Game archive")
        for pattern in ("*.zip", "*.rar", "*.7z", "*.tar", "*.tar.gz", "*.tgz",
                        "*.tar.xz", "*.txz", "*.tar.zst", "*.tar.bz2"):
            every.add_pattern(pattern)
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

    def scan_sources(self):
        """Add the known games found in Downloads/Documents to the library."""
        for profile, folder, source in scan_games():
            entry_id = profile.get("id", profile.get("name", "game"))
            if (source or folder) in self.hidden:
                continue
            if any(e.get("id") == entry_id or (source and e.get("source") == source) for e in self.library):
                continue
            self.library.append(
                {
                    "id": entry_id,
                    "name": profile.get("name", "game"),
                    "path": folder or os.path.join(library_root(), entry_id),
                    "source": source,
                }
            )
        save_library(self.library, self.hidden)
        self.refresh_library()
        return GLib.SOURCE_REMOVE

    def delete_games_dialog(self):
        window = Adw.Window(transient_for=self, modal=True, title="Delete games")
        window.set_default_size(480, 520)

        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        box.append(Adw.HeaderBar())

        select_all = Gtk.CheckButton(label="Select all")
        select_all.set_margin_top(12)
        select_all.set_margin_start(12)
        select_all.set_margin_end(12)
        checks = []
        list_box = Gtk.ListBox()
        list_box.set_selection_mode(Gtk.SelectionMode.NONE)
        list_box.add_css_class("boxed-list")
        list_box.set_margin_top(12)
        list_box.set_margin_bottom(12)
        list_box.set_margin_start(12)
        list_box.set_margin_end(12)
        for entry in self.library:
            row = Adw.ActionRow(
                title=entry.get("name", "game"), subtitle=entry.get("path", "")
            )
            check = Gtk.CheckButton()
            check.set_valign(Gtk.Align.CENTER)
            row.add_prefix(check)
            checks.append((check, entry))
            list_box.append(row)
        if not self.library:
            list_box.append(Adw.ActionRow(title="No games in the library."))

        select_all.connect(
            "toggled",
            lambda button: [c.set_active(button.get_active()) for c, _e in checks],
        )

        delete = Gtk.Button(label="Delete selected")
        delete.add_css_class("destructive-action")
        delete.set_margin_top(6)
        delete.set_margin_bottom(12)
        delete.set_margin_start(12)
        delete.set_margin_end(12)
        delete.connect(
            "clicked",
            lambda *_: self.confirm_delete(
                [e for c, e in checks if c.get_active()], window
            ),
        )

        scroller = Gtk.ScrolledWindow()
        scroller.set_vexpand(True)
        scroller.set_child(list_box)
        box.append(select_all)
        box.append(scroller)
        box.append(delete)
        window.set_content(box)
        escape_closes(window, window.close)
        window.present()

    def confirm_delete(self, entries, window):
        if not entries or getattr(window, "_confirm_open", False):
            return
        # The alert belongs to the Delete games window: presenting it on the
        # launcher would put it behind that modal window (and a second click
        # would queue a second alert).
        window._confirm_open = True
        dialog = Adw.AlertDialog(
            heading="Remove from the library?",
            body=(
                "The game is removed from the library and the copy the app "
                "unpacked is deleted. Your original game files (the archive or "
                "folder in ~/Downloads or ~/Documents) are not touched."
            ),
        )
        dialog.add_response("cancel", "Cancel")
        dialog.add_response("remove", "Remove")
        dialog.set_response_appearance(
            "remove", Adw.ResponseAppearance.DESTRUCTIVE
        )
        dialog.set_default_response("cancel")
        dialog.set_close_response("cancel")

        def on_response(_dialog, response):
            window._confirm_open = False
            if response == "remove":
                self.delete_entries(entries)
                window.close()

        dialog.connect("response", on_response)
        dialog.present(window)

    def delete_entries(self, entries):
        for entry in entries:
            path = entry.get("path") or ""
            key = entry.get("source") or path
            if key:
                # keep it out of the next scan, the source file stays untouched
                self.hidden.add(key)
            # only our own copies are deleted: a game folder in Downloads stays
            if path.startswith(library_root() + os.sep):
                shutil.rmtree(path, ignore_errors=True)
            entry_id = entry.get("id") or ""
            run_dir = os.path.join(data_root(), entry_id)
            if entry_id and os.path.isdir(run_dir):
                shutil.rmtree(run_dir, ignore_errors=True)
            self.library = [e for e in self.library if e is not entry]
        save_library(self.library, self.hidden)
        self.refresh_library()

    def open(self, path, source=None):
        if path and os.path.isdir(path):
            self.entry.set_text(path)
            self.play()
        elif source:
            self.entry.set_text(source)
            self.play()

    def _entry_key(self, entry):
        return str(entry.get("id") or entry.get("path") or entry.get("name") or "")

    def _sort_library_rows(self, first, second):
        order = {key: index for index, key in enumerate(self._library_order)}
        left = order.get(getattr(first, "_apm3_key", ""), len(order))
        right = order.get(getattr(second, "_apm3_key", ""), len(order))
        return (left > right) - (left < right)

    @staticmethod
    def _tuple_xy(value):
        if not value:
            return None
        if len(value) >= 3:
            if not value[0]:
                return None
            return float(value[1]), float(value[2])
        if len(value) >= 2:
            return float(value[0]), float(value[1])
        return None

    def _origin_in_overlay(self, widget):
        return self._tuple_xy(
            widget.translate_coordinates(self.library_overlay, 0, 0)
        )

    def _pointer_in_overlay(self):
        root = self.library_overlay.get_root()
        native = self.library_overlay.get_native()
        display = Gdk.Display.get_default()
        if root is None or native is None or display is None:
            return None
        surface = native.get_surface()
        seat = display.get_default_seat()
        pointer = seat.get_pointer() if seat is not None else None
        if surface is None or pointer is None:
            return None
        pointer_xy = self._tuple_xy(surface.get_device_position(pointer))
        origin_xy = self._tuple_xy(
            self.library_overlay.translate_coordinates(root, 0, 0)
        )
        if pointer_xy is None or origin_xy is None:
            return None
        return pointer_xy[0] - origin_xy[0], pointer_xy[1] - origin_xy[1]

    def _update_drag_preview(self):
        if self._drag_preview is None:
            return False
        position = self._pointer_in_overlay()
        if position is not None:
            self.drag_preview_layer.move(
                self._drag_preview,
                int(self._drag_preview_x),
                int(position[1] - self._drag_hot_y),
            )
            # Keep reordering by the vertical position even if the pointer is
            # left or right of the list: the card stays on its rail.
            for key, row in list(self._library_rows.items()):
                if key == self._dragging_key:
                    continue
                origin = self._origin_in_overlay(row)
                if origin is None:
                    continue
                height = max(1, row.get_height())
                if origin[1] <= position[1] <= origin[1] + height:
                    self._drag_motion(
                        self._dragging_key,
                        row,
                        position[1] - origin[1],
                    )
                    break
        return True

    def _animate_row_move(self, key, old_x, old_y, width, height, snapshot):
        if key in self._animating_keys or snapshot is None:
            return
        self._animating_keys.add(key)
        generation = self._animation_generation
        attempts = 0

        def finish():
            self._animating_keys.discard(key)
            return False

        def start():
            nonlocal attempts
            if generation != self._animation_generation:
                return finish()
            row = self._library_rows.get(key)
            if row is None or row.get_width() == 0:
                attempts += 1
                return True if attempts < 8 else finish()
            origin = self._origin_in_overlay(row)
            if origin is None:
                return finish()
            new_x, new_y = origin
            if abs(new_y - old_y) < 2:
                return finish()

            picture = Gtk.Picture.new_for_paintable(snapshot)
            picture.set_size_request(width, height)
            picture.set_can_shrink(True)
            picture.set_content_fit(Gtk.ContentFit.FILL)
            picture.set_can_target(False)
            card = Gtk.Box()
            card.set_size_request(width, height)
            card.set_can_target(False)
            card.append(picture)
            self.library_preview.put(card, int(old_x), int(old_y))
            try:
                row.set_opacity(0.0)
            except Exception:
                pass
            started = GLib.get_monotonic_time()

            def tick():
                if generation != self._animation_generation:
                    return finish()
                progress = min(
                    1.0, (GLib.get_monotonic_time() - started) / 160000
                )
                eased = 1.0 - (1.0 - progress) ** 3
                self.library_preview.move(
                    card,
                    int(new_x),
                    int(old_y + (new_y - old_y) * eased),
                )
                if progress >= 1.0:
                    try:
                        self.library_preview.remove(card)
                    except Exception:
                        pass
                    try:
                        row.set_opacity(1.0)
                    except Exception:
                        pass
                    return finish()
                return True

            GLib.timeout_add(16, tick)
            return False

        GLib.timeout_add(16, start)

    def _drag_begin(self, source, row):
        self._dragging_key = getattr(row, "_apm3_key", "")
        self._dragging_row = row
        self._drag_start_order = list(self._library_order)
        self._drop_done = False
        # Take the snapshot BEFORE hiding the original; otherwise the card
        # that follows the pointer is transparent.
        try:
            icon = Gtk.WidgetPaintable.new(row).get_current_image()
        except Exception:
            icon = None
        origin = self._origin_in_overlay(row)
        width = max(1, row.get_width())
        height = max(1, row.get_height())
        try:
            row.set_opacity(0.0)
        except Exception:
            pass
        # A transparent GTK icon: the visible card is our own preview, which
        # only moves vertically (the rail), not with the pointer's x.
        try:
            transparent = Gdk.MemoryTexture.new(
                1,
                1,
                Gdk.MemoryFormat.R8G8B8A8_PREMULTIPLIED,
                GLib.Bytes.new(b"\x00\x00\x00\x00"),
                4,
            )
            source.set_icon(transparent, 0, 0)
        except Exception:
            if icon is not None:
                try:
                    source.set_icon(icon, 0, 0)
                except Exception:
                    pass
        if icon is not None and origin is not None:
            picture = Gtk.Picture.new_for_paintable(icon)
            picture.set_size_request(width, height)
            picture.set_can_shrink(True)
            picture.set_content_fit(Gtk.ContentFit.FILL)
            picture.set_can_target(False)
            card = Gtk.Box()
            card.add_css_class("apm3-dragging-card")
            card.set_size_request(width, height)
            card.set_can_target(False)
            card.append(picture)
            self.drag_preview_layer.put(card, int(origin[0]), int(origin[1]))
            self._drag_preview = card
            self._drag_preview_x = origin[0]
            self._drag_hot_y = min(20, height // 2)
            if not self._drag_timer:
                self._drag_timer = GLib.timeout_add(
                    16, self._update_drag_preview
                )

    def _clear_drag_preview(self):
        if self._drag_timer:
            try:
                GLib.source_remove(self._drag_timer)
            except Exception:
                pass
            self._drag_timer = 0
        if self._drag_preview is not None:
            try:
                self.drag_preview_layer.remove(self._drag_preview)
            except Exception:
                pass
        self._drag_preview = None

    def _drag_end(self, *_args):
        self._clear_drag_preview()
        row = self._dragging_row
        if row is not None:
            try:
                row.set_opacity(1.0)
            except Exception:
                pass
        if not self._drop_done:
            # cancelled outside a card: restore the order from before the drag
            self._library_order = list(self._drag_start_order)
            self.refresh_library()
        self._drop_done = False
        self._dragging_row = None
        self._dragging_key = None

    def _drag_motion(self, value, target_row, y):
        dragged = str(value or self._dragging_key or "")
        target = getattr(target_row, "_apm3_key", "")
        if not dragged or not target or dragged == target:
            return Gdk.DragAction.MOVE
        order = list(self._library_order)
        if dragged not in order or target not in order:
            return Gdk.DragAction.MOVE
        # 25% of the target, measured from the edge the card enters:
        # moving down needs the top quarter, moving up the bottom quarter.
        moving_down = order.index(dragged) < order.index(target)
        order.remove(dragged)
        index = order.index(target)
        threshold = 0.25 if moving_down else 0.75
        if y >= max(1, target_row.get_height()) * threshold:
            index += 1
        order.insert(index, dragged)
        if self._drag_preview is not None:
            target_origin = self._origin_in_overlay(target_row)
            if target_origin is not None:
                self.drag_preview_layer.move(
                    self._drag_preview,
                    int(self._drag_preview_x),
                    int(target_origin[1] + y - self._drag_hot_y),
                )
        if order != self._library_order:
            old_origin = self._origin_in_overlay(target_row)
            width = max(1, target_row.get_width())
            height = max(1, target_row.get_height())
            try:
                snapshot = Gtk.WidgetPaintable.new(target_row).get_current_image()
            except Exception:
                snapshot = None
            self._library_order = order
            self.library_list.invalidate_sort()
            if old_origin is not None:
                self._animate_row_move(
                    target,
                    old_origin[0],
                    old_origin[1],
                    width,
                    height,
                    snapshot,
                )
        return Gdk.DragAction.MOVE

    def _background_drop(self, _target, value, _x, _y):
        if not self._dragging_key or not isinstance(value, str):
            return False
        self._drop_done = True
        self._commit_library_order()
        GLib.idle_add(self.refresh_library)
        return True

    def _drag_drop(self, value, target_row, y):
        self._drop_done = True
        self._drag_motion(value, target_row, y)
        self._commit_library_order()
        # rebuild after the drop signal returns (the row is the drop target)
        GLib.idle_add(self.refresh_library)
        return True

    def _commit_library_order(self, refresh=False):
        by_key = {self._entry_key(entry): entry for entry in self.library}
        ordered = [by_key[key] for key in self._library_order if key in by_key]
        seen = {self._entry_key(entry) for entry in ordered}
        ordered.extend(
            entry for entry in self.library if self._entry_key(entry) not in seen
        )
        self.library = ordered
        self._library_order = [self._entry_key(entry) for entry in self.library]
        save_library(self.library, self.hidden)
        if refresh:
            self.refresh_library()

    def refresh_library(self):
        self._animation_generation += 1
        self._animating_keys.clear()
        self._clear_drag_preview()
        while (child := self.drag_preview_layer.get_first_child()) is not None:
            self.drag_preview_layer.remove(child)
        while (child := self.library_preview.get_first_child()) is not None:
            self.library_preview.remove(child)
        while (child := self.library_list.get_first_child()) is not None:
            self.library_list.remove(child)
        self._library_rows = {}
        self._library_order = [self._entry_key(entry) for entry in self.library]
        visible = bool(self.library)
        self.library_title.set_visible(visible)
        self.library_overlay.set_visible(visible)
        self.library_empty.set_visible(not visible)
        for entry in self.library:
            path = entry.get("path", "")
            source = entry.get("source")
            subtitle = path if os.path.isdir(path) else (source or path)
            row = Adw.ActionRow(title=entry.get("name", "game"), subtitle=subtitle)
            row.set_activatable(False)
            row.set_tooltip_text("Drag the handle to reorder")
            row._apm3_key = self._entry_key(entry)

            handle = Gtk.Box()
            handle.set_size_request(24, 44)
            handle.set_valign(Gtk.Align.CENTER)
            handle.set_tooltip_text("Drag to reorder")
            image = Gtk.Image.new_from_icon_name("view-more-symbolic")
            image.set_pixel_size(18)
            handle.append(image)
            handle.set_opacity(0.7)
            row.add_prefix(handle)

            button = Gtk.Button(icon_name="media-playback-start-symbolic")
            button.set_valign(Gtk.Align.CENTER)
            button.set_tooltip_text("Play")
            button.add_css_class("flat")
            button.set_tooltip_text(f"Play {entry.get('name', 'game')}")
            button.update_property(
                [Gtk.AccessibleProperty.LABEL],
                [f"Play {entry.get('name', 'game')}"],
            )
            button.connect("clicked", lambda _b, p=path, s=source: self.open(p, s))
            keys = Gtk.EventControllerKey()
            keys.connect(
                "key-pressed",
                lambda _c, keyval, _code, state, r=row, b=button: self._reorder_key(
                    r, b, keyval, state
                ),
            )
            button.add_controller(keys)
            row.add_suffix(button)

            drag = Gtk.DragSource()
            drag.set_actions(Gdk.DragAction.MOVE)
            drag.connect(
                "prepare",
                lambda _s, _x, _y, key=row._apm3_key: Gdk.ContentProvider.new_for_value(key),
            )
            drag.connect("drag-begin", lambda s, _d, r=row: self._drag_begin(s, r))
            drag.connect("drag-end", self._drag_end)
            drag.connect("drag-cancel", self._drag_end)
            handle.add_controller(drag)

            drop = Gtk.DropTarget.new(GObject.TYPE_STRING, Gdk.DragAction.MOVE)
            drop.connect(
                "motion",
                lambda _t, _x, y, r=row: self._drag_motion(
                    self._dragging_key, r, y
                ),
            )
            drop.connect(
                "drop",
                lambda _t, value, _x, y, r=row: self._drag_drop(value, r, y),
            )
            row.add_controller(drop)
            self._library_rows[row._apm3_key] = row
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
        self.hidden.discard(entry.get("source") or path)
        self.library = [
            e for e in self.library if e.get("path") != path and e.get("id") != entry["id"]
        ]
        self.library.insert(0, entry)
        save_library(self.library, self.hidden)
        self.refresh_library()

    def error(self, message):
        dialog = Adw.AlertDialog(heading="APM3 Games", body=message)
        dialog.add_response("close", "Close")
        dialog.set_close_response("close")
        dialog.set_default_response("close")
        dialog.present(self)

    def _reorder_key(self, row, button, keyval, state):
        if not (state & Gdk.ModifierType.ALT_MASK):
            return False
        if keyval not in (Gdk.KEY_Up, Gdk.KEY_Down):
            return False
        key = getattr(row, "_apm3_key", "")
        order = list(self._library_order)
        if key not in order:
            return False
        index = order.index(key)
        target = index - 1 if keyval == Gdk.KEY_Up else index + 1
        if target < 0 or target >= len(order):
            return True
        order[index], order[target] = order[target], order[index]
        self._library_order = order
        self.library_list.invalidate_sort()
        self._commit_library_order()
        button.grab_focus()
        return True

    def play(self):
        if wine_binary() is None:
            self.error("Wine is not installed.")
            return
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
        if not is_archive(path):
            self.error(
                "That file is not an archive (.zip, .rar, .7z, .tar.*). "
                "Unpack it and use the folder."
            )
            return
        # the .zip is read here (progress); other formats go through bsdtar
        profile = identify_zip(path) if path.lower().endswith(".zip") else None
        self.progress.set_visible(True)
        self.progress.set_fraction(0)
        threading.Thread(target=self._unzip, args=(path, profile), daemon=True).start()

    def _unzip(self, path, profile=None):
        stem = (profile.get("id") if profile else None) or (
            os.path.splitext(os.path.basename(path))[0] or "game"
        )
        try:
            dest = os.path.join(library_root(), stem)
            if os.path.isdir(dest):
                shutil.rmtree(dest)
            os.makedirs(dest, exist_ok=True)
            if path.lower().endswith(".zip"):
                safe_extract(path, dest, self.progress)
            else:
                # libarchive (7z, rar, tar.*) from the runtime
                subprocess.run(
                    ["/usr/bin/bsdtar", "-xf", path, "-C", dest],
                    check=True,
                    capture_output=True,
                )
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
        delete = Gio.SimpleAction.new("delete-games", None)
        delete.connect("activate", self.show_delete_games)
        self.add_action(delete)
        shortcuts = Gio.SimpleAction.new("shortcuts", None)
        shortcuts.connect("activate", self.show_shortcuts)
        self.add_action(shortcuts)
        about = Gio.SimpleAction.new("about", None)
        about.connect("activate", self.show_about)
        self.add_action(about)

    def show_delete_games(self, _action, _param):
        window = self.props.active_window
        if window is not None:
            window.delete_games_dialog()

    def show_dependencies(self, _action, _param):
        parent = self.props.active_window
        if parent is not None:
            Dependencies(parent).present()

    def show_shortcuts(self, _action, _param):
        window = self.props.active_window
        if window is None:
            return
        dialog = Adw.ShortcutsDialog()
        library = Adw.ShortcutsSection(title="Library")
        library.add(
            Adw.ShortcutsItem(
                accelerator="<Alt>Up", title="Move the focused game up"
            )
        )
        library.add(
            Adw.ShortcutsItem(
                accelerator="<Alt>Down", title="Move the focused game down"
            )
        )
        game = Adw.ShortcutsSection(title="Game")
        game.add(
            Adw.ShortcutsItem(
                accelerator="F8", title="Playfield only / show the bezel"
            )
        )
        game.add(
            Adw.ShortcutsItem(
                accelerator="F11", title="Fullscreen / windowed"
            )
        )
        game.add(
            Adw.ShortcutsItem(
                accelerator="Escape", title="Close the game or the launcher"
            )
        )
        dialog.add(library)
        dialog.add(game)
        dialog.present(window)

    def show_about(self, _action, _param):
        window = self.props.active_window
        if window is None:
            return
        dialog = Adw.AboutDialog(
            application_name="APM3 Games",
            application_icon=APP_ID,
            developer_name="nicobm",
            developers=["nicobm"],
            version="0.1.0",
            website="https://github.com/nicobm/apm3-linux",
            issue_url="https://github.com/nicobm/apm3-linux/issues",
            license_type=Gtk.License.GPL_3_0,
            comments="Run Sega APM3 arcade games on Linux.",
        )
        dialog.present(window)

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


def main():
    initial = sys.argv[1] if len(sys.argv) > 1 else None
    return App(initial).run([sys.argv[0]])


if __name__ == "__main__":
    sys.exit(main())
