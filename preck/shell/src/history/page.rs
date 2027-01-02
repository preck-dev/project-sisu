// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The history page as a machine that takes one key at a time (rules HI4 to HI6 of
//! `docs/design/ux/history.md`). It knows nothing of Iced or of the engine, so the page test needs
//! neither: it presses the keys the window passes on and reads what the window would draw
//! ([`super::describe`]).
//!
//! The window holds one of these from the start, whether or not a tab shows the page: it is what
//! a finished load, the command and the address field's suggestions ask.

use std::cell::RefCell;
use std::rc::Rc;

use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};
use unicode_segmentation::UnicodeSegmentation;

use super::clear::{Data, Form, Range, Request};
use super::model::{Deleted, Entry, History, site_of};
use crate::strings::history as words;

/// The most rows the page draws (rule HI4).
pub const MAX_ROWS: usize = 200;

/// The words over the rows of one day.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Day {
    pub heading: String,
    /// The date, beside "Today" and "Yesterday".
    pub date: Option<String>,
}

/// A place the keyboard can be on the page.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum Stop {
    Search,
    /// The button that takes back the last deletion (rule HI6).
    Undo,
    /// The button that opens and closes the form that clears browsing data (rule CL1).
    ClearOpen,
    /// A time of the form, a box of it, and its two buttons.
    Range(Range),
    Box(Data),
    ClearYes,
    ClearCancel,
    /// The name of a page: pressing it opens the page. The page is named by its kept address.
    Open(String),
    Delete(String),
    DeleteSite(String),
    /// The three dots of a row, which open its menu.
    More(String),
    /// "Open in a new tab" of that menu.
    NewTab(String),
}

/// The keys the page takes. Text arrives through [`Page::text`] and [`Page::backspace`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Key {
    Tab,
    ShiftTab,
    Space,
    Enter,
    Escape,
    Up,
    Down,
}

fn local(zone: &TimeZone, seconds: u64) -> ZonedDateTime {
    i64::try_from(seconds)
        .ok()
        .and_then(|seconds| Timestamp::from_second(seconds).ok())
        .unwrap_or(Timestamp::UNIX_EPOCH)
        .to_zoned_datetime(zone.clone())
}

/// The day of `seconds` as the lists head it, seen at `now` in `zone` (the history and the
/// downloads).
pub fn day_at(zone: &TimeZone, now: u64, seconds: u64) -> Day {
    let day = local(zone, seconds).date();
    let today = local(zone, now).date();
    let date = if day.year() == today.year() {
        day.strftime("%A %-d %B").to_string()
    } else {
        day.strftime("%A %-d %B %Y").to_string()
    };
    let word = if day == today {
        Some(words::TODAY)
    } else if today.yesterday().is_ok_and(|yesterday| day == yesterday) {
        Some(words::YESTERDAY)
    } else {
        None
    };
    match word {
        Some(word) => Day {
            heading: word.to_owned(),
            date: Some(date),
        },
        None => Day {
            heading: date,
            date: None,
        },
    }
}

#[derive(Clone, Debug)]
pub struct Page {
    /// What is kept. The one part of the page that every window of a profile shares.
    pub history: Rc<RefCell<History>>,
    pub search: String,
    pub focus: Stop,
    /// What the last deletion took, which Undo gives back (rule HI6).
    pub removed: Option<Vec<Entry>>,
    /// The line under the heading: what was just done.
    pub line: Option<String>,
    /// Why the file could not be read, if it could not (rule HI2): nothing is kept then.
    pub unreadable: Option<String>,
    /// Whether pages are being added (rule HI3: the setting `history.keep`).
    pub keeping: bool,
    /// The form that clears browsing data, while it is open (rule CL1).
    pub form: Option<Form>,
    /// The time the page is drawn for, in seconds since 1 January 1970: what "3 hours ago" is
    /// counted from. The window sets it before it describes the page.
    pub now: u64,
    /// The time zone that the days and the clock times of the list are told in. The window sets
    /// the system's; nothing of it is sent.
    pub zone: TimeZone,
    /// The address of the row whose menu is open.
    pub menu: Option<String>,
    open_new: Option<String>,
    changed: bool,
    open: Option<String>,
    clear: Option<Request>,
    deleted: Option<Deleted>,
}

impl Page {
    pub fn new(history: History, unreadable: Option<String>) -> Page {
        Page::over(Rc::new(RefCell::new(history)), unreadable)
    }

    /// A page of its own over a history that another page may show too.
    pub fn over(history: Rc<RefCell<History>>, unreadable: Option<String>) -> Page {
        Page {
            history,
            search: String::new(),
            focus: Stop::Search,
            removed: None,
            line: None,
            unreadable,
            keeping: true,
            form: None,
            now: 0,
            zone: TimeZone::UTC,
            menu: None,
            open_new: None,
            changed: false,
            open: None,
            clear: None,
            deleted: None,
        }
    }

    /// The page with a history of its own, a copy of this one. A `clone` shares it.
    #[cfg(all(test, feature = "window"))]
    pub(crate) fn copy(&self) -> Page {
        let history = Rc::new(RefCell::new(self.history.borrow().clone()));
        Page {
            history,
            ..self.clone()
        }
    }

    /// Whether anything is written: not when the file could not be read.
    pub fn can_write(&self) -> bool {
        self.unreadable.is_none()
    }

    /// Shows the page afresh, as it is when a tab goes to it.
    pub fn open(&mut self) {
        self.search.clear();
        self.removed = None;
        self.line = None;
        self.form = None;
        self.menu = None;
        self.focus = Stop::Search;
    }

    /// Shows the page with the form that clears browsing data open, the keyboard on its first
    /// time: what the command and the button of Settings do (rule CL1).
    pub fn open_clearing(&mut self) {
        self.open();
        self.form = Some(Form::default());
        self.focus = Stop::Range(Range::LastHour);
    }

    /// What the form asked to clear, once: the window carries out what is not the history
    /// (rule CL2). The history is cleared by the page itself.
    pub fn take_clear(&mut self) -> Option<Request> {
        self.clear.take()
    }

    /// The page or the site that a button just deleted, once: the window forgets its closed
    /// tabs (rule CL2). Undo does not bring those back.
    pub fn take_deleted(&mut self) -> Option<Deleted> {
        self.deleted.take()
    }

    /// The address of the page that was pressed, once.
    pub fn take_open(&mut self) -> Option<String> {
        self.open.take()
    }

    /// The address to open in a new tab, once.
    pub fn take_new_tab(&mut self) -> Option<String> {
        self.open_new.take()
    }

    /// Whether there is a change that has not been taken to be written.
    pub fn is_changed(&self) -> bool {
        self.changed
    }

    /// Whether the history changed since this was last asked, so that it is written.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// A page finished loading (rule HI1). Nothing is added while the setting is off (rule HI3).
    /// Returns whether the page was added.
    pub fn visit(&mut self, address: &str, title: Option<&str>, now: u64) -> bool {
        if !self.keeping {
            return false;
        }
        let kept = self.history.borrow_mut().visit(address, title, now);
        self.changed |= kept;
        kept
    }

    /// The title of a page changed after it loaded. Not a visit, and nothing is added while the
    /// setting is off.
    pub fn retitle(&mut self, address: &str, title: &str) {
        if self.keeping && self.history.borrow_mut().retitle(address, title) {
            self.changed = true;
        }
    }

    /// Takes a page out of the list without a line or an Undo: what Shift+Delete does on a row of
    /// the address field's suggestions (rule HI7). Returns whether it was there.
    pub fn forget(&mut self, address: &str) -> bool {
        let gone = self.history.borrow_mut().remove(address).is_some();
        self.changed |= gone;
        gone
    }

    /// The pages the search finds, the one visited last first.
    pub fn found(&self) -> Vec<Entry> {
        let history = self.history.borrow();
        history.search(&self.search).into_iter().cloned().collect()
    }

    /// How many pages the search finds.
    pub fn found_count(&self) -> usize {
        self.history.borrow().search(&self.search).len()
    }

    /// The rows drawn: the first [`MAX_ROWS`] of what was found (rule HI4).
    pub fn rows(&self) -> Vec<Entry> {
        let history = self.history.borrow();
        let found = history.search(&self.search);
        found.into_iter().take(MAX_ROWS).cloned().collect()
    }

    /// The clock time of the latest visit, "14:05".
    pub fn time_of(&self, entry: &Entry) -> String {
        self.local(entry.last()).strftime("%H:%M").to_string()
    }

    /// The day of the latest visit, as the heading over its rows: "Today" and "Yesterday" with
    /// the date beside them, and any other day by its date alone.
    pub fn day_of(&self, entry: &Entry) -> Day {
        day_at(&self.zone, self.now, entry.last())
    }

    fn local(&self, seconds: u64) -> ZonedDateTime {
        local(&self.zone, seconds)
    }

    /// Every stop of the keyboard, in the order of Tab.
    pub fn stops(&self) -> Vec<Stop> {
        let mut stops = vec![Stop::Search, Stop::ClearOpen];
        stops.extend(self.form_stops());
        // The form stands in for the list while it is open (rule CL1).
        if self.form.is_some() {
            return stops;
        }
        if self.removed.is_some() {
            stops.push(Stop::Undo);
        }
        for entry in self.rows() {
            stops.push(Stop::Open(entry.url.clone()));
            stops.push(Stop::More(entry.url.clone()));
            if self.menu.as_ref() == Some(&entry.url) {
                stops.extend(menu_stops(&entry.url, &entry.site()));
            }
            stops.push(Stop::Delete(entry.url.clone()));
        }
        stops
    }

    /// The stops of the form, if it is open: the times, the boxes and the two buttons.
    pub fn form_stops(&self) -> Vec<Stop> {
        if self.form.is_none() {
            return Vec::new();
        }
        Range::ALL
            .into_iter()
            .map(Stop::Range)
            .chain(Data::ALL.into_iter().map(Stop::Box))
            .chain([Stop::ClearYes, Stop::ClearCancel])
            .collect()
    }

    /// Puts the keyboard on a stop, or on the search field if the stop is not there.
    fn go_to(&mut self, stop: Stop) {
        self.focus = if self.stops().contains(&stop) {
            stop
        } else {
            Stop::Search
        };
    }

    /// One key. Returns whether the page used it; Escape that it did not use is the window's.
    pub fn press(&mut self, key: Key) -> bool {
        match key {
            Key::Tab | Key::ShiftTab => {
                let order = self.stops();
                let at = order
                    .iter()
                    .position(|stop| *stop == self.focus)
                    .unwrap_or(0);
                let next = if key == Key::Tab {
                    (at + 1) % order.len()
                } else {
                    (at + order.len() - 1) % order.len()
                };
                self.focus = order[next].clone();
                self.close_menu_if_left();
                true
            },
            Key::Up | Key::Down => {
                self.arrow(key == Key::Down);
                true
            },
            Key::Escape => {
                if let Some(url) = self.menu.take() {
                    self.focus = Stop::More(url);
                    true
                } else if self.form.is_some() && self.focus != Stop::Search {
                    self.close_form();
                    true
                } else if self.focus == Stop::Search && !self.search.is_empty() {
                    self.search.clear();
                    true
                } else {
                    false
                }
            },
            Key::Enter => {
                match self.focus.clone() {
                    Stop::Search => {},
                    stop => self.activate(stop),
                }
                true
            },
            Key::Space => {
                match self.focus.clone() {
                    Stop::Search => self.text(" "),
                    stop => self.activate(stop),
                }
                true
            },
        }
    }

    /// Up and Down move between the names of the pages, and from the search field to the first
    /// of them.
    fn arrow(&mut self, down: bool) {
        let form = self.form_stops();
        if let Some(at) = form.iter().position(|stop| *stop == self.focus) {
            let next = if down {
                (at + 1).min(form.len() - 1)
            } else {
                at.saturating_sub(1)
            };
            self.focus = form[next].clone();
            return;
        }
        if let Some(url) = self.menu.clone() {
            let items = menu_stops(&url, &site_of(&url));
            if let Some(at) = items.iter().position(|stop| *stop == self.focus) {
                let next = if down {
                    (at + 1).min(items.len() - 1)
                } else {
                    at.saturating_sub(1)
                };
                self.focus = items[next].clone();
                return;
            }
        }
        let opens: Vec<Stop> = self
            .stops()
            .into_iter()
            .filter(|stop| matches!(stop, Stop::Open(_)))
            .collect();
        let at = opens.iter().position(|stop| *stop == self.focus);
        let next = match (at, down) {
            (Some(at), true) => opens.get(at + 1).cloned(),
            (Some(0), false) => Some(Stop::Search),
            (Some(at), false) => opens.get(at - 1).cloned(),
            (None, true) if matches!(self.focus, Stop::Search | Stop::Undo | Stop::ClearOpen) => {
                opens.first().cloned()
            },
            _ => None,
        };
        if let Some(stop) = next {
            self.focus = stop;
            self.close_menu_if_left();
        }
    }

    /// Closes the menu of a row when the keyboard is no longer on the row's dots or in the menu.
    pub(crate) fn close_menu_if_left(&mut self) {
        let Some(url) = &self.menu else {
            return;
        };
        let inside = self.focus == Stop::More(url.clone()) ||
            menu_stops(url, &site_of(url)).contains(&self.focus);
        if !inside {
            self.menu = None;
        }
    }

    /// A press outside the open menu closes it and does nothing else.
    pub fn close_menu(&mut self) {
        if let Some(url) = self.menu.take() {
            self.focus = Stop::More(url);
        }
    }

    /// Text typed with the keyboard on the search field. Control characters are dropped.
    pub fn text(&mut self, typed: &str) {
        let typed: String = typed.chars().filter(|c| !c.is_control()).collect();
        if typed.is_empty() || self.focus != Stop::Search {
            return;
        }
        self.search.push_str(&typed);
        self.menu = None;
    }

    /// Backspace in the search field: takes away the last character as a person sees it.
    pub fn backspace(&mut self) {
        if self.focus == Stop::Search &&
            let Some((start, _)) = self.search.grapheme_indices(true).next_back()
        {
            self.search.truncate(start);
        }
    }

    /// A click, or a press on a control of the interface: the keyboard goes to the stop, and a
    /// button is pressed.
    pub fn click(&mut self, stop: Stop) {
        if !self.stops().contains(&stop) {
            return;
        }
        self.focus = stop.clone();
        if stop != Stop::Search {
            self.activate(stop);
        }
        self.close_menu_if_left();
    }

    fn activate(&mut self, stop: Stop) {
        match stop {
            Stop::Search => {},
            Stop::ClearOpen => {
                if self.form.is_some() {
                    self.close_form();
                } else {
                    self.form = Some(Form::default());
                    self.menu = None;
                    self.say(None);
                    self.focus = Stop::Range(Range::LastHour);
                }
            },
            Stop::Range(range) => {
                if let Some(form) = &mut self.form {
                    form.range = range;
                }
            },
            Stop::Box(data) => {
                if let Some(form) = &mut self.form {
                    form.toggle(data);
                    self.say(None);
                }
            },
            Stop::ClearYes => self.clear_now(),
            Stop::ClearCancel => self.close_form(),
            Stop::Open(url) => self.open = Some(url),
            Stop::NewTab(url) => {
                self.menu = None;
                self.focus = Stop::More(url.clone());
                self.open_new = Some(url);
            },
            Stop::More(url) => {
                if self.menu.take().as_ref() != Some(&url) {
                    self.focus = Stop::NewTab(url.clone());
                    self.menu = Some(url);
                }
            },
            Stop::Delete(url) => {
                let place = self.rows().iter().position(|entry| entry.url == url);
                let Some(gone) = self.history.borrow_mut().remove(&url) else {
                    return;
                };
                self.line = Some(words::deleted(&gone.name()));
                self.deleted = Some(Deleted::Page(url));
                self.removed = Some(vec![gone]);
                self.menu = None;
                self.changed = true;
                self.go_to_row(place);
            },
            Stop::DeleteSite(url) => {
                let site = site_of(&url);
                if site.is_empty() {
                    return;
                }
                let place = self.rows().iter().position(|entry| entry.url == url);
                let gone = self.history.borrow_mut().remove_site(&site);
                if gone.is_empty() {
                    return;
                }
                self.line = Some(words::deleted_site(&site, gone.len()));
                self.deleted = Some(Deleted::Site(site));
                self.removed = Some(gone);
                self.menu = None;
                self.changed = true;
                self.go_to_row(place);
            },
            Stop::Undo => {
                if let Some(entries) = self.removed.take() {
                    self.history.borrow_mut().restore(entries);
                    self.changed = true;
                    self.line = None;
                }
                self.focus = Stop::Search;
            },
        }
    }

    /// Puts other words in the line under the page, or takes it away. "Undo" stands beside
    /// the line of a deletion and is drawn only with it, so it goes too.
    fn say(&mut self, line: Option<String>) {
        self.line = line;
        self.removed = None;
    }

    /// The cookies of the last [`Request`] could not be put on the disk: the line no longer
    /// says that it is done.
    pub fn cookies_not_saved(&mut self) {
        self.say(Some(words::COOKIES_NOT_SAVED.to_owned()));
    }

    /// Closes the form with nothing cleared, and the keyboard goes to the button that opened it.
    fn close_form(&mut self) {
        self.form = None;
        self.focus = Stop::ClearOpen;
    }

    /// "Clear" (rules CL1 and CL2): the history of the time is taken away here, and the rest is
    /// left for the window in a [`Request`]. With no box ticked nothing is done, and the line
    /// says so.
    fn clear_now(&mut self) {
        let Some(form) = &self.form else {
            return;
        };
        let data = form.chosen();
        if data.is_empty() {
            self.say(Some(words::CLEAR_NONE.to_owned()));
            return;
        }
        let range = form.range;
        let since = range.since(self.now);
        if data.contains(&Data::History) {
            let before = self.history.borrow().clone();
            self.history.borrow_mut().clear_since(since);
            self.changed |= *self.history.borrow() != before;
        }
        let names: Vec<&str> = data.iter().map(|data| data.label()).collect();
        let pages_keep = data.iter().any(|data| data.held_by_pages());
        // What was deleted a moment ago must not come back after this.
        self.say(Some(words::cleared(&names, pages_keep)));
        self.clear = Some(Request { range, since, data });
        self.close_form();
    }

    /// After a row went, the keyboard goes to the name of the row that took its place, or to the
    /// last one, or to the search field if there is none.
    fn go_to_row(&mut self, place: Option<usize>) {
        let rows = self.rows();
        let target = place
            .map(|place| place.min(rows.len().saturating_sub(1)))
            .and_then(|place| rows.get(place))
            .map(|entry| Stop::Open(entry.url.clone()));
        self.go_to(target.unwrap_or(Stop::Search));
    }
}

/// The entries of the menu of a row, in their order. A file has no site, so its menu has no
/// "Delete all from this site".
pub fn menu_stops(url: &str, site: &str) -> Vec<Stop> {
    let mut stops = vec![Stop::NewTab(url.to_owned())];
    if !site.is_empty() {
        stops.push(Stop::DeleteSite(url.to_owned()));
    }
    stops
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000;

    fn page() -> Page {
        let mut page = Page::new(History::default(), None);
        page.now = NOW;
        page.visit(
            "https://doc.rust-lang.org/book/",
            Some("The Rust Book"),
            NOW - 7200,
        );
        page.visit("https://example.org/a", Some("Example A"), NOW - 600);
        page.visit("https://www.example.org/b", Some("Example B"), NOW - 60);
        page.visit("file:///tmp/local.html", Some("A local page"), NOW - 10);
        page
    }

    fn type_in(page: &mut Page, text: &str) {
        for c in text.chars() {
            page.text(&c.to_string());
        }
    }

    #[test]
    fn rows_are_the_pages_visited_last_first_and_a_search_narrows_them() {
        let mut page = page();
        let rows = page.rows();
        let names: Vec<_> = rows.iter().map(|entry| entry.name()).collect();
        assert_eq!(
            names,
            ["A local page", "Example B", "Example A", "The Rust Book"]
        );
        type_in(&mut page, "example");
        let rows = page.rows();
        let names: Vec<_> = rows.iter().map(|entry| entry.name()).collect();
        assert_eq!(names, ["Example B", "Example A"]);
        page.backspace();
        assert_eq!(page.search, "exampl");
    }

    // `NOW` is Friday 15 January 2027, 08:00 in UTC.
    #[test]
    fn each_row_has_its_clock_time_in_the_zone_of_the_page() {
        let mut page = page();
        let times = |page: &Page| -> Vec<String> {
            page.rows()
                .iter()
                .map(|entry| page.time_of(entry))
                .collect()
        };
        assert_eq!(times(&page), ["07:59", "07:59", "07:50", "06:00"]);
        page.zone = TimeZone::fixed(jiff::tz::offset(2));
        assert_eq!(times(&page), ["09:59", "09:59", "09:50", "08:00"]);
    }

    #[test]
    fn a_day_is_today_yesterday_or_its_date_with_the_year_when_it_is_another() {
        let mut page = Page::new(History::default(), None);
        page.now = NOW;
        for (number, ago) in [0, 86_400, 2 * 86_400, 20 * 86_400].into_iter().enumerate() {
            page.visit(&format!("https://d.test/{number}"), None, NOW - ago);
        }
        let days: Vec<(String, Option<String>)> = page
            .rows()
            .iter()
            .map(|entry| page.day_of(entry))
            .map(|day| (day.heading, day.date))
            .collect();
        let day = |heading: &str, date: Option<&str>| (heading.to_owned(), date.map(str::to_owned));
        assert_eq!(
            days,
            [
                day("Today", Some("Friday 15 January")),
                day("Yesterday", Some("Thursday 14 January")),
                day("Wednesday 13 January", None),
                day("Saturday 26 December 2026", None),
            ]
        );
        // Midnight is the zone's: nine hours west it is still Thursday.
        page.zone = TimeZone::fixed(jiff::tz::offset(-9));
        let first = page.day_of(&page.rows()[0]);
        assert_eq!(first.date.as_deref(), Some("Thursday 14 January"));
    }

    #[test]
    fn no_more_than_two_hundred_rows_are_drawn_and_a_search_reaches_the_rest() {
        let mut page = Page::new(History::default(), None);
        page.now = NOW;
        for number in 0..250 {
            page.visit(
                &format!("https://p.test/{number}"),
                Some(&format!("Page {number}")),
                NOW - 1000 + number,
            );
        }
        assert_eq!(page.rows().len(), MAX_ROWS);
        assert_eq!(page.found().len(), 250);
        // The oldest are not drawn, and a search finds them.
        assert!(!page.rows().iter().any(|entry| entry.name() == "Page 0"));
        type_in(&mut page, "page 0");
        assert!(page.found().iter().any(|entry| entry.name() == "Page 0"));
        assert_eq!(page.rows()[0].name(), "Page 240");
    }

    #[test]
    fn deleting_a_page_takes_it_away_says_so_and_undo_gives_it_back() {
        let mut page = page();
        page.click(Stop::Delete("https://example.org/a".to_owned()));
        assert_eq!(page.line.as_deref(), Some("Deleted: Example A"));
        assert!(page.history.borrow().get("https://example.org/a").is_none());
        assert!(page.take_changed());
        assert!(page.stops().contains(&Stop::Undo));
        // The keyboard stays in the list, on the row that took its place.
        assert_eq!(
            page.focus,
            Stop::Open("https://doc.rust-lang.org/book/".to_owned())
        );
        page.click(Stop::Undo);
        assert!(page.history.borrow().get("https://example.org/a").is_some());
        assert_eq!(page.line, None);
        assert!(!page.stops().contains(&Stop::Undo));
        assert_eq!(page.focus, Stop::Search);
    }

    #[test]
    fn deleting_a_site_takes_every_page_of_the_host_without_www_and_the_line_counts_them() {
        let mut page = page();
        page.click(Stop::More("https://example.org/a".to_owned()));
        page.click(Stop::DeleteSite("https://example.org/a".to_owned()));
        assert_eq!(page.menu, None);
        assert_eq!(page.line.as_deref(), Some("Deleted 2 pages of example.org"));
        assert_eq!(page.history.borrow().len(), 2);
        assert!(page.stops().contains(&Stop::Undo));
        page.click(Stop::Undo);
        assert_eq!(page.history.borrow().len(), 4);
    }

    #[test]
    fn a_file_has_no_site_to_delete_all_from() {
        let mut page = page();
        let file = "file:///tmp/local.html".to_owned();
        page.click(Stop::More(file.clone()));
        assert!(page.stops().contains(&Stop::NewTab(file.clone())));
        assert!(!page.stops().contains(&Stop::DeleteSite(file.clone())));
        page.click(Stop::DeleteSite(file));
        assert_eq!(page.history.borrow().len(), 4);
    }

    const BOOK: &str = "https://doc.rust-lang.org/book/";
    const A: &str = "https://example.org/a";

    #[test]
    fn the_dots_open_one_menu_with_the_keyboard_in_it_and_close_it_again() {
        let mut page = page();
        assert!(!page.stops().contains(&Stop::NewTab(A.to_owned())));
        page.click(Stop::More(A.to_owned()));
        assert_eq!(page.focus, Stop::NewTab(A.to_owned()));
        // Up and Down stay in the menu.
        page.press(Key::Up);
        assert_eq!(page.focus, Stop::NewTab(A.to_owned()));
        page.press(Key::Down);
        assert_eq!(page.focus, Stop::DeleteSite(A.to_owned()));
        page.press(Key::Down);
        assert_eq!(page.focus, Stop::DeleteSite(A.to_owned()));
        // Escape closes it and goes back to the dots.
        assert!(page.press(Key::Escape));
        assert_eq!(
            (page.menu.clone(), page.focus.clone()),
            (None, Stop::More(A.to_owned()))
        );
        // Enter opens it, and Enter on the dots closes it.
        page.press(Key::Enter);
        page.press(Key::ShiftTab);
        assert_eq!(page.focus, Stop::More(A.to_owned()));
        assert!(page.menu.is_some(), "on the dots the menu stays");
        page.press(Key::Enter);
        assert_eq!(page.menu, None);
        // Another row's dots take the menu over.
        page.click(Stop::More(A.to_owned()));
        page.click(Stop::More(BOOK.to_owned()));
        assert_eq!(page.menu.as_deref(), Some(BOOK));
    }

    #[test]
    fn leaving_the_menu_closes_it() {
        let mut page = page();
        // Tab past its last entry.
        page.click(Stop::More(A.to_owned()));
        page.press(Key::Tab);
        assert!(page.menu.is_some());
        page.press(Key::Tab);
        assert_eq!(
            (page.menu.clone(), page.focus.clone()),
            (None, Stop::Delete(A.to_owned()))
        );
        // A press elsewhere on the page.
        page.click(Stop::More(A.to_owned()));
        page.click(Stop::Search);
        assert_eq!(page.menu, None);
        // A press outside the menu.
        page.click(Stop::More(A.to_owned()));
        page.close_menu();
        assert_eq!(
            (page.menu.clone(), page.focus.clone()),
            (None, Stop::More(A.to_owned()))
        );
        page.click(Stop::More(A.to_owned()));
        page.open();
        assert_eq!(page.menu, None);
        page.click(Stop::More(A.to_owned()));
        page.click(Stop::ClearOpen);
        assert_eq!(page.menu, None);
    }

    #[test]
    fn open_in_a_new_tab_is_handed_over_once_and_closes_the_menu() {
        let mut page = page();
        page.click(Stop::More(A.to_owned()));
        page.press(Key::Enter);
        assert_eq!(page.take_new_tab().as_deref(), Some(A));
        assert_eq!(page.take_new_tab(), None);
        assert_eq!(page.take_open(), None);
        assert_eq!((page.menu, page.focus), (None, Stop::More(A.to_owned())));
    }

    #[test]
    fn tab_goes_round_the_stops_and_the_arrows_go_between_the_names_of_pages() {
        let mut page = page();
        assert_eq!(page.focus, Stop::Search);
        page.press(Key::Down);
        assert_eq!(page.focus, Stop::Open("file:///tmp/local.html".to_owned()));
        page.press(Key::Down);
        assert_eq!(
            page.focus,
            Stop::Open("https://www.example.org/b".to_owned())
        );
        page.press(Key::Up);
        page.press(Key::Up);
        assert_eq!(page.focus, Stop::Search);
        page.press(Key::ShiftTab);
        assert_eq!(
            page.focus,
            Stop::Delete("https://doc.rust-lang.org/book/".to_owned())
        );
        page.press(Key::ShiftTab);
        assert_eq!(
            page.focus,
            Stop::More("https://doc.rust-lang.org/book/".to_owned())
        );
        page.press(Key::Tab);
        page.press(Key::Tab);
        assert_eq!(page.focus, Stop::Search);
        // Every row has its name, the dots and the cross; the search field and the button that
        // opens the form come first.
        assert_eq!(page.stops().len(), 2 + 4 * 3);
    }

    /// Ticks a box of the form, as a click does.
    fn tick(page: &mut Page, data: Data) {
        page.click(Stop::Box(data));
    }

    #[test]
    fn the_button_opens_the_form_with_the_last_hour_and_no_box_ticked_and_cancel_closes_it() {
        let mut page = page();
        assert!(page.form.is_none());
        page.click(Stop::ClearOpen);
        let form = page.form.clone().expect("the form is open");
        assert_eq!(form.range, Range::LastHour);
        assert!(form.chosen().is_empty());
        // The keyboard is on the first time, and Tab goes through the form in order.
        assert_eq!(page.focus, Stop::Range(Range::LastHour));
        page.press(Key::Tab);
        assert_eq!(page.focus, Stop::Range(Range::Last24Hours));
        // Escape closes the form, and the keyboard goes back to the button.
        assert!(page.press(Key::Escape));
        assert!(page.form.is_none());
        assert_eq!(page.focus, Stop::ClearOpen);
        // Pressing the button again opens it, and pressing it once more closes it.
        page.click(Stop::ClearOpen);
        assert!(page.form.is_some());
        page.click(Stop::ClearOpen);
        assert!(page.form.is_none());
    }

    #[test]
    fn clear_with_no_box_ticked_changes_nothing_and_says_to_choose() {
        let mut page = page();
        page.take_changed();
        page.click(Stop::ClearOpen);
        page.click(Stop::ClearYes);
        assert_eq!(page.line.as_deref(), Some(words::CLEAR_NONE));
        assert!(page.form.is_some(), "the form stays open");
        assert_eq!(page.history.borrow().len(), 4);
        assert_eq!(page.take_clear(), None);
        assert!(!page.take_changed());
    }

    #[test]
    fn the_last_hour_of_history_is_cleared_and_the_rest_is_kept() {
        let mut page = page();
        page.click(Stop::ClearOpen);
        tick(&mut page, Data::History);
        page.click(Stop::ClearYes);
        // The pages visited 600, 60 and 10 seconds ago go; the one from two hours ago stays.
        let rows = page.rows();
        let names: Vec<_> = rows.iter().map(|entry| entry.name()).collect();
        assert_eq!(names, ["The Rust Book"]);
        assert!(page.form.is_none());
        assert_eq!(page.focus, Stop::ClearOpen);
        assert_eq!(page.line.as_deref(), Some("Cleared: history."));
        assert!(page.take_changed(), "the file is written");
        let request = page.take_clear().expect("the window is asked");
        assert_eq!(request.since, Some(NOW - 3600));
        assert_eq!(request.data, [Data::History]);
        assert_eq!(page.take_clear(), None);
    }

    #[test]
    fn a_longer_time_takes_the_older_visits_and_everything_takes_all() {
        let mut page = page();
        page.click(Stop::ClearOpen);
        page.click(Stop::Range(Range::Last24Hours));
        tick(&mut page, Data::History);
        page.click(Stop::ClearYes);
        assert!(page.history.borrow().is_empty());
        // Everything, on a list that has a page with an old and a new visit.
        let mut page = Page::new(History::default(), None);
        page.now = NOW;
        page.visit("https://a.test/", Some("A"), NOW - 3 * 86_400);
        page.visit("https://a.test/", Some("A"), NOW - 60);
        page.visit("https://b.test/", Some("B"), NOW - 100_000);
        page.click(Stop::ClearOpen);
        page.click(Stop::Range(Range::Last24Hours));
        tick(&mut page, Data::History);
        page.click(Stop::ClearYes);
        // The page with an old visit stays with the old visit only, and the other is whole.
        assert_eq!(page.history.borrow().len(), 2);
        assert_eq!(
            page.history.borrow().get("https://a.test/").unwrap().visits,
            [NOW - 3 * 86_400]
        );
        page.click(Stop::ClearOpen);
        page.click(Stop::Range(Range::Everything));
        tick(&mut page, Data::History);
        page.click(Stop::ClearYes);
        assert!(page.history.borrow().is_empty());
    }

    #[test]
    fn what_the_window_must_clear_is_handed_over_and_the_line_says_what_pages_keep() {
        let mut page = page();
        page.take_changed();
        page.click(Stop::ClearOpen);
        page.click(Stop::Range(Range::Last7Days));
        tick(&mut page, Data::Cookies);
        tick(&mut page, Data::Downloads);
        tick(&mut page, Data::Answers);
        tick(&mut page, Data::Answers);
        page.click(Stop::ClearYes);
        let request = page.take_clear().expect("the window is asked");
        assert_eq!(request.range, Range::Last7Days);
        assert_eq!(request.data, [Data::Cookies, Data::Downloads]);
        assert_eq!(page.history.borrow().len(), 4, "the history was not ticked");
        assert!(!page.take_changed());
        let line = page.line.clone().unwrap();
        assert!(line.starts_with("Cleared: cookies and site data, the list of downloads."));
        assert!(line.ends_with(words::PAGES_KEEP), "{line}");

        // The window could not save them: the line no longer says that it is done.
        page.cookies_not_saved();
        assert_eq!(page.line.as_deref(), Some(words::COOKIES_NOT_SAVED));
    }

    #[test]
    fn clearing_gives_up_the_undo_of_an_earlier_deletion() {
        let mut page = page();
        page.click(Stop::Delete("https://example.org/a".to_owned()));
        assert!(page.removed.is_some());
        page.click(Stop::ClearOpen);
        tick(&mut page, Data::Cache);
        page.click(Stop::ClearYes);
        assert!(page.removed.is_none());
        assert!(!page.stops().contains(&Stop::Undo));
    }

    #[test]
    fn opening_the_form_takes_away_the_line_and_its_undo() {
        let mut page = page();
        page.click(Stop::Delete("https://example.org/a".to_owned()));
        page.click(Stop::ClearOpen);
        page.click(Stop::ClearCancel);
        assert_eq!(page.line, None);
        assert!(!page.stops().contains(&Stop::Undo));
    }

    #[test]
    fn opening_the_page_afresh_or_for_clearing_closes_an_old_form() {
        let mut page = page();
        page.click(Stop::ClearOpen);
        tick(&mut page, Data::History);
        page.open();
        assert!(page.form.is_none());
        page.open_clearing();
        let form = page.form.clone().expect("open");
        assert!(form.chosen().is_empty(), "no box is ticked on a new form");
        assert_eq!(page.focus, Stop::Range(Range::LastHour));
    }

    #[test]
    fn up_and_down_move_through_the_form_and_stop_at_its_ends() {
        let mut page = page();
        page.open_clearing();
        page.press(Key::Up);
        assert_eq!(page.focus, Stop::Range(Range::LastHour));
        page.press(Key::Down);
        assert_eq!(page.focus, Stop::Range(Range::Last24Hours));
        for _ in 0..20 {
            page.press(Key::Down);
        }
        assert_eq!(page.focus, Stop::ClearCancel);
    }

    #[test]
    fn enter_on_a_name_opens_the_page_once_and_space_in_the_search_field_types_a_space() {
        let mut page = page();
        page.click(Stop::Open("https://example.org/a".to_owned()));
        assert_eq!(page.take_open().as_deref(), Some("https://example.org/a"));
        assert_eq!(page.take_open(), None);
        page.click(Stop::Search);
        type_in(&mut page, "the");
        page.press(Key::Space);
        type_in(&mut page, "rust");
        assert_eq!(page.search, "the rust");
        assert_eq!(page.rows().len(), 1);
    }

    #[test]
    fn escape_clears_the_search_and_is_the_windows_when_there_is_nothing_to_clear() {
        let mut page = page();
        assert!(!page.press(Key::Escape));
        type_in(&mut page, "x");
        assert!(page.press(Key::Escape));
        assert_eq!(page.search, "");
    }

    #[test]
    fn nothing_is_added_while_the_setting_is_off_and_what_is_there_stays() {
        let mut page = page();
        page.keeping = false;
        assert!(!page.visit("https://new.test/", Some("New"), NOW));
        page.retitle("https://example.org/a", "Renamed");
        assert_eq!(page.history.borrow().len(), 4);
        assert_eq!(
            page.history
                .borrow()
                .get("https://example.org/a")
                .unwrap()
                .title,
            "Example A"
        );
        page.take_changed();
        assert!(!page.take_changed());
        assert_eq!(page.rows().len(), 4);
    }

    #[test]
    fn a_page_forgotten_from_the_suggestions_goes_with_no_line() {
        let mut page = page();
        assert!(page.forget("https://example.org/a"));
        assert!(!page.forget("https://example.org/a"));
        assert_eq!(page.line, None);
        assert!(page.removed.is_none());
        assert!(page.take_changed());
    }

    #[test]
    fn opening_the_page_again_starts_afresh() {
        let mut page = page();
        type_in(&mut page, "ex");
        page.click(Stop::Delete("https://example.org/a".to_owned()));
        page.open();
        assert_eq!(page.search, "");
        assert!(page.removed.is_none());
        assert_eq!(page.line, None);
        assert_eq!(page.focus, Stop::Search);
    }
}
