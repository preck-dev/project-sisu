// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The system's file window for a page's file field (issue #2492).

use std::path::PathBuf;

use super::*;
use crate::file_request::FileRequest;
use crate::strings::page_menu as words;

/// What the person chose: files, or nothing.
async fn choose(dialog: rfd::FileDialog, multiple: bool, folder: bool) -> Option<Vec<PathBuf>> {
    let (send, wait) = iced::futures::channel::oneshot::channel();
    // The system's window blocks its thread until it is closed.
    std::thread::spawn(move || {
        let chosen = match (folder, multiple) {
            (true, _) => dialog.pick_folder().map(|folder| vec![folder]),
            (false, true) => dialog.pick_files(),
            (false, false) => dialog.pick_file().map(|file| vec![file]),
        };
        let _ = send.send(chosen);
    });
    wait.await.ok().flatten()
}

impl App {
    /// Opens the system's window for the file that the shown page asks for.
    pub(super) fn follow_files(&mut self) -> Task<Message> {
        let Some(request) = self.engine.as_ref().and_then(Engine::take_file_request) else {
            return Task::none();
        };
        self.ask_for_files(request)
    }

    /// One window at a time, and only for the page that is on screen: any other request is
    /// answered with nothing.
    pub(super) fn ask_for_files(&mut self, request: FileRequest) -> Task<Message> {
        let number = request.number;
        let Some(id) = self.access.window else {
            self.answer_files(number, None);
            return Task::none();
        };
        if self.file_dialog.is_some() || self.tabs.active().content != Content::Web {
            self.answer_files(number, None);
            return Task::none();
        }
        self.file_dialog = Some(number);
        let (multiple, folder) = (request.multiple, request.folder);
        window::run(id, move |parent| {
            let mut dialog = rfd::FileDialog::new()
                .set_title(request.title())
                .set_parent(parent);
            if !folder && !request.kinds.is_empty() {
                dialog = dialog
                    .add_filter(words::PAGE_KINDS, &request.kinds)
                    .add_filter(words::ALL_FILES, &["*"]);
            }
            dialog
        })
        .then(move |dialog| {
            Task::perform(choose(dialog, multiple, folder), move |chosen| {
                Message::FilesChosen(number, chosen)
            })
        })
    }

    pub(super) fn files_chosen(
        &mut self,
        number: u64,
        chosen: Option<Vec<PathBuf>>,
    ) -> Task<Message> {
        if self.file_dialog == Some(number) {
            self.file_dialog = None;
        }
        self.answer_files(number, chosen);
        Task::none()
    }

    fn answer_files(&self, number: u64, chosen: Option<Vec<PathBuf>>) {
        if let Some(engine) = &self.engine {
            engine.answer_files(number, chosen);
        }
    }
}
