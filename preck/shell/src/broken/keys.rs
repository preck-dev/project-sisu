// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Where Tab stops on each of these screens, and where focus ends after a run of keys (section 12
//! of `docs/design/ux/broken-site.md`, rules NK1 to NK6).
//!
//! The stops are by name, in the order of Tab, and are the words of the control (rule NA1 gives
//! "Close" the longer name "Close this message" for an assistive tool, which is not what a person
//! reads). The window's own idea of where the keyboard is (`focus.rs`) walks the same order on
//! the screens it draws; this file is the order itself, so that the runs of section 12.3 are unit
//! tests. As the model's runs do, a run goes round within the page and leaves the toolbar out; in
//! the window it goes on into the toolbar instead (NK2).

use super::report::{self, Tick};
use super::{failure, line, warning};
use crate::strings::broken as words;

/// One of the screens of section 12.2.
#[derive(Clone, Debug)]
pub enum Screen {
    /// The line under the toolbar. The line for a kind of address has "Copy the address" too.
    Line { with_copy: bool },
    /// A page for a load that failed.
    Failure(failure::Page),
    /// The certificate warning, for `host`. For a site that has asked always to be reached with
    /// encryption it has no button that goes on.
    Certificate {
        host: String,
        always_encrypted: bool,
    },
    /// The page that asks before a page is opened without encryption.
    Ask { host: String },
    /// The report page, with the ticks that it offers.
    Report {
        kind: report::Kind,
        ticks: Vec<Tick>,
        list_exists: bool,
    },
}

impl Screen {
    /// The stops, in order, with "More" open or closed.
    pub fn stops(&self, open: bool) -> Vec<String> {
        match self {
            Screen::Line { with_copy } => {
                let mut stops = Vec::new();
                if *with_copy {
                    stops.push(line::Button::Copy.words().to_owned());
                }
                stops.push(line::Button::Close.words().to_owned());
                stops
            },
            Screen::Failure(page) => page
                .buttons
                .iter()
                .map(|button| button.words().to_owned())
                .collect(),
            Screen::Certificate {
                host,
                always_encrypted,
            } => {
                let mut stops = vec![
                    words::CERT_BACK.to_owned(),
                    words::FAIL_TRY.to_owned(),
                    words::CERT_MORE.to_owned(),
                ];
                if open {
                    stops.push(words::FAIL_REPORT.to_owned());
                    if !always_encrypted {
                        stops.push(words::fill(words::CERT_GO, &[("host", host)]));
                    }
                }
                stops
            },
            Screen::Ask { host } => warning::ask_page(
                host,
                warning::Why::Typed,
                warning::Met::NoAnswer,
                crate::window_kind::WindowKind::Ordinary,
            )
            .buttons
            .iter()
            .map(warning::Button::words)
            .collect(),
            Screen::Report {
                kind,
                ticks,
                list_exists,
            } => {
                let mut stops = vec![
                    words::REP_PROBLEM.to_owned(),
                    words::REP_DESCRIBE.to_owned(),
                ];
                stops.extend(ticks.iter().map(|tick| tick.words().to_owned()));
                stops.push(words::REP_TEXT.to_owned());
                stops.push(words::REP_COPY.to_owned());
                stops.push(words::REP_FORM.to_owned());
                match kind {
                    report::Kind::Browser => stops.push(words::REP_PRIVATE.to_owned()),
                    report::Kind::Site if *list_exists => stops.push(words::REP_LIST.to_owned()),
                    report::Kind::Site => {},
                }
                stops
            },
        }
    }

    /// Where the keyboard is when the screen appears (NK2): the first stop.
    pub fn first_stop(&self) -> Option<String> {
        self.stops(false).into_iter().next()
    }
}

/// Where a run of keys ended.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Ended {
    /// Where the keyboard is. After "Close" it is the page: a button that is gone cannot keep
    /// focus (NK5).
    pub focus: String,
    /// The button that was pressed, if one was. A press of anything but "More" or "Details" ends
    /// the run.
    pub pressed: Option<String>,
    pub open: bool,
    pub details_open: bool,
}

/// Presses `keys` (Tab, Shift+Tab, Enter or Space) on `screen`, starting from `start`. Tab and
/// Shift+Tab go round. Enter or Space on "More" or "Details" opens or closes it and keeps focus
/// there (NK3); on another button it presses it.
pub fn press(screen: &Screen, keys: &[&str], start: &str) -> Ended {
    let mut open = false;
    let mut details_open = false;
    let mut order = screen.stops(open);
    let mut at = order
        .iter()
        .position(|stop| stop == start)
        .unwrap_or_else(|| panic!("{start} is no stop of {screen:?}"));
    for key in keys {
        match *key {
            "Tab" => at = (at + 1) % order.len(),
            "Shift+Tab" => at = (at + order.len() - 1) % order.len(),
            "Enter" | "Space" => {
                let here = order[at].clone();
                if here == words::CERT_MORE {
                    open = !open;
                    order = screen.stops(open);
                    at = order
                        .iter()
                        .position(|stop| *stop == words::CERT_MORE)
                        .unwrap_or(0);
                } else if here == words::FAIL_DETAILS {
                    details_open = !details_open;
                } else {
                    let focus = if here == words::LINE_CLOSE {
                        "the page".to_owned()
                    } else {
                        here.clone()
                    };
                    return Ended {
                        focus,
                        pressed: Some(here),
                        open,
                        details_open,
                    };
                }
            },
            other => panic!("no key {other}"),
        }
    }
    Ended {
        focus: order[at].clone(),
        pressed: None,
        open,
        details_open,
    }
}

#[cfg(test)]
mod tests {
    use report::Kind as ReportKind;

    use super::*;
    use crate::broken::failure::{Facts, Kind, page};

    fn line(with_copy: bool) -> Screen {
        Screen::Line { with_copy }
    }

    fn unreadable() -> Screen {
        Screen::Failure(page(
            Kind::Unreadable,
            &Facts {
                host: "example.org".to_owned(),
                engine_said: Some("Decompression error".to_owned()),
                ..Facts::default()
            },
        ))
    }

    fn certificate(always: bool) -> Screen {
        Screen::Certificate {
            host: "example.org".to_owned(),
            always_encrypted: always,
        }
    }

    fn ask() -> Screen {
        Screen::Ask {
            host: "example.org".to_owned(),
        }
    }

    /// The report page of a site, with the ticks of the table's row: the four that a page with
    /// blocked addresses, the lists' date and what it asked for offers.
    fn site_report() -> Screen {
        Screen::Report {
            kind: ReportKind::Site,
            ticks: vec![Tick::Page, Tick::Blocked, Tick::Lists, Tick::Asked],
            list_exists: true,
        }
    }

    fn about() -> Screen {
        Screen::Report {
            kind: ReportKind::Browser,
            ticks: Vec::new(),
            list_exists: true,
        }
    }

    /// The table of section 12.2.
    #[test]
    fn where_tab_stops_on_each_screen() {
        assert_eq!(line(false).stops(false), ["Close"]);
        assert_eq!(line(true).stops(false), ["Copy the address", "Close"]);
        assert_eq!(
            unreadable().stops(false),
            ["Try again", "Report this site", "Details"]
        );
        let port = Screen::Failure(page(Kind::Port, &Facts::default()));
        assert!(port.stops(false).is_empty());
        assert_eq!(
            certificate(false).stops(false),
            ["Go back", "Try again", "More"]
        );
        assert_eq!(
            certificate(false).stops(true),
            [
                "Go back",
                "Try again",
                "More",
                "Report this site",
                "Open example.org anyway"
            ]
        );
        assert_eq!(
            certificate(true).stops(true),
            ["Go back", "Try again", "More", "Report this site"]
        );
        assert_eq!(
            ask().stops(false),
            [
                "Go back",
                "Try again",
                "Open http://example.org without encryption",
                "Report this site"
            ]
        );
        assert_eq!(
            site_report().stops(false),
            [
                "What goes wrong?",
                "Describe it, if you like",
                "The address of the page: its path stays, and what follows a ? or a # is left out",
                "The addresses that were blocked on this page, each without what follows a ? or a #",
                "The date of the blocker's lists in use",
                "What this page asked for and did not get",
                "The report, in full",
                "Copy the report",
                "Open the public form",
                "Open the public list of sites",
            ]
        );
        let from_a_page_of_ours = Screen::Report {
            kind: ReportKind::Site,
            ticks: vec![Tick::Page, Tick::Lists, Tick::Engine],
            list_exists: true,
        };
        assert_eq!(
            from_a_page_of_ours.stops(false),
            [
                "What goes wrong?",
                "Describe it, if you like",
                "The address of the page: its path stays, and what follows a ? or a # is left out",
                "The date of the blocker's lists in use",
                "What the browser's engine reported, in its own words, with what follows a ? or a # left out of each address",
                "The report, in full",
                "Copy the report",
                "Open the public form",
                "Open the public list of sites",
            ]
        );
        assert_eq!(
            about().stops(false),
            [
                "What goes wrong?",
                "Describe it, if you like",
                "The report, in full",
                "Copy the report",
                "Open the public form",
                "Open the private form",
            ]
        );
    }

    /// Until the public list exists the report page does not offer to open it (NV3).
    #[test]
    fn the_report_page_leaves_out_the_list_that_does_not_exist() {
        let screen = Screen::Report {
            kind: ReportKind::Site,
            ticks: vec![Tick::Page],
            list_exists: report::LIST_EXISTS,
        };
        assert_eq!(screen.stops(false).last().unwrap(), "Open the public form");
    }

    const TAB: &str = "Tab";
    const BACK: &str = "Shift+Tab";
    const ENTER: &str = "Enter";
    const SPACE: &str = "Space";

    /// The forty runs of section 12.3: the screen, the keys from the control that has focus when
    /// the screen opens, where focus ends, whether "More" or "Details" is open, and what was
    /// pressed.
    #[test]
    fn the_forty_runs_of_section_12_3() {
        type Run = (
            u8,
            Screen,
            Vec<&'static str>,
            &'static str,
            bool,
            Option<&'static str>,
        );
        let runs: Vec<Run> = vec![
            (1, line(true), vec![TAB], "Close", false, None),
            (
                2,
                line(true),
                vec![TAB, TAB],
                "Copy the address",
                false,
                None,
            ),
            (
                3,
                line(false),
                vec![ENTER],
                "the page",
                false,
                Some("Close"),
            ),
            (4, unreadable(), vec![TAB, TAB], "Details", false, None),
            (
                5,
                unreadable(),
                vec![TAB, TAB, ENTER],
                "Details",
                true,
                None,
            ),
            (
                6,
                unreadable(),
                vec![TAB, TAB, SPACE, SPACE],
                "Details",
                false,
                None,
            ),
            (
                7,
                unreadable(),
                vec![TAB, ENTER],
                "Report this site",
                false,
                Some("Report this site"),
            ),
            (8, certificate(false), vec![TAB, TAB], "More", false, None),
            (
                9,
                certificate(false),
                vec![TAB, TAB, ENTER],
                "More",
                true,
                None,
            ),
            (
                10,
                certificate(false),
                vec![TAB, TAB, SPACE],
                "More",
                true,
                None,
            ),
            (
                11,
                certificate(false),
                vec![TAB, TAB, ENTER, ENTER],
                "More",
                false,
                None,
            ),
            (
                12,
                certificate(false),
                vec![TAB, TAB, ENTER, TAB],
                "Report this site",
                true,
                None,
            ),
            (
                13,
                certificate(false),
                vec![TAB, TAB, ENTER, TAB, TAB],
                "Open example.org anyway",
                true,
                None,
            ),
            (
                14,
                certificate(false),
                vec![TAB, TAB, ENTER, TAB, TAB, TAB],
                "Go back",
                true,
                None,
            ),
            (
                15,
                certificate(false),
                vec![TAB, TAB, ENTER, BACK],
                "Try again",
                true,
                None,
            ),
            (
                16,
                certificate(false),
                vec![TAB, TAB, ENTER, BACK, BACK, BACK],
                "Open example.org anyway",
                true,
                None,
            ),
            (
                17,
                certificate(false),
                vec![TAB, TAB, ENTER, TAB, TAB, ENTER],
                "Open example.org anyway",
                true,
                Some("Open example.org anyway"),
            ),
            (
                18,
                certificate(true),
                vec![TAB, TAB, ENTER, TAB, TAB],
                "Go back",
                true,
                None,
            ),
            (
                19,
                certificate(false),
                vec![ENTER],
                "Go back",
                false,
                Some("Go back"),
            ),
            (20, certificate(false), vec![BACK], "More", false, None),
            (21, ask(), vec![TAB], "Try again", false, None),
            (
                22,
                ask(),
                vec![TAB, TAB, ENTER],
                "Open http://example.org without encryption",
                false,
                Some("Open http://example.org without encryption"),
            ),
            (
                23,
                ask(),
                vec![TAB, TAB, TAB],
                "Report this site",
                false,
                None,
            ),
            (24, ask(), vec![TAB, TAB, TAB, TAB], "Go back", false, None),
            (25, ask(), vec![ENTER], "Go back", false, Some("Go back")),
            (
                26,
                site_report(),
                vec![TAB; 6],
                "The report, in full",
                false,
                None,
            ),
            (
                27,
                site_report(),
                vec![TAB; 7],
                "Copy the report",
                false,
                None,
            ),
            (
                28,
                site_report(),
                vec![TAB; 8],
                "Open the public form",
                false,
                None,
            ),
            (
                29,
                site_report(),
                vec![BACK],
                "Open the public list of sites",
                false,
                None,
            ),
            (
                30,
                about(),
                vec![TAB, TAB],
                "The report, in full",
                false,
                None,
            ),
            (
                31,
                about(),
                vec![TAB; 5],
                "Open the private form",
                false,
                None,
            ),
            (
                32,
                about(),
                vec![BACK, BACK],
                "Open the public form",
                false,
                None,
            ),
            (33, line(true), vec![BACK], "Close", false, None),
            (
                34,
                line(true),
                vec![SPACE],
                "Copy the address",
                false,
                Some("Copy the address"),
            ),
            (35, unreadable(), vec![BACK], "Details", false, None),
            (36, ask(), vec![BACK], "Report this site", false, None),
            (
                37,
                ask(),
                vec![TAB, TAB, SPACE],
                "Open http://example.org without encryption",
                false,
                Some("Open http://example.org without encryption"),
            ),
            (
                38,
                site_report(),
                vec![TAB, TAB, TAB, TAB, TAB, TAB, TAB, ENTER],
                "Copy the report",
                false,
                Some("Copy the report"),
            ),
            (
                39,
                site_report(),
                vec![BACK, SPACE],
                "Open the public list of sites",
                false,
                Some("Open the public list of sites"),
            ),
            (
                40,
                about(),
                vec![BACK, ENTER],
                "Open the private form",
                false,
                Some("Open the private form"),
            ),
        ];
        assert_eq!(runs.len(), 40);
        for (number, screen, keys, focus, open, pressed) in runs {
            let start = screen.first_stop().expect("a screen with a stop");
            let ended = press(&screen, &keys, &start);
            assert_eq!(ended.focus, focus, "run {number}");
            // For the pages for a load that failed the open/closed column is about "Details".
            let is_open = if matches!(screen, Screen::Failure(_)) {
                ended.details_open
            } else {
                ended.open
            };
            assert_eq!(is_open, open, "run {number}");
            assert_eq!(ended.pressed.as_deref(), pressed, "run {number}");
        }
    }

    #[test]
    fn the_report_page_text_comes_before_the_button_that_copies_it() {
        // NK4: a person who moves by Tab passes what will be copied before they copy it.
        for screen in [site_report(), about()] {
            let stops = screen.stops(false);
            let text = stops
                .iter()
                .position(|stop| stop == "The report, in full")
                .unwrap();
            let copy = stops
                .iter()
                .position(|stop| stop == "Copy the report")
                .unwrap();
            assert!(text < copy);
        }
    }
}
