//! GTK4 / libadwaita launcher for apm3-linux.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::env;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use apm3_core::{
    bundled_version, data_dir, in_virtual_machine, load_all_profiles, slugify, wine_binary,
    APP_ID, BUNDLED_DXVK,
};
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use adw::prelude::*;
use serde::{Deserialize, Serialize};

const ARCHIVES: &[&str] = &[
    ".zip", ".rar", ".7z", ".tar", ".tar.gz", ".tgz", ".tar.xz", ".txz", ".tar.zst", ".tar.bz2",
];

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct LibraryEntry {
    id: String,
    name: String,
    path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct LibraryData {
    #[serde(default)]
    games: Vec<LibraryEntry>,
    #[serde(default)]
    hidden: Vec<String>,
}

fn library_root() -> PathBuf {
    data_dir().join("apm3/library")
}

fn library_file() -> PathBuf {
    let dir = data_dir().join("apm3");
    let _ = fs::create_dir_all(&dir);
    dir.join("library.json")
}

fn load_library() -> (Vec<LibraryEntry>, BTreeSet<String>) {
    let Ok(raw) = fs::read_to_string(library_file()) else {
        return (Vec::new(), BTreeSet::new());
    };
    let data: LibraryData = serde_json::from_str(&raw).unwrap_or_default();
    let kept = data
        .games
        .into_iter()
        .filter(|e| {
            Path::new(&e.path).is_dir()
                || e.source.as_deref().is_some_and(|s| Path::new(s).is_file())
        })
        .collect();
    (kept, data.hidden.into_iter().collect())
}

fn save_library(entries: &[LibraryEntry], hidden: &BTreeSet<String>) {
    let data = LibraryData {
        games: entries.to_vec(),
        hidden: hidden.iter().cloned().collect(),
    };
    if let Ok(json) = serde_json::to_string_pretty(&data) {
        let _ = fs::write(library_file(), json);
    }
}

fn is_archive(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    ARCHIVES.iter().any(|suffix| lower.ends_with(suffix))
}

fn identify_folder(folder: &Path) -> Option<(String, String)> {
    for (id, prof) in load_all_profiles() {
        let Some(exe) = prof.exe.as_deref() else {
            continue;
        };
        if folder.join(exe).is_file() {
            return Some((id, prof.name.unwrap_or_else(|| exe.to_string())));
        }
        if let Ok(entries) = fs::read_dir(folder) {
            for entry in entries.flatten() {
                let sub = entry.path();
                if sub.is_dir() && sub.join(exe).is_file() {
                    return Some((id, prof.name.unwrap_or_else(|| exe.to_string())));
                }
            }
        }
    }
    None
}

fn game_dir(dest: &Path) -> PathBuf {
    let entries: Vec<PathBuf> = fs::read_dir(dest)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| !n.to_string_lossy().starts_with('.'))
        })
        .collect();
    if entries.len() == 1 && entries[0].is_dir() {
        entries[0].clone()
    } else {
        dest.to_path_buf()
    }
}

fn extract_archive(archive_path: &Path, dest: &Path) -> Result<PathBuf, String> {
    let _ = fs::create_dir_all(dest);
    let lower = archive_path.to_string_lossy().to_ascii_lowercase();
    if lower.ends_with(".zip") {
        let file = File::open(archive_path).map_err(|e| e.to_string())?;
        let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
            let Some(rel) = entry.enclosed_name() else {
                continue;
            };
            let out_path = dest.join(rel);
            if entry.is_dir() {
                let _ = fs::create_dir_all(&out_path);
            } else {
                if let Some(parent) = out_path.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                let mut out_file = File::create(&out_path).map_err(|e| e.to_string())?;
                io::copy(&mut entry, &mut out_file).map_err(|e| e.to_string())?;
            }
        }
    } else {
        let status = Command::new("bsdtar")
            .args(["-xf"])
            .arg(archive_path)
            .arg("-C")
            .arg(dest)
            .status()
            .map_err(|e| format!("bsdtar: {e}"))?;
        if !status.success() {
            return Err("bsdtar extraction failed".to_string());
        }
    }
    Ok(game_dir(dest))
}

fn flatpak_runtime() -> String {
    fs::read_to_string("/.flatpak-info")
        .ok()
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("runtime="))
                .map(|r| r.trim().trim_start_matches("runtime/").to_string())
        })
        .unwrap_or_else(|| "host".to_string())
}

fn wine_version() -> String {
    let Some(bin) = wine_binary() else {
        return "not installed".to_string();
    };
    Command::new(bin)
        .arg("--version")
        .output()
        .ok()
        .map(|o| {
            let out = String::from_utf8_lossy(&o.stdout);
            let err = String::from_utf8_lossy(&o.stderr);
            let text = if out.trim().is_empty() { err } else { out };
            text.trim().to_string()
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_string())
}

fn dxvk_version() -> String {
    bundled_version(Path::new(BUNDLED_DXVK))
        .map(|v| format!("{v} (bundled)"))
        .unwrap_or_else(|| "bundled".to_string())
}

fn show_dependencies_dialog(parent: &adw::ApplicationWindow) {
    let win = adw::Window::builder()
        .title("Dependencies")
        .transient_for(parent)
        .modal(true)
        .default_width(420)
        .build();

    let content = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    content.append(&adw::HeaderBar::new());

    let list = gtk4::ListBox::builder()
        .selection_mode(gtk4::SelectionMode::None)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .build();
    list.add_css_class("boxed-list");

    let gtk_ver = format!(
        "{}.{}.{}",
        gtk4::major_version(),
        gtk4::minor_version(),
        gtk4::micro_version()
    );
    let rows = [
        ("Flatpak runtime", flatpak_runtime()),
        ("Wine", wine_version()),
        ("DXVK", dxvk_version()),
        ("GTK", gtk_ver),
        ("Host", "Rust (100% pure Rust)".to_string()),
    ];
    for (title, val) in rows {
        let row = adw::ActionRow::builder()
            .title(title)
            .subtitle(&val)
            .build();
        list.append(&row);
    }

    content.append(&list);
    win.set_content(Some(&content));
    win.present();
}

fn cli_binary() -> PathBuf {
    let bundled = Path::new("/app/bin/apm3");
    if bundled.is_file() {
        return bundled.to_path_buf();
    }
    env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("apm3")))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("apm3"))
}

fn launch_game_path(
    path: String,
    status_label: gtk4::Label,
    play_btn: gtk4::Button,
    progress: gtk4::ProgressBar,
    library: Rc<RefCell<(Vec<LibraryEntry>, BTreeSet<String>)>>,
    rebuild_list: Rc<dyn Fn()>,
) {
    play_btn.set_sensitive(false);
    let is_arch = is_archive(&path);
    if is_arch {
        progress.set_visible(true);
        progress.pulse();
        status_label.set_text("Unpacking archive...");
    } else {
        status_label.set_text("Starting game...");
    }

    let (tx, rx) = mpsc::channel::<Result<String, String>>();
    thread::spawn(move || {
        let p = PathBuf::from(&path);
        let game_folder = if is_arch {
            let slug = slugify(
                p.file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("game"),
            );
            let dest = library_root().join(&slug);
            match extract_archive(&p, &dest) {
                Ok(dir) => dir,
                Err(e) => {
                    let _ = tx.send(Err(e));
                    return;
                }
            }
        } else {
            p
        };

        let mut cmd = Command::new(cli_binary());
        cmd.arg("run").arg(&game_folder);
        let res = match cmd.status() {
            Ok(s) if s.success() => Ok(game_folder.display().to_string()),
            Ok(s) => Err(format!("game exited with code {}", s.code().unwrap_or(1))),
            Err(e) => Err(format!("failed to launch apm3: {e}")),
        };
        let _ = tx.send(res);
    });

    glib::timeout_add_local(Duration::from_millis(50), move || {
        let Ok(result) = rx.try_recv() else {
            if progress.is_visible() {
                progress.pulse();
            }
            return glib::ControlFlow::Continue;
        };
        progress.set_visible(false);
        play_btn.set_sensitive(true);
        match result {
            Ok(folder_str) => {
                status_label.set_text("Ready");
                let folder = PathBuf::from(&folder_str);
                let (id, name) = identify_folder(&folder).unwrap_or_else(|| {
                    let n = folder
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("Game")
                        .to_string();
                    (slugify(&n), n)
                });
                {
                    let mut lib = library.borrow_mut();
                    if !lib.0.iter().any(|e| e.path == folder_str) {
                        lib.0.push(LibraryEntry {
                            id,
                            name,
                            path: folder_str,
                            source: None,
                        });
                        save_library(&lib.0, &lib.1);
                    }
                }
                rebuild_list();
            }
            Err(err) => {
                status_label.set_text(&format!("Error: {err}"));
            }
        }
        glib::ControlFlow::Break
    });
}

fn build_ui(app: &adw::Application, initial_game: Option<String>) {
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("APM3 Games")
        .default_width(540)
        .default_height(480)
        .build();

    let key_ctrl = gtk4::EventControllerKey::new();
    let win_weak = window.downgrade();
    key_ctrl.connect_key_pressed(move |_, key, _, _| {
        if key == gdk::Key::Escape {
            if let Some(w) = win_weak.upgrade() {
                w.close();
            }
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    window.add_controller(key_ctrl);

    let main_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    let header = adw::HeaderBar::new();

    let menu = gio::Menu::new();
    menu.append(Some("Add game folder…"), Some("win.add-folder"));
    menu.append(Some("Dependencies"), Some("win.dependencies"));
    let menu_btn = gtk4::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .menu_model(&menu)
        .build();
    header.pack_end(&menu_btn);
    main_box.append(&header);

    let root_box = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(12)
        .margin_top(16)
        .margin_bottom(16)
        .margin_start(16)
        .margin_end(16)
        .build();

    let bar = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(8)
        .build();
    let entry = gtk4::Entry::builder()
        .placeholder_text("Game folder or archive (.zip, .rar, .7z, .tar.*)")
        .hexpand(true)
        .build();
    if let Some(ref g) = initial_game {
        entry.set_text(g);
    }
    let pick_btn = gtk4::Button::builder()
        .icon_name("folder-open-symbolic")
        .tooltip_text("Choose archive")
        .build();
    let play_btn = gtk4::Button::builder()
        .label("Play")
        .build();
    play_btn.add_css_class("suggested-action");

    bar.append(&entry);
    bar.append(&pick_btn);
    bar.append(&play_btn);
    root_box.append(&bar);

    let progress = gtk4::ProgressBar::builder()
        .visible(false)
        .show_text(true)
        .build();
    root_box.append(&progress);

    let status_label = gtk4::Label::builder()
        .label("Select a game folder or archive to play.")
        .xalign(0.0)
        .wrap(true)
        .build();
    status_label.add_css_class("dim-label");
    root_box.append(&status_label);

    let list_box = gtk4::ListBox::builder()
        .selection_mode(gtk4::SelectionMode::None)
        .vexpand(true)
        .build();
    list_box.add_css_class("boxed-list");

    let scroll = gtk4::ScrolledWindow::builder()
        .vexpand(true)
        .child(&list_box)
        .build();
    root_box.append(&scroll);

    main_box.append(&root_box);
    window.set_content(Some(&main_box));

    let library = Rc::new(RefCell::new(load_library()));

    let rebuild_list: Rc<dyn Fn()> = {
        let list_box = list_box.clone();
        let library = Rc::clone(&library);
        let status_label = status_label.clone();
        let play_btn = play_btn.clone();
        let progress = progress.clone();
        Rc::new(move || {
            while let Some(child) = list_box.first_child() {
                list_box.remove(&child);
            }
            let entries = library.borrow().0.clone();
            for (idx, item) in entries.iter().enumerate() {
                let row = adw::ActionRow::builder()
                    .title(&item.name)
                    .subtitle(&item.path)
                    .build();
                let row_play = gtk4::Button::builder()
                    .icon_name("media-playback-start-symbolic")
                    .valign(gtk4::Align::Center)
                    .tooltip_text("Play")
                    .build();
                row_play.add_css_class("flat");
                let p = item.path.clone();
                let sl = status_label.clone();
                let pb = play_btn.clone();
                let pr = progress.clone();
                let lib_ref = Rc::clone(&library);
                let list_ref = list_box.clone();
                row_play.connect_clicked(move |_| {
                    let _ = &list_ref;
                    launch_game_path(
                        p.clone(),
                        sl.clone(),
                        pb.clone(),
                        pr.clone(),
                        Rc::clone(&lib_ref),
                        Rc::new(|| {}),
                    );
                });

                let row_del = gtk4::Button::builder()
                    .icon_name("user-trash-symbolic")
                    .valign(gtk4::Align::Center)
                    .tooltip_text("Remove from library")
                    .build();
                row_del.add_css_class("flat");
                let lib_del = Rc::clone(&library);
                let lb = list_box.clone();
                row_del.connect_clicked(move |_| {
                    {
                        let mut lib = lib_del.borrow_mut();
                        if idx < lib.0.len() {
                            let removed = lib.0.remove(idx);
                            lib.1.insert(removed.id);
                            save_library(&lib.0, &lib.1);
                        }
                    }
                    if let Some(row_widget) = lb.row_at_index(idx as i32) {
                        lb.remove(&row_widget);
                    }
                });

                row.add_suffix(&row_play);
                row.add_suffix(&row_del);
                list_box.append(&row);
            }
        })
    };
    rebuild_list();

    // Archive picker
    {
        let win = window.clone();
        let entry = entry.clone();
        pick_btn.connect_clicked(move |_| {
            let dialog = gtk4::FileChooserNative::new(
                Some("Choose game archive"),
                Some(&win),
                gtk4::FileChooserAction::Open,
                Some("Open"),
                Some("Cancel"),
            );
            let entry_c = entry.clone();
            dialog.connect_response(move |d, resp| {
                if resp == gtk4::ResponseType::Accept {
                    if let Some(path) = d.file().and_then(|f| f.path()) {
                        entry_c.set_text(&path.display().to_string());
                    }
                }
                d.destroy();
            });
            dialog.show();
        });
    }

    // Add game folder action
    {
        let action = gio::SimpleAction::new("add-folder", None);
        let win = window.clone();
        let entry = entry.clone();
        action.connect_activate(move |_, _| {
            let dialog = gtk4::FileChooserNative::new(
                Some("Add game folder"),
                Some(&win),
                gtk4::FileChooserAction::SelectFolder,
                Some("Open"),
                Some("Cancel"),
            );
            let entry_c = entry.clone();
            dialog.connect_response(move |d, resp| {
                if resp == gtk4::ResponseType::Accept {
                    if let Some(path) = d.file().and_then(|f| f.path()) {
                        entry_c.set_text(&path.display().to_string());
                    }
                }
                d.destroy();
            });
            dialog.show();
        });
        window.add_action(&action);
    }

    // Dependencies action
    {
        let action = gio::SimpleAction::new("dependencies", None);
        let win = window.clone();
        action.connect_activate(move |_, _| {
            show_dependencies_dialog(&win);
        });
        window.add_action(&action);
    }

    // Play button
    {
        let entry = entry.clone();
        let status_label = status_label.clone();
        let play_btn_c = play_btn.clone();
        let progress = progress.clone();
        let library = Rc::clone(&library);
        let rebuild = Rc::clone(&rebuild_list);
        play_btn.connect_clicked(move |_| {
            let path = entry.text().trim().to_string();
            if path.is_empty() {
                status_label.set_text("Please choose a game folder or archive first.");
                return;
            }
            launch_game_path(
                path,
                status_label.clone(),
                play_btn_c.clone(),
                progress.clone(),
                Rc::clone(&library),
                Rc::clone(&rebuild),
            );
        });
    }

    window.present();
}

fn main() -> glib::ExitCode {
    if in_virtual_machine() && env::var_os("GSK_RENDERER").is_none() {
        env::set_var("GSK_RENDERER", "cairo");
    }
    let initial_game = env::args().nth(1);
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_activate(move |app| {
        build_ui(app, initial_game.clone());
    });
    app.run_with_args::<&str>(&[])
}
