// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the panel under the address field holds as a person types: the line that says what Enter
//! will do, and rows from the open tabs, the bookmarks and the history (rules G1 to G10 and
//! section 4.2 of `docs/design/ux/address-field.md`, rule BK11 of `docs/design/ux/bookmarks.md`
//! and rule HI7 of `docs/design/ux/history.md`). Nothing here sends anything: all of it is made
//! from what is on this computer, with no request, no name lookup and no icon to fetch (rule G2).

use std::cmp::Reverse;

use crate::address::{Typed, read_typed};
use crate::bookmarks::model::{Bookmarks, Path, matches_all, same_page_key, words_of};
use crate::bookmarks::suggest::{self as bookmark_suggest, rank, resting_form};
use crate::history::model::History;
use crate::search_engines;
use crate::strings::settings::fill;
use crate::strings::{self, bookmarks as bookmark_words, history as history_words};
use crate::tab::TabId;

/// The most rows there are (rule G5).
pub const MAX_ROWS: usize = 7;
/// The rows that each kind has of its own (rule G6); the places that a kind does not use go to
/// history first, then to bookmarks, then to tabs.
const TAB_ROOM: usize = 2;
const BOOKMARK_ROOM: usize = 2;
const HISTORY_ROOM: usize = 3;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    /// A tab that is open.
    Tab,
    Bookmark,
    History,
}

impl Kind {
    /// The kind in words, which ends a row (rule G9).
    pub fn words(self) -> &'static str {
        match self {
            Kind::Tab => strings::SWITCH_TO_TAB,
            Kind::Bookmark => bookmark_words::KIND_BOOKMARK,
            Kind::History => history_words::KIND_HISTORY,
        }
    }
}

/// A suggested page.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Row {
    pub kind: Kind,
    /// The place of the bookmark, for a row of bookmarks.
    pub path: Option<Path>,
    /// The tab that a row of the open tabs goes to.
    pub tab: Option<TabId>,
    pub title: String,
    /// The address to load.
    pub url: String,
    /// The address as the row shows it: no scheme, no closing slash (rule G10).
    pub shown: String,
    /// Whether the page was not fetched over an encrypted connection: the row says so in words.
    pub not_secure: bool,
}

impl Row {
    /// The name of the row for a screen reader (rule A4): the title, the address, and the kind
    /// last, with "not secure" before it when it applies.
    pub fn name(&self) -> String {
        let secure = if self.not_secure { ", not secure" } else { "" };
        // The kind of an open tab comes first, because Enter does something else there (A4).
        if self.kind == Kind::Tab {
            return format!(
                "{}: {}, {}{secure}",
                self.kind.words(),
                self.title,
                self.shown
            );
        }
        format!(
            "{}, {}{secure}, {}",
            self.title,
            self.shown,
            self.kind.words().to_lowercase()
        )
    }

    /// Whether Shift+Delete may take the row away (rule HI7): a page of the history, and no
    /// other kind.
    pub fn can_forget(&self) -> bool {
        self.kind == Kind::History
    }
}

fn from_bookmark(row: bookmark_suggest::Row) -> Row {
    Row {
        kind: Kind::Bookmark,
        path: Some(row.path),
        tab: None,
        title: row.title,
        url: row.url,
        shown: row.shown,
        not_secure: row.not_secure,
    }
}

/// A tab that may be offered: one that shows a page of the web and is not the one in front.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenTab {
    pub id: TabId,
    pub title: String,
    pub url: String,
    /// When it was last in front: a larger number is later.
    pub used: u64,
}

fn open_tabs(tabs: &[OpenTab], words: &[String], first: &str) -> Vec<Row> {
    let mut found: Vec<&OpenTab> = tabs
        .iter()
        .filter(|tab| matches_all(words, &tab.title, &tab.url))
        .collect();
    found.sort_by_key(|tab| {
        (
            rank(first, &tab.title, &tab.url),
            Reverse(tab.used),
            &tab.url,
        )
    });
    let mut rows: Vec<Row> = Vec::new();
    for tab in found {
        // A page appears once (rule G8).
        if rows
            .iter()
            .any(|row| same_page_key(&row.url) == same_page_key(&tab.url))
        {
            continue;
        }
        rows.push(Row {
            kind: Kind::Tab,
            path: None,
            tab: Some(tab.id),
            title: tab.title.clone(),
            url: tab.url.clone(),
            shown: resting_form(&tab.url),
            not_secure: tab.url.starts_with("http://"),
        });
    }
    rows
}

/// The rows for what is typed (rules G6 to G8): open tabs first, then bookmarks, then history, a
/// page once, under the first kind that has it; seven rows at most. Typed text with no word gives
/// no rows. `now` is the time, in seconds since 1 January 1970, that the visits of the last 90
/// days are counted to (rule G7).
pub fn suggest(
    tabs: &[OpenTab],
    bookmarks: &Bookmarks,
    history: &History,
    typed: &str,
    now: u64,
) -> Vec<Row> {
    let words = words_of(typed);
    let Some(first) = words.first() else {
        return Vec::new();
    };
    let mut open = open_tabs(tabs, &words, first);
    let is_open = |url: &str| {
        open.iter()
            .any(|row| same_page_key(&row.url) == same_page_key(url))
    };
    let mut kept = bookmark_suggest::all(bookmarks, typed);
    kept.retain(|row| !is_open(&row.url));
    let mut visited: Vec<(u8, usize, u64, Row)> = history
        .search(typed)
        .into_iter()
        .filter(|entry| {
            !is_open(&entry.url) &&
                !kept
                    .iter()
                    .any(|row| same_page_key(&row.url) == same_page_key(&entry.url))
        })
        .map(|entry| {
            (
                rank(first, &entry.title, &entry.url),
                entry.recent_visits(now),
                entry.last(),
                Row {
                    kind: Kind::History,
                    path: None,
                    tab: None,
                    title: entry.name().into_owned(),
                    url: entry.url.clone(),
                    shown: resting_form(&entry.url),
                    not_secure: entry.url.starts_with("http://"),
                },
            )
        })
        .collect();
    // Where the first word is found, then the visits of the last 90 days, then the latest visit,
    // then the address, so that a test always gets the same list (rule G7).
    visited.sort_by(|a, b| {
        (a.0, Reverse(a.1), Reverse(a.2), &a.3.url).cmp(&(
            b.0,
            Reverse(b.1),
            Reverse(b.2),
            &b.3.url,
        ))
    });
    let mut take_open = open.len().min(TAB_ROOM);
    let mut take_kept = kept.len().min(BOOKMARK_ROOM);
    let mut take_visited = visited.len().min(HISTORY_ROOM);
    let mut spare = MAX_ROWS - take_open - take_kept - take_visited;
    for (take, there) in [
        (&mut take_visited, visited.len()),
        (&mut take_kept, kept.len()),
        (&mut take_open, open.len()),
    ] {
        let more = spare.min(there - *take);
        *take += more;
        spare -= more;
    }
    open.truncate(take_open);
    open.into_iter()
        .chain(kept.into_iter().take(take_kept).map(from_bookmark))
        .chain(
            visited
                .into_iter()
                .take(take_visited)
                .map(|(_, _, _, row)| row),
        )
        .collect()
}

/// The first line of the panel: what Enter will do with the text as it stands (section 4.2).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EnterLine {
    /// Search with the engine of this name for these words.
    Search {
        engine: &'static str,
        text: String,
    },
    /// Go to this address, which is drawn by the rules of section 3.
    Go {
        url: String,
        dropped_user: bool,
    },
    Switch(String),
    /// Enter does nothing: why.
    Refused(String),
}

impl EnterLine {
    /// What follows "Enter:" and comes before the address, if the line has one.
    pub fn words(&self) -> String {
        match self {
            EnterLine::Search { engine, text } => {
                fill(strings::ENTER_SEARCH, &[("engine", engine), ("text", text)])
            },
            EnterLine::Go { .. } => strings::ENTER_GO.to_owned(),
            EnterLine::Switch(title) => fill(strings::ENTER_SWITCH, &[("title", title)]),
            EnterLine::Refused(why) => why.clone(),
        }
    }

    /// The whole line in words.
    pub fn spoken(&self) -> String {
        match self {
            EnterLine::Refused(why) => why.clone(),
            EnterLine::Go { url, dropped_user } => {
                let end = if *dropped_user {
                    format!(". {}", strings::USER_DROPPED)
                } else {
                    String::new()
                };
                format!(
                    "{} {} {}{end}",
                    strings::ENTER,
                    self.words(),
                    resting_form(url)
                )
            },
            _ => format!("{} {}", strings::ENTER, self.words()),
        }
    }
}

/// The panel while it is open.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Panel {
    typed: Typed,
    /// The name of the engine that Enter searches with.
    engine: &'static str,
    pub rows: Vec<Row>,
    /// The row that the arrow keys are on.
    pub highlighted: Option<usize>,
}

impl Panel {
    /// The panel for this text, or none where there is nothing to say (rule G3 and S1).
    pub fn new(typed: &str, rows: Vec<Row>) -> Option<Panel> {
        let typed = read_typed(typed);
        (typed != Typed::Nothing).then_some(Panel {
            typed,
            engine: search_engines::engine(search_engines::DEFAULT).name,
            rows,
            highlighted: None,
        })
    }

    /// The same, for a window whose chosen engine is this one.
    pub fn searching_with(mut self, engine: &search_engines::Engine) -> Panel {
        self.engine = engine.name;
        self
    }

    /// The row that Enter would open.
    pub fn chosen(&self) -> Option<&Row> {
        self.rows.get(self.highlighted?)
    }

    pub fn enter_line(&self) -> EnterLine {
        if let Some(row) = self.chosen() {
            return match row.kind {
                Kind::Tab => EnterLine::Switch(row.title.clone()),
                _ => EnterLine::Go {
                    url: row.url.clone(),
                    dropped_user: false,
                },
            };
        }
        match &self.typed {
            Typed::Search(text) => EnterLine::Search {
                engine: self.engine,
                text: text.clone(),
            },
            Typed::Address { url, dropped_user } => EnterLine::Go {
                url: url.to_string(),
                dropped_user: *dropped_user,
            },
            Typed::Refused(error) => EnterLine::Refused(error.to_string()),
            // Such a text has no panel.
            Typed::Nothing => EnterLine::Refused(String::new()),
        }
    }

    /// What a screen reader is told when typing pauses (rule A5): the Enter line and how many
    /// rows there are.
    pub fn announcement(&self) -> String {
        let count = match self.rows.len() {
            0 => strings::NO_SUGGESTIONS.to_owned(),
            1 => strings::ONE_SUGGESTION.to_owned(),
            several => fill(
                strings::SOME_SUGGESTIONS,
                &[("count", &several.to_string())],
            ),
        };
        let line = self.enter_line().spoken();
        let line = line.trim_end_matches('.');
        format!("{line}. {count}")
    }
}

/// What a screen reader has been told of the panel (rule A5): the Enter line and the number of
/// rows, said again only when the kind of the line or the number changes.
#[derive(Debug, Default)]
pub struct Announced {
    said: String,
    of: Option<(std::mem::Discriminant<EnterLine>, usize)>,
}

impl Announced {
    /// Empty until typing has paused.
    pub fn text(&self) -> &str {
        &self.said
    }

    /// Typing has paused with this panel open.
    pub fn pause(&mut self, panel: &Panel) {
        let now = (
            std::mem::discriminant(&panel.enter_line()),
            panel.rows.len(),
        );
        if self.of != Some(now) {
            self.said = panel.announcement();
            self.of = Some(now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000;

    fn bookmarked(list: &[(&str, &str)]) -> Bookmarks {
        let mut bookmarks = Bookmarks::default();
        for (title, url) in list {
            bookmarks.add_link(&[], title, url, 1);
        }
        bookmarks
    }

    fn visited(list: &[(&str, &str, u64)]) -> History {
        let mut history = History::default();
        for (title, url, ago) in list {
            history.visit(url, Some(title), NOW - ago);
        }
        history
    }

    fn titles(rows: &[Row]) -> Vec<&str> {
        rows.iter().map(|row| row.title.as_str()).collect()
    }

    fn open(list: &[(&str, &str)]) -> Vec<OpenTab> {
        list.iter()
            .zip(1..)
            .map(|((title, url), number)| OpenTab {
                id: number,
                title: (*title).to_owned(),
                url: (*url).to_owned(),
                used: u64::from(number),
            })
            .collect()
    }

    #[test]
    fn an_open_page_is_offered_once_and_only_as_a_tab() {
        let tabs = open(&[
            ("Open", "https://example.org/a#one"),
            ("Open", "https://example.org/a#two"),
        ]);
        let bookmarks = bookmarked(&[("Open", "https://example.org/a")]);
        let history = visited(&[("Open", "https://example.org/a", 10)]);
        let rows = suggest(&tabs, &bookmarks, &history, "open", NOW);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, Kind::Tab);
        // The one that was in front later.
        assert_eq!(rows[0].url, "https://example.org/a#two");
        assert_eq!(rows[0].tab, Some(tabs[1].id));
    }

    #[test]
    fn open_tabs_have_two_rows_of_their_own_and_say_that_enter_switches() {
        let tabs = open(&[
            ("Tab 1", "https://t.test/1"),
            ("Tab 2", "https://t.test/2"),
            ("Tab 3", "https://t.test/3"),
        ]);
        let pages: Vec<(String, String)> = (0..10)
            .map(|number| {
                (
                    format!("Visit {number}"),
                    format!("https://v.test/{number}"),
                )
            })
            .collect();
        let visits: Vec<(&str, &str, u64)> = pages
            .iter()
            .map(|(title, url)| (title.as_str(), url.as_str(), 10))
            .collect();
        let rows = suggest(
            &tabs,
            &Bookmarks::default(),
            &visited(&visits),
            ".test",
            NOW,
        );
        assert_eq!(rows.len(), MAX_ROWS);
        assert_eq!(rows.iter().filter(|row| row.kind == Kind::Tab).count(), 2);
        assert_eq!(rows[0].name(), "Switch to tab: Tab 3, t.test/3");
        let mut panel = Panel::new(".test", rows).unwrap();
        panel.highlighted = Some(0);
        assert_eq!(panel.enter_line(), EnterLine::Switch("Tab 3".to_owned()));
    }

    #[test]
    fn a_pause_in_typing_tells_how_many_rows_there_are() {
        let history = visited(&[("Plain", "https://example.org/", 10)]);
        let rows = suggest(&[], &Bookmarks::default(), &history, "plain", NOW);
        let said = Panel::new("plain", rows).unwrap().announcement();
        assert!(
            said.ends_with(&format!(". {}", strings::ONE_SUGGESTION)),
            "{said}"
        );
    }

    #[test]
    fn a_screen_reader_is_told_again_only_when_the_kind_or_the_number_changes() {
        let mut told = Announced::default();
        assert_eq!(told.text(), "");
        let panel = |typed: &str, rows: Vec<Row>| Panel::new(typed, rows).unwrap();
        told.pause(&panel("plain", Vec::new()));
        let first = told.text().to_owned();
        assert!(first.contains("plain"), "{first}");
        // Another text, a line of the same kind and as many rows: nothing new is said.
        told.pause(&panel("plainer", Vec::new()));
        assert_eq!(told.text(), first);
        // Another kind of line.
        told.pause(&panel("example.org", Vec::new()));
        assert!(told.text().contains("example.org"), "{}", told.text());
        // The same kind of line, another number of rows.
        let history = visited(&[("Plain", "https://example.org/", 10)]);
        let rows = suggest(&[], &Bookmarks::default(), &history, "example", NOW);
        told.pause(&panel("example.com", rows));
        assert!(told.text().contains("example.com"), "{}", told.text());
    }

    #[test]
    fn nothing_typed_gives_no_rows_and_every_word_must_be_found_in_a_visited_page() {
        let history = visited(&[
            ("The Rust Book", "https://doc.rust-lang.org/book/", 100),
            ("Python", "https://python.org/", 50),
        ]);
        let none = Bookmarks::default();
        assert!(suggest(&[], &none, &history, "", NOW).is_empty());
        assert!(suggest(&[], &none, &history, "  ", NOW).is_empty());
        assert_eq!(
            titles(&suggest(&[], &none, &history, "RUST book", NOW)),
            ["The Rust Book"]
        );
        assert!(suggest(&[], &none, &history, "rust python", NOW).is_empty());
    }

    #[test]
    fn a_visited_page_is_a_row_that_says_history_and_may_be_forgotten() {
        let history = visited(&[("Plain", "http://example.org/a/", 10)]);
        let rows = suggest(&[], &Bookmarks::default(), &history, "plain", NOW);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, Kind::History);
        assert_eq!(rows[0].shown, "example.org/a");
        assert!(rows[0].not_secure);
        assert!(rows[0].can_forget());
        assert_eq!(rows[0].name(), "Plain, example.org/a, not secure, history");
    }

    #[test]
    fn a_page_that_is_a_bookmark_and_was_visited_is_offered_as_the_bookmark_only() {
        let bookmarks = bookmarked(&[("Kept", "https://example.org/a#top")]);
        let history = visited(&[
            ("Kept", "https://example.org/a", 10),
            ("Other kept page", "https://example.org/b", 20),
        ]);
        let rows = suggest(&[], &bookmarks, &history, "example", NOW);
        assert_eq!(titles(&rows), ["Kept", "Other kept page"]);
        assert_eq!(rows[0].kind, Kind::Bookmark);
        assert!(!rows[0].can_forget());
        assert_eq!(rows[0].name(), "Kept, example.org/a#top, bookmark");
        assert_eq!(rows[1].kind, Kind::History);
    }

    #[test]
    fn history_is_ordered_by_where_the_word_is_found_then_by_visits_in_ninety_days_then_by_recency()
    {
        let mut history = History::default();
        history.visit("https://notes.test/x", Some("Notes on an example"), NOW - 5);
        history.visit("https://example.org/", Some("Home"), NOW - 1000);
        history.visit("https://example.net/", Some("Busy"), NOW - 3000);
        history.visit("https://example.net/", Some("Busy"), NOW - 2000);
        history.visit("https://counterexample.test/", Some("Big"), NOW - 1);
        let rows = suggest(&[], &Bookmarks::default(), &history, "example", NOW);
        // Host first (the page with more visits before the one with more recent), then the start
        // of a word, then anywhere.
        assert_eq!(
            titles(&rows),
            ["Busy", "Home", "Notes on an example", "Big"]
        );
    }

    #[test]
    fn bookmarks_have_two_rows_of_their_own_and_history_the_rest_and_the_places_left_go_to_history_first()
     {
        let many_bookmarks: Vec<(String, String)> = (0..10)
            .map(|number| (format!("Mark {number}"), format!("https://m.test/{number}")))
            .collect();
        let pairs: Vec<(&str, &str)> = many_bookmarks
            .iter()
            .map(|(title, url)| (title.as_str(), url.as_str()))
            .collect();
        let many_visits: Vec<(String, String, u64)> = (0..10)
            .map(|number| {
                (
                    format!("Visit {number}"),
                    format!("https://v.test/{number}"),
                    number + 1,
                )
            })
            .collect();
        let visits: Vec<(&str, &str, u64)> = many_visits
            .iter()
            .map(|(title, url, ago)| (title.as_str(), url.as_str(), *ago))
            .collect();
        let bookmarks = bookmarked(&pairs);
        let history = visited(&visits);
        let count = |rows: &[Row], kind: Kind| rows.iter().filter(|row| row.kind == kind).count();
        // Both full: two and five.
        let rows = suggest(&[], &bookmarks, &history, ".test", NOW);
        assert_eq!(rows.len(), MAX_ROWS);
        assert_eq!(
            (count(&rows, Kind::Bookmark), count(&rows, Kind::History)),
            (2, 5)
        );
        // Little history: bookmarks take the places.
        let rows = suggest(&[], &bookmarks, &visited(&visits[..1]), ".test", NOW);
        assert_eq!(
            (count(&rows, Kind::Bookmark), count(&rows, Kind::History)),
            (6, 1)
        );
        // One bookmark: history takes the places.
        let rows = suggest(&[], &bookmarked(&pairs[..1]), &history, ".test", NOW);
        assert_eq!(
            (count(&rows, Kind::Bookmark), count(&rows, Kind::History)),
            (1, 6)
        );
        // Bookmarks come first.
        assert_eq!(rows[0].kind, Kind::Bookmark);
    }
}
