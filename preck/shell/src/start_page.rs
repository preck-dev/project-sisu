// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The two pages of the window itself: the new tab page and the welcome page.
//!
//! Sections 5.5 and 5.13 of `docs/design/ux-direction.md` say what is on them, and section 9 of
//! `docs/design/first-run.md` says how the welcome page is reached. Both are drawn by the window
//! (`start_view.rs`), not by the engine, which is what makes the first rule of section 5.1 true of
//! them: *opening them sends nothing*. No address is loaded, no icon is fetched, and there is no
//! image or font to download. [`open`] is the one place that says so. Its tests only read that
//! rule; the test that the window follows it is `preck-shell --check-start-pages` (`check.rs`),
//! which opens the real window on both pages, and, in the Linux check, `strace` on the same runs
//! (`docs/shell.md`).
//!
//! This file is plain data and rules, with no window in it, so its tests need neither Iced nor the
//! engine. Every word is in `strings.rs`.

use url::Url;

use crate::backdrop::Backdrop;
use crate::sites::Tile;
use crate::sites::edit::Control;
use crate::strings;

/// One of the two pages.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum StartPage {
    /// The page of a tab that has no address yet.
    #[default]
    NewTab,
    /// The page of the first tab, after the first-run screen.
    Welcome,
}

impl StartPage {
    /// The text on the tab. The new tab has no title of its own, so the caller's name for a tab
    /// with none is used.
    pub fn tab_label(self, no_title: &str) -> String {
        match self {
            StartPage::NewTab => no_title.to_string(),
            StartPage::Welcome => strings::WELCOME_TAB.to_string(),
        }
    }
}

/// What opening a page causes: the text in the address field, and the address the engine is told
/// to load. There never is one: that is the point of the page being drawn by the window.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Opened {
    /// What the address field shows. Empty: the page has no address, and the field is ready for
    /// one.
    pub address: String,
    /// What the engine is asked to load. `None`, so that nothing is requested from anywhere.
    pub load: Option<Url>,
}

/// What opening `page` does. The window calls this for every opening of either page, and does
/// nothing to the engine but what it says.
pub fn open(page: StartPage) -> Opened {
    match page {
        StartPage::NewTab | StartPage::Welcome => Opened {
            address: String::new(),
            load: None,
        },
    }
}

/// The tiles of the new tab page when a window opens: none. Nothing is preset (section 5.5).
pub fn default_sites() -> Vec<Tile> {
    Vec::new()
}

/// One of the two optional things of the welcome page.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Choice {
    Bookmarks,
    DefaultBrowser,
}

/// What the person has chosen on the welcome page. Neither is, in advance: that is the default.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Choices {
    pub bookmarks: bool,
    pub default_browser: bool,
}

impl Choices {
    pub fn is_chosen(self, choice: Choice) -> bool {
        match choice {
            Choice::Bookmarks => self.bookmarks,
            Choice::DefaultBrowser => self.default_browser,
        }
    }

    pub fn toggle(&mut self, choice: Choice) {
        match choice {
            Choice::Bookmarks => self.bookmarks = !self.bookmarks,
            Choice::DefaultBrowser => self.default_browser = !self.default_browser,
        }
    }

    /// What the window says when the person goes on with something chosen that cannot be done
    /// yet. Bookmarks from a file can (issue #83: "Continue" opens the page of bookmarks with
    /// the form of import); the system's setting for the default browser has no code, and a
    /// browser that cannot do a thing says so in a plain sentence (section 5.14). `None` when
    /// nothing that is chosen is left undone.
    pub fn cannot_yet(self) -> Option<String> {
        self.default_browser
            .then(|| strings::DEFAULT_NOT_YET.to_owned())
    }
}

/// The first sentence of the welcome page. The page says that the browser blocks ads and trackers
/// only where something is blocked; a build without lists (or with blocking switched off, or whose
/// blocker could not start) says that it does not (issue #472, W3).
pub fn blocking_sentence(blocks: bool) -> &'static str {
    if blocks {
        strings::WELCOME_BLOCKS
    } else {
        strings::WELCOME_BLOCKS_NOT_YET
    }
}

/// What a person chose to have on the new tab page (the settings `new_tab.*`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Shows {
    pub sites: bool,
    /// The sites visited often, after the pinned ones.
    pub often: bool,
    pub search: bool,
    pub cards: bool,
    pub background: Backdrop,
}

/// A switch or a choice of "Customise this page", in the order the panel has them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PanelItem {
    Sites,
    Often,
    Search,
    Cards,
    Background(Backdrop),
}

impl PanelItem {
    pub const ALL: [PanelItem; 7] = [
        PanelItem::Sites,
        PanelItem::Often,
        PanelItem::Search,
        PanelItem::Cards,
        PanelItem::Background(Backdrop::Night),
        PanelItem::Background(Backdrop::Dusk),
        PanelItem::Background(Backdrop::Forest),
    ];

    pub fn words(self) -> &'static str {
        match self {
            PanelItem::Sites => strings::SHOW_SITES,
            PanelItem::Often => strings::SHOW_OFTEN,
            PanelItem::Search => strings::SHOW_SEARCH,
            PanelItem::Cards => strings::SHOW_CARDS,
            PanelItem::Background(Backdrop::Night) => strings::BACKGROUND_NIGHT,
            PanelItem::Background(Backdrop::Dusk) => strings::BACKGROUND_DUSK,
            PanelItem::Background(Backdrop::Forest) => strings::BACKGROUND_FOREST,
        }
    }

    /// Whether the switch is on, or the background is the chosen one.
    pub fn is_on(self, shows: Shows) -> bool {
        match self {
            PanelItem::Sites => shows.sites,
            PanelItem::Often => shows.often,
            PanelItem::Search => shows.search,
            PanelItem::Cards => shows.cards,
            PanelItem::Background(backdrop) => shows.background == backdrop,
        }
    }

    /// The setting that a press changes, and its new value.
    pub fn change(self, shows: Shows) -> (&'static str, &'static str) {
        let flip = |on: bool| if on { "off" } else { "on" };
        match self {
            PanelItem::Sites => ("new_tab.sites", flip(shows.sites)),
            PanelItem::Often => ("new_tab.sites_often", flip(shows.often)),
            PanelItem::Search => ("new_tab.search", flip(shows.search)),
            PanelItem::Cards => ("new_tab.cards", flip(shows.cards)),
            PanelItem::Background(backdrop) => ("new_tab.background", backdrop.id()),
        }
    }
}

/// Something on a page that the keyboard can stop at, in the order Tab visits them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stop {
    /// A control of the row of tiles, or of what is open under it (`sites/edit.rs`).
    Tiles(Control),
    /// The search field.
    Search,
    /// The page with this number in "Recently closed".
    Closed(usize),
    /// The button that opens "Customise this page".
    Customise,
    /// A switch or a choice of the open panel.
    Panel(PanelItem),
    Choice(Choice),
    /// The button that leaves the welcome page.
    Continue,
}

/// What the stops of the new tab page are made of.
#[derive(Clone, Copy, Debug, Default)]
pub struct Parts<'a> {
    pub tiles: &'a [Control],
    pub search: bool,
    pub closed: usize,
    /// "Customise this page" is there, which a private window's page does not have.
    pub customise: bool,
    /// Its panel is open.
    pub panel: bool,
}

/// The stops of `page`, in order. In `focus.rs` the keyboard goes through them where it goes
/// through the page: after the address field, and then on to the first tab. The new tab page has
/// the controls of its tiles, the search field, the closed pages, and then "Customise this page"
/// with what it opens.
pub fn stops(page: StartPage, parts: Parts) -> Vec<Stop> {
    match page {
        StartPage::NewTab => parts
            .tiles
            .iter()
            .copied()
            .map(Stop::Tiles)
            .chain(parts.search.then_some(Stop::Search))
            .chain((0..parts.closed).map(Stop::Closed))
            .chain(parts.customise.then_some(Stop::Customise))
            .chain(
                PanelItem::ALL
                    .into_iter()
                    .filter(|_| parts.customise && parts.panel)
                    .map(Stop::Panel),
            )
            .collect(),
        StartPage::Welcome => vec![
            Stop::Choice(Choice::Bookmarks),
            Stop::Choice(Choice::DefaultBrowser),
            Stop::Continue,
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOTH: [StartPage; 2] = [StartPage::NewTab, StartPage::Welcome];

    /// The test that opening either page causes no network request: it asks the engine to load
    /// nothing, so nothing in the window can send a request. The window draws both pages itself.
    #[test]
    fn opening_either_page_loads_nothing() {
        for page in BOTH {
            let opened = open(page);
            assert_eq!(opened.load, None, "{page:?} asked the engine to load");
            assert_eq!(opened.address, "");
        }
    }

    /// Nothing on either page is an address, an image or a font that the window would have to
    /// fetch: every word is plain text from the text module, and none of it names a place.
    #[test]
    fn no_word_of_either_page_is_an_address() {
        for text in strings::START_PAGE_TEXT {
            assert!(!text.contains("://"), "{text:?}");
            assert!(!text.contains("www."), "{text:?}");
            assert!(!text.is_empty());
        }
    }

    #[test]
    fn nothing_is_preset_on_the_new_tab_page() {
        assert!(default_sites().is_empty());
        assert!(stops(StartPage::NewTab, Parts::default()).is_empty());
    }

    #[test]
    fn neither_choice_is_made_in_advance() {
        let choices = Choices::default();
        assert!(!choices.is_chosen(Choice::Bookmarks));
        assert!(!choices.is_chosen(Choice::DefaultBrowser));
        assert_eq!(choices.cannot_yet(), None);
    }

    #[test]
    fn a_choice_can_be_made_and_taken_back() {
        let mut choices = Choices::default();
        choices.toggle(Choice::Bookmarks);
        assert!(choices.is_chosen(Choice::Bookmarks));
        assert!(!choices.is_chosen(Choice::DefaultBrowser));
        // Bringing bookmarks in from a file is possible (issue #83): nothing is said to be
        // impossible for it.
        assert_eq!(choices.cannot_yet(), None);
        choices.toggle(Choice::Bookmarks);
        assert_eq!(choices, Choices::default());
        choices.toggle(Choice::Bookmarks);
        choices.toggle(Choice::DefaultBrowser);
        assert_eq!(
            choices.cannot_yet().as_deref(),
            Some(strings::DEFAULT_NOT_YET)
        );
    }

    #[test]
    fn the_welcome_page_says_the_browser_blocks_only_where_it_does() {
        assert_eq!(
            blocking_sentence(true),
            "This browser blocks ads and trackers."
        );
        assert_eq!(
            blocking_sentence(false),
            "This browser does not block ads and trackers yet."
        );
    }

    #[test]
    fn the_welcome_page_has_the_two_choices_then_a_way_on() {
        assert_eq!(
            stops(StartPage::Welcome, Parts::default()),
            vec![
                Stop::Choice(Choice::Bookmarks),
                Stop::Choice(Choice::DefaultBrowser),
                Stop::Continue
            ]
        );
    }

    #[test]
    fn the_stops_go_from_the_tiles_over_the_field_to_customise() {
        let mut parts = Parts {
            tiles: &[Control::Tile(0), Control::Add],
            search: true,
            closed: 1,
            customise: true,
            panel: false,
        };
        let mut expected = vec![
            Stop::Tiles(Control::Tile(0)),
            Stop::Tiles(Control::Add),
            Stop::Search,
            Stop::Closed(0),
            Stop::Customise,
        ];
        assert_eq!(stops(StartPage::NewTab, parts), expected);
        parts.panel = true;
        expected.extend(PanelItem::ALL.map(Stop::Panel));
        assert_eq!(stops(StartPage::NewTab, parts), expected);
    }

    #[test]
    fn a_press_in_the_panel_turns_a_switch_or_chooses_a_background() {
        let shows = Shows {
            sites: true,
            often: false,
            search: true,
            cards: false,
            background: Backdrop::Dusk,
        };
        assert_eq!(PanelItem::Sites.change(shows), ("new_tab.sites", "off"));
        assert_eq!(
            PanelItem::Often.change(shows),
            ("new_tab.sites_often", "on")
        );
        assert_eq!(PanelItem::Search.change(shows), ("new_tab.search", "off"));
        assert_eq!(PanelItem::Cards.change(shows), ("new_tab.cards", "on"));
        let forest = PanelItem::Background(Backdrop::Forest);
        assert_eq!(forest.change(shows), ("new_tab.background", "forest"));
        assert!(!forest.is_on(shows));
        assert!(PanelItem::Background(Backdrop::Dusk).is_on(shows));
    }

    #[test]
    fn the_tab_of_each_page_has_a_label() {
        assert_eq!(StartPage::NewTab.tab_label("New tab"), "New tab");
        assert_eq!(
            StartPage::Welcome.tab_label("New tab"),
            strings::WELCOME_TAB
        );
    }
}
