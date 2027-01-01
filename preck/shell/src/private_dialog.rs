// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Windows' file window for a private window (issue #2492). The crate that opens it for an
//! ordinary window cannot say that the system is to keep nothing of it: here the chosen file
//! is not added to the recent items, and the dialog has an identity of its own, whose kept
//! state (the last folder) is cleared before and after. It needs only the `windows` crate.

use std::ffi::{OsString, c_void};
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_ALLOWMULTISELECT, FOS_DONTADDTORECENT, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS,
    FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
};
use windows::core::{GUID, HSTRING, PCWSTR, Result};

/// The identity under which the dialog of private windows keeps its state.
const PRIVATE: GUID = GUID::from_u128(0x6f1d9c52_3b7e_4a81_9e0c_2d5a7b1c84f3);

/// What the dialog asks for.
pub struct Ask {
    pub title: String,
    /// The handle of the window that the dialog belongs to.
    pub owner: Option<isize>,
    /// Each filter's name and its patterns, as `*.png;*.jpg`.
    pub filters: Vec<(String, String)>,
    pub multiple: bool,
    pub folder: bool,
    /// The folder it opens in, whatever was chosen before.
    pub start: PathBuf,
}

/// Shows the dialog and waits for it. `None` if nothing was chosen, or it could not be shown:
/// never the ordinary dialog in its place. Blocks, so it is called on a thread of its own.
pub fn choose(ask: &Ask) -> Option<Vec<PathBuf>> {
    // SAFETY: this thread is the caller's own for the dialog; the call is paired below.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
        .ok()
        .ok()?;
    // The error is dropped here too: it can hold a COM object of its own (`IErrorInfo`).
    let chosen = show(ask).ok();
    // SAFETY: every COM object of `show` is gone, and the initialising above succeeded.
    unsafe { CoUninitialize() };
    chosen
}

fn show(ask: &Ask) -> Result<Vec<PathBuf>> {
    // SAFETY: COM is initialised on this thread.
    let dialog: IFileOpenDialog =
        unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }?;
    let mut options = FOS_DONTADDTORECENT | FOS_FORCEFILESYSTEM;
    if ask.folder {
        options |= FOS_PICKFOLDERS;
    } else if ask.multiple {
        options |= FOS_ALLOWMULTISELECT;
    }
    // SAFETY: calls on the dialog made above, with values that live through each call.
    unsafe {
        // Without these three the system would keep something: then there is no dialog.
        dialog.SetOptions(dialog.GetOptions()? | options)?;
        dialog.SetClientGuid(&PRIVATE)?;
        // Fails when nothing was kept, which is the usual case.
        let _ = dialog.ClearClientData();
        dialog.SetTitle(&HSTRING::from(ask.title.as_str()))?;
    }
    if let Ok(start) = item(&ask.start) {
        // SAFETY: `start` is a shell item made just now.
        unsafe { dialog.SetFolder(&start) }?;
    }
    let texts: Vec<(HSTRING, HSTRING)> = ask
        .filters
        .iter()
        .map(|(name, patterns)| (name.into(), patterns.into()))
        .collect();
    if !ask.folder && !texts.is_empty() {
        let filters: Vec<COMDLG_FILTERSPEC> = texts
            .iter()
            .map(|(name, patterns)| COMDLG_FILTERSPEC {
                pszName: PCWSTR(name.as_ptr()),
                pszSpec: PCWSTR(patterns.as_ptr()),
            })
            .collect();
        // SAFETY: `texts` holds the strings that `filters` points into, past this call.
        unsafe { dialog.SetFileTypes(&filters) }?;
    }
    let owner = ask.owner.map(|handle| HWND(handle as *mut c_void));
    // SAFETY: the owner is a window of this program, or none.
    let shown = unsafe { dialog.Show(owner) };
    // What the dialog kept as it closed goes too.
    // SAFETY: as above.
    let _ = unsafe { dialog.ClearClientData() };
    shown?;
    // SAFETY: the dialog was closed with a choice.
    let results = unsafe { dialog.GetResults() }?;
    let mut chosen = Vec::new();
    // SAFETY: the index is below the count, and the name is freed once, after it is copied.
    unsafe {
        for index in 0..results.GetCount()? {
            let name = results
                .GetItemAt(index)?
                .GetDisplayName(SIGDN_FILESYSPATH)?;
            // A name that is not valid UTF-16 is a file all the same.
            let path = OsString::from_wide(name.as_wide());
            CoTaskMemFree(Some(name.0 as *const c_void));
            chosen.push(PathBuf::from(path));
        }
    }
    Ok(chosen)
}

fn item(path: &Path) -> Result<IShellItem> {
    // SAFETY: the string lives through the call.
    unsafe { SHCreateItemFromParsingName(&HSTRING::from(path), None) }
}
