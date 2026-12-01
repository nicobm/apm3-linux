//! `apm3`: run Sega APM3 (ALL.Net P-ras MULTI v3) games on Linux.
//!
//! Three layers, kept apart on purpose:
//!   - this CLI: game folder -> run directory, payload install, environment, input server,
//!     and the call to the Wine/Proton runtime;
//!   - `apm3-input`: local devices -> virtual arcade stick over `wal-protocol`;
//!   - the payload (`apm_x86.dll`): the APM3 API inside the game process.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand};
use serde::Deserialize;
use wal_protocol::InputFrame;

use apm3_input::{Gamepads, InputServer, Keyboard};

#[derive(Parser)]
#[command(
    name = "apm3",
    version,
    about = "Run Sega APM3 arcade games on Linux (Wine/Proton + payload)"
)]
struct Cli {
    /// A game folder or .zip: opens the launcher and plays it.
    #[arg(value_name = "GAME")]
    game: Option<PathBuf>,
    /// With no subcommand, the GTK launcher opens.
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run an APM3 game folder (none: the launcher opens).
    Run(RunArgs),
    /// Serve the virtual arcade stick without launching a game (Bottles, manual Wine).
    Serve(ServeArgs),
    /// Check Wayland, Vulkan, Wine/umu, the payload and the input device.
    Doctor,
    /// List the bundled game profiles.
    List,
}

#[derive(Args)]
struct ServeArgs {
    /// Input server port (the payload's WAL_PORT).
    #[arg(long, default_value_t = 33700)]
    port: u16,
    /// Input device (default: the first readable keyboard).
    #[arg(long)]
    device: Option<PathBuf>,
    /// Serve default (empty) frames and do not read a device.
    #[arg(long)]
    no_input: bool,
}

#[derive(Args)]
struct RunArgs {
    /// Game folder (none: the GTK launcher opens).
    #[arg(value_name = "GAME")]
    game: Option<PathBuf>,
    /// Executable inside the game folder (default: the profile's, else the first .exe).
    #[arg(long)]
    exe: Option<String>,
    /// Payload DLL (default: $APM3_PAYLOAD, dist/payloads, or the installed one).
    #[arg(long)]
    payload: Option<PathBuf>,
    /// Profile TOML (default: the profile whose `exe` matches).
    #[arg(long)]
    profile: Option<PathBuf>,
    /// Arguments for the game (repeatable; replaces the profile's).
    #[arg(long = "arg", allow_hyphen_values = true)]
    args: Vec<String>,
    /// Runtime: auto (flatpak org.winehq.Wine, then umu-run, then wine), flatpak-wine, umu, wine.
    #[arg(long, default_value = "auto")]
    runtime: String,
    /// Input server port (passed to the payload as WAL_PORT).
    #[arg(long, default_value_t = 33700)]
    port: u16,
    /// Do not read the keyboard (the payload still connects; no input).
    #[arg(long)]
    no_input: bool,
    /// Print the command and the environment; run nothing.
    #[arg(long)]
    dry_run: bool,
}

#[derive(Deserialize, Default, Clone)]
struct Profile {
    id: Option<String>,
    name: Option<String>,
    exe: Option<String>,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    /// Default: apm_x86.dll for a 32-bit game, apm.dll for a 64-bit one.
    #[serde(default)]
    install_as: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Runtime {
    FlatpakWine,
    Umu,
    Wine,
}

impl Runtime {
    fn name(self) -> &'static str {
        match self {
            Runtime::FlatpakWine => "flatpak org.winehq.Wine",
            Runtime::Umu => "umu-run",
            Runtime::Wine => "wine",
        }
    }

    fn available(self) -> bool {
        match self {
            Runtime::FlatpakWine => flatpak_wine_installed(),
            Runtime::Umu => which("umu-run"),
            Runtime::Wine => wine_binary().is_some() || which("wine"),
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Runtime::FlatpakWine => " (run: flatpak install flathub org.winehq.Wine)",
            Runtime::Umu => " (install umu-launcher, or use --runtime flatpak-wine)",
            Runtime::Wine => " (download Wine in the launcher: Components)",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Renderer {
    Vulkan,
    Opengl,
}

impl Renderer {
    fn name(self) -> &'static str {
        match self {
            Renderer::Vulkan => "vulkan (DXVK)",
            Renderer::Opengl => "opengl (wined3d; no Vulkan ICD, or APM3_RENDERER=opengl)",
        }
    }

    fn overrides(self) -> &'static str {
        match self {
            // mscoree/mshtml empty: no Wine Mono/Gecko installer dialog, ever
            Renderer::Vulkan => "d3d8,d3d9,d3d10core,d3d11,dxgi=n;apm_x86=n;apm=n;mscoree,mshtml=",
            Renderer::Opengl => "d3d8,d3d9,d3d10core,d3d11,dxgi=b;apm_x86=n;apm=n;mscoree,mshtml=",
        }
    }
}

fn vulkan_available() -> bool {
    if env::var_os("VK_ICD_FILENAMES").is_some_and(|value| !value.is_empty())
        || env::var_os("VK_DRIVER_FILES").is_some_and(|value| !value.is_empty())
    {
        return true;
    }
    const DIRS: [&str; 5] = [
        "/usr/share/vulkan/icd.d",
        "/usr/lib/x86_64-linux-gnu/GL/vulkan/icd.d",
        "/usr/lib/i386-linux-gnu/GL/vulkan/icd.d",
        "/app/share/vulkan/icd.d",
        "/run/host/usr/share/vulkan/icd.d",
    ];
    DIRS.iter().any(|dir| {
        fs::read_dir(dir)
            .map(|entries| {
                entries
                    .flatten()
                    .any(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
            })
            .unwrap_or(false)
    })
}

/// DXVK is what makes Vulkan work; without the component, force wined3d so the
/// D3D DLLs are not overridden native with nothing to load.
fn effective_renderer() -> Renderer {
    match select_renderer() {
        Renderer::Vulkan if !dxvk_available() => {
            eprintln!(
                "warning: DXVK is not downloaded; using wined3d/OpenGL (launcher: Components)"
            );
            Renderer::Opengl
        }
        renderer => renderer,
    }
}

fn select_renderer() -> Renderer {
    match env::var("APM3_RENDERER").ok().as_deref() {
        Some("vulkan") => Renderer::Vulkan,
        Some("opengl") => Renderer::Opengl,
        // A virtual machine without a real GPU still gets a working Vulkan
        // device from llvmpipe; wined3d/OpenGL showed a black picture there.
        _ if vulkan_available() => Renderer::Vulkan,
        _ => Renderer::Opengl,
    }
}

fn detect_runtime() -> Runtime {
    if flatpak_wine_installed() {
        Runtime::FlatpakWine
    } else if which("umu-run") {
        Runtime::Umu
    } else {
        Runtime::Wine
    }
}

fn flatpak_wine_installed() -> bool {
    Command::new("flatpak")
        .args(["info", "org.winehq.Wine"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match (cli.game, cli.cmd) {
        (Some(game), None) => launch_gui(Some(&game)),
        (None, Some(Cmd::Run(a))) if a.game.is_none() => {
            if a.dry_run {
                bail!("run --dry-run needs a game folder (the Flatpak embeds no game)");
            }
            launch_gui(None)
        }
        (None, Some(Cmd::Run(a))) => run(a),
        (None, Some(Cmd::Serve(a))) => serve(a),
        (None, Some(Cmd::Doctor)) => doctor(),
        (None, Some(Cmd::List)) => list(),
        (Some(_), Some(_)) => bail!("use either a game path or a subcommand, not both"),
        (None, None) => launch_gui(None),
    }
}

/// `flatpak run <app>` with no arguments: the GTK launcher, optionally already
/// pointing at a game folder or .zip.
fn launch_gui(game: Option<&Path>) -> Result<()> {
    use std::os::unix::process::CommandExt;
    let mut command = Command::new("apm3-gui");
    if let Some(game) = game {
        command.arg(game);
    }
    let error = command.exec();
    Err(error).context("launching apm3-gui (is the launcher installed?)")
}

fn run(a: RunArgs) -> Result<()> {
    let requested = a
        .game
        .clone()
        .context("run needs a game folder (the Flatpak embeds no game)")?;
    let game = requested
        .canonicalize()
        .with_context(|| format!("game folder not found: {}", requested.display()))?;
    if !game.is_dir() {
        bail!("{} is not a folder", game.display());
    }

    let profile = match &a.profile {
        Some(p) => Some(load_profile(p)?),
        None => None,
    };

    let exe = match (&a.exe, profile.as_ref().and_then(|p| p.exe.clone())) {
        (Some(e), _) => e.clone(),
        (None, Some(e)) => e,
        (None, None) => find_exe(&game)?,
    };
    if !game.join(&exe).is_file() {
        bail!("{} not found in {}", exe, game.display());
    }

    // A profile without --profile: the first one whose `exe` matches.
    let profile = match profile {
        Some(p) => Some(p),
        None => find_profile_for_exe(&exe)?,
    };
    if let Some(p) = &profile {
        if let Some(name) = &p.name {
            println!("profile: {} ({})", p.id.as_deref().unwrap_or("?"), name);
        }
    }

    let x64 = pe_machine(&game.join(&exe)) == Some(0x8664);
    let payload = find_payload(a.payload.as_deref(), x64)?;
    let slug = slugify(
        profile
            .as_ref()
            .and_then(|p| p.id.clone())
            .as_deref()
            .unwrap_or_else(|| game.file_name().and_then(|n| n.to_str()).unwrap_or("game")),
    );
    let install_as = profile
        .as_ref()
        .and_then(|p| p.install_as.clone())
        .unwrap_or_else(|| if x64 { "apm.dll" } else { "apm_x86.dll" }.to_string());
    let run_dir = prepare_run_dir(&game, &payload, &slug, &install_as)?;

    let game_args: Vec<String> = if !a.args.is_empty() {
        a.args.clone()
    } else {
        profile.as_ref().map(|p| p.args.clone()).unwrap_or_default()
    };
    let profile_env = profile.as_ref().map(|p| p.env.clone()).unwrap_or_default();

    let prefix = env::var_os("APM3_PREFIX")
        .map(PathBuf::from)
        .unwrap_or_else(|| data_dir().join("apm3/prefix"));
    fs::create_dir_all(&prefix).ok();
    let renderer = effective_renderer();
    if let Err(e) = prepare_prefix(&prefix, renderer) {
        eprintln!("warning: {e:#}");
    }

    let runtime = match a.runtime.as_str() {
        "auto" => detect_runtime(),
        "flatpak-wine" => Runtime::FlatpakWine,
        "umu" => Runtime::Umu,
        "wine" => Runtime::Wine,
        other => bail!("unknown runtime {other:?} (auto, flatpak-wine, umu, wine)"),
    };
    if !runtime.available() {
        if !a.dry_run {
            bail!("runtime {} not found{}", runtime.name(), runtime.hint());
        }
        eprintln!(
            "warning: runtime {} not found; the command below would fail",
            runtime.name()
        );
    }

    let mut command = match runtime {
        Runtime::FlatpakWine => {
            let mut c = Command::new("flatpak");
            c.arg("run")
                .arg(format!("--cwd={}", run_dir.display()))
                .arg(format!("--filesystem={}:rw", run_dir.display()))
                .arg(format!("--filesystem={}:rw", prefix.display()))
                .arg("--share=network")
                .arg("--socket=wayland")
                .arg("--unset-env=DISPLAY")
                .arg(format!("--env=WINEPREFIX={}", prefix.display()))
                .arg(format!("--env=WINEDLLOVERRIDES={}", renderer.overrides()))
                .arg(format!("--env=WAL_PORT={}", a.port))
                .arg("--env=WAL_APM3_ONLINE=0");
            for (key, value) in &profile_env {
                c.arg(format!("--env={key}={value}"));
            }
            if let Some(icd) = software_vulkan() {
                c.arg(format!("--env=VK_ICD_FILENAMES={icd}"));
                c.arg(format!("--env=VK_DRIVER_FILES={icd}"));
            }
            c.arg("org.winehq.Wine").arg(&exe).args(&game_args);
            c
        }
        Runtime::Umu | Runtime::Wine => {
            let program = if runtime == Runtime::Wine {
                wine_binary().unwrap_or_else(|| PathBuf::from("wine"))
            } else {
                PathBuf::from(runtime.name())
            };
            let mut c = Command::new(program);
            c.current_dir(&run_dir);
            c.arg(&exe).args(&game_args);
            c.env("WINEPREFIX", &prefix);
            c.env("WINEDLLOVERRIDES", renderer.overrides());
            c.env("WAL_PORT", a.port.to_string());
            c.env("WAL_APM3_ONLINE", "0");
            c.env_remove("DISPLAY");
            if let Some(w) = env::var_os("WAYLAND_DISPLAY") {
                c.env("WAYLAND_DISPLAY", w);
            }
            if env::var_os("GAMEID").is_none() {
                c.env("GAMEID", "0");
            }
            for (key, value) in &profile_env {
                c.env(key, value);
            }
            if let Some(icd) = software_vulkan() {
                c.env("VK_ICD_FILENAMES", &icd);
                c.env("VK_DRIVER_FILES", &icd);
            }
            c
        }
    };

    println!("run dir: {}", run_dir.display());
    println!("payload: {} -> {}", payload.display(), install_as);
    println!("runtime:  {}", runtime.name());
    println!("renderer: {}", renderer.name());

    if a.dry_run {
        println!("\ncommand: {:?}", command);
        for (key, value) in command.get_envs() {
            match value {
                Some(v) => println!("  {}=\"{}\"", key.to_string_lossy(), v.to_string_lossy()),
                None => println!("  {} (unset)", key.to_string_lossy()),
            }
        }
        return Ok(());
    }

    // The payload connects here; it retries every 500 ms until the server is up.
    let server = InputServer::start(a.port)?;
    if a.no_input {
        let status = command.status().context("starting the game")?;
        std::process::exit(status.code().unwrap_or(1));
    }

    // SDL3 must be initialized on the main thread.
    let mut keyboard = match Keyboard::open(None) {
        Ok(keyboard) => {
            eprintln!("input: keyboard {}", keyboard.path().display());
            Some(keyboard)
        }
        Err(e) => {
            eprintln!("input: keyboard: {e:#}");
            None
        }
    };
    let mut gamepads = match Gamepads::open() {
        Ok(gamepads) => {
            eprintln!("input: SDL3 gamepads");
            Some(gamepads)
        }
        Err(e) => {
            eprintln!("input: gamepads: {e:#}");
            None
        }
    };
    if keyboard.is_none() && gamepads.is_none() {
        eprintln!("input: no input device; the game gets no buttons");
    }

    let mut child = command.spawn().context("starting the game")?;
    let mut keyboard_frame = InputFrame::default();
    let mut gamepad_frame = InputFrame::default();
    loop {
        if let Some(keyboard) = &mut keyboard {
            let _ = keyboard.poll(&mut keyboard_frame);
        }
        if let Some(gamepads) = &mut gamepads {
            let _ = gamepads.poll(&mut gamepad_frame);
        }
        let mut frame = InputFrame::default();
        for (index, player) in frame.players.iter_mut().enumerate() {
            player.buttons =
                keyboard_frame.players[index].buttons | gamepad_frame.players[index].buttons;
            player.axes = gamepad_frame.players[index].axes;
        }
        server.broadcast(&frame);
        if let Some(status) = child.try_wait().context("waiting for the game")? {
            std::process::exit(status.code().unwrap_or(1));
        }
        std::thread::sleep(Duration::from_millis(8));
    }
}

/// Initializes the prefix and copies the downloaded DXVK into it.
fn prepare_prefix(prefix: &Path, renderer: Renderer) -> Result<()> {
    let dxvk = dxvk_path();
    let install_dxvk = renderer == Renderer::Vulkan && dxvk.join("x32").is_dir();
    // a prefix made while the sandbox could not run 32-bit PEs has no syswow64,
    // and the game (a 32-bit PE) would not start
    let syswow64 = prefix.join("drive_c/windows/syswow64");
    let half_prefix = !prefix.join("drive_c").is_dir()
        || !syswow64.is_dir()
        || fs::read_dir(&syswow64).map(|mut d| d.next().is_none()).unwrap_or(true);
    if half_prefix {
        let wineboot = wineboot_binary().or_else(|| {
            which("wineboot").then(|| PathBuf::from("wineboot"))
        });
        let Some(wineboot) = wineboot else {
            bail!(
                "prefix is not initialized and wineboot is not available \
                 (download Wine in the launcher)"
            );
        };
        let status = Command::new(wineboot)
            .arg("-u")
            .env("WINEPREFIX", prefix)
            .env("WINEDLLOVERRIDES", "mscoree,mshtml=")
            .env("WINEDEBUG", "-all")
            .env_remove("DISPLAY")
            .status()
            .context("running wineboot")?;
        if !status.success() {
            bail!("wineboot failed");
        }
    }
    if !install_dxvk {
        return Ok(());
    }
    let syswow64 = prefix.join("drive_c/windows/syswow64");
    let system32 = prefix.join("drive_c/windows/system32");
    for (src, dst) in [(dxvk.join("x32"), &syswow64), (dxvk.join("x64"), &system32)] {
        if !src.is_dir() {
            continue;
        }
        fs::create_dir_all(dst)?;
        for entry in fs::read_dir(&src)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().is_some_and(|ext| ext == "dll") {
                fs::copy(&path, dst.join(entry.file_name()))?;
            }
        }
    }
    Ok(())
}

fn serve(a: ServeArgs) -> Result<()> {
    let server = InputServer::start(a.port)?;
    println!("input server: 127.0.0.1:{}", a.port);
    println!(
        "set WAL_PORT={} and WINEDLLOVERRIDES=apm_x86=n in the game's prefix",
        a.port
    );

    if a.no_input {
        println!("no input device: serving empty frames");
        loop {
            std::thread::sleep(Duration::from_secs(3600));
        }
    }

    let mut keyboard = match Keyboard::open(a.device.as_deref()) {
        Ok(keyboard) => {
            println!("input: keyboard {}", keyboard.path().display());
            Some(keyboard)
        }
        Err(e) => {
            eprintln!("input: keyboard: {e:#}");
            None
        }
    };
    let mut gamepads = match Gamepads::open() {
        Ok(gamepads) => {
            println!("input: SDL3 gamepads");
            Some(gamepads)
        }
        Err(e) => {
            eprintln!("input: gamepads: {e:#}");
            None
        }
    };
    if keyboard.is_none() && gamepads.is_none() {
        eprintln!("input: no input device; serving empty frames");
    }

    let mut keyboard_frame = InputFrame::default();
    let mut gamepad_frame = InputFrame::default();
    let mut clients = 0;
    loop {
        if let Some(keyboard) = &mut keyboard {
            let _ = keyboard.poll(&mut keyboard_frame);
        }
        if let Some(gamepads) = &mut gamepads {
            let _ = gamepads.poll(&mut gamepad_frame);
        }
        let mut frame = InputFrame::default();
        for (index, player) in frame.players.iter_mut().enumerate() {
            player.buttons =
                keyboard_frame.players[index].buttons | gamepad_frame.players[index].buttons;
            player.axes = gamepad_frame.players[index].axes;
        }
        server.broadcast(&frame);
        if server.clients() != clients {
            clients = server.clients();
            println!("payload(s) connected: {clients}");
        }
        std::thread::sleep(Duration::from_millis(8));
    }
}

fn doctor() -> Result<()> {
    let mut rows: Vec<(bool, &str, String)> = Vec::new();

    let wayland = env::var_os("WAYLAND_DISPLAY").is_some();
    rows.push((
        wayland,
        "wayland",
        if wayland {
            env::var("WAYLAND_DISPLAY").unwrap_or_default()
        } else {
            "WAYLAND_DISPLAY not set".into()
        },
    ));

    let display = env::var_os("DISPLAY").is_some();
    rows.push((
        !display,
        "no XWayland",
        if display {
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
    rows.push((true, "renderer", renderer.name().into()));

    let runtime = if flatpak_wine_installed() {
        Some("flatpak org.winehq.Wine".to_string())
    } else if which("umu-run") {
        Some("umu-run".to_string())
    } else if wine_binary().is_some() {
        Some(format!(
            "wine (component {})",
            installed_component_name("wine").unwrap_or_default()
        ))
    } else if which("wine") {
        Some("wine (system)".to_string())
    } else {
        None
    };
    rows.push((
        runtime.is_some(),
        "runtime",
        runtime.unwrap_or_else(|| {
            "none: open the launcher and download Wine in Components".to_string()
        }),
    ));

    match find_payload(None, false) {
        Ok(p) => rows.push((true, "payload x86", p.display().to_string())),
        Err(e) => rows.push((false, "payload x86", format!("{e:#}"))),
    }
    match find_payload(None, true) {
        Ok(p) => rows.push((true, "payload x64", p.display().to_string())),
        Err(e) => rows.push((false, "payload x64", format!("{e:#}"))),
    }
    match wine_binary() {
        Some(p) => rows.push((true, "wine (component)", p.display().to_string())),
        None => rows.push((
            false,
            "wine (component)",
            "not downloaded: use Components in the launcher".into(),
        )),
    }
    match dxvk_dir() {
        Some(p) => rows.push((true, "dxvk (component)", p.display().to_string())),
        None => rows.push((
            false,
            "dxvk (component)",
            "not downloaded: use Components in the launcher".into(),
        )),
    }

    match Keyboard::open(None) {
        Ok(k) => rows.push((true, "input", k.path().display().to_string())),
        Err(e) => rows.push((false, "input", format!("{e:#}"))),
    }

    let prefix = env::var_os("APM3_PREFIX")
        .map(PathBuf::from)
        .unwrap_or_else(|| data_dir().join("apm3/prefix"));
    rows.push((true, "prefix", prefix.display().to_string()));

    for (ok, label, detail) in &rows {
        println!(
            "{} {:<12} {}",
            if *ok { "ok  " } else { "FAIL" },
            label,
            detail
        );
    }
    let failed = rows.iter().filter(|(ok, _, _)| !ok).count();
    if failed > 0 {
        println!("\n{failed} check(s) failed.");
    }
    Ok(())
}

fn list() -> Result<()> {
    let Some(dir) = profiles_dir() else {
        println!("no profiles found");
        return Ok(());
    };
    let mut files: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    files.sort();
    for file in files {
        let profile = load_profile(&file)?;
        println!(
            "{:<24} {}",
            profile.id.unwrap_or_else(|| file
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into()),
            profile.name.unwrap_or_default()
        );
    }
    Ok(())
}

// --- helpers ------------------------------------------------------------------------------

fn data_dir() -> PathBuf {
    dirs::data_dir().unwrap_or_else(|| PathBuf::from("."))
}

/// `profiles/apm3`: the checkout, or the copy installed by the Flatpak.
fn profiles_dir() -> Option<PathBuf> {
    if let Some(path) = env::var_os("APM3_PROFILES") {
        return Some(PathBuf::from(path));
    }
    ["profiles/apm3", "/app/share/apm3/profiles/apm3"]
        .into_iter()
        .map(PathBuf::from)
        .find(|path| path.is_dir())
}

fn load_profile(path: &Path) -> Result<Profile> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    Ok(toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?)
}

fn find_profile_for_exe(exe: &str) -> Result<Option<Profile>> {
    let Some(dir) = profiles_dir() else {
        return Ok(None);
    };
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension().is_none_or(|x| x != "toml") {
            continue;
        }
        let profile = load_profile(&path)?;
        if profile
            .exe
            .as_deref()
            .is_some_and(|e| e.eq_ignore_ascii_case(exe))
        {
            return Ok(Some(profile));
        }
    }
    Ok(None)
}

fn find_exe(dir: &Path) -> Result<String> {
    let mut exes: Vec<String> = fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.to_ascii_lowercase().ends_with(".exe"))
        .collect();
    exes.sort();
    exes.into_iter()
        .next()
        .with_context(|| format!("no .exe in {}", dir.display()))
}

/// PE machine of the game executable (0x14c x86, 0x8664 x86_64).
fn pe_machine(exe: &Path) -> Option<u16> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = fs::File::open(exe).ok()?;
    let mut dos = [0u8; 0x40];
    file.read_exact(&mut dos).ok()?;
    if &dos[0..2] != b"MZ" {
        return None;
    }
    let offset = u32::from_le_bytes([dos[0x3c], dos[0x3d], dos[0x3e], dos[0x3f]]) as u64;
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut header = [0u8; 6];
    file.read_exact(&mut header).ok()?;
    if &header[0..4] != b"PE\0\0" {
        return None;
    }
    Some(u16::from_le_bytes([header[4], header[5]]))
}

fn in_virtual_machine() -> bool {
    fs::read_to_string("/proc/cpuinfo")
        .map(|info| {
            info.lines()
                .filter(|line| line.starts_with("flags"))
                .any(|line| line.split_whitespace().any(|flag| flag == "hypervisor"))
        })
        .unwrap_or(false)
}

/// A guest without a real GPU: pin Vulkan to llvmpipe instead of probing the
/// host's broken drivers (that is where the `radv`/`vdrm` Mesa noise comes from).
/// `APM3_VULKAN_ICD` overrides it.
fn software_vulkan() -> Option<String> {
    if let Ok(icd) = env::var("APM3_VULKAN_ICD") {
        if !icd.is_empty() {
            return Some(icd);
        }
    }
    if !in_virtual_machine() {
        return None;
    }
    const CANDIDATES: [&str; 2] = [
        "/usr/share/vulkan/icd.d/lvp_icd.x86_64.json",
        "/usr/lib/x86_64-linux-gnu/GL/vulkan/icd.d/lvp_icd.x86_64.json",
    ];
    CANDIDATES
        .iter()
        .find(|path| Path::new(path).is_file())
        .map(|path| path.to_string())
}

/// Components the launcher downloads (Wine, DXVK), under the app data.
fn components_dir() -> PathBuf {
    data_dir().join("apm3/components")
}

fn version_key(name: &str) -> Vec<u64> {
    name.split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse().ok())
        .collect()
}

fn installed_component_name(kind: &str) -> Option<String> {
    let mut best: Option<(Vec<u64>, String)> = None;
    for entry in fs::read_dir(components_dir().join(kind)).ok()?.flatten() {
        if !entry.path().is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let key = version_key(&name);
        if key.is_empty() {
            continue;
        }
        if best.as_ref().map(|(k, _)| key > *k).unwrap_or(true) {
            best = Some((key, name));
        }
    }
    best.map(|(_, name)| name)
}

fn newest_component(kind: &str) -> Option<PathBuf> {
    let mut best: Option<(Vec<u64>, PathBuf)> = None;
    for entry in fs::read_dir(components_dir().join(kind)).ok()?.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let key = version_key(&entry.file_name().to_string_lossy());
        if key.is_empty() {
            continue;
        }
        if best.as_ref().map(|(k, _)| key > *k).unwrap_or(true) {
            best = Some((key, path));
        }
    }
    best.map(|(_, path)| path)
}

fn wine_binary() -> Option<PathBuf> {
    let path = newest_component("wine")?.join("bin/wine");
    path.is_file().then_some(path)
}

fn wineboot_binary() -> Option<PathBuf> {
    let path = newest_component("wine")?.join("bin/wineboot");
    path.is_file().then_some(path)
}

fn dxvk_dir() -> Option<PathBuf> {
    let x32 = newest_component("dxvk")?.join("x32");
    x32.is_dir().then(|| x32.parent().unwrap_or(&x32).to_path_buf())
}

fn dxvk_path() -> PathBuf {
    env::var_os("APM3_DXVK_DIR")
        .map(PathBuf::from)
        .or_else(dxvk_dir)
        .unwrap_or_else(|| PathBuf::from("/app/share/apm3/dxvk"))
}

fn dxvk_available() -> bool {
    dxvk_path().join("x32").is_dir()
}

fn find_payload(explicit: Option<&Path>, x64: bool) -> Result<PathBuf> {
    if let Some(p) = explicit {
        return p
            .canonicalize()
            .with_context(|| format!("payload not found: {}", p.display()));
    }
    let env_name = if x64 { "APM3_PAYLOAD_X64" } else { "APM3_PAYLOAD" };
    if let Some(p) = env::var_os(env_name) {
        let p = PathBuf::from(p);
        return p
            .canonicalize()
            .with_context(|| format!("{env_name} not found: {}", p.display()));
    }
    let name = if x64 { "wal_apm3_x64.dll" } else { "wal_apm3.dll" };
    let candidates = [
        PathBuf::from("dist/payloads").join(name),
        PathBuf::from("../windowsarcadeloader/dist/payloads").join(name),
        data_dir().join("apm3").join(name),
        PathBuf::from("/app/share/apm3").join(name),
    ];
    for candidate in candidates {
        if candidate.is_file() {
            return candidate
                .canonicalize()
                .context("resolving the payload path");
        }
    }
    bail!("payload {name} not found: pass --payload, set {env_name}, or run tools/build-apm3-fedora.sh in the payload repo")
}

fn prepare_run_dir(game: &Path, payload: &Path, slug: &str, install_as: &str) -> Result<PathBuf> {
    let run_dir = data_dir().join("apm3/games").join(slug);
    fs::create_dir_all(&run_dir)?;
    for entry in fs::read_dir(game)? {
        let entry = entry?;
        let name = entry.file_name();
        let lower = name.to_string_lossy().to_ascii_lowercase();
        if lower == "apm_x86.dll" || lower == "apm.dll" || lower == "apm_x86.sega.dll" {
            continue;
        }
        let dst = run_dir.join(&name);
        match dst.symlink_metadata() {
            Ok(meta) if meta.file_type().is_symlink() => {
                let _ = fs::remove_file(&dst);
            }
            Ok(_) => continue,
            Err(_) => {}
        }
        std::os::unix::fs::symlink(entry.path(), &dst)
            .with_context(|| format!("linking {} into the run dir", entry.path().display()))?;
    }
    let dll = run_dir.join(install_as);
    fs::copy(payload, &dll)
        .with_context(|| format!("installing the payload as {}", dll.display()))?;
    Ok(run_dir)
}

fn slugify(text: &str) -> String {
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

fn which(name: &str) -> bool {
    env::var_os("PATH")
        .map(|paths| env::split_paths(&paths).any(|dir| dir.join(name).is_file()))
        .unwrap_or(false)
}

fn vulkan_icds() -> Vec<String> {
    let mut names = Vec::new();
    if let Ok(entries) = fs::read_dir("/usr/share/vulkan/icd.d") {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|x| x == "json") {
                names.push(
                    path.file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                );
            }
        }
    }
    names.sort();
    names
}
