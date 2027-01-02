/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Whether the computer has a touch screen, asked once at the start, for
//! `navigator.maxTouchPoints` (`docs/design/idle-and-touch.md`).

#[cfg(any(target_os = "android", target_env = "ohos"))]
pub(crate) fn present() -> bool {
    true
}

#[cfg(target_os = "windows")]
pub(crate) fn present() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, NID_EXTERNAL_TOUCH, NID_INTEGRATED_TOUCH, NID_READY, SM_DIGITIZER,
    };

    // SAFETY: a query without pointers.
    let digitizer = unsafe { GetSystemMetrics(SM_DIGITIZER) } as u32;
    digitizer & NID_READY != 0 && digitizer & (NID_INTEGRATED_TOUCH | NID_EXTERNAL_TOUCH) != 0
}

#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
pub(crate) fn present() -> bool {
    std::fs::read_to_string("/proc/bus/input/devices")
        .is_ok_and(|devices| any_touch_screen(&devices, usize::BITS))
}

#[cfg(not(any(
    target_os = "android",
    target_os = "windows",
    target_os = "linux",
    target_env = "ohos"
)))]
pub(crate) fn present() -> bool {
    false
}

/// Reads the kernel's list of input devices. A touch screen is a device that is touched where it
/// shows (`INPUT_PROP_DIRECT`) and that reports the places of fingers (`ABS_MT_POSITION_X`); a
/// touchpad has only the second. `word_bits` is the width of the numbers in the list.
#[cfg(any(test, all(target_os = "linux", not(target_env = "ohos"))))]
fn any_touch_screen(devices: &str, word_bits: u32) -> bool {
    const INPUT_PROP_DIRECT: u32 = 1;
    const ABS_MT_POSITION_X: u32 = 0x35;

    devices.split("\n\n").any(|device| {
        let has = |name: &str, bit: u32| {
            device
                .lines()
                .find_map(|line| line.strip_prefix("B: ")?.strip_prefix(name))
                // The words are written with the highest first.
                .and_then(|words| {
                    words
                        .split_whitespace()
                        .rev()
                        .nth((bit / word_bits) as usize)
                })
                .and_then(|word| u64::from_str_radix(word, 16).ok())
                .is_some_and(|word| word & (1 << (bit % word_bits)) != 0)
        };
        has("PROP=", INPUT_PROP_DIRECT) && has("ABS=", ABS_MT_POSITION_X)
    })
}

#[cfg(test)]
mod tests {
    use super::any_touch_screen;

    const TOUCHPAD: &str = "N: Name=\"pad\"\nB: PROP=5\nB: ABS=2e0800000000003\n";
    const SCREEN: &str = "N: Name=\"screen\"\nB: PROP=2\nB: ABS=260800000000003\n";
    const SCREEN_32_BIT: &str = "N: Name=\"screen\"\nB: PROP=2\nB: ABS=2608000 3\n";

    #[test]
    fn a_touch_screen_is_told_from_a_touchpad() {
        assert!(!any_touch_screen("", 64));
        assert!(!any_touch_screen(TOUCHPAD, 64));
        assert!(any_touch_screen(SCREEN, 64));
        assert!(any_touch_screen(&format!("{TOUCHPAD}\n{SCREEN}"), 64));
        assert!(any_touch_screen(SCREEN_32_BIT, 32));
    }

    #[test]
    fn what_one_device_has_does_not_count_for_another() {
        let direct = "N: Name=\"pen\"\nB: PROP=2\nB: ABS=3\n";
        assert!(!any_touch_screen(&format!("{direct}\n{TOUCHPAD}"), 64));
    }
}
