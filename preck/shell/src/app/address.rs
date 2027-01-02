// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The address bar: what is shown in it, what is typed into it, and the suggestions under it.

use super::*;
use crate::address::{Typed, read_typed};

/// How long typing must have paused before a screen reader is told (rule A5).
const ANNOUNCE_AFTER: Duration = Duration::from_millis(500);

/// Ready once `delay` has passed. A thread of its own does the waiting: a thread of Iced's pool
/// that slept would hold up everything else that the pool does for the window.
pub(super) fn after(delay: Duration) -> impl Future<Output = ()> + Send + 'static {
    let (send, wait) = iced::futures::channel::oneshot::channel::<()>();
    std::thread::spawn(move || {
        std::thread::sleep(delay);
        let _ = send.send(());
    });
    async move {
        let _ = wait.await;
    }
}

impl App {
    /// The host of the page on screen, for the line under the toolbar: the lines that were closed
    /// are remembered by it. A page of the window's own has none.
    pub(super) fn line_host(&self) -> String {
        let tab = self.tabs.active();
        match tab.content {
            Content::Start(_) |
            Content::Settings |
            Content::Bookmarks |
            Content::History |
            Content::Report |
            Content::Downloads => String::new(),
            Content::Web => tab
                .page
                .url
                .as_deref()
                .and_then(line::host_of)
                .unwrap_or_default(),
        }
    }

    /// The address of the page on screen, which the site button speaks of. It is never what is
    /// in the address field: that may be typed, or asked for and not shown yet. Empty, which is
    /// no site, until a page is shown: on the first empty page, and where a page of the window's
    /// own stands for a load that failed or a page that crashed (issue #2914). A page of the
    /// window's own has its own address.
    pub(super) fn page_address(&self) -> String {
        let tab = self.tabs.active();
        match tab.content {
            Content::Start(_) |
            Content::Settings |
            Content::Bookmarks |
            Content::History |
            Content::Report |
            Content::Downloads => tab.address.clone(),
            Content::Web => tab
                .page
                .url
                .clone()
                .filter(|url| url != "about:blank" && self.ours().is_none())
                .unwrap_or_default(),
        }
    }

    /// The site of the address that the engine reports for the tab's page of the web, if it
    /// reports one. A panel that is open closes when this is no longer the same (rule SP3): the
    /// failure or the crash of a page does not change it.
    pub(super) fn reported_site(&self) -> Option<String> {
        let tab = self.tabs.active();
        let url = tab.page.url.as_deref()?;
        (tab.content == Content::Web)
            .then(|| crate::site::site_key(url))
            .flatten()
    }

    /// The address of what is loading: the page that is waited for, or the page on screen.
    fn loading_address(&self) -> String {
        self.engine
            .as_ref()
            .and_then(Engine::pending_url)
            .unwrap_or_else(|| {
                let tab = self.tabs.active();
                let reported = tab.page.url.clone().filter(|url| url != "about:blank");
                reported.unwrap_or_else(|| tab.address.clone())
            })
    }

    /// What the panel over the page says, if it is shown.
    pub(super) fn status_text(&self) -> Option<String> {
        let tab = self.tabs.active();
        if self.engine.as_ref().is_some_and(Engine::drawing_stopped) {
            // It stays: nothing that the window does brings the pages back (issue #968). It says
            // that the tabs come back only if they were kept (issue #1032).
            let come_back = self.after_restart.as_ref().is_some_and(|(_, kept)| *kept);
            Some(strings::drawing_stopped(come_back).to_string())
        } else if self.demo_panel {
            Some(strings::OVERLAY_DEMO.to_string())
        } else if let Some(problem) = &self.problem {
            Some(problem.clone())
        } else if self.panel_closed_by_page {
            Some(strings::PANEL_CLOSED_PAGE_CHANGED.to_string())
        } else if let Some(said) = &self.tabs_said {
            Some(said.clone())
        } else if let Some(notice) = &tab.notice {
            Some(notice.clone())
        } else if let Some(said) = &self.downloads_said {
            Some(said.clone())
        } else if let Some(said) = &self.kept_said {
            Some(said.clone())
        } else if let Some(said) = self.card_said {
            Some(said.to_string())
        } else if (tab.content == Content::Web ||
            (self.load == Load::Stopped && matches!(tab.content, Content::Start(_)))) &&
            let Some(said) = self.load.said(&self.loading_address())
        {
            // NG3: "Loading example.org" when a load starts and "Page loaded" when it ends.
            Some(said)
        } else {
            None
        }
    }

    /// Puts a whole new text in the address field, as a person does by selecting everything and
    /// typing: the text is the person's to send with Enter (nothing is loaded), the caret is at
    /// its end, and a line break, which a single line cannot hold, is left out.
    pub(super) fn set_address_from_outside(&mut self, value: &str) -> Task<Message> {
        let value = field::one_line(value);
        note!(
            "preck-shell: an assistive tool put a text of {} characters in the address field",
            field::length(&value)
        );
        let tab = self.tabs.active_mut();
        tab.address = value;
        tab.address_edited = true;
        tab.notice = None;
        // An open panel speaks of the text in the field: it is made again for the new one.
        let told = if self.suggestions.is_some() {
            let value = self.tabs.active().address.clone();
            self.open_panel(&value);
            self.tell_after_a_pause()
        } else {
            Task::none()
        };
        Task::batch([
            told,
            operation::move_cursor_to_end(ADDRESS_ID).chain(self.survey()),
        ])
    }

    /// The text has changed: a screen reader is told once it has stayed for a moment (A5).
    fn tell_after_a_pause(&mut self) -> Task<Message> {
        self.typed_count += 1;
        let count = self.typed_count;
        Task::perform(after(ANNOUNCE_AFTER), move |()| {
            Message::TypingPaused(count)
        })
    }

    /// Moves the caret of the address field, or selects part of its text, where an assistive
    /// tool asked, and gives the field the keyboard, which it needs to show a caret. Iced puts the
    /// caret at the end of the text when a field takes the keyboard, so the keyboard comes first
    /// and the caret after it.
    pub(super) fn select_from_outside(&mut self, selection: TextSelection) -> Task<Message> {
        let length = field::length(&self.tabs.active().address);
        let Some(caret) = access::caret_asked(selection, length) else {
            return Task::none();
        };
        note!(
            "preck-shell: an assistive tool moved the caret of the address field to {}..{}",
            caret.anchor,
            caret.focus
        );
        let keyboard = if self.focus == Focus::Address {
            Task::none()
        } else {
            self.focus = Focus::Address;
            operation::focus(ADDRESS_ID)
        };
        keyboard
            .chain(widget::operate(Select { caret }))
            .chain(self.survey())
    }

    /// The tabs that the panel may offer to switch to: those that show a page of the web, and
    /// never the one in front (rule G8).
    fn open_tabs(&self) -> Vec<OpenTab> {
        let front = self.tabs.active_index();
        self.tabs
            .iter()
            .enumerate()
            .filter(|(index, tab)| *index != front && tab.content == Content::Web)
            .filter_map(|(_, tab)| {
                let url = crate::address::shown_address(&tab.open_address()?);
                Some(OpenTab {
                    id: tab.id,
                    title: tab
                        .page
                        .title
                        .clone()
                        .filter(|t| !t.is_empty())
                        .unwrap_or_else(|| crate::bookmarks::suggest::resting_form(&url)),
                    url,
                    used: tab.used,
                })
            })
            .collect()
    }

    /// Opens, or makes again, the panel under the address field for this text (rule G3). All of
    /// it comes from this computer: nothing is sent (rule G2).
    pub(super) fn open_panel(&mut self, typed: &str) {
        let mut rows = address_suggest::suggest(
            &self.open_tabs(),
            &self.bookmarks.bookmarks.borrow(),
            &self.history.history.borrow(),
            typed,
            history::now(),
        );
        rows.truncate(self.suggestion_rows());
        self.suggestions_below = self.in_search(self.focus);
        let engine = self.search_engine();
        self.suggestions = Suggestions::new(typed, rows).map(|panel| panel.searching_with(engine));
        if self.suggestions.is_none() {
            self.close_panel_of_field();
        }
    }

    /// The panel closes, and what a screen reader was told of it is forgotten.
    pub(super) fn close_panel_of_field(&mut self) {
        self.suggestions = None;
        self.announced = Default::default();
    }

    /// The press that began in the panel is over. If it took the keyboard from the field and no
    /// line acted, the panel closes now.
    pub(super) fn let_go_of_panel(&mut self) {
        if std::mem::take(&mut self.suggestions_held) && !self.typing_address(self.focus) {
            self.close_panel_of_field();
        }
    }

    /// The text of the field was typed or pasted. The text is shown at once; the panel follows.
    pub(super) fn type_address(&mut self, typed: String) -> Task<Message> {
        self.open_panel(&typed);
        let tab = self.tabs.active_mut();
        tab.address = typed;
        tab.address_edited = true;
        tab.notice = None;
        self.tell_after_a_pause()
    }

    /// Typing has paused (rule A5).
    pub(super) fn typing_paused(&mut self, count: u64) {
        if count == self.typed_count &&
            let Some(panel) = &self.suggestions
        {
            self.announced.pause(panel);
        }
    }

    pub(super) fn submit_address(&mut self) -> Task<Message> {
        // The row of the panel that is highlighted is what Enter goes to (section 7.1 of the
        // address field's specification). Any other Enter closes the panel.
        let chosen = self
            .suggestions
            .as_ref()
            .and_then(|panel| panel.chosen().cloned());
        self.close_panel_of_field();
        if let Some(row) = chosen {
            if let Some(place) = row.tab.and_then(|id| self.tabs.place_of(id)) {
                // The tab that was typed in shows its own page again.
                self.tabs.active_mut().restore_address();
                return Task::batch([self.show_tab(place), self.set_focus(Focus::Page)]);
            }
            self.tabs.active_mut().address = row.url;
        }
        // The address of the bookmarks page opens it, as the address of settings opens that.
        if self
            .tabs
            .active()
            .address
            .trim()
            .eq_ignore_ascii_case(strings::bookmarks::ADDRESS)
        {
            // The tab that was typed in shows what it showed before, if another tab has the page.
            if let Some(place) = self.bookmarks_tab() &&
                place != self.tabs.active_index()
            {
                self.tabs.active_mut().restore_address();
            }
            return self.open_bookmarks(BookmarkOpenAt::Top);
        }
        // The address of the history page opens it in the same way (rule HI4).
        if self
            .tabs
            .active()
            .address
            .trim()
            .eq_ignore_ascii_case(strings::history::ADDRESS)
        {
            if let Some(place) = self.history_tab() &&
                place != self.tabs.active_index()
            {
                self.tabs.active_mut().restore_address();
            }
            return self.open_history();
        }
        // The address of the report page opens a report about the browser (rule NR1): nothing is
        // loaded, and there is no tab behind it to report on.
        if self
            .tabs
            .active()
            .address
            .trim()
            .eq_ignore_ascii_case(REPORT_ADDRESS)
        {
            return self.open_report(report_rules::Kind::Browser);
        }
        if self
            .tabs
            .active()
            .address
            .trim()
            .eq_ignore_ascii_case(strings::downloads::ADDRESS)
        {
            return self.open_downloads();
        }
        if self
            .tabs
            .active()
            .address
            .trim()
            .eq_ignore_ascii_case(strings::settings::ADDRESS)
        {
            // There is one page of settings in a window: the tab that shows it is brought
            // forward, and this one shows what it showed before.
            if let Some(place) = self.settings_tab() &&
                place != self.tabs.active_index()
            {
                self.tabs.active_mut().restore_address();
                return Task::batch([self.show_tab(place), self.set_focus(Focus::Page)]);
            }
            self.show_settings(OpenAt::Menu);
            return self.set_focus(Focus::Page);
        }
        let engine = self.search_engine();
        let tab = self.tabs.active_mut();
        let (typed, url) = match read_typed(&tab.address) {
            // Enter does nothing with nothing (rule S1).
            Typed::Nothing => return Task::none(),
            Typed::Address { url, .. } => (tab.address.trim().to_owned(), url),
            Typed::Search(text) => {
                let url = engine.search_address(&text);
                (url.to_string(), url)
            },
            Typed::Refused(error) => {
                tab.refuse_address(&error);
                return Task::none();
            },
        };
        // A name typed with no scheme is tried with encryption first, and is asked about when
        // nobody answers (NH2); one that the person agreed to open without encryption is loaded
        // with `http:` straight away (NH4).
        let url = self.notice.typed(&typed, url, &tab.page);
        tab.notice = None;
        tab.address = url.to_string();
        tab.address_edited = false;
        tab.content = Content::Web;
        tab.report = None;
        // The page of settings stays where it is if another tab shows it.
        self.refresh_settings();
        // The keyboard goes with the person into the page, as in other browsers (issue #2607).
        let moved = self.set_focus(Focus::Page);
        if let Some(engine) = &self.engine {
            engine.load_typed(url);
        }
        moved
    }

    /// Down and Up in the address field while the panel is open (section 7.1 of the address
    /// field's specification): the highlight moves, the text does not change.
    pub(super) fn move_suggestion(&mut self, down: bool) -> Task<Message> {
        let Some(panel) = self.suggestions.as_mut() else {
            return Task::none();
        };
        let count = panel.rows.len();
        if count == 0 {
            return Task::none();
        }
        panel.highlighted = match (panel.highlighted, down) {
            (None, true) => Some(0),
            (Some(row), true) if row + 1 < count => Some(row + 1),
            (Some(0) | None, false) | (Some(_), true) => None,
            (Some(row), false) => Some(row - 1),
        };
        Task::none()
    }

    /// A row of the panel was chosen with the pointer or an assistive tool: it does what Enter
    /// would do with it highlighted, and the keyboard is in the page (section 7.2).
    pub(super) fn open_suggestion(&mut self, index: usize) -> Task<Message> {
        match self.suggestions.as_mut() {
            Some(panel) if index < panel.rows.len() => panel.highlighted = Some(index),
            _ => return Task::none(),
        }
        let opened = self.submit_address();
        Task::batch([opened, self.set_focus(Focus::Page)])
    }
}

#[cfg(test)]
mod tests {
    use std::task::{Context, Poll, Waker};
    use std::time::Instant;

    use super::*;

    #[test]
    fn waiting_does_not_hold_the_thread_that_asks() {
        let started = Instant::now();
        let mut wait = std::pin::pin!(after(Duration::from_secs(2)));
        let asked = wait.as_mut().poll(&mut Context::from_waker(Waker::noop()));
        assert_eq!(asked, Poll::Pending);
        assert!(started.elapsed() < Duration::from_secs(1));
        iced::futures::executor::block_on(wait);
        assert!(started.elapsed() >= Duration::from_secs(2));
    }
}
