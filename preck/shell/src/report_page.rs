// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The report page (section 9.3 of `docs/design/ux/broken-site.md`, rules NR1 to NR13, NK4 and
//! NA4), as the window shows it and describes it.
//!
//! The rules of what a report holds are in `broken/report.rs`. This file puts them to use for one
//! tab: it says what is on the page, in what order Tab visits it, and what a press of each
//! control does. It is plain data with no window and no engine in it (`report_view.rs` draws it,
//! `access.rs` describes it, `app.rs` carries out what a press asks), so its tests need neither.
//!
//! Nothing here makes a request. Opening the page, choosing, writing, ticking, selecting and
//! copying send nothing (NW1); a press of one of the buttons that open a page only *says* which
//! address, and the window loads it. A report is never put into an address (NW3).
//!
//! **One tab.** The window has one tab, so the three buttons that open a page cannot open it
//! "in a new tab" as section 14 says. They open it in this tab, in the place of the report page,
//! and the report is gone (`strings::broken::HERE` has the three sentences, which say so). The
//! page opens in a tab of its own once the window has tabs.

use crate::broken::line::{self, LIST_COPY};
use crate::broken::report::{
    self, Choices, FORM, FORM_HOST, Facts, Kind, LIST, LIST_EXISTS, PRIVATE_FORM, Problem, Tick,
};
use crate::strings::broken as words;
use crate::window_kind::WindowKind;

/// What has the keyboard, or can be pressed, on the page: one stop for the group of choices,
/// one for the description, one for each tick that is offered, one for the report's text, and
/// one for each button (rules NK2, NK4, section 12.2).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stop {
    /// "What goes wrong?": the group of choices. Arrow keys change the choice.
    Problems,
    /// "Describe it, if you like".
    Describe,
    /// A tick of "Add to the report".
    Tick(Tick),
    /// "The report, in full".
    Text,
    /// "Copy the report".
    Copy,
    /// "Open the public form".
    Form,
    /// "Open the public list of sites". Not offered while the list does not exist.
    List,
    /// "Open the private form", in a report about the browser.
    Private,
}

/// What a press asks the window to do.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Pressed {
    Nothing,
    /// Put this text on the clipboard of this computer, and say "Copied. Nothing was sent." The
    /// text is exactly the one on the page (NR5).
    Copy(String),
    /// Load this address. It is one of three constants of the build, and holds nothing of the
    /// report (NW3).
    Open(&'static str),
}

/// The report page of a tab: what the browser knew when it was opened, taken once (NR3), and what
/// the person has done on it. Nothing is chosen or ticked in advance, and nothing is kept
/// afterwards (NR8, NR13).
#[derive(Clone, Debug)]
pub struct ReportPage {
    facts: Facts,
    choices: Choices,
    /// "Copy the report" was pressed, and nothing has changed since.
    copied: bool,
}

/// What is on the page, for the window to draw and to describe.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Screen {
    pub kind: Kind,
    pub heading: &'static str,
    /// The sentences under the heading: what the page does not do, whether the site is known,
    /// and the one for a private window.
    pub sentences: Vec<String>,
    /// The choices of "What goes wrong?", and whether each is the one chosen.
    pub problems: Vec<(Problem, bool)>,
    /// What the person wrote, as they wrote it.
    pub description: String,
    /// The ticks that are offered, and whether each is set.
    pub ticks: Vec<(Tick, bool)>,
    /// The report, whole: the same text that "Copy the report" puts on the clipboard.
    pub text: String,
    /// "Copied. Nothing was sent." is shown.
    pub copied: bool,
    /// The sentence above "Open the public form".
    pub form_note: String,
    /// The sentence above "Open the public list of sites", where it is offered.
    pub list_note: Option<String>,
    /// The sentence above "Open the private form", in a report about the browser.
    pub security: Option<String>,
    /// Every stop, in the order of Tab.
    pub stops: Vec<Stop>,
}

impl Screen {
    /// What a screen reader is given as the page's description (NA2): the sentences.
    pub fn description_of_page(&self) -> String {
        self.sentences.join(" ")
    }

    /// The words of a stop that is a button, which are its name (NA1).
    pub fn button_words(stop: Stop) -> Option<&'static str> {
        match stop {
            Stop::Copy => Some(words::REP_COPY),
            Stop::Form => Some(words::REP_FORM),
            Stop::List => Some(words::REP_LIST),
            Stop::Private => Some(words::REP_PRIVATE),
            Stop::Problems | Stop::Describe | Stop::Tick(_) | Stop::Text => None,
        }
    }

    /// The sentence that stands above a button and is its description (NA2), if it has one.
    pub fn note_of(&self, stop: Stop) -> Option<&str> {
        match stop {
            Stop::Form => Some(&self.form_note),
            Stop::List => self.list_note.as_deref(),
            Stop::Private => self.security.as_deref(),
            _ => None,
        }
    }
}

impl ReportPage {
    /// A report page for what the browser knows of the tab, or for the browser itself
    /// ([`Facts::browser`]).
    pub fn new(facts: Facts) -> ReportPage {
        ReportPage {
            facts,
            choices: Choices::default(),
            copied: false,
        }
    }

    pub fn kind(&self) -> Kind {
        self.facts.kind
    }

    pub fn facts(&self) -> &Facts {
        &self.facts
    }

    pub fn choices(&self) -> &Choices {
        &self.choices
    }

    /// The report, as it is now. The page shows it, and "Copy the report" copies it.
    pub fn text(&self) -> String {
        report::build(&self.facts, &self.choices)
    }

    /// Every stop, in the order of Tab (section 12.2): what goes wrong, the description, the
    /// ticks that are offered, the report's text, and the buttons.
    pub fn stops(&self) -> Vec<Stop> {
        let mut stops = vec![Stop::Problems, Stop::Describe];
        stops.extend(
            report::ticks_offered(&self.facts)
                .into_iter()
                .map(Stop::Tick),
        );
        stops.extend([Stop::Text, Stop::Copy, Stop::Form]);
        match self.facts.kind {
            Kind::Site if LIST_EXISTS => stops.push(Stop::List),
            Kind::Site => {},
            Kind::Browser => stops.push(Stop::Private),
        }
        stops
    }

    /// What is on the page.
    pub fn screen(&self) -> Screen {
        let kind = self.facts.kind;
        let mut sentences = vec![words::REP_INTRO.to_owned()];
        if kind == Kind::Site {
            let host = self.facts.host.as_str();
            if line::known_site(&line::copy_of(&LIST_COPY), host).is_some() {
                sentences.push(words::fill(
                    words::REP_KNOWN,
                    &[(
                        "site",
                        crate::site::name_of_host(&host.to_ascii_lowercase()).as_str(),
                    )],
                ));
            }
            if self.facts.window == WindowKind::Private {
                sentences.push(words::REP_PRIVATE_WINDOW.to_owned());
            }
        }
        let offered = report::ticks_offered(&self.facts);
        let host = [("form_host", FORM_HOST)];
        Screen {
            kind,
            heading: match kind {
                Kind::Site => words::REP_TITLE_SITE,
                Kind::Browser => words::REP_TITLE_BROWSER,
            },
            sentences,
            problems: Problem::of(kind)
                .iter()
                .map(|problem| (*problem, self.choices.problem == Some(*problem)))
                .collect(),
            description: self.choices.description.clone(),
            ticks: offered
                .into_iter()
                .map(|tick| (tick, self.choices.is_ticked(tick)))
                .collect(),
            text: self.text(),
            copied: self.copied,
            form_note: words::fill(words::REP_FORM_NOTE_HERE, &host),
            list_note: (kind == Kind::Site && LIST_EXISTS)
                .then(|| words::fill(words::REP_LIST_NOTE_HERE, &host)),
            security: (kind == Kind::Browser).then(|| words::fill(words::REP_SECURITY_HERE, &host)),
            stops: self.stops(),
        }
    }

    /// Chooses what goes wrong. A choice, once made, can be changed and not taken back; "Something
    /// else" is there for that (NR8). A choice that is not one of this kind of report is ignored.
    pub fn choose(&mut self, problem: Problem) {
        if Problem::of(self.facts.kind).contains(&problem) {
            self.choices.problem = Some(problem);
            self.copied = false;
        }
    }

    /// Moves the choice by `by` places along the list, with the first choice for a start where
    /// none was made and no wrapping round: arrow keys of a group of choices (NR8: a choice is
    /// never made by the page).
    pub fn step_problem(&mut self, by: isize) {
        let list = Problem::of(self.facts.kind);
        let at = self
            .choices
            .problem
            .and_then(|chosen| list.iter().position(|problem| *problem == chosen));
        let next = match at {
            None => 0,
            Some(at) => (at as isize + by).clamp(0, list.len() as isize - 1) as usize,
        };
        self.choose(list[next]);
    }

    /// Ticks or unticks a part that is offered (NR8: a part that is not offered cannot be added).
    pub fn toggle(&mut self, tick: Tick) {
        if report::ticks_offered(&self.facts).contains(&tick) {
            self.choices.toggle(tick);
            self.copied = false;
        }
    }

    /// What the person wrote. It is kept as written, up to what the report can hold; the report
    /// holds it as one line (NR7).
    pub fn describe(&mut self, written: &str) {
        self.choices.description = written.chars().take(report::TEXT_LIMIT).collect();
        self.copied = false;
    }

    /// Presses the stop with this number. A group, a field and a text are not pressed.
    pub fn press(&mut self, index: usize) -> Pressed {
        let Some(stop) = self.stops().get(index).copied() else {
            return Pressed::Nothing;
        };
        match stop {
            Stop::Copy => {
                self.copied = true;
                Pressed::Copy(self.text())
            },
            Stop::Form => Pressed::Open(form_address(&self.text())),
            Stop::List => Pressed::Open(LIST),
            Stop::Private => Pressed::Open(PRIVATE_FORM),
            Stop::Tick(tick) => {
                self.toggle(tick);
                Pressed::Nothing
            },
            // Space on the group chooses the first choice where none was made.
            Stop::Problems => {
                if self.choices.problem.is_none() {
                    self.step_problem(1);
                }
                Pressed::Nothing
            },
            Stop::Describe | Stop::Text => Pressed::Nothing,
        }
    }
}

/// The address "Open the public form" loads: whatever it is handed, the report included, is not
/// used (NW3).
fn form_address(text: &str) -> &'static str {
    let address = report::form_address(text);
    debug_assert_eq!(address, FORM);
    address
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::broken::report::{Blocking, Cookies, Mode};

    fn site() -> ReportPage {
        let mut facts = Facts::site(
            "www.example.org",
            "https://www.example.org/guide/start?session=abc",
            "1.4.2",
            "windows-x86_64",
        );
        facts.mode = Mode::PrivacyFirst;
        facts.cookies = Cookies::Blocked;
        facts.https_only = true;
        facts.clear_on_close = true;
        facts.blocking = Blocking::On;
        ReportPage::new(facts)
    }

    fn browser() -> ReportPage {
        ReportPage::new(Facts::browser("1.4.2", "windows-x86_64"))
    }

    fn with_everything() -> ReportPage {
        let mut page = site();
        page.facts.blocked = vec!["https://tracker.example/pixel.gif?visitor=77".to_owned()];
        page.facts.lists_date = Some("2 March 2027".to_owned());
        page.facts.asked = vec!["the location".to_owned()];
        page.facts.engine_said = Some("Decompression error".to_owned());
        page
    }

    #[test]
    fn nothing_is_chosen_or_ticked_in_advance() {
        for page in [site(), with_everything(), browser()] {
            let screen = page.screen();
            assert!(screen.problems.iter().all(|(_, chosen)| !chosen));
            assert!(screen.ticks.iter().all(|(_, ticked)| !ticked));
            assert_eq!(screen.description, "");
            assert!(!screen.copied);
        }
    }

    /// Section 12.2: the stops of the report page for a site, with the four ticks that are
    /// offered when the engine said nothing; the page opened from a page of ours offers the
    /// address, the lists and the engine's words; and a report about the browser has none.
    #[test]
    fn the_stops_are_those_of_the_table_of_section_12_2() {
        assert_eq!(
            site().stops(),
            [
                Stop::Problems,
                Stop::Describe,
                Stop::Tick(Tick::Page),
                Stop::Text,
                Stop::Copy,
                Stop::Form
            ]
        );
        assert_eq!(
            with_everything().stops(),
            [
                Stop::Problems,
                Stop::Describe,
                Stop::Tick(Tick::Page),
                Stop::Tick(Tick::Blocked),
                Stop::Tick(Tick::Lists),
                Stop::Tick(Tick::Asked),
                Stop::Tick(Tick::Engine),
                Stop::Text,
                Stop::Copy,
                Stop::Form
            ]
        );
        assert_eq!(
            browser().stops(),
            [
                Stop::Problems,
                Stop::Describe,
                Stop::Text,
                Stop::Copy,
                Stop::Form,
                Stop::Private
            ]
        );
    }

    /// Runs 26 to 29 and 30 to 32 of section 12.3, which count the stops of a page with four
    /// ticks: Tab six times from the first stop reaches "The report, in full", seven times
    /// "Copy the report", eight times "Open the public form", and Shift+Tab from the first
    /// stop wraps to the last ("Open the public list of sites" in the document, which is not
    /// offered while the list does not exist).
    #[test]
    fn the_runs_of_section_12_3_end_where_they_say() {
        let mut offered = site();
        offered.facts.blocked = vec!["https://tracker.example/pixel.gif".to_owned()];
        offered.facts.lists_date = Some("2 March 2027".to_owned());
        offered.facts.asked = vec!["the location".to_owned()];
        let stops = offered.stops();
        assert_eq!(stops[6], Stop::Text);
        assert_eq!(stops[7], Stop::Copy);
        assert_eq!(stops[8], Stop::Form);
        // About the browser: Tab twice reaches the text, five times the private form.
        let about = browser().stops();
        assert_eq!(about[2], Stop::Text);
        assert_eq!(about[5], Stop::Private);
        assert_eq!(about[about.len() - 2], Stop::Form);
    }

    #[test]
    fn the_text_on_the_page_is_the_text_that_is_copied() {
        let mut page = with_everything();
        page.choose(Problem::Looks);
        page.describe("The price list under the picture is empty.");
        page.toggle(Tick::Page);
        page.toggle(Tick::Lists);
        for tick in Tick::ALL {
            let screen = page.screen();
            let copy = screen
                .stops
                .iter()
                .position(|stop| *stop == Stop::Copy)
                .unwrap();
            assert_eq!(page.press(copy), Pressed::Copy(screen.text.clone()));
            assert!(page.screen().copied);
            // Any change after it takes "Copied." away.
            page.toggle(tick);
            assert!(!page.screen().copied);
        }
    }

    #[test]
    fn the_second_report_of_section_9_4_is_on_the_page() {
        let mut page = site();
        page.facts.lists_date = Some("2 March 2027".to_owned());
        page.choose(Problem::Looks);
        page.describe("The price list under the picture is empty.");
        page.toggle(Tick::Page);
        page.toggle(Tick::Lists);
        let text = page.screen().text;
        assert!(text.contains("Problem: Part of the page is missing or looks wrong"));
        assert!(text.contains("Description: The price list under the picture is empty."));
        assert!(text.contains("Page: https://www.example.org/guide/start\n"));
        assert!(!text.contains("session"));
        assert!(text.ends_with("Blocker's lists: of 2 March 2027"));
    }

    #[test]
    fn a_tick_that_is_not_offered_cannot_be_set() {
        let mut page = site();
        page.toggle(Tick::Blocked);
        assert!(!page.choices().is_ticked(Tick::Blocked));
        page.toggle(Tick::Page);
        assert!(page.choices().is_ticked(Tick::Page));
        page.toggle(Tick::Page);
        assert!(!page.choices().is_ticked(Tick::Page));
    }

    #[test]
    fn a_choice_is_made_by_the_person_and_can_be_changed() {
        let mut page = site();
        page.step_problem(-1);
        assert_eq!(page.choices().problem, Some(Problem::Blank));
        page.step_problem(1);
        assert_eq!(page.choices().problem, Some(Problem::Looks));
        for _ in 0..20 {
            page.step_problem(1);
        }
        assert_eq!(page.choices().problem, Some(Problem::Other));
        // A choice of the other kind of report is not one of this.
        page.choose(Problem::BrowserClosed);
        assert_eq!(page.choices().problem, Some(Problem::Other));
        // Space on the group chooses the first only where none was chosen.
        let mut fresh = site();
        assert_eq!(fresh.press(0), Pressed::Nothing);
        assert_eq!(fresh.choices().problem, Some(Problem::Blank));
        assert_eq!(fresh.press(0), Pressed::Nothing);
        assert_eq!(fresh.choices().problem, Some(Problem::Blank));
    }

    #[test]
    fn a_description_is_kept_as_written_and_cut_at_a_thousand_characters() {
        let mut page = site();
        page.describe("a\nb");
        assert_eq!(page.screen().description, "a\nb");
        assert!(page.text().contains("Description: a b\n"));
        page.describe(&"é".repeat(1500));
        assert_eq!(
            page.screen().description.chars().count(),
            report::TEXT_LIMIT
        );
    }

    /// NW1, NW3: the buttons that open a page say one fixed address each, which holds nothing of
    /// the report, and the other presses open nothing.
    #[test]
    fn only_the_buttons_that_open_a_page_ask_for_one_and_none_holds_the_report() {
        let mut page = with_everything();
        page.describe("secret words");
        for index in 0..page.stops().len() {
            match page.press(index) {
                Pressed::Open(address) => {
                    assert!(address.starts_with("https://"), "{address}");
                    assert!(!address.contains('?') && !address.contains('#'));
                    assert!(!address.contains("secret"), "{address}");
                    assert!(address.contains(FORM_HOST));
                },
                Pressed::Copy(_) | Pressed::Nothing => {},
            }
        }
        let form = page
            .stops()
            .iter()
            .position(|stop| *stop == Stop::Form)
            .unwrap();
        assert_eq!(page.press(form), Pressed::Open(FORM));
        let mut about = browser();
        let private = about
            .stops()
            .iter()
            .position(|stop| *stop == Stop::Private)
            .unwrap();
        assert_eq!(about.press(private), Pressed::Open(PRIVATE_FORM));
        // The public list is not offered while it does not exist (NV3).
        if !LIST_EXISTS {
            assert!(!page.stops().contains(&Stop::List));
        }
    }

    #[test]
    fn a_report_about_the_browser_says_nothing_of_a_site() {
        let mut page = browser();
        page.choose(Problem::BrowserSetting);
        let screen = page.screen();
        assert_eq!(screen.heading, words::REP_TITLE_BROWSER);
        assert_eq!(
            screen
                .problems
                .iter()
                .map(|(problem, _)| *problem)
                .collect::<Vec<_>>(),
            Problem::BROWSER
        );
        assert!(screen.ticks.is_empty());
        assert!(screen.security.is_some());
        assert_eq!(
            screen.text,
            "A problem with the browser\nProblem: A setting does not do what its sentence says\n\
             Browser: version 1.4.2, windows-x86_64"
        );
    }

    #[test]
    fn the_sentences_say_where_the_page_opens_while_there_is_one_tab() {
        let screen = site().screen();
        assert!(screen.form_note.contains("in this tab"));
        assert!(!screen.form_note.contains("{"));
        assert!(browser().screen().security.unwrap().contains("in this tab"));
        assert_eq!(screen.sentences, [words::REP_INTRO]);
    }
}
