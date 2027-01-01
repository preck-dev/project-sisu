// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The system's colour dialog for a page's colour field (issue #2684), which only Windows has.
//! Elsewhere the window's own box asks (`app/page_message.rs`).

use super::*;

impl App {
    /// Opens the system's dialog for the colour that the shown page asks for: one system window
    /// at a time, and only for a page that is on screen.
    #[cfg(windows)]
    pub(super) fn follow_colour(&mut self) -> Task<Message> {
        use iced::window::raw_window_handle::RawWindowHandle;

        let Some((number, current)) = self.engine.as_ref().and_then(Engine::take_colour_request)
        else {
            return Task::none();
        };
        let Some(id) = self.access.window else {
            return self.colour_chosen(number, None);
        };
        if self.file_dialog.is_some() || self.tabs.active().content != Content::Web {
            return self.colour_chosen(number, None);
        }
        self.file_dialog = Some(number);
        window::run(id, |parent| {
            match parent.window_handle().map(|handle| handle.as_raw()) {
                Ok(RawWindowHandle::Win32(handle)) => Some(handle.hwnd.get()),
                _ => None,
            }
        })
        .then(move |owner| {
            let (send, wait) = iced::futures::channel::oneshot::channel();
            // The dialog blocks its thread until it is closed.
            std::thread::spawn(move || {
                let _ = send.send(crate::colour_dialog::choose(owner, current));
            });
            Task::perform(async move { wait.await.ok().flatten() }, move |chosen| {
                Message::ColourChosen(number, chosen)
            })
        })
    }

    #[cfg(not(windows))]
    pub(super) fn follow_colour(&mut self) -> Task<Message> {
        Task::none()
    }

    pub(super) fn colour_chosen(&mut self, number: u64, chosen: Option<[u8; 3]>) -> Task<Message> {
        if self.file_dialog == Some(number) {
            self.file_dialog = None;
        }
        if let Some(engine) = &self.engine {
            engine.answer_colour(number, chosen);
        }
        Task::none()
    }
}
