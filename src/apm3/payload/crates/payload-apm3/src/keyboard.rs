//! Windows keyboard -> APM3 switches.
//!
//! For hosts where the launcher cannot read /dev/input (VMs, sandboxes). The game
//! window has the focus, so Wine delivers the keys to GetAsyncKeyState.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use wal_payload_common::log;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    keybd_event, KEYEVENTF_KEYUP, VK_MENU, VK_RETURN,
};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, CallNextHookEx, EnumWindows, GetForegroundWindow, GetMessageW,
    GetWindowLongW, GetWindowRect, GetWindowThreadProcessId, IsWindow, IsWindowVisible,
    KBDLLHOOKSTRUCT, MSG, PostMessageW, SetForegroundWindow, SetWindowLongW, SetWindowPos,
    SetWindowsHookExW, ShowWindow, UnhookWindowsHookEx, GWL_EXSTYLE, GWL_STYLE, HWND_TOP,
    SWP_FRAMECHANGED, SWP_NOZORDER, SWP_SHOWWINDOW, SW_RESTORE, WH_KEYBOARD_LL, WM_CLOSE,
    WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP, WS_CAPTION, WS_MAXIMIZEBOX, WS_MINIMIZEBOX,
    WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
};
use windows_sys::Win32::System::Threading::GetCurrentProcessId;

pub(crate) static ENABLED: AtomicBool = AtomicBool::new(true);
static F11: AtomicBool = AtomicBool::new(false);
/// The game's window as seen on the last toggle. Wine's foreground window can
/// change when the window is resized, so the first one found is kept.
static WINDOW: AtomicUsize = AtomicUsize::new(0);
static F8: AtomicBool = AtomicBool::new(false);
static ESC: AtomicBool = AtomicBool::new(false);
static P_AS_ENTER: AtomicBool = AtomicBool::new(false);
/// The pad's start/menu button arrives as virtual input 20 from `hostd`.
static PAD_PAUSE: AtomicBool = AtomicBool::new(false);
static PAD_PAUSE_DOWN: AtomicBool = AtomicBool::new(false);
/// Physical scan codes held, as two 64-bit masks. They are independent of the
/// Windows keyboard layout, which Wine's Wayland driver may fail to map.
static SCAN_LOW: AtomicU64 = AtomicU64::new(0);
static SCAN_HIGH: AtomicU64 = AtomicU64::new(0);
/// `WAL_APM3_INPUT_TRACE=1`: log focus transitions (foreground PID vs game PID)
/// and every change of the APM3 switches the payload produces.
static TRACE: AtomicBool = AtomicBool::new(false);
static LAST_FOCUS: AtomicBool = AtomicBool::new(true);
static LAST_BITS: AtomicU32 = AtomicU32::new(0);

#[link(name = "user32")]
unsafe extern "system" {
    fn GetAsyncKeyState(vkey: i32) -> i16;
}

fn down(vk: i32) -> bool {
    (unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000) != 0
}

fn set_scan(scan: u16, down: bool) {
    let bit = 1u64 << (scan & 63);
    let mask = if scan < 64 { &SCAN_LOW } else { &SCAN_HIGH };
    if down {
        mask.fetch_or(bit, Ordering::Relaxed);
    } else {
        mask.fetch_and(!bit, Ordering::Relaxed);
    }
}

fn scan_down(scan: u16) -> bool {
    let bit = 1u64 << (scan & 63);
    let mask = if scan < 64 { &SCAN_LOW } else { &SCAN_HIGH };
    mask.load(Ordering::Relaxed) & bit != 0
}

/// Low-level keyboard hook: the scan code arrives even when Wine cannot map
/// the non-US layout to a virtual key (special keys work, the letters do not).
unsafe extern "system" fn keyboard_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let info = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        let message = wparam as u32;
        let down = message == WM_KEYDOWN || message == WM_SYSKEYDOWN;
        let up = message == WM_KEYUP || message == WM_SYSKEYUP;
        if down || up {
            set_scan(info.scanCode as u16, down);
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

/// Unity's own fullscreen toggle. Its window/swapchain state cannot be changed
/// from outside (it resets the window on the next frame), so F11 presses
/// Alt+Enter and lets the player do it.
unsafe fn alt_enter() {
    unsafe {
        keybd_event(VK_MENU as u8, 0, 0, 0);
        keybd_event(VK_RETURN as u8, 0, 0, 0);
        keybd_event(VK_RETURN as u8, 0, KEYEVENTF_KEYUP, 0);
        keybd_event(VK_MENU as u8, 0, KEYEVENTF_KEYUP, 0);
    }
}

/// P and Pause act as Enter. Some games handle Enter in their own window
/// procedure and never read the APM3 start switch, so a dedicated thread turns
/// them into a synthetic Enter even when the game does not call `switches()`.
pub(crate) fn start() {
    TRACE.store(
        std::env::var("WAL_APM3_INPUT_TRACE").is_ok_and(|v| v.trim() == "1"),
        Ordering::Relaxed,
    );
    // Wine's Wayland driver can fail to map a non-US layout to virtual keys:
    // special keys work but the letters and arrows do not. The low-level hook
    // still receives the physical scan code, so the switches are read from
    // those.
    std::thread::spawn(|| {
        let hook = unsafe {
            SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), std::ptr::null_mut(), 0)
        };
        if hook.is_null() {
            log!("keyboard: low-level hook not installed");
            return;
        }
        log!("keyboard: low-level hook installed");
        let mut message: MSG = unsafe { std::mem::zeroed() };
        while unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) } > 0 {}
        unsafe { UnhookWindowsHookEx(hook) };
    });
    // Connecting a controller (or another app, such as a VM frontend) can take
    // the focus from the game window. Wine then stops updating
    // GetAsyncKeyState and every key, including the gameplay keys, is lost.
    // Keep the game's own window in front during startup.
    // `WAL_APM3_FOCUS_KEEP=1` keeps restoring focus for the whole session
    // (a pad hotplug can take it away long after startup). Off by default:
    // normally the player is free to alt-tab.
    let keep = std::env::var("WAL_APM3_FOCUS_KEEP").is_ok_and(|v| v.trim() == "1");
    std::thread::spawn(move || {
        let mut attempts = 0usize;
        while keep || attempts < 20 {
            attempts += 1;
            std::thread::sleep(Duration::from_millis(500));
            if !game_focused() && focus_game_window() {
                log!("apm3: focus restored");
            }
        }
    });
    std::thread::spawn(|| loop {
        poll_pause_as_enter();
        std::thread::sleep(Duration::from_millis(10));
    });
}

static FOUND: AtomicUsize = AtomicUsize::new(0);

unsafe extern "system" fn find_game_window(hwnd: HWND, _lparam: LPARAM) -> i32 {
    let mut process = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut process) };
    if process == unsafe { GetCurrentProcessId() } && unsafe { IsWindowVisible(hwnd) } != 0 {
        FOUND.store(hwnd as usize, Ordering::Relaxed);
        return 0;
    }
    1
}

/// Put the game's visible top-level window in front.
fn focus_game_window() -> bool {
    FOUND.store(0, Ordering::Relaxed);
    unsafe { EnumWindows(Some(find_game_window), 0) };
    let hwnd = FOUND.load(Ordering::Relaxed) as HWND;
    if hwnd.is_null() {
        return false;
    }
    WINDOW.store(hwnd as usize, Ordering::Relaxed);
    unsafe {
        ShowWindow(hwnd, SW_RESTORE);
        SetForegroundWindow(hwnd);
    }
    true
}

unsafe fn foreground_pid() -> u32 {
    let window = unsafe { GetForegroundWindow() };
    if window.is_null() {
        return 0;
    }
    let mut process = 0u32;
    unsafe { GetWindowThreadProcessId(window, &mut process) };
    process
}

fn game_focused() -> bool {
    unsafe { foreground_pid() == GetCurrentProcessId() }
}

fn poll_pause_as_enter() {
    if !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    let pressed = down(0x50) || down(0x13);
    if pressed {
        if game_focused() && !P_AS_ENTER.swap(true, Ordering::Relaxed) {
            log!("apm3: P/Pause -> Enter");
            unsafe { keybd_event(VK_RETURN as u8, 0, 0, 0) };
        }
    } else if P_AS_ENTER.swap(false, Ordering::Relaxed) {
        unsafe { keybd_event(VK_RETURN as u8, 0, KEYEVENTF_KEYUP, 0) };
    }

    // The pad's start/menu button: press the game's P/Pause key. That key is
    // picked up by the same P -> Enter helper above, which is how the keyboard
    // pause input reaches these games.
    let pad = PAD_PAUSE.load(Ordering::Relaxed);
    if pad && !PAD_PAUSE_DOWN.swap(true, Ordering::Relaxed) {
        log!("apm3: gamepad pause -> P");
        unsafe { keybd_event(0x50, 0, 0, 0) };
    } else if !pad && PAD_PAUSE_DOWN.swap(false, Ordering::Relaxed) {
        unsafe { keybd_event(0x50, 0, KEYEVENTF_KEYUP, 0) };
    }
}

pub(crate) fn set_pad_pause(on: bool) {
    PAD_PAUSE.store(on, Ordering::Relaxed);
}

pub(crate) fn switches() -> u32 {
    if !ENABLED.load(Ordering::Relaxed) {
        return 0;
    }
    // A key-up can be lost when another window takes the focus: do not leave a
    // switch stuck down. The trace tells us whether a hot-plugged controller
    // takes the focus away from the game window (the two-input blackout).
    let focused = game_focused();
    if TRACE.load(Ordering::Relaxed) {
        if LAST_FOCUS.swap(focused, Ordering::Relaxed) != focused {
            log!(
                "apm3: focus {} (foreground pid {}, game pid {})",
                if focused { "gained" } else { "lost" },
                unsafe { foreground_pid() },
                unsafe { GetCurrentProcessId() }
            );
        }
    }
    if !focused {
        SCAN_LOW.store(0, Ordering::Relaxed);
        SCAN_HIGH.store(0, Ordering::Relaxed);
    }
    // One owner for the gameplay switches: the physical scan codes (set 1).
    // Wine's Wayland driver may not translate a non-US layout to virtual keys;
    // the scan codes are the same on every layout. `down()` (GetAsyncKeyState)
    // stays only for the fixed virtual keys below (F8/F11/ESC, P/Pause) and
    // for the synthetic Enter: it must not be a second owner of these switches.
    let mut bits = 0u32;
    let scan_map: [(u16, u32); 22] = [
        (0x48, 2),  // Up
        (0x11, 2),  // W
        (0x50, 3),  // Down
        (0x1F, 3),  // S
        (0x4B, 4),  // Left
        (0x1E, 4),  // A
        (0x4D, 5),  // Right
        (0x20, 5),  // D
        (0x2C, 7),  // Z
        (0x24, 7),  // J
        (0x2D, 8),  // X
        (0x25, 8),  // K
        (0x2E, 9),  // C
        (0x26, 9),  // L
        (0x2F, 10), // V
        (0x17, 10), // I
        (0x1C, 6),  // Enter: start
        (0x19, 6),  // P: start/pause
        (0x45, 6),  // Pause: start/pause
        (0x06, 16), // 5: coin
        (0x07, 1),  // 6: service
        (0x0F, 0),  // Tab: test
    ];
    for (scan, id) in scan_map {
        if scan_down(scan) {
            bits |= 1 << id;
        }
    }
    if TRACE.load(Ordering::Relaxed) && LAST_BITS.swap(bits, Ordering::Relaxed) != bits {
        log!("apm3: switches {bits:#06x}");
    }
    bits
}


/// F11 toggles between a small window (70% of the monitor, 16:9, centered on
/// it) and borderless fullscreen.
pub(crate) fn poll_window_toggle() {
    if !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    let f11 = down(0x7A); // VK_F11
    if f11 && !F11.swap(true, Ordering::Relaxed) {
        if std::env::var("WAL_APM3_F11").is_ok_and(|v| v.eq_ignore_ascii_case("alt-enter")) {
            let window = unsafe { game_window() };
            let was_fullscreen = !window.is_null() && unsafe { is_fullscreen(window) };
            unsafe { alt_enter() };
            log!("apm3: F11 -> Alt+Enter (the game's own fullscreen toggle)");
            if was_fullscreen && !window.is_null() {
                let address = window as usize;
                std::thread::spawn(move || unsafe {
                    let window = address as HWND;
                    let mut applied = false;
                    for _ in 0..12 {
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        if IsWindow(window) == 0 {
                            return;
                        }
                        if !is_fullscreen(window) {
                            apply_windowed(window);
                            applied = true;
                            break;
                        }
                    }
                    if !applied {
                        // Alt+Enter did not shrink the window: force it anyway
                        apply_windowed(window);
                    }
                    // Unity may re-style the window once more after its own toggle
                    std::thread::sleep(std::time::Duration::from_millis(300));
                    if IsWindow(window) != 0 && !is_fullscreen(window) {
                        apply_windowed(window);
                        log!("apm3: F11: decorations applied after Alt+Enter");
                    }
                });
            }
        } else {
            unsafe { toggle_window() };
        }
    } else if !f11 {
        F11.store(false, Ordering::Relaxed);
    }

    // no ESC on a cabinet: closing the game with it is the player's way out
    let esc = down(0x1B); // VK_ESCAPE
    if esc && !ESC.swap(true, Ordering::Relaxed) {
        let window = unsafe { game_window() };
        if !window.is_null() {
            unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
            log!("apm3: ESC: closing the game");
        }
    } else if !esc {
        ESC.store(false, Ordering::Relaxed);
    }

    let f8 = down(0x77); // VK_F8
    if f8 && !F8.swap(true, Ordering::Relaxed) {
        if wal_payload_common::nobezel::feature() {
            crate::display::next();
        }
    } else if !f8 {
        F8.store(false, Ordering::Relaxed);
    }
}

/// The decorated style of a game window: a normal, resizable, closable window.
fn decorated_style(style: u32) -> u32 {
    (style & !WS_POPUP)
        | WS_CAPTION
        | WS_SYSMENU
        | WS_MINIMIZEBOX
        | WS_MAXIMIZEBOX
        | WS_THICKFRAME
}

/// The borderless style: the whole window is the game's picture.
fn bare_style(style: u32) -> u32 {
    (style & !(WS_CAPTION | WS_THICKFRAME | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX))
        | WS_POPUP
}

/// The window's monitor: monitor rect `(x, y, w, h)` and work area `(x, y, w, h)`.
unsafe fn monitor_rect(window: HWND) -> Option<(i32, i32, i32, i32, i32, i32, i32, i32)> {
    let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
    let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return None;
    }
    let m = info.rcMonitor;
    let w = info.rcWork;
    Some((
        m.left,
        m.top,
        m.right - m.left,
        m.bottom - m.top,
        w.left,
        w.top,
        w.right - w.left,
        w.bottom - w.top,
    ))
}

pub(crate) unsafe fn game_window() -> HWND {
    let saved = WINDOW.load(Ordering::Relaxed) as HWND;
    if !saved.is_null() && IsWindow(saved) != 0 {
        return saved;
    }
    let foreground = GetForegroundWindow();
    if !foreground.is_null() && IsWindowVisible(foreground) != 0 {
        WINDOW.store(foreground as usize, Ordering::Relaxed);
    }
    foreground
}

/// Whether the window covers its monitor (the game's fullscreen mode).
unsafe fn is_fullscreen(window: HWND) -> bool {
    let Some((_mx, _my, mon_w, mon_h, _wx, _wy, _ww, _wh)) = (unsafe { monitor_rect(window) }) else {
        return false;
    };
    let mut rect = RECT::default();
    if unsafe { GetWindowRect(window, &mut rect) } == 0 {
        return false;
    }
    rect.right - rect.left >= mon_w - 8 && rect.bottom - rect.top >= mon_h - 8
}

/// A decorated, centered 70% 16:9 window (F11's windowed side).
unsafe fn apply_windowed(window: HWND) {
    let Some((mon_x, mon_y, mon_w, mon_h, _work_x, _work_y, _work_w, _work_h)) =
        (unsafe { monitor_rect(window) })
    else {
        log!("apm3: F11: no monitor info");
        return;
    };
    let style = unsafe { GetWindowLongW(window, GWL_STYLE) } as u32;
    let exstyle = unsafe { GetWindowLongW(window, GWL_EXSTYLE) } as u32;
    let decorated = std::env::var("WAL_APM3_F11_DECORATIONS").map(|v| v.trim() != "0").unwrap_or(true);
    // 70% of the monitor, not of the work area: the window is centered on the
    // screen itself, so a panel or dock on one edge does not push it aside.
    let mut width = mon_w * 70 / 100;
    let mut height = width * 9 / 16;
    if height > mon_h * 70 / 100 {
        height = mon_h * 70 / 100;
        width = height * 16 / 9;
    }
    let new_style = if decorated {
        decorated_style(style)
    } else {
        bare_style(style)
    };
    let mut frame = RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: height,
    };
    unsafe { AdjustWindowRectEx(&mut frame, new_style, 0, exstyle) };
    let outer_w = frame.right - frame.left;
    let outer_h = frame.bottom - frame.top;
    let x = mon_x + (mon_w - outer_w) / 2;
    let y = mon_y + (mon_h - outer_h) / 2;
    if new_style != style {
        unsafe { SetWindowLongW(window, GWL_STYLE, new_style as i32) };
    }
    unsafe { ShowWindow(window, SW_RESTORE) };
    unsafe {
        SetWindowPos(
            window,
            HWND_TOP,
            x,
            y,
            outer_w,
            outer_h,
            SWP_NOZORDER | SWP_SHOWWINDOW | SWP_FRAMECHANGED,
        )
    };
    wal_payload_common::screenshot::set_windowed(true);
    log!(
        "apm3: F11 window {width}x{height} (outer {outer_w}x{outer_h}, decorations {decorated})"
    );
}

unsafe fn toggle_window() {
    let window = game_window();
    if window.is_null() {
        log!("apm3: F11: no game window");
        return;
    }
    // The whole monitor, not the work area: a window that exactly fills the work
    // area (a panel above) is what the compositor treats as maximized, and coming
    // back from it plays an unmaximize animation (the window sliding in from the
    // corner).
    let Some((mon_x, mon_y, mon_w, mon_h, _work_x, _work_y, _work_w, _work_h)) =
        (unsafe { monitor_rect(window) })
    else {
        log!("apm3: F11: no monitor info");
        return;
    };
    let fullscreen = unsafe { is_fullscreen(window) };
    let style = unsafe { GetWindowLongW(window, GWL_STYLE) } as u32;

    if fullscreen {
        // windowed: a 70% 16:9 client area, centered on the work area
        unsafe { apply_windowed(window) };
    } else {
        // fullscreen: no decorations, the whole monitor
        let new_style = bare_style(style);
        if new_style != style {
            SetWindowLongW(window, GWL_STYLE, new_style as i32);
        }
        SetWindowPos(
            window,
            HWND_TOP,
            mon_x,
            mon_y,
            mon_w,
            mon_h,
            SWP_NOZORDER | SWP_SHOWWINDOW | SWP_FRAMECHANGED,
        );
        wal_payload_common::screenshot::set_windowed(false);
        log!("apm3: F11 fullscreen {mon_w}x{mon_h} at {mon_x},{mon_y}");
    }
}
