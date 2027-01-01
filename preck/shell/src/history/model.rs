// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The pages that were visited (rules HI1 and HI2 of `docs/design/ux/history.md`): what a visit
//! is, what is kept of it and for how long. Plain data and rules; nothing here reads the clock,
//! the disk or the engine, so every rule is a unit test.

use std::borrow::Cow;

use url::Url;

use crate::address::page_name;
use crate::bookmarks::model::{can_keep, words_of};

/// The visits kept for each page (rule HI2).
pub const MAX_VISITS: usize = 50;
/// The pages kept (rule HI2).
pub const MAX_PAGES: usize = 5000;
/// How long a visit is kept, in seconds: 90 days, the length of Chrome's list (rule HI2).
pub const KEEP_SECONDS: u64 = 90 * 24 * 60 * 60;
/// The longest title kept, in characters (rule HI1).
pub const MAX_TITLE: usize = 200;

/// A page that was visited.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    /// The address as kept (rule HI1): no user name, no password, no fragment.
    pub url: String,
    /// The page's title, or nothing if it had none.
    pub title: String,
    /// When it was visited, in seconds since 1 January 1970, the earliest first. There is always
    /// one.
    pub visits: Vec<u64>,
}

impl Entry {
    /// The time of the latest visit.
    pub fn last(&self) -> u64 {
        self.visits.last().copied().unwrap_or(0)
    }

    /// The words that stand for the page: its title, or, when it has none, the host and the last
    /// part of its address.
    pub fn name(&self) -> Cow<'_, str> {
        if self.title.trim().is_empty() {
            Cow::Owned(page_name(&self.url))
        } else {
            Cow::Borrowed(&self.title)
        }
    }

    /// The number of visits in the 90 days before `now` (rule G7 of the address field).
    pub fn recent_visits(&self, now: u64) -> usize {
        let from = now.saturating_sub(KEEP_SECONDS);
        self.visits.iter().filter(|visit| **visit >= from).count()
    }

    /// The site of the page, as rule HI6 counts it: the host, without a leading `www.`; the
    /// empty text for a page that has no host (a file).
    pub fn site(&self) -> String {
        site_of(&self.url)
    }
}

/// The host of an address without a leading `www.`, in lower case; empty if there is none.
pub fn site_of(address: &str) -> String {
    Url::parse(address)
        .ok()
        .and_then(|url| url.host_str().map(str::to_lowercase))
        .map(|host| host.strip_prefix("www.").unwrap_or(&host).to_owned())
        .unwrap_or_default()
}

/// The address as it is kept, or nothing for one that is not a visit (rule HI1): a page of the
/// web or a file, with no user name, no password and no fragment.
pub fn kept_form(address: &str) -> Option<String> {
    if !can_keep(address) {
        return None;
    }
    let mut url = Url::parse(address.trim()).ok()?;
    let _ = url.set_username("");
    let _ = url.set_password(None);
    url.set_fragment(None);
    Some(url.to_string())
}

fn cut_title(title: &str) -> String {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    title.chars().take(MAX_TITLE).collect()
}

/// What a person deleted from the history: one page, by its kept address, or a site, as
/// [`site_of`] names it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Deleted {
    Page(String),
    Site(String),
}

impl Deleted {
    /// Whether `address` is the deleted page, as the history would keep it, or a page of the
    /// deleted site. The closed tabs at such an address go with it (rule CL2).
    pub fn covers(&self, address: &str) -> bool {
        match self {
            Deleted::Page(url) => kept_form(address).is_some_and(|kept| kept == *url),
            Deleted::Site(site) => site_of(address) == *site,
        }
    }
}

/// Every page that was visited.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct History {
    pub entries: Vec<Entry>,
}

impl History {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    fn position(&self, url: &str) -> Option<usize> {
        self.entries.iter().position(|entry| entry.url == url)
    }

    /// The page with this address, as kept.
    pub fn get(&self, url: &str) -> Option<&Entry> {
        self.position(url).map(|at| &self.entries[at])
    }

    /// A page was visited at `now` (rule HI1). Returns whether anything was kept: an address
    /// that is not a visit keeps nothing. A title that is empty leaves the old one.
    pub fn visit(&mut self, address: &str, title: Option<&str>, now: u64) -> bool {
        let Some(url) = kept_form(address) else {
            return false;
        };
        let title = title.map(cut_title).unwrap_or_default();
        match self.position(&url) {
            Some(at) => {
                let entry = &mut self.entries[at];
                if !title.is_empty() {
                    entry.title = title;
                }
                entry.visits.push(now.max(entry.last()));
            },
            None => self.entries.push(Entry {
                url,
                title,
                visits: vec![now],
            }),
        }
        self.trim(now);
        true
    }

    /// The title of a page that is kept changed after its load (a page may set it late). Not a
    /// visit. Returns whether the title changed.
    pub fn retitle(&mut self, address: &str, title: &str) -> bool {
        let Some(url) = kept_form(address) else {
            return false;
        };
        let title = cut_title(title);
        match self.position(&url) {
            Some(at) if !title.is_empty() && self.entries[at].title != title => {
                self.entries[at].title = title;
                true
            },
            _ => false,
        }
    }

    /// Takes away what is older than 90 days, keeps the last [`MAX_VISITS`] of a page, and the
    /// last visited [`MAX_PAGES`] pages (rule HI2).
    pub fn trim(&mut self, now: u64) {
        let from = now.saturating_sub(KEEP_SECONDS);
        for entry in &mut self.entries {
            entry.visits.retain(|visit| *visit >= from);
            if entry.visits.len() > MAX_VISITS {
                let extra = entry.visits.len() - MAX_VISITS;
                entry.visits.drain(..extra);
            }
        }
        self.entries.retain(|entry| !entry.visits.is_empty());
        if self.entries.len() > MAX_PAGES {
            self.entries
                .sort_by(|a, b| b.last().cmp(&a.last()).then_with(|| a.url.cmp(&b.url)));
            self.entries.truncate(MAX_PAGES);
        }
    }

    /// Takes a page away (rule HI6), and gives it back.
    pub fn remove(&mut self, url: &str) -> Option<Entry> {
        self.position(url).map(|at| self.entries.remove(at))
    }

    /// Takes away every page of a site (rule HI6) and gives them back.
    pub fn remove_site(&mut self, site: &str) -> Vec<Entry> {
        let (gone, kept): (Vec<Entry>, Vec<Entry>) = std::mem::take(&mut self.entries)
            .into_iter()
            .partition(|entry| entry.site() == site);
        self.entries = kept;
        gone
    }

    /// Puts back what [`History::remove`] or [`History::remove_site`] took: a page that has been
    /// visited again since keeps both its visits.
    pub fn restore(&mut self, entries: Vec<Entry>) {
        for entry in entries {
            match self.position(&entry.url) {
                Some(at) => {
                    let now = &mut self.entries[at];
                    now.visits.extend(entry.visits);
                    now.visits.sort_unstable();
                    now.visits.dedup();
                    let extra = now.visits.len().saturating_sub(MAX_VISITS);
                    now.visits.drain(..extra);
                },
                None => self.entries.push(entry),
            }
        }
    }

    /// Takes away the visits from `since` on, and the pages that have none left (clearing the
    /// last hour, section 3 of the specification). `None` takes everything. Returns how many
    /// pages went.
    pub fn clear_since(&mut self, since: Option<u64>) -> usize {
        let before = self.entries.len();
        match since {
            None => self.entries.clear(),
            Some(since) => {
                for entry in &mut self.entries {
                    entry.visits.retain(|visit| *visit < since);
                }
                self.entries.retain(|entry| !entry.visits.is_empty());
            },
        }
        before - self.entries.len()
    }

    /// The pages that have every word of `typed` in the title or the address, the one visited
    /// last first; a page that was visited at the same time comes in the order of its address,
    /// so that a test always gets the same list. With no word, every page.
    pub fn search(&self, typed: &str) -> Vec<&Entry> {
        let words = words_of(typed);
        let mut found: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|entry| crate::bookmarks::model::matches_all(&words, &entry.title, &entry.url))
            .collect();
        found.sort_by(|a, b| b.last().cmp(&a.last()).then_with(|| a.url.cmp(&b.url)));
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000;

    #[test]
    fn a_deletion_covers_the_addresses_of_its_page_or_site_and_no_others() {
        let page = Deleted::Page("https://example.org/a".to_owned());
        // The addresses that the history keeps as this page (rule HI1).
        assert!(page.covers("https://example.org/a"));
        assert!(page.covers("https://user:secret@EXAMPLE.org/a#part"));
        assert!(!page.covers("https://example.org/b"));
        assert!(!page.covers("https://example.org/a?x=1"));
        assert!(!page.covers("http://example.org/a"));
        assert!(!page.covers("about:settings"));
        let site = Deleted::Site("example.org".to_owned());
        assert!(site.covers("https://example.org/a"));
        assert!(site.covers("http://www.example.org:8080/b"));
        assert!(!site.covers("https://sub.example.org/a"));
        assert!(!site.covers("https://other.test/example.org"));
        assert!(!site.covers("about:settings"));
    }

    #[test]
    fn a_visit_keeps_the_page_without_user_name_password_and_fragment() {
        let mut history = History::default();
        assert!(history.visit(
            "https://user:secret@Example.org/a?x=1#token=abc",
            Some("  A  page \n title "),
            NOW
        ));
        let entry = &history.entries[0];
        assert_eq!(entry.url, "https://example.org/a?x=1");
        assert_eq!(entry.title, "A page title");
        assert_eq!(entry.visits, [NOW]);
    }

    #[test]
    fn only_pages_of_the_web_and_files_are_visits() {
        let mut history = History::default();
        for address in [
            "about:settings",
            "about:blank",
            "data:text/html,hi",
            "javascript:alert(1)",
            "ftp://example.org/",
            "mailto:a@example.org",
            "not an address",
            "",
        ] {
            assert!(!history.visit(address, Some("x"), NOW), "{address}");
        }
        assert!(history.is_empty());
        assert!(history.visit("file:///tmp/page.html", None, NOW));
        assert!(history.visit("http://127.0.0.1:8000/", None, NOW));
        assert_eq!(history.len(), 2);
    }

    #[test]
    fn two_addresses_that_differ_only_in_the_fragment_are_one_page() {
        let mut history = History::default();
        history.visit("https://example.org/a#one", Some("A"), NOW);
        history.visit("https://example.org/a#two", None, NOW + 5);
        assert_eq!(history.len(), 1);
        // An empty title does not take the old one away.
        assert_eq!(history.entries[0].title, "A");
        assert_eq!(history.entries[0].visits, [NOW, NOW + 5]);
    }

    #[test]
    fn a_title_is_cut_at_two_hundred_characters() {
        let mut history = History::default();
        history.visit("https://example.org/", Some(&"é".repeat(500)), NOW);
        assert_eq!(history.entries[0].title.chars().count(), MAX_TITLE);
    }

    #[test]
    fn a_title_set_late_changes_the_title_and_is_not_a_visit() {
        let mut history = History::default();
        history.visit("https://example.org/", None, NOW);
        assert!(history.retitle("https://example.org/#x", "Late"));
        assert!(!history.retitle("https://example.org/", "Late"));
        assert!(!history.retitle("https://other.test/", "Late"));
        assert_eq!(history.entries[0].title, "Late");
        assert_eq!(history.entries[0].visits.len(), 1);
    }

    #[test]
    fn visits_older_than_ninety_days_and_beyond_fifty_go_and_so_does_a_page_with_none() {
        let mut history = History::default();
        history.visit("https://old.test/", None, NOW - KEEP_SECONDS - 10);
        history.visit("https://busy.test/", None, NOW - KEEP_SECONDS - 10);
        for number in 0..60 {
            history.visit("https://busy.test/", None, NOW - 100 + number);
        }
        history.trim(NOW);
        assert!(history.get("https://old.test/").is_none());
        let busy = history.get("https://busy.test/").unwrap();
        assert_eq!(busy.visits.len(), MAX_VISITS);
        assert_eq!(busy.last(), NOW - 100 + 59);
        assert!(busy.visits.iter().all(|visit| *visit >= NOW - 100));
    }

    #[test]
    fn at_most_five_thousand_pages_are_kept_the_last_visited() {
        let mut history = History::default();
        for number in 0..(MAX_PAGES + 20) {
            history.entries.push(Entry {
                url: format!("https://p.test/{number}"),
                title: String::new(),
                visits: vec![NOW - 1_000_000 + number as u64],
            });
        }
        history.trim(NOW);
        assert_eq!(history.len(), MAX_PAGES);
        assert!(history.get("https://p.test/0").is_none());
        assert!(
            history
                .get(&format!("https://p.test/{}", MAX_PAGES + 19))
                .is_some()
        );
    }

    #[test]
    fn a_page_and_a_site_are_taken_away_and_given_back() {
        let mut history = History::default();
        history.visit("https://example.org/a", Some("A"), NOW);
        history.visit("https://www.example.org/b", Some("B"), NOW + 1);
        history.visit("https://other.test/", Some("O"), NOW + 2);
        let before = history.clone();
        let gone = history.remove("https://example.org/a").unwrap();
        assert_eq!(history.len(), 2);
        history.restore(vec![gone]);
        assert_eq!(history.len(), 3);
        // `www.` is not counted in the site.
        let gone = history.remove_site("example.org");
        assert_eq!(gone.len(), 2);
        assert_eq!(history.len(), 1);
        history.restore(gone);
        let mut a = history.entries.clone();
        let mut b = before.entries;
        a.sort_by(|x, y| x.url.cmp(&y.url));
        b.sort_by(|x, y| x.url.cmp(&y.url));
        assert_eq!(a, b);
    }

    #[test]
    fn a_page_visited_again_after_it_was_deleted_keeps_both_visits_when_it_is_restored() {
        let mut history = History::default();
        history.visit("https://example.org/", Some("A"), NOW);
        let gone = history.remove("https://example.org/").unwrap();
        history.visit("https://example.org/", Some("A"), NOW + 60);
        history.restore(vec![gone]);
        assert_eq!(history.entries[0].visits, [NOW, NOW + 60]);
    }

    #[test]
    fn clearing_from_a_time_takes_the_visits_from_then_and_the_pages_left_with_none() {
        let mut history = History::default();
        history.visit("https://a.test/", None, NOW - 7200);
        history.visit("https://b.test/", None, NOW - 7200);
        history.visit("https://b.test/", None, NOW - 60);
        history.visit("https://c.test/", None, NOW - 30);
        let gone = history.clear_since(Some(NOW - 3600));
        assert_eq!(gone, 1);
        assert!(history.get("https://c.test/").is_none());
        assert_eq!(history.get("https://b.test/").unwrap().visits, [NOW - 7200]);
        assert!(history.get("https://a.test/").is_some());
        assert_eq!(history.clear_since(None), 2);
        assert!(history.is_empty());
    }

    #[test]
    fn search_needs_every_word_and_puts_the_page_visited_last_first() {
        let mut history = History::default();
        history.visit(
            "https://doc.rust-lang.org/book/",
            Some("The Rust Book"),
            NOW,
        );
        history.visit(
            "https://example.org/reviews",
            Some("Rust book reviews"),
            NOW + 10,
        );
        history.visit("https://python.org/", Some("Python"), NOW + 20);
        let names = |found: Vec<&Entry>| -> Vec<String> {
            found
                .iter()
                .map(|entry| entry.name().into_owned())
                .collect()
        };
        assert_eq!(
            names(history.search("")),
            ["Python", "Rust book reviews", "The Rust Book"]
        );
        assert_eq!(
            names(history.search("RUST book")),
            ["Rust book reviews", "The Rust Book"]
        );
        assert_eq!(names(history.search("rust reviews")), ["Rust book reviews"]);
        assert!(history.search("rust python").is_empty());
    }

    #[test]
    fn recent_visits_count_the_last_ninety_days() {
        let entry = Entry {
            url: "https://a.test/".to_owned(),
            title: String::new(),
            visits: vec![NOW - KEEP_SECONDS - 1, NOW - KEEP_SECONDS, NOW],
        };
        assert_eq!(entry.recent_visits(NOW), 2);
        assert_eq!(entry.name(), "a.test");
        assert_eq!(entry.site(), "a.test");
    }
}
