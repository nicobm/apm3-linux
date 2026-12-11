//! Core of the APM3 Linux host: launcher, run directory, payload install, and Wine invocation.

use std::collections::BTreeMap;
use std::env;
use std::fs::{self, File};
use std::io::Read;
use std::os::unix::fs::symlink;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::Deserialize;

pub const APP_ID: &str = "io.github.nicobm.Apm3Linux";
pub const DEFAULT_PORT: u16 = 33700;
pub const DECODER_PORT_OFFSET: u16 = 1;

pub const BUNDLED_WINE: &str = "/app/share/apm3/wine";
pub const BUNDLED_DXVK: &str = "/app/share/apm3/dxvk";

pub const VULKAN: &str = "vulkan";
pub const OPENGL: &str = "opengl";

pub const XINPUT_STUB: &str = "stub";
pub const XINPUT_NATIVE: &str = "native";
const XINPUT_DLL_NAMES: &[&str] = &["XINPUT1_3.dll", "xinput9_1_0.dll", "xinput1_4.dll"];

const VULKAN_DIRS: &[&str] = &[
    "/usr/share/vulkan/icd.d",
    "/usr/lib/x86_64-linux-gnu/GL/vulkan/icd.d",
    "/usr/lib/i386-linux-gnu/GL/vulkan/icd.d",
    "/app/share/vulkan/icd.d",
    "/run/host/usr/share/vulkan/icd.d",
];

const WINEBUS_KEY: &str = r"HKLM\System\CurrentControlSet\Services\WineBus";
const WINEBUS_VALUES: &[(&str, &str)] = &[
    ("Enable SDL", "0"),
    ("DisableHidraw", "1"),
    ("DisableInput", "1"),
    ("DisableUdevd", "1"),
];

pub fn env_on(name: &str) -> bool {
    env::var(name)
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on"))
        .unwrap_or(false)
}

pub fn data_dir() -> PathBuf {
    if let Ok(val) = env::var("XDG_DATA_HOME") {
        if !val.is_empty() {
            return PathBuf::from(val);
        }
    }
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    home.join(".local/share")
}

pub fn bundled_version(path: &Path) -> Option<String> {
    fs::read_to_string(path.join("VERSION"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn wine_binary() -> Option<PathBuf> {
    let p = Path::new(BUNDLED_WINE).join("bin/wine");
    p.is_file().then_some(p)
}

pub fn wineboot_binary() -> Option<PathBuf> {
    let p = Path::new(BUNDLED_WINE).join("bin/wineboot");
    p.is_file().then_some(p)
}

pub fn dxvk_dir() -> Option<PathBuf> {
    let p = Path::new(BUNDLED_DXVK);
    p.join("x32").is_dir().then(|| p.to_path_buf())
}

pub fn dxvk_path() -> PathBuf {
    if let Ok(val) = env::var("APM3_DXVK_DIR") {
        if !val.is_empty() {
            return PathBuf::from(val);
        }
    }
    dxvk_dir().unwrap_or_else(|| PathBuf::from(BUNDLED_DXVK))
}

pub fn dxvk_available() -> bool {
    dxvk_path().join("x32").is_dir()
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct Profile {
    pub id: Option<String>,
    pub name: Option<String>,
    pub exe: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    pub install_as: Option<String>,
}

pub fn profiles_dir() -> Option<PathBuf> {
    if let Ok(val) = env::var("APM3_PROFILES") {
        if !val.is_empty() {
            return Some(PathBuf::from(val));
        }
    }
    let candidates = [
        PathBuf::from("profiles"),
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../profiles"),
        PathBuf::from("/app/share/apm3/profiles"),
    ];
    candidates.into_iter().find(|p| p.is_dir())
}

pub fn load_profile(path: &Path) -> Result<Profile, String> {
    let raw = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    toml::from_str(&raw).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn load_all_profiles() -> Vec<(String, Profile)> {
    let Some(dir) = profiles_dir() else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .collect();
    paths.sort();
    paths
        .into_iter()
        .filter_map(|p| {
            let prof = load_profile(&p).ok()?;
            let id = prof
                .id
                .clone()
                .unwrap_or_else(|| p.file_stem().unwrap().to_string_lossy().into_owned());
            Some((id, prof))
        })
        .collect()
}

pub fn find_profile_for_exe(exe: &str) -> Option<Profile> {
    load_all_profiles().into_iter().find_map(|(_, prof)| {
        prof.exe
            .as_deref()
            .is_some_and(|e| e.eq_ignore_ascii_case(exe))
            .then_some(prof)
    })
}

pub fn list_profiles() -> Vec<(String, String)> {
    load_all_profiles()
        .into_iter()
        .map(|(id, p)| (id, p.name.unwrap_or_default()))
        .collect()
}

pub fn pe_machine(exe: &Path) -> Option<u16> {
    let mut file = File::open(exe).ok()?;
    let mut dos = [0u8; 0x40];
    file.read_exact(&mut dos).ok()?;
    if &dos[..2] != b"MZ" {
        return None;
    }
    let offset = u32::from_le_bytes(dos[0x3C..0x40].try_into().ok()?) as u64;
    use std::io::{Seek, SeekFrom};
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut header = [0u8; 6];
    file.read_exact(&mut header).ok()?;
    if &header[..4] != b"PE\0\0" {
        return None;
    }
    Some(u16::from_le_bytes([header[4], header[5]]))
}

pub fn slugify(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

pub fn hostd_binary() -> Option<PathBuf> {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let candidates = [
        PathBuf::from("/app/bin/apm3-hostd"),
        repo_root.join("target/release/apm3-hostd"),
        repo_root.join("target/debug/apm3-hostd"),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

pub fn find_payload(explicit: Option<&Path>, x64: bool) -> Result<PathBuf, String> {
    if let Some(p) = explicit {
        if !p.is_file() {
            return Err(format!("payload not found: {}", p.display()));
        }
        return fs::canonicalize(p).map_err(|e| e.to_string());
    }
    let env_name = if x64 { "APM3_PAYLOAD_X64" } else { "APM3_PAYLOAD" };
    if let Ok(val) = env::var(env_name) {
        if !val.is_empty() {
            let p = PathBuf::from(val);
            if !p.is_file() {
                return Err(format!("{env_name} not found: {}", p.display()));
            }
            return fs::canonicalize(p).map_err(|e| e.to_string());
        }
    }
    let name = if x64 { "wal_apm3_x64.dll" } else { "wal_apm3.dll" };
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let candidates = [
        repo_root.join("src/payload/target/i686-pc-windows-gnu/release").join(name),
        repo_root.join("src/payload/target/x86_64-pc-windows-gnu/release").join(name),
        repo_root.join("src/payload/dist").join(name),
        data_dir().join("apm3").join(name),
        PathBuf::from("/app/share/apm3").join(name),
    ];
    for c in candidates {
        if c.is_file() {
            return fs::canonicalize(c).map_err(|e| e.to_string());
        }
    }
    Err(format!(
        "payload {name} not found: pass --payload, set {env_name}, or build the payload DLL"
    ))
}

pub fn prepare_run_dir(
    game: &Path,
    payload: &Path,
    slug: &str,
    install_as: &str,
) -> Result<PathBuf, String> {
    let run_dir = data_dir().join("apm3/games").join(slug);
    fs::create_dir_all(&run_dir).map_err(|e| e.to_string())?;
    let skip = ["apm_x86.dll", "apm.dll", "apm_x86.sega.dll"];
    for entry in fs::read_dir(game).map_err(|e| e.to_string())?.flatten() {
        let name = entry.file_name();
        let name_lower = name.to_string_lossy().to_ascii_lowercase();
        if skip.contains(&name_lower.as_str()) {
            continue;
        }
        let dest = run_dir.join(&name);
        if dest.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) {
            let _ = fs::remove_file(&dest);
        } else if dest.exists() {
            continue;
        }
        let target = fs::canonicalize(entry.path()).unwrap_or_else(|_| entry.path());
        symlink(&target, &dest).map_err(|e| format!("symlink {}: {e}", dest.display()))?;
    }
    fs::copy(payload, run_dir.join(install_as))
        .map_err(|e| format!("copy payload: {e}"))?;
    Ok(run_dir)
}

pub fn renderer_name(renderer: &str) -> &'static str {
    if renderer == VULKAN {
        "vulkan (DXVK)"
    } else {
        "opengl (wined3d; no Vulkan ICD, or APM3_RENDERER=opengl)"
    }
}

pub fn renderer_overrides(renderer: &str, xinput_stub: bool) -> String {
    let d3d = if renderer == VULKAN { "n" } else { "b" };
    let mut overrides = format!("d3d8,d3d9,d3d10core,d3d11,dxgi={d3d};apm_x86=n;apm=n;mscoree,mshtml=");
    if xinput_stub {
        overrides.push_str(";xinput1_3,xinput9_1_0,xinput1_4=n");
    }
    overrides
}

pub fn vulkan_available() -> bool {
    if env::var_os("VK_ICD_FILENAMES").is_some_and(|v| !v.is_empty())
        || env::var_os("VK_DRIVER_FILES").is_some_and(|v| !v.is_empty())
    {
        return true;
    }
    for dir in VULKAN_DIRS {
        if let Ok(entries) = fs::read_dir(dir) {
            if entries
                .flatten()
                .any(|e| e.path().extension().is_some_and(|ext| ext == "json"))
            {
                return true;
            }
        }
    }
    false
}

pub fn vulkan_icds() -> Vec<String> {
    let mut out: Vec<String> = fs::read_dir("/usr/share/vulkan/icd.d")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension().is_some_and(|ext| ext == "json") {
                p.file_stem().map(|s| s.to_string_lossy().into_owned())
            } else {
                None
            }
        })
        .collect();
    out.sort();
    out
}

pub fn in_virtual_machine() -> bool {
    fs::read_to_string("/proc/cpuinfo")
        .map(|s| {
            s.lines()
                .any(|l| l.starts_with("flags") && l.split_whitespace().any(|w| w == "hypervisor"))
        })
        .unwrap_or(false)
}

pub fn software_vulkan() -> Option<String> {
    if let Ok(forced) = env::var("APM3_VULKAN_ICD") {
        if !forced.is_empty() {
            return Some(forced);
        }
    }
    if !in_virtual_machine() {
        return None;
    }
    for candidate in [
        "/usr/share/vulkan/icd.d/lvp_icd.x86_64.json",
        "/usr/lib/x86_64-linux-gnu/GL/vulkan/icd.d/lvp_icd.x86_64.json",
    ] {
        if Path::new(candidate).is_file() {
            return Some(candidate.to_string());
        }
    }
    None
}

pub fn select_renderer() -> &'static str {
    match env::var("APM3_RENDERER").ok().as_deref() {
        Some("vulkan") => VULKAN,
        Some("opengl") => OPENGL,
        _ => {
            if vulkan_available() {
                VULKAN
            } else {
                OPENGL
            }
        }
    }
}

pub fn effective_renderer() -> &'static str {
    let renderer = select_renderer();
    if renderer == VULKAN && !dxvk_available() {
        eprintln!("warning: DXVK is not bundled; using wined3d/OpenGL");
        return OPENGL;
    }
    renderer
}

pub fn which(name: &str) -> bool {
    env::var_os("PATH").is_some_and(|paths| {
        env::split_paths(&paths).any(|dir| dir.join(name).is_file())
    })
}

pub fn runtime_description() -> String {
    if wine_binary().is_some() {
        match bundled_version(Path::new(BUNDLED_WINE)) {
            Some(v) => format!("wine (bundled {v})"),
            None => String::from("wine (bundled)"),
        }
    } else {
        String::from("wine (system, development fallback)")
    }
}

pub fn xinput_mode() -> &'static str {
    match env::var("APM3_XINPUT")
        .unwrap_or_else(|_| XINPUT_STUB.to_string())
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "native" | "builtin" | "off" | "0" | "none" => XINPUT_NATIVE,
        _ => XINPUT_STUB,
    }
}

pub fn xinput_stub_files() -> Option<(PathBuf, PathBuf)> {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for dir in [
        PathBuf::from("/app/share/apm3/xinput"),
        repo_root.join("src/xinput-stub/dist"),
    ] {
        let mut x86 = dir.join("x86/XINPUT1_3.dll");
        let mut x64 = dir.join("x64/XINPUT1_3.dll");
        if !x86.is_file() {
            x86 = dir.join("XINPUT1_3_x86.dll");
            x64 = dir.join("XINPUT1_3_x64.dll");
        }
        if x86.is_file() && x64.is_file() {
            return Some((x86, x64));
        }
    }
    None
}

pub fn xinput_system_dir(prefix: &Path) -> PathBuf {
    let windows = prefix.join("drive_c/windows");
    let syswow64 = windows.join("syswow64");
    if syswow64.is_dir() {
        syswow64
    } else {
        windows.join("system32")
    }
}

pub fn xinput_stub_installed(prefix: &Path) -> bool {
    xinput_mode() == XINPUT_STUB && xinput_system_dir(prefix).join("XINPUT1_3.dll").is_file()
}

pub fn install_xinput_stub(prefix: &Path) {
    if xinput_mode() != XINPUT_STUB {
        return;
    }
    let Some((x86, x64)) = xinput_stub_files() else {
        eprintln!(
            "warning: the XInput stub is not built; using Wine's XInput \
             (a connected controller may disable the keyboard)"
        );
        return;
    };
    let windows = prefix.join("drive_c/windows");
    let system32 = windows.join("system32");
    let syswow64 = windows.join("syswow64");
    let targets: Vec<(&PathBuf, &PathBuf)> = if syswow64.is_dir() {
        vec![(&x86, &syswow64), (&x64, &system32)]
    } else {
        vec![(&x86, &system32)]
    };
    for (src, dir) in targets {
        let _ = fs::create_dir_all(dir);
        for name in XINPUT_DLL_NAMES {
            if let Err(e) = fs::copy(src, dir.join(name)) {
                eprintln!("warning: installing the XInput stub: {e}");
            }
        }
    }
}

pub fn winebus_hidden(prefix: &Path) -> bool {
    let Ok(text) = fs::read_to_string(prefix.join("system.reg")) else {
        return false;
    };
    let lower = text.to_ascii_lowercase();
    lower.contains("services\\\\winebus")
        && lower.contains("\"enable sdl\"=dword:00000000")
        && lower.contains("\"disablehidraw\"=dword:00000001")
        && lower.contains("\"disableinput\"=dword:00000001")
        && lower.contains("\"disableudevd\"=dword:00000001")
}

pub fn hide_wine_controllers(prefix: &Path) {
    if xinput_mode() != XINPUT_STUB || winebus_hidden(prefix) {
        return;
    }
    let Some(wine) = wine_binary().or_else(|| which("wine").then(|| PathBuf::from("wine"))) else {
        return;
    };
    for (name, value) in WINEBUS_VALUES {
        let status = Command::new(&wine)
            .args([
                "reg",
                "add",
                WINEBUS_KEY,
                "/v",
                name,
                "/t",
                "REG_DWORD",
                "/d",
                value,
                "/f",
            ])
            .env_remove("DISPLAY")
            .env("WINEPREFIX", prefix)
            .env("WINEDEBUG", "-all")
            .env("WINEDLLOVERRIDES", "mscoree,mshtml=")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if !status.is_ok_and(|s| s.success()) {
            eprintln!("warning: hiding Wine controllers (reg add {name}) failed");
        }
    }
    let wineserver = wine.with_file_name("wineserver");
    if wineserver.is_file() {
        let _ = Command::new(wineserver)
            .arg("-k")
            .env_remove("DISPLAY")
            .env("WINEPREFIX", prefix)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

pub fn prepare_prefix(prefix: &Path, renderer: &str) -> Result<(), String> {
    let install_dxvk = renderer == VULKAN && dxvk_available();
    let syswow64 = prefix.join("drive_c/windows/syswow64");
    let empty_syswow64 = fs::read_dir(&syswow64)
        .map(|mut d| d.next().is_none())
        .unwrap_or(true);
    if !prefix.join("drive_c").is_dir() || !syswow64.is_dir() || empty_syswow64 {
        let wineboot = wineboot_binary()
            .or_else(|| which("wineboot").then(|| PathBuf::from("wineboot")))
            .ok_or_else(|| {
                "prefix is not initialized and wineboot is not available".to_string()
            })?;
        let mut cmd = Command::new(wineboot);
        cmd.arg("-u")
            .env_remove("DISPLAY")
            .env("WINEPREFIX", prefix)
            .env("WINEDLLOVERRIDES", "mscoree,mshtml=")
            .env("WINEDEBUG", "-all");
        if let Some(icd) = software_vulkan() {
            cmd.env("VK_ICD_FILENAMES", &icd)
                .env("VK_DRIVER_FILES", &icd);
        }
        let status = cmd.status().map_err(|e| format!("wineboot: {e}"))?;
        if !status.success() {
            return Err("wineboot failed".to_string());
        }
    }
    install_xinput_stub(prefix);
    hide_wine_controllers(prefix);
    if !install_dxvk {
        return Ok(());
    }
    let system32 = prefix.join("drive_c/windows/system32");
    for (src, dst) in [
        (dxvk_path().join("x32"), syswow64),
        (dxvk_path().join("x64"), system32),
    ] {
        if !src.is_dir() {
            continue;
        }
        let _ = fs::create_dir_all(&dst);
        for entry in fs::read_dir(&src).into_iter().flatten().flatten() {
            let p = entry.path();
            if p.is_file()
                && p.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("dll"))
            {
                let _ = fs::copy(&p, dst.join(entry.file_name()));
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct RunOptions {
    pub game: Option<String>,
    pub exe: Option<String>,
    pub payload: Option<String>,
    pub profile: Option<String>,
    pub args: Vec<String>,
    pub port: u16,
    pub no_input: bool,
    pub dry_run: bool,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            game: None,
            exe: None,
            payload: None,
            profile: None,
            args: Vec::new(),
            port: DEFAULT_PORT,
            no_input: false,
            dry_run: false,
        }
    }
}

pub fn keyboard_devices() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for dir in ["/dev/input/by-id", "/dev/input/by-path"] {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.file_name()
                    .is_some_and(|n| n.to_string_lossy().ends_with("-event-kbd"))
                {
                    out.push(p);
                }
            }
        }
    }
    out.sort();
    out.dedup();
    if !out.is_empty() {
        return out;
    }
    if let Ok(entries) = fs::read_dir("/dev/input") {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if !name.to_string_lossy().starts_with("event") {
                continue;
            }
            let caps = Path::new("/sys/class/input")
                .join(&name)
                .join("device/capabilities/key");
            if let Ok(text) = fs::read_to_string(caps) {
                if let Some(first) = text.split_whitespace().next() {
                    if let Ok(bits) = u64::from_str_radix(first, 16) {
                        if (bits & (1 << 30)) != 0 && (bits & (1 << 57)) != 0 {
                            out.push(entry.path());
                        }
                    }
                }
            }
        }
    }
    out.sort();
    out
}

pub fn gamepad_devices() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for dir in ["/dev/input/by-id", "/dev/input/by-path"] {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.file_name()
                    .is_some_and(|n| n.to_string_lossy().ends_with("-event-joystick"))
                {
                    out.push(p);
                }
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

fn openable(path: &Path) -> bool {
    File::open(path).is_ok()
}

pub fn run_game(options: &RunOptions) -> Result<i32, String> {
    let Some(requested_str) = options.game.as_deref() else {
        return Err("run needs a game folder".to_string());
    };
    let requested = Path::new(requested_str);
    let game = fs::canonicalize(requested).map_err(|_| {
        let mut msg = format!("game folder not found: {}", requested.display());
        if Path::new("/.flatpak-info").exists() {
            msg.push_str(&format!(
                "\nif this is a path on the host, pass it through the portal:\n  flatpak run --file-forwarding {APP_ID} @@ {} @@",
                requested.display()
            ));
        }
        msg
    })?;
    if !game.is_dir() {
        return Err(format!("game folder not found: {}", requested.display()));
    }

    let mut profile = options
        .profile
        .as_deref()
        .map(|p| load_profile(Path::new(p)))
        .transpose()?;

    let exe = match options
        .exe
        .clone()
        .or_else(|| profile.as_ref().and_then(|p| p.exe.clone()))
    {
        Some(e) => e,
        None => {
            let mut exes: Vec<String> = fs::read_dir(&game)
                .map_err(|e| e.to_string())?
                .flatten()
                .filter_map(|e| {
                    let n = e.file_name().to_string_lossy().into_owned();
                    n.to_ascii_lowercase().ends_with(".exe").then_some(n)
                })
                .collect();
            exes.sort();
            exes.into_iter()
                .next()
                .ok_or_else(|| format!("no .exe in {}", game.display()))?
        }
    };
    if !game.join(&exe).is_file() {
        return Err(format!("{exe} not found in {}", game.display()));
    }
    if profile.is_none() {
        profile = find_profile_for_exe(&exe);
    }
    if let Some(ref prof) = profile {
        if let Some(ref name) = prof.name {
            println!(
                "profile: {} ({name})",
                prof.id.as_deref().unwrap_or("?")
            );
        }
    }

    let x64 = pe_machine(&game.join(&exe)) == Some(0x8664);
    let payload = find_payload(options.payload.as_deref().map(Path::new), x64)?;
    let slug = slugify(
        profile
            .as_ref()
            .and_then(|p| p.id.as_deref())
            .or_else(|| game.file_name().and_then(|n| n.to_str()))
            .unwrap_or("game"),
    );
    let install_as = profile
        .as_ref()
        .and_then(|p| p.install_as.clone())
        .unwrap_or_else(|| {
            if x64 {
                "apm.dll".to_string()
            } else {
                "apm_x86.dll".to_string()
            }
        });
    let run_dir = prepare_run_dir(&game, &payload, &slug, &install_as)?;

    let game_args = if !options.args.is_empty() {
        options.args.clone()
    } else {
        profile
            .as_ref()
            .map(|p| p.args.clone())
            .unwrap_or_default()
    };
    let profile_env = profile
        .as_ref()
        .map(|p| p.env.clone())
        .unwrap_or_default();

    let prefix = env::var("APM3_PREFIX")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| data_dir().join("apm3/prefix"));
    let _ = fs::create_dir_all(&prefix);
    let renderer = effective_renderer();
    if let Err(e) = prepare_prefix(&prefix, renderer) {
        eprintln!("warning: {e}");
    }

    if wine_binary().is_none() && !which("wine") && !options.dry_run {
        return Err("Wine is not bundled and no wine is on PATH".to_string());
    }

    let overrides = renderer_overrides(renderer, xinput_stub_installed(&prefix));
    let icd = software_vulkan();
    let wine_prog = wine_binary()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "wine".to_string());

    println!("run dir: {}", run_dir.display());
    println!("payload: {} -> {install_as}", payload.display());
    println!("runtime:  {}", runtime_description());
    println!("renderer: {}", renderer_name(renderer));
    if xinput_stub_installed(&prefix) {
        println!("xinput:   stub (controller input goes through apm3-hostd)");
    } else {
        println!("xinput:   native (Wine's XInput)");
    }
    if xinput_mode() == XINPUT_STUB {
        println!("winebus:  controllers hidden from Wine");
    }

    if options.dry_run {
        println!("\ncommand: cd {} && env -u DISPLAY {wine_prog} {exe} {}", run_dir.display(), game_args.join(" "));
        println!("  WINEPREFIX=\"{}\"", prefix.display());
        println!("  WINEDLLOVERRIDES=\"{overrides}\"");
        println!("  WAL_PORT=\"{}\"", options.port);
        println!("  WAL_DECODER_PORT=\"{}\"", options.port + DECODER_PORT_OFFSET);
        println!("  WAL_APM3_ONLINE=\"0\"");
        if let Some(ref icd) = icd {
            println!("  VK_ICD_FILENAMES=\"{icd}\"");
            println!("  VK_DRIVER_FILES=\"{icd}\"");
        }
        return Ok(0);
    }

    let Some(hostd) = hostd_binary() else {
        return Err("apm3-hostd not found: build it with `cargo build --release` or install the Flatpak".to_string());
    };

    let mut hostd_cmd = Command::new(&hostd);
    hostd_cmd
        .arg("--input-port")
        .arg(options.port.to_string())
        .arg("--decoder-port")
        .arg((options.port + DECODER_PORT_OFFSET).to_string());
    if options.no_input || env_on("APM3_HOSTD_NO_INPUT") {
        hostd_cmd.arg("--no-input");
    }
    if env_on("APM3_HOSTD_EVDEV_KEYBOARD") {
        hostd_cmd.arg("--evdev-keyboard");
    }
    if env_on("APM3_HOSTD_SDL_GAMEPAD") {
        hostd_cmd.arg("--sdl-gamepad");
    }
    if env_on("APM3_HOSTD_PAD_TRACE") {
        hostd_cmd.arg("--pad-trace");
    }
    if let Ok(script) = env::var("APM3_HOSTD_SCRIPT") {
        let s = script.trim();
        if !s.is_empty() {
            hostd_cmd.args(["--script", s]);
        }
    }
    let mut hostd_child = hostd_cmd
        .spawn()
        .map_err(|e| format!("apm3-hostd: could not start ({e})"))?;

    let mut wine_cmd = Command::new(&wine_prog);
    wine_cmd
        .arg(&exe)
        .args(&game_args)
        .current_dir(&run_dir)
        .env_remove("DISPLAY")
        .env("WINEPREFIX", &prefix)
        .env("WINEDLLOVERRIDES", &overrides)
        .env("WAL_PORT", options.port.to_string())
        .env("WAL_DECODER_PORT", (options.port + DECODER_PORT_OFFSET).to_string())
        .env("WAL_APM3_ONLINE", "0");
    if env::var_os("GAMEID").is_none() {
        wine_cmd.env("GAMEID", "0");
    }
    for (k, v) in profile_env {
        wine_cmd.env(k, v);
    }
    if let Some(icd) = icd {
        wine_cmd.env("VK_ICD_FILENAMES", &icd)
            .env("VK_DRIVER_FILES", &icd);
    }

    let status = wine_cmd.status();
    let _ = hostd_child.kill();
    let _ = hostd_child.wait();

    match status {
        Ok(s) => Ok(s.code().unwrap_or(1)),
        Err(e) => Err(format!("wine failed: {e}")),
    }
}

pub fn doctor() -> i32 {
    let mut rows: Vec<(bool, &str, String)> = Vec::new();
    let wayland = env::var("WAYLAND_DISPLAY").ok().filter(|s| !s.is_empty());
    rows.push((
        wayland.is_some(),
        "wayland",
        wayland.unwrap_or_else(|| "WAYLAND_DISPLAY not set".into()),
    ));
    let display = env::var("DISPLAY").ok().filter(|s| !s.is_empty());
    rows.push((
        display.is_none(),
        "no XWayland",
        if display.is_some() {
            "DISPLAY is set: Wine may use X11".into()
        } else {
            "DISPLAY unset".into()
        },
    ));
    let icds = vulkan_icds();
    rows.push((
        !icds.is_empty(),
        "vulkan",
        if icds.is_empty() {
            "no Vulkan ICD found".into()
        } else {
            format!("{} ICD(s): {}", icds.len(), icds.join(", "))
        },
    ));
    let renderer = effective_renderer();
    rows.push((true, "renderer", renderer_name(renderer).into()));

    let binary = wine_binary();
    let runtime = (binary.is_some() || which("wine")).then(runtime_description);
    rows.push((
        runtime.is_some(),
        "runtime",
        runtime.unwrap_or_else(|| "none: Wine is not bundled".into()),
    ));

    for (x64, label) in [(false, "payload x86"), (true, "payload x64")] {
        match find_payload(None, x64) {
            Ok(p) => rows.push((true, label, p.display().to_string())),
            Err(e) => rows.push((false, label, e)),
        }
    }
    rows.push((
        binary.is_some(),
        "wine",
        binary
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "not bundled".into()),
    ));
    let dxvk = dxvk_dir();
    rows.push((
        dxvk.is_some(),
        "dxvk",
        dxvk.as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "not bundled".into()),
    ));

    if xinput_mode() == XINPUT_NATIVE {
        rows.push((true, "xinput", "native (Wine's XInput)".into()));
    } else if xinput_stub_files().is_none() {
        rows.push((false, "xinput", "stub requested but not built".into()));
    } else {
        rows.push((
            true,
            "xinput",
            "stub (the controller goes through apm3-hostd)".into(),
        ));
    }

    let hostd = hostd_binary();
    rows.push((
        hostd.is_some(),
        "apm3-hostd",
        hostd
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "not built or installed".into()),
    ));

    let keyboards = keyboard_devices();
    let readable: Vec<String> = keyboards
        .iter()
        .filter(|d| openable(d))
        .take(3)
        .map(|d| d.display().to_string())
        .collect();
    if !readable.is_empty() {
        rows.push((true, "input keyboard", readable.join(", ")));
    } else if !keyboards.is_empty() {
        rows.push((
            true,
            "input keyboard",
            "not readable; the payload reads the window keyboard".into(),
        ));
    } else {
        rows.push((
            true,
            "input keyboard",
            "no /dev/input keyboard; the payload reads the window keyboard".into(),
        ));
    }

    let gamepads = gamepad_devices();
    if !gamepads.is_empty() {
        let readable_pads: Vec<String> = gamepads
            .iter()
            .filter(|d| openable(d))
            .take(3)
            .map(|d| d.display().to_string())
            .collect();
        rows.push((
            true,
            "input gamepad",
            if readable_pads.is_empty() {
                "found; SDL3 may still open it".into()
            } else {
                readable_pads.join(", ")
            },
        ));
    }

    let prefix = env::var("APM3_PREFIX")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| data_dir().join("apm3/prefix"));
    rows.push((true, "prefix", prefix.display().to_string()));
    if xinput_mode() == XINPUT_NATIVE {
        rows.push((true, "winebus", "Wine controllers enabled (APM3_XINPUT=native)".into()));
    } else if winebus_hidden(&prefix) {
        rows.push((true, "winebus", "controllers hidden from Wine (hostd reads them)".into()));
    } else {
        rows.push((
            true,
            "winebus",
            "controllers visible until the next run sets the registry".into(),
        ));
    }

    let mut failed = 0;
    for (ok, label, detail) in &rows {
        if !ok {
            failed += 1;
        }
        println!("{} {label:<12} {detail}", if *ok { "ok  " } else { "FAIL" });
    }
    if failed > 0 {
        println!("\n{failed} check(s) failed.");
    }
    0
}

pub fn print_profiles() -> i32 {
    let profiles = list_profiles();
    if profiles.is_empty() {
        println!("no profiles found");
        return 0;
    }
    for (id, name) in profiles {
        println!("{id:<24} {name}");
    }
    0
}

pub fn launch_gui(game: Option<&str>) -> Result<(), String> {
    let mut cmd = Command::new("apm3-gui");
    if let Some(g) = game {
        cmd.arg(g);
    }
    let err = cmd.exec();
    Err(format!("launching apm3-gui: {err}"))
}
