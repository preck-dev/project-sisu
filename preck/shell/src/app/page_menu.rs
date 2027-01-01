// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the window does when an entry of the menu of the right mouse button is chosen (issue
//! #2492, `docs/design/ux/page-menu.md`). The menu itself is drawn and moved in as the list of
//! a `<select>` is (`app/select.rs`).

use servo::ContextMenuAction;

use super::*;
use crate::engine::PICTURE_WAIT;
use crate::page_menu::{Action, Facts, fetchable, search_words};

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
            Action::CopyPicture => Some(ContextMenuAction::CopyImage),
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
        if action == Action::CopyPicture {
            // A page that is busy may give nothing: the window looks when the wait is over.
            return Task::perform(address::after(PICTURE_WAIT), |()| Message::PictureWaitOver);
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
                    let url = self.search_engine().search_address(&search_words(selected));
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
            _ => Task::none(),
        }
    }

    /// Says in the line if a picture that was to be copied has not come from its page.
    pub(super) fn picture_wait_over(&mut self) {
        if self
            .engine
            .as_ref()
            .is_some_and(Engine::take_picture_not_copied)
        {
            self.tabs.active_mut().notice = Some(strings::page_menu::PICTURE_NOT_COPIED.to_owned());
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
}
