// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The file field whose dialog a page of a tab waits for (issue #2492). The engine gives the
//! page only the files at the paths that are answered here; the first process opens them.
//! A request that is dropped is answered as "nothing chosen".

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::Ordering;

use servo::FilePicker;

use super::Engine;
use super::select::ASKED;
use crate::file_request::{self, FileRequest};

/// The request of one tab, and whether the window has taken it to open the dialog.
#[derive(Default)]
pub(super) struct FilePickers {
    open: RefCell<Option<(u64, FilePicker, bool)>>,
}

impl FilePickers {
    /// A request whose dialog the window is opening, or has open, stays: what is chosen there
    /// is for it. The new one is dropped (as a double click on the field makes it).
    pub(super) fn show(&self, picker: FilePicker) {
        let mut open = self.open.borrow_mut();
        if matches!(*open, Some((_, _, true))) {
            return;
        }
        let number = ASKED.fetch_add(1, Ordering::Relaxed) + 1;
        *open = Some((number, picker, false));
    }

    /// Drops a request that the window has not taken: it was for a page that was on screen.
    pub(super) fn drop_untaken(&self) {
        let mut open = self.open.borrow_mut();
        if matches!(*open, Some((_, _, false))) {
            *open = None;
        }
    }

    pub(super) fn drop_all(&self) {
        *self.open.borrow_mut() = None;
    }
}

impl Engine {
    /// The request of the shown tab for a file, the first time it is asked for.
    pub fn take_file_request(&self) -> Option<FileRequest> {
        let mut open = self.view().shared.files.open.borrow_mut();
        let (number, picker, taken) = open.as_mut()?;
        if std::mem::replace(taken, true) {
            return None;
        }
        Some(FileRequest {
            number: *number,
            multiple: picker.allow_select_multiple(),
            folder: picker.select_directory(),
            kinds: file_request::kinds(
                picker
                    .filter_patterns()
                    .iter()
                    .map(|pattern| pattern.0.as_str()),
            ),
        })
    }

    /// Answers the request with this number, of whichever tab: with what the person chose, or
    /// with `None` if they chose nothing. Says whether there was such a request to answer.
    pub fn answer_files(&self, asked: u64, chosen: Option<Vec<PathBuf>>) -> bool {
        for view in &self.views {
            let mut open = view.shared.files.open.borrow_mut();
            if !open.as_ref().is_some_and(|(number, ..)| *number == asked) {
                continue;
            }
            let Some((_, mut picker, _)) = open.take() else {
                continue;
            };
            drop(open);
            match chosen {
                Some(paths) if !paths.is_empty() => {
                    picker.select(&paths);
                    picker.submit();
                },
                _ => picker.dismiss(),
            }
            return true;
        }
        false
    }
}
