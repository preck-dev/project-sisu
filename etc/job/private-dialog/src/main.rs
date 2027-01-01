// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Opens the real file dialog of Windows over a window of its own, the private window's or the
//! ordinary one, types a name into it and presses its button: `probe private|ordinary <start>
//! <choice>`. It ends with 0 only if the dialog gave exactly the file that was typed. The choice
//! `odd` is a file of the start folder whose name is not valid UTF-16. Run by
//! `etc/job/private-dialog.sh`.

#[path = "../../../../preck/shell/src/private_dialog.rs"]
mod private_dialog;

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DispatchMessageW, EnumChildWindows, FindWindowW, GW_OWNER, GetClassNameW,
    GetDlgCtrlID, GetParent, GetWindow, IDOK, IsWindow, MSG, PM_REMOVE, PeekMessageW, PostMessageW,
    SendMessageW, TranslateMessage, WINDOW_EX_STYLE, WM_COMMAND, WM_SETTEXT, WS_OVERLAPPEDWINDOW,
    WS_VISIBLE,
};
use windows::core::{BOOL, HSTRING, PCWSTR, w};

const TITLE: &str = "Probe of the file dialog";

fn class(window: HWND) -> String {
    let mut name = [0u16; 64];
    let length = unsafe { GetClassNameW(window, &mut name) } as usize;
    String::from_utf16_lossy(&name[..length])
}

/// The field for the name: the edit of the combo box.
unsafe extern "system" fn name_field(window: HWND, found: LPARAM) -> BOOL {
    if class(window) == "Edit" {
        let parent = unsafe { GetParent(window) }.unwrap_or_default();
        if class(parent) == "ComboBox" || unsafe { GetDlgCtrlID(window) } == 1152 {
            unsafe { *(found.0 as *mut HWND) = window };
            return false.into();
        }
    }
    true.into()
}

fn drive(choice: HSTRING, owner: isize) {
    let title = HSTRING::from(TITLE);
    let mut dialog = HWND::default();
    for _ in 0..200 {
        thread::sleep(Duration::from_millis(100));
        if let Ok(found) = unsafe { FindWindowW(w!("#32770"), PCWSTR(title.as_ptr())) } {
            dialog = found;
            break;
        }
    }
    assert!(!dialog.is_invalid(), "no dialog");
    thread::sleep(Duration::from_secs(3));
    let owned_by = unsafe { GetWindow(dialog, GW_OWNER) }.unwrap_or_default();
    assert_eq!(owned_by.0 as isize, owner, "not the owner's dialog");
    let mut field = HWND::default();
    unsafe {
        let _ = EnumChildWindows(
            Some(dialog),
            Some(name_field),
            LPARAM(&raw mut field as isize),
        );
    }
    assert!(!field.is_invalid(), "no field for the name");
    for _ in 0..10 {
        unsafe {
            SendMessageW(
                field,
                WM_SETTEXT,
                None,
                Some(LPARAM(choice.as_ptr() as isize)),
            );
            let _ = PostMessageW(Some(dialog), WM_COMMAND, WPARAM(IDOK.0 as usize), LPARAM(0));
        }
        thread::sleep(Duration::from_secs(2));
        if !unsafe { IsWindow(Some(dialog)) }.as_bool() {
            return;
        }
    }
    panic!("the dialog stayed open");
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mode = args.next().expect("a mode");
    let start = PathBuf::from(args.next().expect("a start folder"));
    let typed = args.next().expect("a choice");
    let (choice, expected) = if typed == "odd" {
        let mut name: Vec<u16> = "odd-".encode_utf16().collect();
        name.push(0xd800);
        name.extend(".txt".encode_utf16());
        let path = start.join(OsString::from_wide(&name));
        std::fs::write(&path, "4").expect("the odd file");
        let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        (HSTRING::from_wide(&wide), path)
    } else {
        // A bare name is a file of the start folder.
        (HSTRING::from(typed.as_str()), start.join(&typed))
    };

    // The window that the dialog belongs to, on this thread, which answers its messages while
    // the dialog is on another one, as in the browser.
    let owner = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            w!("owner"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            0,
            0,
            800,
            600,
            None,
            None,
            None,
            None,
        )
    }
    .expect("the owner window")
    .0 as isize;

    // A driver that fails ends the program, which would else wait for ever.
    thread::spawn(move || {
        if std::panic::catch_unwind(|| drive(choice, owner)).is_err() {
            std::process::exit(2);
        }
    });
    let shown = thread::spawn(move || {
        if mode == "ordinary" {
            // SAFETY: the window lives until the program ends.
            let parent = Owner(owner);
            rfd::FileDialog::new()
                .set_title(TITLE)
                .set_parent(&parent)
                .pick_file()
                .map(|file| vec![file])
        } else {
            private_dialog::choose(&private_dialog::Ask {
                title: TITLE.to_owned(),
                owner: Some(owner),
                filters: vec![("All files".to_owned(), "*.*".to_owned())],
                multiple: false,
                folder: false,
                start,
            })
        }
    });
    while !shown.is_finished() {
        let mut message = MSG::default();
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        thread::sleep(Duration::from_millis(10));
    }
    let chosen = shown.join().expect("the dialog's thread");
    println!("CHOSEN: {chosen:?}, expected {expected:?}");
    // Windows spells the temporary folder short or long: the files are compared.
    let same = chosen.is_some_and(|chosen| {
        chosen.len() == 1 &&
            std::fs::canonicalize(&chosen[0]).ok() == std::fs::canonicalize(&expected).ok()
    });
    std::process::exit(if same { 0 } else { 1 });
}

/// The owner, as `rfd` takes it.
struct Owner(isize);

impl raw_window_handle::HasWindowHandle for Owner {
    fn window_handle(
        &self,
    ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        let handle = raw_window_handle::Win32WindowHandle::new(
            std::num::NonZeroIsize::new(self.0).expect("a window"),
        );
        // SAFETY: the window lives until the program ends.
        Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(handle.into()) })
    }
}

impl raw_window_handle::HasDisplayHandle for Owner {
    fn display_handle(
        &self,
    ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        Ok(raw_window_handle::DisplayHandle::windows())
    }
}
