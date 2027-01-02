// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the operating system says about colours, which the window follows (issue #82,
//! `docs/design/ux/palette.md`, section 4).
//!
//! Only Windows has contrast themes that a program can read: `SystemParametersInfo` says whether
//! one is on, and `GetSysColor` gives the colours of the theme. A program is told when they
//! change by `WM_SETTINGCHANGE`, `WM_SYSCOLORCHANGE` and `WM_THEMECHANGED`, which the window of
//! Iced would have to be given a handler for; here the answer is asked for once a second instead,
//! which costs one call to the system and needs no change to Iced's window. A change of theme
//! shows within a second.
//!
//! On every other system there is nothing to read, and [`contrast`] says there is no theme on:
//! the high-contrast variant is used there only when it is asked for (`--colours high-contrast`).
//! Whether the person chose light or dark is read by Iced and handled in `app.rs`.

use crate::look::SystemColours;

/// The colours of the contrast theme that is on, or `None` if none is (or the system cannot say).
#[cfg(windows)]
pub fn contrast() -> Option<SystemColours> {
    use std::ffi::c_void;
    use std::mem::size_of;

    use windows::Win32::Graphics::Gdi::{
        COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_WINDOW, COLOR_WINDOWTEXT,
        GetSysColor,
    };
    use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };

    let mut state = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..HIGHCONTRASTW::default()
    };
    // SAFETY: `state` is a HIGHCONTRASTW whose size is in `cbSize`, as the call requires, and
    // it outlives the call.
    let asked = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            state.cbSize,
            Some((&mut state as *mut HIGHCONTRASTW).cast::<c_void>()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    if asked.is_err() || state.dwFlags.0 & HCF_HIGHCONTRASTON.0 == 0 {
        return None;
    }
    // A COLORREF is 0x00BBGGRR.
    let read = |index| {
        // SAFETY: `GetSysColor` takes an index and nothing else.
        let value = unsafe { GetSysColor(index) };
        [
            (value & 0xFF) as u8,
            ((value >> 8) & 0xFF) as u8,
            ((value >> 16) & 0xFF) as u8,
        ]
    };
    // The order of `look::SystemColour`.
    Some([
        read(COLOR_WINDOW),
        read(COLOR_WINDOWTEXT),
        read(COLOR_GRAYTEXT),
        read(COLOR_HIGHLIGHT),
        read(COLOR_HIGHLIGHTTEXT),
    ])
}

#[cfg(not(windows))]
pub fn contrast() -> Option<SystemColours> {
    None
}

/// Whether the system is set to show where the keyboard is at all times: Windows, "Underline
/// access keys" (`SPI_GETKEYBOARDCUES`), which programs are to read as "show focus marks without
/// waiting for a key". No other system that the window runs on says such a thing.
#[cfg(windows)]
pub fn keyboard_cues() -> bool {
    use std::ffi::c_void;

    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETKEYBOARDCUES, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };
    use windows::core::BOOL;

    let mut cues = BOOL(0);
    // SAFETY: `cues` is a BOOL, which is what this call writes, and it outlives the call.
    let asked = unsafe {
        SystemParametersInfoW(
            SPI_GETKEYBOARDCUES,
            0,
            Some((&mut cues as *mut BOOL).cast::<c_void>()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    asked.is_ok() && cues.as_bool()
}

#[cfg(not(windows))]
pub fn keyboard_cues() -> bool {
    false
}

/// Whether the system is set to show scroll bars at all times: Windows, "Always show scrollbars"
/// (`UISettings.AutoHideScrollBars` is off), with which the page's scroll bar is wide (rule SB10
/// of `docs/design/ux/scroll-bars.md`). No other system that the window runs on says such a thing.
#[cfg(windows)]
pub fn always_show_scroll_bars() -> bool {
    use windows::UI::ViewManagement::UISettings;

    UISettings::new()
        .and_then(|settings| settings.AutoHideScrollBars())
        .is_ok_and(|hidden| !hidden)
}

#[cfg(not(windows))]
pub fn always_show_scroll_bars() -> bool {
    false
}

/// Whether the system is set to show less motion, which the window's movements and the line that
/// moves while a page loads follow (`docs/design/ux/motion.md`). Only Windows says: `SystemParametersInfo`
/// tells whether animations in the client area are on. Elsewhere there is nothing to read, and
/// the answer is that the person has not asked for less motion. The setting `accessibility.motion`
/// asks for it everywhere. The setting `accessibility.motion_pages`, which tells
/// web pages, does not follow this: only a line at it says what the system asks.
#[cfg(windows)]
pub fn reduced_motion() -> bool {
    use std::ffi::c_void;

    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };
    use windows::core::BOOL;

    let mut animations = BOOL(1);
    // SAFETY: `animations` is a BOOL, which is what this call writes, and it outlives the call.
    let asked = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut animations as *mut BOOL).cast::<c_void>()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    asked.is_ok() && !animations.as_bool()
}

#[cfg(not(windows))]
pub fn reduced_motion() -> bool {
    false
}

/// What the system says now, each time it says something else: a contrast theme was switched on
/// or off, or changed to another, or [`keyboard_cues`], [`reduced_motion`] or
/// [`always_show_scroll_bars`] changed. It does not say the first thing it finds; the window asks
/// for that itself when it starts.
#[cfg(all(windows, feature = "window"))]
pub fn changes() -> impl iced::futures::Stream<Item = (Option<SystemColours>, bool, bool, bool)> {
    use std::time::Duration;

    use iced::futures::channel::mpsc;
    use iced::futures::{SinkExt, StreamExt};

    iced::stream::channel(4, async |mut output| {
        let (sender, mut receiver) = mpsc::unbounded();
        std::thread::spawn(move || {
            let read = || {
                (
                    contrast(),
                    keyboard_cues(),
                    reduced_motion(),
                    always_show_scroll_bars(),
                )
            };
            let mut last = read();
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let now = read();
                if now != last {
                    last = now;
                    if sender.unbounded_send(now).is_err() {
                        break;
                    }
                }
            }
        });
        while let Some(now) = receiver.next().await {
            if output.send(now).await.is_err() {
                break;
            }
        }
    })
}

#[cfg(test)]
mod tests {
    #[cfg(not(windows))]
    #[test]
    fn there_is_no_contrast_theme_to_read_off_windows() {
        assert_eq!(super::contrast(), None);
    }
}
