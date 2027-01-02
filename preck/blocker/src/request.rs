// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the blocker is asked, and what it answers (the site button's rules SE1 and SE2, and
//! BQ9 and BQ11 of `docs/design/blocker-lists.md`).

/// What a request is for. The first eight are the words of the site button's rule SE1; the last
/// two are the words that BQ11 adds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RequestKind {
    Script,
    Image,
    /// A frame inside a page. The tab's own document is never asked about (BQ5).
    Frame,
    Stylesheet,
    Font,
    Media,
    /// A message sent in the background, by a script or by the engine for the page.
    Background,
    /// A connection kept open.
    Connection,
    /// A report the page asked for (BQ11).
    Report,
    /// Something else (BQ11).
    Other,
}

impl RequestKind {
    /// The word the lists file's examples use for the kind (`"for"` in the table of contents).
    /// A word that is not known means "something else": a later version of the form may name a
    /// kind that this one does not (BF1).
    pub fn from_word(word: &str) -> RequestKind {
        match word {
            "script" => RequestKind::Script,
            "image" => RequestKind::Image,
            "frame" | "subdocument" => RequestKind::Frame,
            "stylesheet" => RequestKind::Stylesheet,
            "font" => RequestKind::Font,
            "media" => RequestKind::Media,
            "xhr" | "background" => RequestKind::Background,
            "websocket" | "connection" => RequestKind::Connection,
            "report" => RequestKind::Report,
            _ => RequestKind::Other,
        }
    }

    /// The word the matching library knows the kind by. Only [`crate::rules`] uses it.
    pub(crate) fn library_word(self) -> &'static str {
        match self {
            RequestKind::Script => "script",
            RequestKind::Image => "image",
            RequestKind::Frame => "subdocument",
            RequestKind::Stylesheet => "stylesheet",
            RequestKind::Font => "font",
            RequestKind::Media => "media",
            RequestKind::Background => "xmlhttprequest",
            RequestKind::Connection => "websocket",
            // Not `csp_report`: the library keeps that for rules with the option `csp`, and a rule
            // that names a host with no option does not match it. A report is a beacon.
            RequestKind::Report => "ping",
            RequestKind::Other => "other",
        }
    }
}

/// The three things of the site button's rule SE1: what is asked for, as what, and by which page.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Question {
    pub address: String,
    pub kind: RequestKind,
    /// The address of the page that causes the request.
    pub page: String,
}

impl Question {
    pub fn new(address: impl Into<String>, kind: RequestKind, page: impl Into<String>) -> Self {
        Question {
            address: address.into(),
            kind,
            page: page.into(),
        }
    }

    /// BQ9: a call's server is asked about by its host, as a request for something else. Its own
    /// address (`stun:host:3478`) does not begin with `http`, and the library answers only for
    /// addresses that do.
    pub fn for_call_server(host: &str, page: impl Into<String>) -> Self {
        Question::new(format!("https://{host}/"), RequestKind::Other, page)
    }
}

/// The page that causes a request, for the question about it (the site button's rule SE1).
///
/// The engine applies the page's referrer policy before it tells the window about a request, so
/// the referrer is empty under `no-referrer` and, for another site, under `same-origin` and
/// `strict-origin`. A page, or a tracker on it, can choose that. The page is then the address
/// that the engine gives for the tab's page (`page`: the document that made the request says
/// it, so it is right while the tab is moving to a new page), then the tab's own address (the
/// last that the window was told, which still names the previous page until the move is
/// reported: used only for a request that no document made), so that a rule `$third-party` or
/// `$domain=` still sees a request for another site as one. When none is known, the page is
/// [`UNKNOWN_PAGE`], so the request is judged as another site's (issue #787).
pub fn page_for(referrer: Option<&str>, page: Option<&str>, tab: Option<&str>) -> String {
    [referrer, page, tab]
        .into_iter()
        .flatten()
        .find(|page| !page.is_empty())
        .unwrap_or(UNKNOWN_PAGE)
        .to_owned()
}

/// The page of a request for which no page is known: an address of no site (`.invalid` is
/// reserved for that, RFC 6761). A rule `$third-party` therefore matches, so that what is not
/// known stops and does not let go. The first process of a browser with content processes writes
/// the same address into a request for which it knows no page (`preck-broker`, check 45).
pub const UNKNOWN_PAGE: &str = "https://unknown-page.invalid/";

/// The address of the tab's page, for the site button's switch (rules SW1 and SE4): whether
/// blocking is off for it decides whether a request is asked about at all.
///
/// It is the page that the document which made the request names (`page`), and the tab's own
/// address only for a request that no document made. The tab's address is the last that the
/// window was told, and it names the previous page until the move to a new one is reported
/// (issue #389): a switch that is off for the previous page must not decide for a request of the
/// new one, nor a switch that is on. When neither is known, it is [`UNKNOWN_PAGE`], for which
/// no switch is off: never the referrer, which the process that asks writes, so that a process
/// that has been taken over could name a site for which the person switched blocking off.
pub fn tab_page_for<'a>(page: Option<&'a str>, tab: Option<&'a str>) -> &'a str {
    [page, tab]
        .into_iter()
        .flatten()
        .find(|address| !address.is_empty())
        .unwrap_or(UNKNOWN_PAGE)
}

/// `question`, unless blocking is off (`off`) for the page of the tab that causes the request
/// ([`tab_page_for`]): then the blocker is not asked (rule SE4). `question.page` is for the
/// blocker's own third-party test and has no say here.
pub fn unless_off(
    question: Question,
    page: Option<&str>,
    tab: Option<&str>,
    off: Option<&dyn Fn(&str) -> bool>,
) -> Option<Question> {
    if off.is_some_and(|off| off(tab_page_for(page, tab))) {
        return None;
    }
    Some(question)
}

/// The first two answers of the site button's rule SE2. A blocker that gives only these "is
/// enough" (BK1).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Answer {
    Stop,
    LetGo,
}

impl Answer {
    /// The words of the lists file's examples.
    pub fn word(self) -> &'static str {
        match self {
            Answer::Stop => "stop",
            Answer::LetGo => "let go",
        }
    }

    pub fn from_word(word: &str) -> Option<Answer> {
        match word {
            "stop" => Some(Answer::Stop),
            "let go" => Some(Answer::LetGo),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Blocker;

    #[test]
    fn the_page_is_the_referrer_then_the_documents_page_then_the_tab_then_none() {
        let tab = Some("https://old.example/previous");
        let page = Some("https://news.example/story");
        let referrer = Some("https://news.example/story?page=2");
        assert_eq!(
            page_for(referrer, page, tab),
            "https://news.example/story?page=2"
        );
        // A referrer policy left the referrer empty: the page the document says, and not the
        // tab's address, which is still the previous page's while the tab moves.
        assert_eq!(page_for(None, page, tab), "https://news.example/story");
        assert_eq!(page_for(Some(""), page, tab), "https://news.example/story");
        // No document made the request: the tab's address.
        assert_eq!(page_for(None, None, tab), "https://old.example/previous");
        assert_eq!(
            page_for(None, Some(""), tab),
            "https://old.example/previous"
        );
        assert_eq!(page_for(None, None, None), UNKNOWN_PAGE);
    }

    #[test]
    fn the_switch_follows_the_page_of_the_request_and_not_the_tab_that_lags() {
        let old = Some("https://old.example/previous");
        let new = Some("https://new.example/story");
        // The tab still names the previous page: the document's page decides.
        assert_eq!(tab_page_for(new, old), "https://new.example/story");
        // No document made the request: the tab's address, then no page at all.
        assert_eq!(tab_page_for(None, old), "https://old.example/previous");
        assert_eq!(tab_page_for(None, None), UNKNOWN_PAGE);
        assert_eq!(tab_page_for(Some(""), None), UNKNOWN_PAGE);
    }

    #[test]
    fn the_switch_does_not_go_by_the_referrer_when_no_page_is_known() {
        let off = |page: &str| page.starts_with("https://off.example/");
        let referrer = Some("https://off.example/");
        let question = Question::new(
            "https://tracker.example/t.js",
            RequestKind::Script,
            page_for(referrer, None, None),
        );
        let asked =
            unless_off(question.clone(), None, None, Some(&off)).expect("the blocker is asked");
        let blocker = Blocker::from_list_texts(&["||tracker.example^\n"]);
        assert_eq!(blocker.ask(&asked), Answer::Stop);
        // With the page or the tab known to be of that site, the switch is off.
        for (page, tab) in [(referrer, None), (None, referrer)] {
            assert_eq!(unless_off(question.clone(), page, tab, Some(&off)), None);
        }
    }

    #[test]
    fn words_round_trip() {
        for answer in [Answer::Stop, Answer::LetGo] {
            assert_eq!(Answer::from_word(answer.word()), Some(answer));
        }
        assert_eq!(Answer::from_word("block"), None);
    }

    #[test]
    fn an_unknown_kind_is_something_else() {
        assert_eq!(RequestKind::from_word("script"), RequestKind::Script);
        assert_eq!(RequestKind::from_word("a-kind-of-2031"), RequestKind::Other);
    }

    #[test]
    fn a_call_server_is_asked_about_by_its_host() {
        let question = Question::for_call_server("stun.ads.example", "https://news.example/");
        assert_eq!(question.address, "https://stun.ads.example/");
        assert_eq!(question.kind, RequestKind::Other);
    }
}
