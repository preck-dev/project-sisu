// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the window does when an entry of the menu of the right mouse button is chosen (issue
//! #2492, `docs/design/ux/page-menu.md`). The menu itself is drawn and moved in as the list of
//! a `<select>` is (`app/select.rs`).

use std::time::{Duration, Instant};

use servo::ContextMenuAction;

use super::*;
use crate::download_transfer::{Incoming, Poll};
use crate::page_menu::{Action, Facts, fetchable, search_words};
use crate::private_clipboard;

/// The most bytes of a picture that is copied, the longest it may take to arrive, and the
/// longest side of its picture in pixels.
const PICTURE_BYTES: usize = 32 * 1024 * 1024;
const PICTURE_TIME: Duration = Duration::from_secs(60);
const PICTURE_SIDE: u32 = 8192;

/// A picture that is ready for the clipboard.
#[derive(Clone, Debug)]
pub struct CopiedPicture {
    pub width: usize,
    pub height: usize,
    pub rgba: std::sync::Arc<Vec<u8>>,
}

/// The bytes of a file that the engine was asked for.
fn read_all(mut source: crate::engine::Source) -> Option<Vec<u8>> {
    let started = Instant::now();
    let mut bytes = Vec::new();
    while started.elapsed() < PICTURE_TIME {
        match source(Duration::from_millis(100)) {
            Poll::Event(Incoming::Answer { status, .. }) if status >= 400 => return None,
            Poll::Event(Incoming::Data(chunk)) => {
                if bytes.len() + chunk.len() > PICTURE_BYTES {
                    return None;
                }
                bytes.extend_from_slice(&chunk);
            },
            Poll::Event(Incoming::Done) => return Some(bytes),
            Poll::Event(Incoming::Failed(_)) | Poll::Closed => return None,
            Poll::Event(Incoming::Answer { .. }) | Poll::Idle => {},
        }
    }
    None
}

/// The picture in these bytes, if they are one that the window can read.
pub(super) fn decode(bytes: &[u8]) -> Option<CopiedPicture> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(PICTURE_SIDE);
    limits.max_image_height = Some(PICTURE_SIDE);
    reader.limits(limits);
    let picture = reader.decode().ok()?.into_rgba8();
    Some(CopiedPicture {
        width: picture.width() as usize,
        height: picture.height() as usize,
        rgba: std::sync::Arc::new(picture.into_raw()),
    })
}

impl App {
    /// Does what the entry `action` of the menu with the number `number` says.
    pub(super) fn run_page_menu(
        &mut self,
        number: u64,
        action: Action,
        facts: &Facts,
    ) -> Task<Message> {
        // What the page's process is to do, with its menu as the act of the person.
        let in_page = match action {
            Action::OpenLinkInTab => Some(ContextMenuAction::OpenLinkInNewWebView),
            Action::CopyLink => Some(ContextMenuAction::CopyLink),
            Action::CopyPictureAddress => Some(ContextMenuAction::CopyImageLink),
            Action::Cut => Some(ContextMenuAction::Cut),
            Action::Copy => Some(ContextMenuAction::Copy),
            Action::Paste => Some(ContextMenuAction::Paste),
            Action::SelectAll => Some(ContextMenuAction::SelectAll),
            _ => None,
        };
        if let Some(engine) = &self.engine {
            match in_page {
                Some(in_page) => engine.menu_act(number, in_page),
                None => engine.dismiss_menu(number),
            }
        }
        if in_page.is_some() {
            return Task::none();
        }
        match action {
            Action::OpenLinkInPrivate => {
                self.wants_window = Some(WindowKind::Private);
                self.wants_address = facts.link.clone();
                Task::none()
            },
            Action::Search => match &facts.selected {
                Some(selected) => {
                    let url = crate::address::search_address(&search_words(selected));
                    self.open_tab(Some(url), true)
                },
                None => Task::none(),
            },
            Action::Back => self.run(Command::Back),
            Action::Forward => self.run(Command::Forward),
            Action::Reload => self.run(Command::Reload),
            Action::SavePage => {
                self.save_address(facts.page.as_ref(), facts.page.as_ref(), Some("html"));
                Task::none()
            },
            Action::SavePicture => {
                self.save_address(facts.picture.as_ref(), facts.page.as_ref(), None);
                Task::none()
            },
            Action::CopyPicture => self.copy_picture(facts),
            _ => Task::none(),
        }
    }

    /// Puts the file at `address` in the download list, as a download of the person's.
    fn save_address(&mut self, address: Option<&Url>, page: Option<&Url>, ending: Option<&str>) {
        let Some(address) = address.filter(|address| fetchable(address)) else {
            return;
        };
        self.change_downloads(|app| {
            let Some(engine) = &app.engine else {
                return;
            };
            let mut downloads = app.downloads.borrow_mut();
            let id = downloads.save(
                engine,
                address,
                page,
                ending,
                engine.shown_private_session(),
            );
            downloads.belongs_to(id, app.number);
        });
    }

    fn copy_picture(&mut self, facts: &Facts) -> Task<Message> {
        let (Some(engine), Some(picture)) = (
            &self.engine,
            facts.picture.as_ref().filter(|url| fetchable(url)),
        ) else {
            return Task::none();
        };
        let source = engine.fetch_download(
            picture.as_str(),
            facts.page.as_ref().map(Url::as_str),
            None,
            None,
            engine.shown_private_session(),
        );
        let Ok(source) = source else {
            return Task::none();
        };
        let (send, wait) = iced::futures::channel::oneshot::channel();
        std::thread::spawn(move || {
            let _ = send.send(read_all(source).and_then(|bytes| decode(&bytes)));
        });
        Task::perform(
            async move { wait.await.ok().flatten() },
            Message::PictureCopied,
        )
    }

    /// A picture that was to be copied has arrived, or could not be had.
    pub(super) fn picture_copied(&mut self, picture: Option<CopiedPicture>) -> Task<Message> {
        match picture {
            Some(picture) => private_clipboard::write_picture(
                self.kind.is_private(),
                picture.width,
                picture.height,
                &picture.rgba,
            ),
            None => eprintln!("preck-shell: the picture could not be copied"),
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        image::RgbaImage::from_pixel(width, height, image::Rgba([1, 2, 3, 4]))
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .expect("a picture in memory");
        bytes
    }

    #[test]
    fn a_picture_is_read_for_the_clipboard_and_what_is_none_is_not() {
        let picture = decode(&png(2, 3)).expect("a picture");
        assert_eq!((picture.width, picture.height), (2, 3));
        assert_eq!(picture.rgba[..4], [1, 2, 3, 4]);
        assert!(decode(b"<svg/>").is_none());
    }

    #[test]
    fn a_picture_with_too_long_a_side_is_not_copied() {
        assert!(decode(&png(PICTURE_SIDE + 1, 1)).is_none());
    }
}
