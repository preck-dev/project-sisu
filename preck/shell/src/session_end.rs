// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Windows ends a program whose window is open when the person signs out or shuts the computer
//! down, and nothing of the program runs afterwards. This takes the mark of `card_mark.rs` away
//! then: such an end says nothing about the card. All the `unsafe` code of it is in this file.

#![allow(unsafe_code)]

use std::path::PathBuf;
use std::sync::OnceLock;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, MSG, RegisterClassW,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_ENDSESSION, WNDCLASSW,
};
use windows::core::w;

static FILE: OnceLock<PathBuf> = OnceLock::new();

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // With 0 the session goes on after all.
    if message == WM_ENDSESSION && wparam.0 != 0 {
        if let Some(file) = FILE.get() {
            crate::card_mark::remove(file);
        }
        return LRESULT(0);
    }
    // SAFETY: the arguments are the ones that Windows gave.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

/// Removes `file` when the Windows session ends. Call it once.
pub fn remove_at_the_end_of_the_session(file: PathBuf) {
    if FILE.set(file).is_err() {
        return;
    }
    // Windows asks the thread that made a window: one of its own, which only waits.
    std::thread::spawn(|| {
        // SAFETY: the class and the window are made and served on this thread; the procedure
        // is a function of the program, and the name is a constant.
        unsafe {
            let class = w!("PreckSessionEnd");
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(procedure),
                lpszClassName: class,
                ..Default::default()
            });
            // Never shown, and a window of the top level: a message-only one is not told.
            if let Err(error) = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                w!(""),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            ) {
                eprintln!("preck-shell: the end of the session is not heard: {error}");
                return;
            }
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).0 > 0 {
                DispatchMessageW(&message);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SendMessageW};
    use windows::core::PCWSTR;

    use super::*;

    #[test]
    fn the_end_of_the_session_takes_the_file_away() {
        let folder = tempfile::tempdir().expect("a folder");
        let file = folder.path().join("mark");
        std::fs::write(&file, b"").expect("a file");
        remove_at_the_end_of_the_session(file.clone());
        // SAFETY: the name is a constant.
        let find = || unsafe { FindWindowW(w!("PreckSessionEnd"), PCWSTR::null()) };
        let asked = std::time::Instant::now();
        let window = loop {
            if let Ok(window) = find() {
                break window;
            }
            assert!(asked.elapsed().as_secs() < 10, "no window");
            std::thread::yield_now();
        };
        // SAFETY: a message to a window of ours, with no pointer in it.
        unsafe { SendMessageW(window, WM_ENDSESSION, Some(WPARAM(0)), Some(LPARAM(0))) };
        assert!(file.is_file(), "the session goes on");
        // SAFETY: as above.
        unsafe { SendMessageW(window, WM_ENDSESSION, Some(WPARAM(1)), Some(LPARAM(0))) };
        assert!(!file.exists());
    }
}
