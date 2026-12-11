//! XInput stub for the Flatpak.
//!
//! The game imports `XINPUT1_3.dll`. When Wine reports a connected controller,
//! the game switches to its gamepad mode, where it stops reading both the
//! keyboard and the APM3 switches; Wine's XInput does not deliver that
//! controller's input (`winexinput`'s PnP handling is incomplete for it), so
//! every input path dies.
//!
//! This DLL loads in place of Wine's `xinput1_3` and always reports "no
//! controller connected", which keeps the game on the APM3 input path. The
//! controller is not lost: `apm3-hostd` reads it through SDL and sends it to
//! the payload as APM3 switches.
//!
//! Set `APM3_XINPUT=native` to use Wine's own XInput instead.

#![no_std]
#![allow(non_snake_case)]

use core::ffi::c_void;
use core::panic::PanicInfo;

/// `ERROR_DEVICE_NOT_CONNECTED`, the value XInput returns for an empty slot.
const NOT_CONNECTED: u32 = 1167;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {}
}

#[unsafe(no_mangle)]
pub extern "system" fn XInputGetState(_index: u32, _state: *mut c_void) -> u32 {
    NOT_CONNECTED
}

#[unsafe(no_mangle)]
pub extern "system" fn XInputSetState(_index: u32, _vibration: *mut c_void) -> u32 {
    NOT_CONNECTED
}

#[unsafe(no_mangle)]
pub extern "system" fn XInputGetCapabilities(
    _index: u32,
    _flags: u32,
    _caps: *mut c_void,
) -> u32 {
    NOT_CONNECTED
}

#[unsafe(no_mangle)]
pub extern "system" fn XInputGetBatteryInformation(
    _index: u32,
    _kind: u8,
    _battery: *mut c_void,
) -> u32 {
    NOT_CONNECTED
}

#[unsafe(no_mangle)]
pub extern "system" fn XInputGetKeystroke(
    _index: u32,
    _reserved: u32,
    _keystroke: *mut c_void,
) -> u32 {
    NOT_CONNECTED
}

#[unsafe(no_mangle)]
pub extern "system" fn XInputGetDSoundAudioDeviceGuids(
    _index: u32,
    _render: *mut c_void,
    _capture: *mut c_void,
) -> u32 {
    NOT_CONNECTED
}

#[unsafe(no_mangle)]
pub extern "system" fn XInputEnable(_enable: i32) {}

/// Ordinal 100 of XInput1_3/1_4: the undocumented "state including the guide
/// button". Some games import it by ordinal.
#[unsafe(no_mangle)]
pub extern "system" fn XInputGetStateEx(_index: u32, _state: *mut c_void) -> u32 {
    NOT_CONNECTED
}
