// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The line under the toolbar (section 4 of `docs/design/ux/broken-site.md`, rules NM1 to NM9).
//!
//! One row, in the form "This browser cannot play protected video yet.", shown when a page needs
//! something the browser lacks, when a page sends the tab to a kind of address the browser cannot
//! open, and for a site that the copy of the public list names as refusing this browser. It never
//! states a guess (NM2).
//!
//! [`lines_for`] gives the lines that apply to one document, in the order of NM4, without the
//! ones the person closed on this site. The first is the one shown. What the engine has to say
//! for each [`Event`] it does not say yet (section 16): `Used(Feature)` waits for it, and
//! `SentTo` is what a refused navigation gives (`app.rs`).

use url::Url;

use super::memory::Memory;
use crate::site::name_of_host;
use crate::strings::broken as words;
use crate::window_kind::WindowKind;

/// What the browser lacks, and a page may need (NM7).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Feature {
    /// The page was handed protected media to play.
    Video,
    /// The page tried to set up a call within five seconds of a click or a key press on it.
    Calls,
    /// The page asked to share the screen within five seconds of a click or a key press on it.
    Screen,
    /// The tab was sent to a PDF file.
    Pdf,
}

impl Feature {
    /// The line's id, which the closed lines are remembered by.
    fn id(self) -> &'static str {
        match self {
            Feature::Video => "video",
            Feature::Calls => "calls",
            Feature::Screen => "screen",
            Feature::Pdf => "pdf",
        }
    }

    fn sentence(self) -> &'static str {
        match self {
            Feature::Video => words::LINE_VIDEO,
            Feature::Calls => words::LINE_CALLS,
            Feature::Screen => words::LINE_SCREEN,
            Feature::Pdf => words::LINE_PDF,
        }
    }
}

/// What happened to the document on screen, as the engine told the window (NM7). A page that
/// only asked whether a feature is there is no event: nothing is shown for it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Event {
    /// The page needed the thing.
    Used(Feature),
    /// The tab was sent to this address, by a link or by itself.
    SentTo(String),
}

/// Why a site is on the public list (NL2).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cause {
    Engine,
    Blocker,
    RefusesThisBrowser,
    TheSiteItself,
}

/// Where a row of the public list stands (NL2).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Confirmed,
    SiteContacted,
    Fixed,
}

/// A row of the copy of the public list that a version carries (NL6): three columns. A row that
/// is fixed is not in the copy.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Row {
    /// The site name, as the address field's rule D7 gives it.
    pub site: &'static str,
    pub cause: Cause,
    pub state: State,
}

/// The copy of the list in this build. The public list does not exist yet (follow-up 4 of the
/// specification), so the copy has no row: no site is named as refusing this browser, because
/// the browser reads no page to guess (NM2).
pub const LIST_COPY: [Row; 0] = [];

/// The sites of `list` that the copy carries: the rows that are not fixed (NL6).
pub fn copy_of(list: &[Row]) -> Vec<Row> {
    list.iter()
        .filter(|row| row.state != State::Fixed)
        .cloned()
        .collect()
}

/// The row of the copy for a host, found by its site name and so by any host of the site, and by
/// no name that only ends like it (NL6).
pub fn known_site<'a>(copy: &'a [Row], host: &str) -> Option<&'a Row> {
    let site = name_of_host(&host.to_ascii_lowercase());
    copy.iter().find(|row| row.site == site)
}

/// A button of the line.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Button {
    /// "Copy the address", on the line for a kind of address only.
    Copy,
    /// "Close".
    Close,
}

impl Button {
    /// The words on the button.
    pub fn words(self) -> &'static str {
        match self {
            Button::Copy => words::LINE_COPY,
            Button::Close => words::LINE_CLOSE,
        }
    }

    /// The name that an assistive tool is given (NA1): "Close" says what it closes.
    pub fn name(self) -> &'static str {
        match self {
            Button::Copy => words::LINE_COPY,
            Button::Close => words::LINE_CLOSE_NAME,
        }
    }
}

/// One line to show.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Line {
    /// What the closed lines are remembered by: `video`, `address:mailto`, and so on.
    pub id: String,
    pub sentence: String,
    pub buttons: Vec<Button>,
    /// What "Copy the address" copies: the whole address that the tab was sent to, as the page
    /// wrote it, and the last of them where there were several (NM9).
    pub copies: Option<String>,
}

/// The kinds of address that rule S5 of the address field names, and that the browser cannot
/// open (NM8).
const CANNOT_OPEN: [&str; 11] = [
    "ftp",
    "mailto",
    "tel",
    "sms",
    "magnet",
    "ws",
    "wss",
    "irc",
    "ssh",
    "git",
    "view-source",
];

/// The kinds the browser can open, or has a rule of its own for.
const CAN_OPEN: [&str; 6] = ["http", "https", "file", "about", "data", "blob"];

/// The kind of address, in small letters, if the browser cannot open it (NM8): one that rule S5
/// names, or any other `scheme://`. `None` for an address of a kind the browser can open, for
/// `javascript:` (rule S3 of the address field has its own sentence) and for a host.
pub fn cannot_open(address: &str) -> Option<String> {
    let address = address.trim();
    let (kind, rest) = address.split_once(':')?;
    let mut letters = kind.chars();
    let first = letters.next()?;
    if !first.is_ascii_alphabetic() ||
        !letters.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
    {
        return None;
    }
    let kind = kind.to_ascii_lowercase();
    if kind == "javascript" || CAN_OPEN.contains(&kind.as_str()) {
        return None;
    }
    (CANNOT_OPEN.contains(&kind.as_str()) || rest.starts_with("//")).then_some(kind)
}

/// The sentence of a kind of address that the browser cannot open (rule S5 of the address field
/// and NM8). The address field shows it as its Enter line when the person types such an address.
pub fn scheme_sentence(kind: &str) -> String {
    words::fill(words::LINE_SCHEME, &[("kind", kind)])
}

/// NM4: the order in which lines are shown when more than one applies. The kinds of address come
/// last, in the order in which the tab was sent to them.
const ORDER: [&str; 5] = ["refused", "video", "calls", "screen", "pdf"];

fn rank(id: &str) -> usize {
    ORDER
        .iter()
        .position(|first| *first == id)
        .unwrap_or(ORDER.len())
}

/// The lines that apply to the document of the tab now, in the order of NM4, without the ones
/// the person closed on this site in this kind of window (NM6). The first is the one shown; once
/// it is closed, the next is.
///
/// `host` is the host of the page, `events` what the engine told the window about the document,
/// `copy` the copy of the public list (NL6).
pub fn lines_for(
    host: &str,
    events: &[Event],
    copy: &[Row],
    memory: &Memory,
    window: WindowKind,
) -> Vec<Line> {
    let site = name_of_host(&host.to_ascii_lowercase());
    let mut wanted: Vec<Line> = Vec::new();
    // NM2: only a site that the list names for this cause, and that is not fixed.
    if let Some(row) = known_site(copy, host) &&
        row.cause == Cause::RefusesThisBrowser &&
        row.state != State::Fixed
    {
        let sentence = if row.state == State::SiteContacted {
            words::LINE_REFUSED_ASKED
        } else {
            words::LINE_REFUSED
        };
        wanted.push(Line {
            id: "refused".to_owned(),
            sentence: words::fill(sentence, &[("site", &site)]),
            buttons: vec![Button::Close],
            copies: None,
        });
    }
    for event in events {
        match event {
            Event::Used(feature) => wanted.push(Line {
                id: feature.id().to_owned(),
                sentence: feature.sentence().to_owned(),
                buttons: vec![Button::Close],
                copies: None,
            }),
            Event::SentTo(address) => {
                if let Some(kind) = cannot_open(address) {
                    wanted.push(Line {
                        id: format!("address:{kind}"),
                        sentence: scheme_sentence(&kind),
                        buttons: vec![Button::Copy, Button::Close],
                        copies: Some(address.clone()),
                    });
                }
            },
        }
    }
    // NM9: where the tab was sent to one kind of address more than once, the line is there once
    // and copies the last of them.
    let last: Vec<(String, Option<String>)> = wanted
        .iter()
        .map(|line| (line.id.clone(), line.copies.clone()))
        .collect();
    for line in &mut wanted {
        if let Some((_, copies)) = last.iter().rev().find(|(id, _)| *id == line.id) {
            line.copies.clone_from(copies);
        }
    }
    let mut seen: Vec<String> = Vec::new();
    let mut shown: Vec<Line> = wanted
        .into_iter()
        .filter(|line| !memory.is_line_closed(window, &site, &line.id))
        .filter(|line| {
            if seen.contains(&line.id) {
                false
            } else {
                seen.push(line.id.clone());
                true
            }
        })
        .collect();
    shown.sort_by_key(|line| rank(&line.id));
    shown
}

/// The line that is shown, the first of the order of NM4.
pub fn line_shown(
    host: &str,
    events: &[Event],
    copy: &[Row],
    memory: &Memory,
    window: WindowKind,
) -> Option<Line> {
    lines_for(host, events, copy, memory, window)
        .into_iter()
        .next()
}

/// NM6: the person closed this line.
pub fn close_line(memory: &mut Memory, window: WindowKind, host: &str, line: &Line) {
    let site = name_of_host(&host.to_ascii_lowercase());
    memory.close_line(window, &site, &line.id);
}

/// The host of an address, in small letters, for the site name of the line; `None` for an
/// address that has none.
pub fn host_of(address: &str) -> Option<String> {
    Url::parse(address.trim())
        .ok()?
        .host_str()
        .map(str::to_ascii_lowercase)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The public list of section 11.2, as the copy of section 11.4 carries it: the four rows
    /// that are not fixed.
    fn list() -> Vec<Row> {
        vec![
            Row {
                site: "video.example",
                cause: Cause::Engine,
                state: State::Confirmed,
            },
            Row {
                site: "shop.example",
                cause: Cause::Blocker,
                state: State::Fixed,
            },
            Row {
                site: "bank.example",
                cause: Cause::RefusesThisBrowser,
                state: State::SiteContacted,
            },
            Row {
                site: "mail.example",
                cause: Cause::RefusesThisBrowser,
                state: State::Confirmed,
            },
            Row {
                site: "blog.example",
                cause: Cause::TheSiteItself,
                state: State::Confirmed,
            },
        ]
    }

    fn shown(host: &str, events: &[Event], memory: &Memory) -> Option<String> {
        line_shown(
            host,
            events,
            &copy_of(&list()),
            memory,
            WindowKind::Ordinary,
        )
        .map(|line| line.sentence)
    }

    fn used(feature: Feature) -> Event {
        Event::Used(feature)
    }

    fn sent(address: &str) -> Event {
        Event::SentTo(address.to_owned())
    }

    /// Closes the line that is shown, as a press of "Close" does.
    fn close(memory: &mut Memory, host: &str, events: &[Event]) {
        let copy = copy_of(&list());
        let line = line_shown(host, events, &copy, memory, WindowKind::Ordinary).unwrap();
        close_line(memory, WindowKind::Ordinary, host, &line);
    }

    const VIDEO: &str = "This browser cannot play protected video yet.";

    #[test]
    fn rows_1_to_4_of_section_4_3_protected_video() {
        let mut memory = Memory::default();
        // 1: a question about support is no event, so the page brings nothing.
        assert_eq!(shown("films.example", &[], &memory), None);
        // 2: the page is handed protected video.
        let events = [used(Feature::Video)];
        assert_eq!(
            shown("films.example", &events, &memory).as_deref(),
            Some(VIDEO)
        );
        // 3: after the person closed the line on this site, none.
        close(&mut memory, "films.example", &events);
        assert_eq!(shown("films.example", &events, &memory), None);
        // 4: another site does the same.
        assert_eq!(
            shown("other.example", &events, &memory).as_deref(),
            Some(VIDEO)
        );
    }

    #[test]
    fn rows_5_to_8_of_section_4_3_calls_and_sharing_the_screen() {
        let mut memory = Memory::default();
        // 5: a page looks for the feature with no click.
        assert_eq!(shown("meet.example", &[], &memory), None);
        // 6, 7: the person presses "Join", and then "Share screen". The first of the order is
        // the one shown.
        let events = [used(Feature::Calls), used(Feature::Screen)];
        assert_eq!(
            shown("meet.example", &events, &memory).as_deref(),
            Some("This browser cannot make calls yet.")
        );
        // 8: closed, the next is.
        close(&mut memory, "meet.example", &events);
        assert_eq!(
            shown("meet.example", &events, &memory).as_deref(),
            Some("This browser cannot share your screen yet.")
        );
    }

    #[test]
    fn row_9_of_section_4_3_a_link_to_a_pdf_file() {
        assert_eq!(
            shown("docs.example", &[used(Feature::Pdf)], &Memory::default()).as_deref(),
            Some("This browser cannot show PDF files yet.")
        );
    }

    #[test]
    fn rows_10_to_13_of_section_4_3_the_copy_of_the_list() {
        let memory = Memory::default();
        // 10: the list names the site as refusing this browser; any host of the site is found.
        assert_eq!(
            shown("www.mail.example", &[], &memory).as_deref(),
            Some("mail.example turned this browser away when this version was made.")
        );
        // 11: written to, and also needing protected video: the first of the order.
        assert_eq!(
            shown("bank.example", &[used(Feature::Video)], &memory).as_deref(),
            Some(
                "bank.example turned this browser away when this version was made. Its owners \
                 have been asked to stop."
            )
        );
        // 12: fixed, so it is not in the copy. 13: listed for another cause than refusing.
        assert_eq!(shown("shop.example", &[], &memory), None);
        assert_eq!(shown("video.example", &[], &memory), None);
        assert_eq!(shown("blog.example", &[], &memory), None);
    }

    #[test]
    fn rows_14_to_16_of_section_4_3_kinds_of_address() {
        let mut memory = Memory::default();
        let mut events = vec![sent("mailto:ana@example.org")];
        // 14
        assert_eq!(
            shown("example.org", &events, &memory).as_deref(),
            Some("This browser cannot open mailto addresses.")
        );
        // 15: closed, and then a link to a telephone number. The sentence for one kind of
        // address is not the sentence for another.
        close(&mut memory, "example.org", &events);
        assert_eq!(shown("example.org", &events, &memory), None);
        events.push(sent("TEL:112"));
        assert_eq!(
            shown("example.org", &events, &memory).as_deref(),
            Some("This browser cannot open tel addresses.")
        );
        // 16: a link to another site is nothing.
        assert_eq!(
            shown("example.org", &[sent("https://example.com/")], &memory),
            None
        );
    }

    #[test]
    fn the_kinds_of_address_of_section_4_2() {
        let table = [
            ("ftp://files.example/a.zip", Some("ftp")),
            ("mailto:ana@example.org", Some("mailto")),
            ("TEL:112", Some("tel")),
            ("magnet:?xt=urn:btih:abc", Some("magnet")),
            ("view-source:https://example.org/", Some("view-source")),
            ("steam://run/440", Some("steam")),
            ("https://example.org/", None),
            ("about:settings", None),
            ("javascript:alert(1)", None),
            ("example.org", None),
            ("localhost:8080", None),
        ];
        for (address, kind) in table {
            assert_eq!(cannot_open(address).as_deref(), kind, "{address}");
        }
        // The sentence of each, with the kind in small letters.
        assert_eq!(
            scheme_sentence(&cannot_open("TEL:112").unwrap()),
            "This browser cannot open tel addresses."
        );
        // Rule S5 names eleven kinds; each is refused, and a kind it does not name is refused
        // when it is written `scheme://`.
        for kind in CANNOT_OPEN {
            assert_eq!(cannot_open(&format!("{kind}:x")).as_deref(), Some(kind));
        }
        for kind in CAN_OPEN {
            assert_eq!(cannot_open(&format!("{kind}:x")), None, "{kind}");
        }
    }

    #[test]
    fn a_document_that_causes_every_line_gets_them_in_the_order_of_nm4_each_once() {
        let events = [
            sent("mailto:a@example.org"),
            used(Feature::Pdf),
            used(Feature::Screen),
            sent("tel:112"),
            used(Feature::Calls),
            used(Feature::Video),
            used(Feature::Video),
            sent("mailto:b@example.org"),
        ];
        let lines = lines_for(
            "mail.example",
            &events,
            &copy_of(&list()),
            &Memory::default(),
            WindowKind::Ordinary,
        );
        let ids: Vec<&str> = lines.iter().map(|line| line.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "refused",
                "video",
                "calls",
                "screen",
                "pdf",
                "address:mailto",
                "address:tel"
            ]
        );
        // NM9: the line for a kind of address copies the last address of that kind, whole.
        assert_eq!(lines[5].copies.as_deref(), Some("mailto:b@example.org"));
        assert_eq!(lines[6].copies.as_deref(), Some("tel:112"));
        assert_eq!(lines[5].buttons, [Button::Copy, Button::Close]);
        assert_eq!(lines[0].buttons, [Button::Close]);
        assert_eq!(lines[0].copies, None);
    }

    #[test]
    fn closing_one_line_closes_that_one_on_that_site_in_that_kind_of_window_only() {
        let events = [used(Feature::Video), used(Feature::Pdf)];
        let copy = copy_of(&list());
        let mut memory = Memory::default();
        let video = lines_for(
            "films.example",
            &events,
            &copy,
            &memory,
            WindowKind::Ordinary,
        )
        .remove(0);
        // On the bare name, which closes it for `www.` too.
        close_line(&mut memory, WindowKind::Ordinary, "films.example", &video);
        let ids = |memory: &Memory, host: &str, window| {
            lines_for(host, &events, &copy, memory, window)
                .into_iter()
                .map(|line| line.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ids(&memory, "www.films.example", WindowKind::Ordinary),
            ["pdf"]
        );
        assert_eq!(
            ids(&memory, "other.example", WindowKind::Ordinary),
            ["video", "pdf"]
        );
        assert_eq!(
            ids(&memory, "films.example", WindowKind::Private),
            ["video", "pdf"]
        );
        // What was closed in a private window ends with the last private window.
        close_line(&mut memory, WindowKind::Private, "films.example", &video);
        assert_eq!(ids(&memory, "films.example", WindowKind::Private), ["pdf"]);
        memory.close_last_private_window();
        assert_eq!(
            ids(&memory, "films.example", WindowKind::Private),
            ["video", "pdf"]
        );
        // A numeric address is a site of its own, and capitals or a dot at the end of a name
        // make no other site.
        let mut memory = Memory::default();
        close_line(&mut memory, WindowKind::Ordinary, "Films.Example.", &video);
        assert!(
            lines_for(
                "films.example",
                &events,
                &copy,
                &memory,
                WindowKind::Ordinary
            )
            .iter()
            .all(|line| line.id != "video")
        );
    }

    #[test]
    fn the_copy_has_the_rows_that_are_not_fixed_and_a_site_is_found_by_any_host_of_it() {
        let copy = copy_of(&list());
        let sites: Vec<&str> = copy.iter().map(|row| row.site).collect();
        assert_eq!(
            sites,
            [
                "video.example",
                "bank.example",
                "mail.example",
                "blog.example"
            ]
        );
        assert!(known_site(&copy, "www.mail.example").is_some());
        assert!(known_site(&copy, "MAIL.example").is_some());
        // No name that only ends like it.
        assert!(known_site(&copy, "notmail.example").is_none());
        assert!(known_site(&copy, "mail.example.org").is_none());
        assert!(known_site(&copy, "shop.example").is_none());
    }

    #[test]
    fn this_build_names_no_site_because_there_is_no_public_list_yet() {
        assert!(copy_of(&LIST_COPY).is_empty());
        assert_eq!(
            line_shown(
                "mail.example",
                &[],
                &copy_of(&LIST_COPY),
                &Memory::default(),
                WindowKind::Ordinary
            ),
            None
        );
    }

    #[test]
    fn the_close_button_has_a_longer_name_for_an_assistive_tool() {
        assert_eq!(Button::Close.words(), "Close");
        assert_eq!(Button::Close.name(), "Close this message");
        assert_eq!(Button::Copy.words(), Button::Copy.name());
        assert_eq!(
            host_of("https://Www.Example.org/a"),
            Some("www.example.org".to_owned())
        );
        assert_eq!(host_of("mailto:a@example.org"), None);
    }
}
