// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The pages of the tabs that have been closed, for the content blocker (issue #787).
//!
//! A request can still be on the way when its tab is closed: a beacon, a report, a request of a
//! shared worker. Its page is then the referrer, or what the document that made it knew of the
//! tab's page. A frame of another site and a sandboxed frame know nothing of it, and under
//! `no-referrer` neither does the referrer. So the window keeps the address that each closed
//! tab showed last.
//!
//! These are addresses of visited pages. They are kept in memory only, at most [`KEPT`] of them
//! and for [`KEPT_FOR`], or until the history is cleared or their page or site is deleted from it;
//! those of private windows go with the last private window.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::window_kind::WindowKind;

/// How many closed tabs are remembered: the last ones.
pub const KEPT: usize = 32;

/// How long a closed tab is remembered.
pub const KEPT_FOR: Duration = Duration::from_secs(10 * 60);

struct Closed<Tab> {
    tab: Tab,
    page: String,
    window: WindowKind,
    at: Instant,
}

/// The last page of each tab that was closed. `Tab` is what names a tab (the engine's id of its
/// web view).
pub struct ClosedTabs<Tab> {
    /// In the order in which they were closed.
    closed: VecDeque<Closed<Tab>>,
    /// Every private tab that was closed in this run: the engine's number for it and no
    /// address. It outlasts what is above, so that a late request is never taken for one of an
    /// ordinary window.
    private: Vec<Tab>,
}

impl<Tab> Default for ClosedTabs<Tab> {
    fn default() -> Self {
        ClosedTabs {
            closed: VecDeque::new(),
            private: Vec::new(),
        }
    }
}

impl<Tab: PartialEq> ClosedTabs<Tab> {
    /// A tab has been closed, at `now`, while it showed `page`.
    pub fn remember(&mut self, tab: Tab, page: String, window: WindowKind, now: Instant) {
        self.expire(now);
        if self.closed.len() >= KEPT {
            self.closed.pop_front();
        }
        self.closed.push_back(Closed {
            tab,
            page,
            window,
            at: now,
        });
    }

    /// A private tab has been closed, whether or not it showed a page.
    pub fn closed_private(&mut self, tab: Tab) {
        self.private.push(tab);
    }

    /// Whether `tab` is a private tab that has been closed.
    pub fn was_private(&self, tab: &Tab) -> bool {
        self.private.contains(tab)
    }

    /// The page that a closed tab showed last, if it is still remembered at `now`.
    pub fn page_of(&mut self, tab: &Tab, now: Instant) -> Option<&str> {
        self.expire(now);
        self.closed
            .iter()
            .find(|closed| closed.tab == *tab)
            .map(|closed| closed.page.as_str())
    }

    #[cfg(all(test, feature = "window"))]
    pub(crate) fn private_tabs(&self) -> usize {
        self.closed
            .iter()
            .filter(|closed| closed.window == WindowKind::Private)
            .count()
    }

    /// The last private window was closed: its tabs are forgotten.
    pub fn forget_private(&mut self) {
        self.closed
            .retain(|closed| closed.window != WindowKind::Private);
    }

    /// The history was cleared (rule CL2): no address stays, whatever its time.
    pub fn clear(&mut self) {
        self.closed.clear();
    }

    /// A page or a site was deleted from the history (rule CL2): the addresses that are `gone`
    /// are forgotten.
    pub fn forget(&mut self, gone: impl Fn(&str) -> bool) {
        self.closed.retain(|closed| !gone(&closed.page));
    }

    /// The addresses that are remembered, the oldest first. Only the window's tests ask.
    #[cfg(all(test, feature = "window"))]
    pub(crate) fn pages(&self) -> Vec<&str> {
        self.closed
            .iter()
            .map(|closed| closed.page.as_str())
            .collect()
    }

    fn expire(&mut self, now: Instant) {
        while self
            .closed
            .front()
            .is_some_and(|closed| now.saturating_duration_since(closed.at) >= KEPT_FOR)
        {
            self.closed.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(closed: &mut ClosedTabs<usize>, tab: usize, window: WindowKind, now: Instant) {
        closed.remember(tab, format!("https://{tab}.example/"), window, now);
    }

    #[test]
    fn the_last_page_of_a_closed_tab_is_remembered() {
        let now = Instant::now();
        let mut closed = ClosedTabs::default();
        close(&mut closed, 1, WindowKind::Ordinary, now);
        close(&mut closed, 2, WindowKind::Ordinary, now);
        assert_eq!(closed.page_of(&1, now), Some("https://1.example/"));
        assert_eq!(closed.page_of(&2, now), Some("https://2.example/"));
        assert_eq!(closed.page_of(&3, now), None);
    }

    #[test]
    fn only_the_last_ones_are_kept() {
        let now = Instant::now();
        let mut closed = ClosedTabs::default();
        for tab in 0..=KEPT {
            close(&mut closed, tab, WindowKind::Ordinary, now);
        }
        assert_eq!(closed.page_of(&0, now), None);
        assert!(closed.page_of(&1, now).is_some());
        assert!(closed.page_of(&KEPT, now).is_some());
        assert_eq!(closed.closed.len(), KEPT);
    }

    #[test]
    fn a_page_goes_after_its_time() {
        let start = Instant::now();
        let later = start + Duration::from_secs(60);
        let mut closed = ClosedTabs::default();
        close(&mut closed, 1, WindowKind::Ordinary, start);
        close(&mut closed, 2, WindowKind::Ordinary, later);
        let just_before = start + KEPT_FOR - Duration::from_millis(1);
        assert!(closed.page_of(&1, just_before).is_some());
        assert_eq!(closed.page_of(&1, start + KEPT_FOR), None);
        assert!(closed.page_of(&2, start + KEPT_FOR).is_some());
        // Closing another tab drops what has run out, without anybody asking.
        close(&mut closed, 3, WindowKind::Ordinary, later + KEPT_FOR);
        assert_eq!(closed.closed.len(), 1);
    }

    #[test]
    fn clearing_the_history_forgets_every_page() {
        let now = Instant::now();
        let mut closed = ClosedTabs::default();
        close(&mut closed, 1, WindowKind::Ordinary, now);
        close(&mut closed, 2, WindowKind::Private, now);
        closed.clear();
        assert_eq!(closed.page_of(&1, now), None);
        assert_eq!(closed.page_of(&2, now), None);
        assert!(closed.closed.is_empty());
    }

    #[test]
    fn a_closed_private_tab_stays_known_as_private() {
        let start = Instant::now();
        let mut closed = ClosedTabs::default();
        closed.closed_private(1);
        close(&mut closed, 1, WindowKind::Private, start);
        close(&mut closed, 2, WindowKind::Ordinary, start);
        assert!(closed.was_private(&1));
        assert!(!closed.was_private(&2));
        // Its address goes after its time, with the history and with the private session;
        // that it was private does not.
        assert_eq!(closed.page_of(&1, start + KEPT_FOR), None);
        closed.clear();
        closed.forget_private();
        assert!(closed.was_private(&1));
    }

    #[test]
    fn the_pages_of_private_windows_go_with_the_private_session() {
        let now = Instant::now();
        let mut closed = ClosedTabs::default();
        close(&mut closed, 1, WindowKind::Private, now);
        close(&mut closed, 2, WindowKind::Ordinary, now);
        close(&mut closed, 3, WindowKind::Private, now);
        closed.forget_private();
        assert_eq!(closed.page_of(&1, now), None);
        assert!(closed.page_of(&2, now).is_some());
        assert_eq!(closed.page_of(&3, now), None);
    }
}
