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
    pub(super) fn show(&self, picker: FilePicker) {
        let number = ASKED.fetch_add(1, Ordering::Relaxed) + 1;
        *self.open.borrow_mut() = Some((number, picker, false));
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
    /// with `None` if they chose nothing.
    pub fn answer_files(&self, asked: u64, chosen: Option<Vec<PathBuf>>) {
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
            return;
        }
    }
}
