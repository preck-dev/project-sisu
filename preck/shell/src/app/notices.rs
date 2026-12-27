// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The pages of the window's own that tell of a failure, and the line under the toolbar.

use super::*;

impl App {
    /// The page of ours that stands in the place of the engine's page for a failed load, if the
    /// tab shows one: the engine's own page for it stays behind, hidden, as its blank page does
    /// behind the new tab page.
    pub(super) fn ours(&self) -> Option<notice::Screen> {
        let tab = self.tabs.active();
        if tab.content == Content::Web {
            self.notice.screen(&tab.page)
        } else {
            None
        }
    }

    /// Presses a button of the page of ours that stands in the place of the engine's page (a
    /// press with the keyboard, the mouse or an assistive tool).
    pub(super) fn notice_press(&mut self, index: usize) -> Task<Message> {
        let Some(screen) = self.ours() else {
            return Task::none();
        };
        match self.notice.press(&screen, index, &self.tabs.active().page) {
            // "Details" and "More" open in place, and the keyboard stays on the button (NK3).
            NoticePressed::Nothing => Task::none(),
            // The page is asked for again, as Reload asks. The keyboard goes to the page, which
            // is where it is when a page is loading; a page of ours that comes back again takes
            // it to its first button.
            NoticePressed::TryAgain => {
                if let Some(engine) = &self.engine {
                    engine.reload();
                }
                self.set_focus(Focus::Page)
            },
            NoticePressed::UsePassword(password) => {
                if let Some(engine) = &self.engine {
                    if let Some(asks) = &self.tabs.active().page.proxy_asks {
                        engine.use_proxy_password(asks.proxy.clone(), password);
                    }
                    engine.reload();
                }
                self.set_focus(Focus::Page)
            },
            NoticePressed::GoBack => {
                if self.tabs.active().page.can_go_back {
                    if let Some(engine) = &self.engine {
                        engine.go_back();
                    }
                    return self.set_focus(Focus::Page);
                }
                // A tab with no earlier page shows the page that a new tab starts with. The engine
                // stays on the address that failed, behind it, as it stays on its blank page.
                let opened = start_page::open(StartPage::NewTab);
                let tab = self.tabs.active_mut();
                tab.content = Content::Start(StartPage::NewTab);
                tab.address = opened.address;
                tab.address_edited = false;
                tab.notice = None;
                self.set_focus(Focus::Address)
            },
            NoticePressed::Report => self.open_report(report_rules::Kind::Site),
            NoticePressed::OpenSettings => self.open_settings(OpenAt::Proxy),
            NoticePressed::Load(url) => {
                let tab = self.tabs.active_mut();
                tab.address = crate::address::shown_address(url.as_str());
                tab.address_edited = false;
                tab.notice = None;
                if let Some(engine) = &self.engine {
                    engine.load(url);
                }
                self.set_focus(Focus::Page)
            },
        }
    }

    /// The stop of the page of ours that is the field for the proxy's password.
    pub(super) fn password_stop(&self) -> Option<usize> {
        self.ours()?
            .buttons
            .iter()
            .position(|action| *action == notice::Action::PasswordField)
    }

    /// Enter in the field for the password presses the button beside it. Space is a character
    /// there, and a press of the field itself does nothing.
    pub(super) fn submit_password(&mut self) -> Option<Task<Message>> {
        let index = self.password_stop()?;
        (self.focus == Focus::Stop(index)).then(|| self.notice_press(index + 1))
    }

    /// Gives the keyboard of Iced to the field for the password, or takes it from it, when the
    /// window's keyboard goes to a stop of the page of ours.
    pub(super) fn password_focus_task(&self, focus: Focus) -> Option<Task<Message>> {
        let field = self.password_stop()?;
        let Focus::Stop(index) = focus else {
            return None;
        };
        Some(if index == field {
            operation::focus(notice_view::password_id())
        } else {
            widget::operate(widget::operation::focusable::unfocus::<Message>())
        })
    }

    /// Presses a button of the line under the toolbar.
    pub(super) fn line_press(&mut self, index: usize) -> Task<Message> {
        match self.notice.press_line(&self.line_host(), index) {
            LinePressed::Nothing => Task::none(),
            // The address goes on the clipboard, and the line says "Copied." (NM9). The keyboard
            // stays on the button.
            LinePressed::Copy(address) => self.copy(address),
            // A button that is gone cannot keep the keyboard: it goes to the page (NK5).
            LinePressed::Closed => self.set_focus(Focus::Page),
        }
    }

    /// Opens a pinned site of the new tab page, as if its address had been typed.
    pub(super) fn open_site(&mut self, index: usize) -> Task<Message> {
        if let Some(site) = self.pinned.get(index) {
            self.tabs.active_mut().address = site.address.clone();
            return self.submit_address();
        }
        Task::none()
    }
}
