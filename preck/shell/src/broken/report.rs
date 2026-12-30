// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The report (section 9 of `docs/design/ux/broken-site.md`, rules NR1 to NR13) and where it may
//! go (section 10, NW1 to NW8).
//!
//! A report is a text that the person makes on a page of the browser, reads in full, copies and
//! posts themselves. [`build`] makes it from what the browser knew of the tab when the report was
//! opened ([`Facts`], NR3) and what the person did on the page ([`Choices`]); the text on the page
//! and the text that "Copy the report" puts on the clipboard are the same string (NR5). Nothing
//! here sends anything: the three addresses below are handed to whatever opens a page, one for
//! each of the three buttons that do (NW1).

use url::Url;

use crate::strings::broken as words;
use crate::window_kind::WindowKind;

/// Whether the report page exists. It is the second pull request of issue #291, so until it does
/// the window offers no "Report this site" button, and no sentence that introduces one: a
/// button that opened nothing would be a promise that is not kept (NV3).
pub const REPORT_PAGE_EXISTS: bool = true;

/// The host of the public form, the list and the private form. They are on one host, with
/// encryption, and are constants of the build: not settings, and a page cannot change them (NW2).
pub const FORM_HOST: &str = "github.com";
/// The public form: the bare form, never filled in from the report (NW3). It is the repository's
/// own page for a new issue, which asks a visitor who is not signed in to sign in (NW4).
pub const FORM: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/issues/new");
/// The public list of sites that do not work yet (NL1). The file is a proposal and does not exist
/// yet (follow-up 4 of the specification), so the report page does not offer the button until
/// [`LIST_EXISTS`] is true: a sentence is shipped only while it is true (NV3).
pub const LIST: &str = concat!(
    env!("CARGO_PKG_REPOSITORY"),
    "/blob/dev/known-site-problems.csv"
);
/// Whether the public list exists, so that the report page can offer to open it.
pub const LIST_EXISTS: bool = false;
/// The private form that `SECURITY.md` names, for a security problem (NW5).
pub const PRIVATE_FORM: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/security/advisories/new");

/// The address that "Open the public form" loads. Whatever it is handed, the report included, is
/// not used (NW3).
pub fn form_address(_report: &str) -> &'static str {
    FORM
}

/// How long a description or the engine's words may be, in characters (NR7).
pub const TEXT_LIMIT: usize = 1000;
/// How many different blocked addresses a report lists (NR4).
pub const BLOCKED_LIMIT: usize = 200;

/// What kind of report it is (NR1, NR9).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    /// A site does not work.
    Site,
    /// A problem with the browser itself, from Settings or by the address `about:report`.
    Browser,
}

/// The two protection modes of the first-run screen.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    UserFriendly,
    PrivacyFirst,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Mode::UserFriendly => "User-friendly",
            Mode::PrivacyFirst => "Privacy first",
        }
    }
}

/// `cookies.third_party`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cookies {
    Partitioned,
    Blocked,
    Allowed,
}

/// Whether blocking is on for the site (NR4).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Blocking {
    On,
    OffForThisSite,
    OffForAllSites,
    NotWorking,
}

impl Blocking {
    fn words(self) -> &'static str {
        match self {
            Blocking::On => words::RW_BLOCK_ON,
            Blocking::OffForThisSite => words::RW_BLOCK_OFF_SITE,
            Blocking::OffForAllSites => words::RW_BLOCK_OFF_ALL,
            Blocking::NotWorking => words::RW_BLOCK_BROKEN,
        }
    }
}

/// The choices of "What goes wrong?": eight for a site, four for the browser (NR8, NR9).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Problem {
    Blank,
    Looks,
    Dead,
    Media,
    SignIn,
    Refused,
    Slow,
    /// "Something else", in both kinds of report.
    Other,
    BrowserClosed,
    BrowserLooks,
    BrowserSetting,
}

impl Problem {
    /// The choices of a site, in the order they are drawn.
    pub const SITE: [Problem; 8] = [
        Problem::Blank,
        Problem::Looks,
        Problem::Dead,
        Problem::Media,
        Problem::SignIn,
        Problem::Refused,
        Problem::Slow,
        Problem::Other,
    ];

    /// The choices for the browser, in the order they are drawn.
    pub const BROWSER: [Problem; 4] = [
        Problem::BrowserClosed,
        Problem::BrowserLooks,
        Problem::BrowserSetting,
        Problem::Other,
    ];

    /// The choices of a kind of report.
    pub fn of(kind: Kind) -> &'static [Problem] {
        match kind {
            Kind::Site => &Problem::SITE,
            Kind::Browser => &Problem::BROWSER,
        }
    }

    pub fn words(self) -> &'static str {
        match self {
            Problem::Blank => words::REP_P_BLANK,
            Problem::Looks => words::REP_P_LOOKS,
            Problem::Dead => words::REP_P_DEAD,
            Problem::Media => words::REP_P_MEDIA,
            Problem::SignIn => words::REP_P_SIGNIN,
            Problem::Refused => words::REP_P_REFUSED,
            Problem::Slow => words::REP_P_SLOW,
            Problem::Other => words::REP_P_OTHER,
            Problem::BrowserClosed => words::REP_B_CLOSED,
            Problem::BrowserLooks => words::REP_B_LOOKS,
            Problem::BrowserSetting => words::REP_B_SETTING,
        }
    }
}

/// The five parts that are added only if the person ticks them (NR4).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Tick {
    Page,
    Blocked,
    Lists,
    Asked,
    Engine,
}

impl Tick {
    /// In the order of the table of section 9.2.
    pub const ALL: [Tick; 5] = [
        Tick::Page,
        Tick::Blocked,
        Tick::Lists,
        Tick::Asked,
        Tick::Engine,
    ];

    pub fn words(self) -> &'static str {
        match self {
            Tick::Page => words::REP_T_PAGE,
            Tick::Blocked => words::REP_T_BLOCKED,
            Tick::Lists => words::REP_T_LISTS,
            Tick::Asked => words::REP_T_ASKED,
            Tick::Engine => words::REP_T_ENGINE,
        }
    }
}

/// What the browser knows when the report is opened, taken once, from the tab (NR3). If the tab
/// moves on afterwards, the report does not change. It holds nothing from the content of the
/// page: no picture, no text, no cookie, nothing that was typed into it.
#[derive(Clone, Debug)]
pub struct Facts {
    pub kind: Kind,
    /// The host of the page, as the address field shows it.
    pub host: String,
    /// The sentence of the line, the page of ours or the warning that was on screen in that tab.
    pub shown: Option<String>,
    pub mode: Mode,
    pub cookies: Cookies,
    pub https_only: bool,
    pub clear_on_close: bool,
    pub blocking: Blocking,
    /// The address of the page, whole. Only its shortened form is ever in the report.
    pub address: String,
    /// What was blocked on the page, one address for each request.
    pub blocked: Vec<String>,
    /// The date of the blocker's lists in use, as it is to be written.
    pub lists_date: Option<String>,
    /// What the page asked for and did not get, as words ("the location").
    pub asked: Vec<String>,
    /// The engine's own words about a failure, as it said them.
    pub engine_said: Option<String>,
    /// Whether the copy of the public list names the site (NR11).
    pub known: bool,
    pub window: WindowKind,
    /// The version of the running browser.
    pub version: String,
    /// The kind of computer, as a download of an update names it.
    pub platform: String,
}

/// The kind of computer: the system and the processor, as "windows-x86_64".
pub fn platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

impl Facts {
    /// The facts of a report about the browser itself (NR9): nothing about any site or tab.
    pub fn browser(version: &str, platform: &str) -> Facts {
        Facts {
            kind: Kind::Browser,
            host: String::new(),
            shown: None,
            mode: Mode::UserFriendly,
            cookies: Cookies::Partitioned,
            https_only: false,
            clear_on_close: false,
            blocking: Blocking::On,
            address: String::new(),
            blocked: Vec::new(),
            lists_date: None,
            asked: Vec::new(),
            engine_said: None,
            known: false,
            window: WindowKind::Ordinary,
            version: version.to_owned(),
            platform: platform.to_owned(),
        }
    }

    /// The facts of a report of a site, with what the browser has nothing to say of left empty.
    pub fn site(host: &str, address: &str, version: &str, platform: &str) -> Facts {
        Facts {
            kind: Kind::Site,
            host: host.to_owned(),
            address: address.to_owned(),
            ..Facts::browser(version, platform)
        }
    }
}

/// What the person did on the report page (NR8): nothing is chosen or ticked in advance, and
/// nothing is remembered from an earlier report.
#[derive(Clone, Debug, Default)]
pub struct Choices {
    pub problem: Option<Problem>,
    /// What the person wrote, as they wrote it. The report holds it as one line (NR7).
    pub description: String,
    pub ticks: Vec<Tick>,
}

impl Choices {
    /// Ticks or unticks a part.
    pub fn toggle(&mut self, tick: Tick) {
        if let Some(at) = self.ticks.iter().position(|set| *set == tick) {
            self.ticks.remove(at);
        } else {
            self.ticks.push(tick);
        }
    }

    pub fn is_ticked(&self, tick: Tick) -> bool {
        self.ticks.contains(&tick)
    }
}

/// NR6: an address as a report may hold it: no user name, no password, nothing after a `?` and
/// nothing after a `#`. The path stays. `data:` and `blob:` addresses are `data:…` and `blob:…`,
/// and what cannot be read is said so.
pub fn shorten(address: &str) -> String {
    let Ok(mut url) = Url::parse(address) else {
        return words::RW_UNREADABLE.to_owned();
    };
    if matches!(url.scheme(), "data" | "blob") {
        return format!("{}:…", url.scheme());
    }
    // A scheme that cannot have a user name (a `file:` address) says so with an error, and has
    // none to remove.
    let _ = url.set_username("");
    let _ = url.set_password(None);
    url.set_query(None);
    url.set_fragment(None);
    url.to_string()
}

/// The characters that cannot be seen and are no part of a word, and the ones that turn the
/// direction of the text round (NR7). The two joiners (U+200C and U+200D) stay.
fn is_turning(c: char) -> bool {
    matches!(c,
        '\u{00ad}' | '\u{061c}' | '\u{200b}' | '\u{200e}' | '\u{200f}' |
        '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

/// A line break and every control character become a space.
fn is_control(c: char) -> bool {
    matches!(c, '\u{0000}'..='\u{001f}' | '\u{007f}'..='\u{009f}' | '\u{2028}' | '\u{2029}')
}

/// NR7: what the person writes, and the engine's words, as one line of at most 1,000 characters.
/// A line break and every control character become a space, and a run of spaces becomes one, so
/// that it cannot bring a line of its own into the report that looks like one of the browser's.
/// The limit counts characters, so that none is cut in half, and nothing ends in a space.
pub fn tidy(written: &str) -> String {
    let mut line = String::with_capacity(written.len());
    let mut space = false;
    for c in written.chars().filter(|c| !is_turning(*c)) {
        if is_control(c) || c == ' ' {
            space = true;
        } else {
            if space {
                line.push(' ');
            }
            space = false;
            line.push(c);
        }
    }
    // A leading run of spaces is not kept, and a trailing one is dropped by `space` above. Other
    // white space (a no-break space) stays, as the original's `trim` would take it only at the
    // ends.
    let line = line.trim().to_owned();
    let cut: String = line.chars().take(TEXT_LIMIT).collect();
    cut.trim_end().to_owned()
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Where an address in some words ends, if one starts at `start`: what begins with a scheme and
/// `://`, and what begins with `data:` or `blob:` (NR7). An address that the engine wrote in
/// some other way stays whole.
fn address_end(text: &str, start: usize) -> Option<usize> {
    let rest = &text[start..];
    let lower = rest.to_ascii_lowercase();
    for scheme in ["data:", "blob:"] {
        if lower.starts_with(scheme) {
            let after = &rest[scheme.len()..];
            let length = after.find(char::is_whitespace).unwrap_or(after.len());
            if length > 0 {
                return Some(start + scheme.len() + length);
            }
        }
    }
    let mut chars = rest.char_indices();
    let (_, first) = chars.next()?;
    if !first.is_ascii_alphabetic() {
        return None;
    }
    let mut end = first.len_utf8();
    for (at, c) in chars {
        if c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-') {
            end = at + c.len_utf8();
        } else {
            break;
        }
    }
    let after = rest[end..].strip_prefix("://")?;
    let length = after
        .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>'))
        .unwrap_or(after.len());
    (length > 0).then_some(start + end + 3 + length)
}

/// NR7: the engine's words, as a page of ours and a report hold them: one line, with each
/// address in them shortened as NR6 says. Words that are nothing but spaces are no words.
pub fn engine_words(said: &str) -> String {
    let said = tidy(said);
    let mut out = String::with_capacity(said.len());
    let mut at = 0;
    let mut previous: Option<char> = None;
    while at < said.len() {
        let Some(c) = said[at..].chars().next() else {
            break;
        };
        if previous.is_none_or(|p| !is_word(p)) &&
            let Some(end) = address_end(&said, at)
        {
            out.push_str(&shorten(&said[at..end]));
            previous = said[..end].chars().next_back();
            at = end;
            continue;
        }
        out.push(c);
        previous = Some(c);
        at += c.len_utf8();
    }
    tidy(&out)
}

/// NR8: which ticks the page offers. A tick is on the page only when there is something behind
/// it. The one for the address of the page is always there. A report about the browser has none.
pub fn ticks_offered(facts: &Facts) -> Vec<Tick> {
    if facts.kind == Kind::Browser {
        return Vec::new();
    }
    Tick::ALL
        .into_iter()
        .filter(|tick| match tick {
            Tick::Page => true,
            Tick::Blocked => !facts.blocked.is_empty(),
            Tick::Lists => facts.lists_date.is_some(),
            Tick::Asked => !facts.asked.is_empty(),
            Tick::Engine => facts
                .engine_said
                .as_deref()
                .is_some_and(|said| !engine_words(said).is_empty()),
        })
        .collect()
}

fn problem_line(choices: &Choices) -> String {
    match choices.problem {
        Some(problem) => words::fill(words::RT_PROBLEM, &[("problem", problem.words())]),
        None => words::RT_PROBLEM_NONE.to_owned(),
    }
}

/// NR2 to NR9: the text of a report. The lines come in the order of the table of section 9.2,
/// each once, and a part is there exactly when its tick is set and offered. A description or the
/// engine's words never bring a line of their own.
pub fn build(facts: &Facts, choices: &Choices) -> String {
    let description = tidy(&choices.description);
    let mut lines: Vec<String> = Vec::new();
    if facts.kind == Kind::Browser {
        lines.push(words::RT_HEAD_BROWSER.to_owned());
        lines.push(problem_line(choices));
        if !description.is_empty() {
            lines.push(words::fill(
                words::RT_DESCRIPTION,
                &[("description", &description)],
            ));
        }
        lines.push(words::fill(
            words::RT_BROWSER,
            &[("version", &facts.version), ("platform", &facts.platform)],
        ));
        return lines.join("\n");
    }
    let offered = ticks_offered(facts);
    let ticked = |tick: Tick| choices.is_ticked(tick) && offered.contains(&tick);
    lines.push(words::RT_HEAD_SITE.to_owned());
    lines.push(words::fill(words::RT_SITE, &[("host", &facts.host)]));
    lines.push(problem_line(choices));
    if !description.is_empty() {
        lines.push(words::fill(
            words::RT_DESCRIPTION,
            &[("description", &description)],
        ));
    }
    if let Some(shown) = &facts.shown {
        lines.push(words::fill(words::RT_SHOWN, &[("sentence", shown)]));
    }
    lines.push(words::fill(
        words::RT_BROWSER,
        &[("version", &facts.version), ("platform", &facts.platform)],
    ));
    lines.push(words::fill(
        words::RT_PROTECTION,
        &[
            ("mode", facts.mode.name()),
            (
                "cookies",
                match facts.cookies {
                    Cookies::Partitioned => words::RW_COOKIES_APART,
                    Cookies::Blocked => words::RW_COOKIES_BLOCKED,
                    Cookies::Allowed => words::RW_COOKIES_ALLOWED,
                },
            ),
            (
                "http",
                if facts.https_only {
                    words::RW_HTTP_ASKED
                } else {
                    words::RW_HTTP_OPENED
                },
            ),
            (
                "close",
                if facts.clear_on_close {
                    words::RW_CLOSE_DELETED
                } else {
                    words::RW_CLOSE_KEPT
                },
            ),
        ],
    ));
    lines.push(words::fill(
        words::RT_BLOCKING,
        &[("blocking", facts.blocking.words())],
    ));
    if ticked(Tick::Page) {
        lines.push(words::fill(
            words::RT_PAGE,
            &[("address", &shorten(&facts.address))],
        ));
    }
    if ticked(Tick::Blocked) {
        let mut different: Vec<String> = Vec::new();
        for address in &facts.blocked {
            let short = shorten(address);
            if !different.contains(&short) {
                different.push(short);
            }
        }
        let count = if facts.blocked.len() == 1 {
            words::RW_REQUESTS_ONE.to_owned()
        } else {
            words::fill(
                words::RW_REQUESTS,
                &[("n", &facts.blocked.len().to_string())],
            )
        };
        lines.push(words::fill(words::RT_BLOCKED, &[("count", &count)]));
        for address in different.iter().take(BLOCKED_LIMIT) {
            lines.push(format!("  {address}"));
        }
        if different.len() > BLOCKED_LIMIT {
            let more = (different.len() - BLOCKED_LIMIT).to_string();
            lines.push(format!(
                "  {}",
                words::fill(words::RW_MORE, &[("n", &more)])
            ));
        }
    }
    if ticked(Tick::Lists) &&
        let Some(date) = &facts.lists_date
    {
        lines.push(words::fill(words::RT_LISTS, &[("date", date)]));
    }
    if ticked(Tick::Asked) {
        lines.push(words::fill(
            words::RT_ASKED,
            &[("kinds", &facts.asked.join(", "))],
        ));
    }
    if ticked(Tick::Engine) &&
        let Some(said) = &facts.engine_said
    {
        lines.push(words::fill(
            words::RT_ENGINE,
            &[("text", &engine_words(said))],
        ));
    }
    lines.join("\n")
}

/// The version of the running browser, as `crate::version` says it.
pub fn version() -> &'static str {
    crate::version::version()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Issue #1103: the three addresses come from the manifest and name the repository where it
    /// is now.
    #[test]
    fn the_forms_and_the_list_are_the_repositorys() {
        assert_eq!(FORM, "https://github.com/preck-dev/project-sisu/issues/new");
        assert_eq!(
            LIST,
            "https://github.com/preck-dev/project-sisu/blob/dev/known-site-problems.csv"
        );
        assert_eq!(
            PRIVATE_FORM,
            "https://github.com/preck-dev/project-sisu/security/advisories/new"
        );
    }

    fn site(host: &str, address: &str) -> Facts {
        Facts::site(host, address, "1.4.2", "windows-x86_64")
    }

    fn privacy_first(mut facts: Facts) -> Facts {
        facts.mode = Mode::PrivacyFirst;
        facts.cookies = Cookies::Blocked;
        facts.https_only = true;
        facts.clear_on_close = true;
        facts
    }

    const PRIVACY: &str = "Protection: Privacy first; cookies of embedded sites blocked; pages \
                           without encryption asked about; site data at close deleted";

    /// The first report of section 9.4: nothing chosen and nothing ticked, so six lines.
    #[test]
    fn a_report_with_nothing_chosen_has_six_lines() {
        let facts = privacy_first(site(
            "www.example.org",
            "https://www.example.org/guide/start",
        ));
        let report = build(&facts, &Choices::default());
        assert_eq!(
            report,
            format!(
                "A site does not work\nSite: www.example.org\nProblem: not said\nBrowser: version \
                 1.4.2, windows-x86_64\n{PRIVACY}\nBlocking on this site: on"
            )
        );
        assert_eq!(report.lines().count(), 6);
    }

    /// The second report of section 9.4: a choice, a description and every tick that the page
    /// offers, which is four here, since the engine said nothing. The address of the page had a
    /// session key after a `?`, and one blocked address a visitor's number, and neither is in
    /// the report.
    #[test]
    fn a_report_with_a_choice_a_description_and_every_tick() {
        let mut facts = privacy_first(site(
            "www.example.org",
            "https://www.example.org/guide/start?session=abc",
        ));
        facts.blocked = [
            "https://tracker.example/pixel.gif?visitor=77",
            "https://tracker.example/collect",
            "wss://live.tracker.example/socket?id=77",
            "https://ads.example.net/banner.js?x=1",
            "https://cdn.example.net/track.js",
            "https://ads.example.net/frame.html",
            "https://stats.example.com/analytics.js",
            "https://tracker.example/pixel.gif?visitor=78",
            "https://tracker.example/collect?s=1",
            "https://ads.example.net/banner.js?x=2",
            "https://stats.example.com/analytics.js?z=3",
        ]
        .map(str::to_owned)
        .to_vec();
        facts.lists_date = Some("2 March 2027".to_owned());
        facts.asked = vec!["the location".to_owned()];
        assert_eq!(
            ticks_offered(&facts),
            [Tick::Page, Tick::Blocked, Tick::Lists, Tick::Asked]
        );
        let choices = Choices {
            problem: Some(Problem::Looks),
            description: "The price list under the picture is empty.".to_owned(),
            ticks: Tick::ALL.to_vec(),
        };
        assert_eq!(
            build(&facts, &choices),
            format!(
                "A site does not work\n\
                 Site: www.example.org\n\
                 Problem: Part of the page is missing or looks wrong\n\
                 Description: The price list under the picture is empty.\n\
                 Browser: version 1.4.2, windows-x86_64\n\
                 {PRIVACY}\n\
                 Blocking on this site: on\n\
                 Page: https://www.example.org/guide/start\n\
                 Blocked on this page: 11 requests\n  \
                 https://tracker.example/pixel.gif\n  \
                 https://tracker.example/collect\n  \
                 wss://live.tracker.example/socket\n  \
                 https://ads.example.net/banner.js\n  \
                 https://cdn.example.net/track.js\n  \
                 https://ads.example.net/frame.html\n  \
                 https://stats.example.com/analytics.js\n\
                 Blocker's lists: of 2 March 2027\n\
                 Asked for and not got: the location"
            )
        );
    }

    /// The third report: from a page of ours, in User-friendly, with the tick for the engine's
    /// words and the sentence that was on screen.
    #[test]
    fn a_report_opened_from_a_page_of_ours_names_what_the_browser_showed() {
        let mut facts = site("example.org", "https://example.org/");
        facts.shown = Some("The answer from example.org could not be read".to_owned());
        facts.engine_said = Some("Decompression error".to_owned());
        let choices = Choices {
            problem: Some(Problem::Blank),
            ticks: vec![Tick::Engine],
            ..Choices::default()
        };
        assert_eq!(
            build(&facts, &choices),
            "A site does not work\n\
             Site: example.org\n\
             Problem: The page stays blank or does not load\n\
             The browser showed: The answer from example.org could not be read\n\
             Browser: version 1.4.2, windows-x86_64\n\
             Protection: User-friendly; cookies of embedded sites kept apart; pages without \
             encryption opened; site data at close kept\n\
             Blocking on this site: on\n\
             The engine reported: Decompression error"
        );
    }

    /// The fourth: about the browser itself, which is its three or four lines whatever it is
    /// handed.
    #[test]
    fn a_report_about_the_browser_is_three_or_four_lines() {
        let mut facts = Facts::browser("1.4.2", "windows-x86_64");
        facts.host = "www.example.org".to_owned();
        facts.blocked = vec!["https://tracker.example/".to_owned()];
        facts.lists_date = Some("2 March 2027".to_owned());
        let mut choices = Choices {
            problem: Some(Problem::BrowserSetting),
            description: "\"Stronger focus outline\" is on, and the outline in the settings is \
                          as thin as before."
                .to_owned(),
            ticks: Tick::ALL.to_vec(),
        };
        assert_eq!(
            build(&facts, &choices),
            "A problem with the browser\n\
             Problem: A setting does not do what its sentence says\n\
             Description: \"Stronger focus outline\" is on, and the outline in the settings is as \
             thin as before.\n\
             Browser: version 1.4.2, windows-x86_64"
        );
        assert!(ticks_offered(&facts).is_empty());
        choices.description.clear();
        choices.problem = None;
        assert_eq!(build(&facts, &choices).lines().count(), 3);
    }

    #[test]
    fn a_tick_is_offered_only_when_there_is_something_behind_it() {
        let mut facts = site("example.org", "https://example.org/");
        assert_eq!(ticks_offered(&facts), [Tick::Page]);
        facts.engine_said = Some("   ".to_owned());
        assert_eq!(ticks_offered(&facts), [Tick::Page]);
        facts.engine_said = Some("Decompression error".to_owned());
        assert_eq!(ticks_offered(&facts), [Tick::Page, Tick::Engine]);
        // A tick that is not offered counts for nothing, even if it is set.
        facts.engine_said = None;
        let choices = Choices {
            ticks: Tick::ALL.to_vec(),
            ..Choices::default()
        };
        assert!(build(&facts, &choices).contains("Page: https://example.org/"));
        assert!(!build(&facts, &choices).contains("The engine reported"));
        assert!(!build(&facts, &choices).contains("Blocked on this page"));
        assert!(!build(&facts, &choices).contains("Blocker's lists"));
        assert!(!build(&facts, &choices).contains("Asked for"));
    }

    #[test]
    fn nothing_is_chosen_or_ticked_in_advance() {
        let choices = Choices::default();
        assert_eq!(choices.problem, None);
        assert!(choices.ticks.is_empty());
        assert!(choices.description.is_empty());
    }

    #[test]
    fn a_tick_can_be_set_and_taken_back() {
        let mut choices = Choices::default();
        choices.toggle(Tick::Page);
        assert!(choices.is_ticked(Tick::Page));
        choices.toggle(Tick::Page);
        assert!(!choices.is_ticked(Tick::Page));
    }

    /// The table of section 9.5.
    #[test]
    fn addresses_are_shortened_as_section_9_5_shows() {
        let table = [
            (
                "https://www.example.org/guide/start",
                "https://www.example.org/guide/start",
            ),
            (
                "https://www.example.org/search?q=my+illness",
                "https://www.example.org/search",
            ),
            (
                "https://www.example.org/account#orders",
                "https://www.example.org/account",
            ),
            (
                "https://ana:pw@www.example.org/",
                "https://www.example.org/",
            ),
            (
                "https://www.example.org/reset/8f3a9c?token=abc",
                "https://www.example.org/reset/8f3a9c",
            ),
            (
                "http://ana:pw@192.168.1.1:8080/admin?page=2#top",
                "http://192.168.1.1:8080/admin",
            ),
            (
                "wss://ana:pw@live.tracker.example/socket?id=77#x",
                "wss://live.tracker.example/socket",
            ),
            (
                "ftp://ana:pw@files.example/a.zip?x=1",
                "ftp://files.example/a.zip",
            ),
            (
                "file:///home/ana/page.html?x=1#y",
                "file:///home/ana/page.html",
            ),
            ("data:text/html,<p>hello</p>", "data:…"),
            ("blob:https://www.example.org/1f0c", "blob:…"),
            ("not an address", "(an address that could not be read)"),
            (
                "https://www.example.org/?session=abc",
                "https://www.example.org/",
            ),
            (
                "https://www.example.org:8443/a/?b=1#c",
                "https://www.example.org:8443/a/",
            ),
            (
                "ws://ana:pw@live.tracker.example/socket",
                "ws://live.tracker.example/socket",
            ),
        ];
        for (address, short) in table {
            assert_eq!(shorten(address), short, "{address}");
        }
    }

    #[test]
    fn an_address_in_the_engines_words_is_shortened_and_the_rest_is_as_it_was_said() {
        assert_eq!(engine_words("Decompression error"), "Decompression error");
        assert_eq!(
            engine_words(
                "error sending request for url https://ana:pw@a.example/x?token=1#top (connect)"
            ),
            "error sending request for url https://a.example/x (connect)"
        );
        assert_eq!(
            engine_words("see blob:https://a.example/1f0c and data:text/plain,secret here"),
            "see blob:… and data:… here"
        );
        // Nothing but spaces is nothing.
        assert_eq!(engine_words("   \n\t "), "");
        // Not at a word boundary, and not an address: left as it is.
        assert_eq!(engine_words("xdata:abc"), "xdata:abc");
    }

    /// Characters that become a space, characters that are taken out and ones that stay (NR7).
    #[test]
    fn what_is_written_becomes_one_line() {
        assert_eq!(tidy("a\nb\r\nc\td"), "a b c d");
        assert_eq!(
            tidy("a\u{2028}b\u{2029}c\u{0}d\u{7f}e\u{85}f"),
            "a b c d e f"
        );
        assert_eq!(tidy("a    b"), "a b");
        assert_eq!(tidy("  a  "), "a");
        // Characters that cannot be seen, and the ones that turn the direction of the text.
        assert_eq!(
            tidy("a\u{200b}b\u{202e}c\u{200f}d\u{feff}e\u{00ad}f\u{2066}g"),
            "abcdefg"
        );
        // The two joiners stay, and so do a letter with its accent and a picture.
        assert_eq!(tidy("a\u{200d}b\u{200c}c"), "a\u{200d}b\u{200c}c");
        assert_eq!(tidy("e\u{301} 😀"), "e\u{301} 😀");
        // A description cannot bring a line of its own that looks like one of the browser's.
        let facts = site("example.org", "https://example.org/");
        let choices = Choices {
            description: "x\nProtection: nothing at all\nBlocking on this site: off".to_owned(),
            ..Choices::default()
        };
        let report = build(&facts, &choices);
        assert_eq!(report.lines().count(), 7);
        assert!(
            report
                .contains("Description: x Protection: nothing at all Blocking on this site: off\n")
        );
    }

    #[test]
    fn the_limits_are_a_thousand_characters_and_two_hundred_addresses() {
        let long = "é".repeat(1500);
        let tidied = tidy(&long);
        assert_eq!(tidied.chars().count(), TEXT_LIMIT);
        // Nothing ends in a space after the cut.
        let spaced = format!("{} {}", "a".repeat(999), "b".repeat(10));
        assert_eq!(tidy(&spaced), "a".repeat(999));

        let mut facts = site("example.org", "https://example.org/");
        facts.blocked = (0..250)
            .map(|n| format!("https://t.example/{n}?x=1"))
            .collect();
        let choices = Choices {
            ticks: vec![Tick::Blocked],
            ..Choices::default()
        };
        let report = build(&facts, &choices);
        assert!(report.contains("Blocked on this page: 250 requests\n"));
        assert_eq!(
            report
                .lines()
                .filter(|line| line.starts_with("  https://t.example/"))
                .count(),
            200
        );
        assert!(report.ends_with("  and 50 more that are not listed"));
        // One request is "1 request".
        facts.blocked.truncate(1);
        assert!(build(&facts, &choices).contains("Blocked on this page: 1 request\n"));
    }

    #[test]
    fn nothing_after_a_question_mark_or_a_hash_and_no_user_name_is_ever_in_a_report() {
        let mut facts = site(
            "example.org",
            "https://u:secret@example.org/a?key=SECRET1#SECRET2",
        );
        facts.blocked = vec!["https://t.example/p?visitor=SECRET3#SECRET4".to_owned()];
        facts.engine_said =
            Some("failed: https://u:secret@x.example/q?k=SECRET5#SECRET6".to_owned());
        facts.shown = None;
        let choices = Choices {
            ticks: Tick::ALL.to_vec(),
            ..Choices::default()
        };
        let report = build(&facts, &choices);
        for planted in ["SECRET", "secret", "u:"] {
            assert!(!report.contains(planted), "{planted} is in {report}");
        }
    }

    #[test]
    fn a_report_holds_no_version_of_the_page_but_the_running_browser() {
        assert!(!version().is_empty());
        let platform = platform();
        assert!(platform.contains('-'), "{platform}");
    }

    /// NW1 to NW3: the three addresses are on one host, with encryption, and hold nothing of a
    /// report; the form's address is the same whatever it is handed.
    #[test]
    fn the_three_addresses_are_on_one_host_with_encryption_and_hold_nothing() {
        for address in [FORM, LIST, PRIVATE_FORM] {
            let url = Url::parse(address).unwrap();
            assert_eq!(url.scheme(), "https", "{address}");
            assert_eq!(url.host_str(), Some(FORM_HOST), "{address}");
            assert_eq!(url.username(), "");
            assert_eq!(url.password(), None);
            assert_eq!(url.query(), None, "{address}");
            assert_eq!(url.fragment(), None, "{address}");
        }
        assert_eq!(
            form_address("A site does not work\nSite: example.org"),
            FORM
        );
        assert_eq!(form_address(""), FORM);
    }

    #[test]
    fn the_report_page_does_not_offer_a_list_that_does_not_exist() {
        // A sentence is shipped only while it is true (NV3). When the file exists, this fails,
        // and the button comes in with it.
        const _: () = assert!(!LIST_EXISTS);
    }
}
