// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The sidebar of Bookmarks, History, Downloads and Settings (`sidebar.rs`): what it shows, what
//! a press does, and how Tab goes between it and the page.
//!
//! The sidebar is before the page in the order of Tab. The pages of Settings, bookmarks and
//! history have stops of their own that Tab goes round; where the round would start again, it
//! goes through the sidebar instead.

use super::focus_keys::focus_task;
use super::reveal::Reveal;
use super::*;
use crate::sidebar::{Current, Entry, Scrolls, Sidebar, Stands, entry_from_page, scrolled_by};

impl App {
    /// The sidebar, if the tab shows one of the four pages that have it.
    pub(super) fn sidebar(&self) -> Option<Sidebar> {
        let current = match self.tabs.active().content {
            Content::Bookmarks => Current::Bookmarks,
            Content::History => Current::History,
            Content::Downloads => Current::Downloads,
            // The view of a profile that is older than the checks is a page of its own.
            Content::Settings => match &self.settings {
                Some(page) if !page.new_view => Current::Settings,
                _ => return None,
            },
            Content::Web | Content::Start(_) | Content::Report => return None,
        };
        Some(Sidebar {
            current,
            bookmarks: self.bookmarks.bookmarks.borrow().count(),
            downloads: self.downloads.borrow().list_of(self.kind).len(),
            version: self.loaded.borrow().facts().version,
        })
    }

    /// The id of the part of the shown page that scrolls, on the four pages with a sidebar.
    fn page_scroll_id(&self) -> Option<&'static str> {
        match self.tabs.active().content {
            Content::Bookmarks => Some(bookmarks_view::MAIN_ID),
            Content::History => Some(history_view::MAIN_ID),
            Content::Downloads => Some(download_view::MAIN_ID),
            Content::Settings => Some(settings_view::MAIN_ID),
            Content::Web | Content::Start(_) | Content::Report => None,
        }
    }

    pub(super) fn is_narrow(&self) -> bool {
        crate::sidebar::is_narrow(self.window_width)
    }

    /// Scrolls whatever moves what stands at `stands` so that the widgets from `first` to `last`
    /// are in view.
    pub(super) fn reveal(
        &self,
        stands: Stands,
        first: widget::Id,
        last: widget::Id,
    ) -> Task<Message> {
        let target = match scrolled_by(stands, self.is_narrow()) {
            Some(Scrolls::Column) => Some(sidebar_view::SIDE_ID),
            Some(Scrolls::Page) => self.page_scroll_id(),
            None => None,
        };
        match target {
            Some(target) => widget::operate(Reveal::new(first, last, widget::Id::new(target))),
            None => Task::none(),
        }
    }

    /// The row of the sidebar that the keyboard has come to is brought into view, and so is a
    /// stop of the page of downloads.
    pub(super) fn side_focus_task(&self, focus: Focus) -> Option<Task<Message>> {
        let (stands, id) = match focus {
            Focus::Side(entry) => (Stands::Column, sidebar_view::entry_id(entry)),
            Focus::Stop(index) if self.tabs.active().content == Content::Downloads => {
                (Stands::Main, download_view::page_stop_id(index))
            },
            _ => return None,
        };
        Some(Task::batch([
            focus_task(focus),
            self.reveal(stands, id.clone(), id),
        ]))
    }

    /// A press on an entry of the sidebar, by the pointer, a key or an assistive tool: the page
    /// it names is shown, with the keyboard on it.
    pub(super) fn press_side(&mut self, entry: Entry) -> Task<Message> {
        self.site.close_panel();
        self.leave_menu();
        if self.sidebar().is_some_and(|side| side.is_current(entry)) {
            return self.set_focus(Focus::Page);
        }
        match entry {
            Entry::Bookmarks => self.open_bookmarks(BookmarkOpenAt::Top),
            Entry::History => self.open_history(),
            Entry::Downloads => self.open_downloads(),
            Entry::Category(cat) => {
                let opened = self.open_settings(OpenAt::Menu);
                if let Some(page) = self.settings.as_mut() {
                    page.show_category(cat);
                }
                Task::batch([opened, self.settings_changed()])
            },
        }
    }

    /// Tab, or Shift+Tab, on a page with a sidebar: from the last stop of the page (or back from
    /// the first) it goes to the sidebar. `None` for every other place, where the page's own
    /// round or the window's goes on.
    pub(super) fn tab_to_sidebar(&mut self, backwards: bool) -> Option<Task<Message>> {
        if self.focus != Focus::Page {
            return None;
        }
        let side = self.sidebar()?;
        let entry = match self.tabs.active().content {
            // A question holds the keyboard (rule EO6).
            Content::Settings => {
                let page = self
                    .settings
                    .as_ref()
                    .filter(|page| page.question.is_none())?;
                entry_from_page(&side, &page.stops(), &page.focus, backwards)
            },
            Content::Bookmarks => entry_from_page(
                &side,
                &self.bookmarks.stops(),
                &self.bookmarks.focus,
                backwards,
            ),
            Content::History => {
                entry_from_page(&side, &self.history.stops(), &self.history.focus, backwards)
            },
            Content::Web | Content::Start(_) | Content::Report | Content::Downloads => None,
        }?;
        Some(self.set_focus(Focus::Side(entry)))
    }

    /// The keyboard came from the sidebar into the page by Tab: it starts at the page's first
    /// stop.
    pub(super) fn start_page_from_sidebar(&mut self) -> Task<Message> {
        match self.tabs.active().content {
            Content::Settings => {
                if let Some(page) = self.settings.as_mut() &&
                    let Some(first) = page.stops().first().copied()
                {
                    page.focus_stop(first);
                    self.refresh_settings();
                    return self.scroll_settings_to_keyboard();
                }
            },
            Content::Bookmarks => {
                if let Some(first) = self.bookmarks.stops().first().cloned() {
                    self.bookmarks.focus = first;
                    self.refresh_bookmarks();
                    return self.reveal_bookmarks_keyboard();
                }
            },
            Content::History => {
                if let Some(first) = self.history.stops().first().cloned() {
                    self.history.focus = first;
                    self.refresh_history();
                    return self.reveal_history_keyboard();
                }
            },
            Content::Web | Content::Start(_) | Content::Report | Content::Downloads => {},
        }
        Task::none()
    }
}
