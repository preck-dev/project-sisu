// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The certificate warning and the page that asks before a page is opened without encryption
//! (sections 6 and 7 of `docs/design/ux/broken-site.md`, rules NC1 to NC8 and NH1 to NH10).
//!
//! Both are "warnings": a page of ours that stands before a page and offers a choice, with the
//! way back first and focus on it. [`certificate_warning`] and [`ask_page`] give what each holds;
//! [`navigate`] says which of them, if either, a navigation of the tab ends in.
//!
//! What the window cannot do yet is in section 16 of the document: it is not told the kind of
//! failure of a certificate, nor the certificate's fields, nor whether a host has asked always to
//! be reached with encryption, and it cannot add an exception for one host. So the window shows
//! no button that goes on, anywhere, until the engine says so (NC4's safe side), and the rules
//! here are tested, with all of that as input.

use super::report::engine_words;
use crate::strings::broken as words;
use crate::window_kind::WindowKind;

/// What kind of failure a certificate has, and what the warning says of it (NC6). Where a
/// certificate has more than one fault, the first of this order is the one shown.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Reason {
    /// The dates: the certificate is not valid today.
    Dates { from: String, until: String },
    /// It was issued for another name.
    Name { names: Vec<String> },
    /// The site issued it to itself.
    SelfIssued,
    /// The issuer is not one that this computer knows.
    Issuer { issuer: String },
    /// Any other failure, and every failure whose kind the engine does not say.
    Other,
}

impl Reason {
    fn rank(&self) -> usize {
        match self {
            Reason::Dates { .. } => 0,
            Reason::Name { .. } => 1,
            Reason::SelfIssued => 2,
            Reason::Issuer { .. } => 3,
            Reason::Other => 4,
        }
    }
}

/// NC6: the reason that is shown where a certificate has more than one fault: the first of the
/// order dates, name, issued by the site itself, issuer, other.
pub fn choose_reason(mut faults: Vec<Reason>) -> Reason {
    faults.sort_by_key(Reason::rank);
    faults.into_iter().next().unwrap_or(Reason::Other)
}

/// What the certificate says about itself, for the sentence under "More".
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Certificate {
    pub names: Vec<String>,
    pub issuer: String,
    pub from: String,
    pub until: String,
}

/// A button of a warning, by what it does.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Button {
    /// "Go back": returns to the page the tab was on; in a tab with no earlier page it shows
    /// the new tab page. The first, and it has focus (NC2).
    GoBack,
    /// "Try again".
    TryAgain,
    /// "More": opens and closes the rest of the certificate warning.
    More,
    /// "Report this site".
    Report,
    /// "Open {host} anyway", on the certificate warning.
    GoOn(String),
    /// "Open http://{host} without encryption", on the page that asks.
    GoOnWithoutEncryption(String),
}

impl Button {
    /// The words on the button.
    pub fn words(&self) -> String {
        match self {
            Button::GoBack => words::CERT_BACK.to_owned(),
            Button::TryAgain => words::FAIL_TRY.to_owned(),
            Button::More => words::CERT_MORE.to_owned(),
            Button::Report => words::FAIL_REPORT.to_owned(),
            Button::GoOn(host) => words::fill(words::CERT_GO, &[("host", host)]),
            Button::GoOnWithoutEncryption(host) => words::fill(words::HTTP_GO, &[("host", host)]),
        }
    }
}

/// What stands under "More", or under the buttons of the page that asks, in order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Item {
    Line(String),
    Button(Button),
}

/// A warning: the heading, the sentences above the buttons, the buttons, and what stands under
/// them.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Warning {
    pub heading: String,
    pub lines: Vec<String>,
    /// Every button in the order of Tab, the ones under "More" last.
    pub buttons: Vec<Button>,
    pub items: Vec<Item>,
    /// Whether the person is offered a way on past the warning.
    pub go_on: bool,
}

impl Warning {
    /// The button that has focus when the warning appears (NC2, NH7): the way back.
    pub fn focus(&self) -> &Button {
        &self.buttons[0]
    }
}

/// What the window knows when it shows the certificate warning.
#[derive(Clone, Debug)]
pub struct CertificateInput {
    pub host: String,
    pub reason: Reason,
    pub certificate: Option<Certificate>,
    /// The computer's own date, for the sentence about dates.
    pub today: String,
    /// Whether the host has asked always to be reached with encryption (NC4): there is no way
    /// past, for such a host.
    pub always_encrypted: bool,
    /// Whether "More" is open.
    pub open: bool,
    pub engine_said: Option<String>,
    pub window: WindowKind,
}

fn reason_sentence(input: &CertificateInput) -> String {
    match &input.reason {
        Reason::Dates { from, until } => words::fill(
            words::CERT_DATES,
            &[("from", from), ("until", until), ("today", &input.today)],
        ),
        Reason::Name { names } => words::fill(words::CERT_NAME, &[("names", &names.join(", "))]),
        Reason::SelfIssued => words::CERT_SELF.to_owned(),
        Reason::Issuer { issuer } => words::fill(words::CERT_ISSUER, &[("issuer", issuer)]),
        Reason::Other => words::CERT_OTHER.to_owned(),
    }
}

/// NC1 to NC6: the certificate warning. The heading says what the browser could not do, and not
/// that the site is dangerous. The way back is first; going on is behind "More" and is the last
/// thing there; for a host of NC4 it is not there at all, and a sentence says why.
pub fn certificate_warning(input: &CertificateInput) -> Warning {
    let host = input.host.as_str();
    let go_on = !input.always_encrypted;
    let lines = vec![
        words::fill(words::CERT_B, &[("host", host)]),
        reason_sentence(input),
        words::CERT_NOTHING.to_owned(),
    ];
    let mut buttons = vec![Button::GoBack, Button::TryAgain, Button::More];
    let mut items = Vec::new();
    if input.open {
        if let Some(certificate) = &input.certificate {
            items.push(Item::Line(words::fill(
                words::CERT_DETAILS,
                &[
                    ("names", &certificate.names.join(", ")),
                    ("issuer", &certificate.issuer),
                    ("from", &certificate.from),
                    ("until", &certificate.until),
                ],
            )));
        }
        let said = input
            .engine_said
            .as_deref()
            .map(engine_words)
            .filter(|said| !said.is_empty());
        if let Some(said) = said {
            items.push(Item::Line(words::FAIL_DETAILS_NOTE.to_owned()));
            items.push(Item::Line(said));
        }
        items.push(Item::Line(words::fill(
            words::CERT_REPORT,
            &[("host", host)],
        )));
        items.push(Item::Button(Button::Report));
        if go_on {
            items.push(Item::Line(words::fill(
                words::CERT_GO_NOTE,
                &[("host", host), ("until", input.window.until())],
            )));
            items.push(Item::Button(Button::GoOn(host.to_owned())));
        } else {
            items.push(Item::Line(words::fill(words::CERT_HSTS, &[("host", host)])));
        }
    }
    for item in &items {
        if let Item::Button(button) = item {
            buttons.push(button.clone());
        }
    }
    Warning {
        heading: words::fill(words::CERT_H, &[("host", host)]),
        lines,
        buttons,
        items,
        go_on,
    }
}

/// What kind of host this is, for the question of whether it is asked about (NH5).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HostClass {
    ThisComputer,
    LocalNetwork,
    Public,
}

/// NH5, section 7.3: the computer itself and the local network are never asked about. They are
/// taken from rows a, c and e of rule S8 of the address field, narrowed to what cannot be a
/// public site: `localhost` and its neighbours; numeric addresses of the ranges kept for private
/// networks; a name of one word; and names that end in `.local`, `.internal`, `.test` or
/// `.home.arpa`.
pub fn host_class(host: &str) -> HostClass {
    let name = host.to_ascii_lowercase();
    let name = name.trim_end_matches('.');
    if name == "localhost" || name.ends_with(".localhost") || name == "[::1]" {
        return HostClass::ThisComputer;
    }
    let parts: Vec<&str> = name.split('.').collect();
    if parts.len() == 4 &&
        parts.iter().all(|part| {
            (1..=3).contains(&part.len()) && part.chars().all(|c| c.is_ascii_digit())
        })
    {
        let number = |part: &str| part.parse::<u16>().unwrap_or(u16::MAX);
        let (a, b) = (number(parts[0]), number(parts[1]));
        return match (a, b) {
            (127, _) => HostClass::ThisComputer,
            (10, _) | (192, 168) | (169, 254) | (172, 16..=31) => HostClass::LocalNetwork,
            _ => HostClass::Public,
        };
    }
    if let Some(inner) = name.strip_prefix('[') {
        let inner = inner.strip_suffix(']').unwrap_or(inner);
        let hex = |c: char| c.is_ascii_hexdigit();
        let mut chars = inner.chars();
        let unique_local = matches!(
            (chars.next(), chars.next(), chars.next(), chars.next(), chars.next()),
            (Some('f'), Some('c' | 'd'), Some(a), Some(b), Some(':')) if hex(a) && hex(b)
        );
        let mut chars = inner.chars();
        let link_local = matches!(
            (chars.next(), chars.next(), chars.next(), chars.next(), chars.next()),
            (Some('f'), Some('e'), Some('8' | '9' | 'a' | 'b'), Some(a), Some(':')) if hex(a)
        );
        return if unique_local || link_local {
            HostClass::LocalNetwork
        } else {
            HostClass::Public
        };
    }
    if !name.contains('.') ||
        [".local", ".internal", ".test", ".home.arpa"]
            .iter()
            .any(|ending| name.ends_with(ending))
    {
        return HostClass::LocalNetwork;
    }
    HostClass::Public
}

/// How the address that the tab is sent to arrived (NH2).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Asked {
    /// A public name typed with no scheme, to which the address field adds `https://` (rule S8).
    Bare,
    /// `https:` in the address.
    Https,
    /// `http:` in the address: typed, in a link or in a bookmark.
    Http,
}

/// What the try with encryption meets.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Met {
    /// An answer.
    Answer,
    /// No answer, which includes a host that has not answered in ten seconds (NH2).
    NoAnswer,
    /// A certificate that cannot be checked.
    BadCertificate,
    /// The connection was cut off while encryption was being set up, on both tries. It ends
    /// where no answer ends, and the page that asks says what happened.
    CutOff,
}

/// How long the try with encryption is given before a host counts as not answering (NH2). Ten
/// seconds is a judgement; it is the time that Nielsen gives as about the limit for keeping the
/// user's attention.
pub const TRY_SECONDS: u64 = 10;

/// What a navigation of the tab's own document is asked (NH10).
#[derive(Clone, Debug)]
pub struct Navigation {
    pub asked: Asked,
    pub host: String,
    /// `connections.https_only`, which is on in Privacy first.
    pub https_only: bool,
    pub met: Met,
    /// The hosts that the person agreed to open without encryption, in this kind of window
    /// (NH4).
    pub agreed: Vec<String>,
    /// Whether the host has asked always to be reached with encryption (NC4, NH8).
    pub always_encrypted: bool,
    pub window: WindowKind,
}

/// How a navigation ends (NH1 to NH8).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Ends {
    LoadedWithEncryption,
    LoadedWithoutEncryption,
    /// The certificate warning.
    CertificateWarning,
    /// The page that asks.
    Ask(Why),
    /// A page of section 5 that says it could not be loaded.
    CouldNotBeLoaded,
}

/// Why the person is asked (NH7).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Why {
    /// "You typed no http:// or https://, so this browser tried encryption first."
    Typed,
    /// "You are asked because this browser is set to try encryption first."
    Setting,
}

/// What happens to one navigation: how it ends, and whether a try with encryption is made.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Decision {
    pub result: Ends,
    pub tried: bool,
}

/// A name typed with no scheme that rule S8 of the address field loads with `http:` (a numeric
/// address, the computer itself, the local network) is never a [`Asked::Bare`] navigation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NotBare;

/// NH1 to NH8: what happens to a navigation.
pub fn navigate(navigation: &Navigation) -> std::result::Result<Decision, NotBare> {
    let class = host_class(&navigation.host);
    let numeric = navigation
        .host
        .chars()
        .all(|c| c.is_ascii_digit() || c == '.') ||
        navigation.host.starts_with('[');
    if navigation.asked == Asked::Bare && (class != HostClass::Public || numeric) {
        return Err(NotBare);
    }
    let decided = |result, tried| Ok(Decision { result, tried });
    if navigation.asked == Asked::Https || navigation.always_encrypted {
        // NH1, NH8: never without encryption, and never the page that asks.
        return decided(
            match navigation.met {
                Met::Answer => Ends::LoadedWithEncryption,
                Met::BadCertificate => Ends::CertificateWarning,
                Met::NoAnswer | Met::CutOff => Ends::CouldNotBeLoaded,
            },
            true,
        );
    }
    // NH4: the person agreed for this host, so no try is made again.
    if navigation.agreed.contains(&navigation.host) {
        return decided(Ends::LoadedWithoutEncryption, false);
    }
    if navigation.asked == Asked::Http {
        // NH3: where the setting is off, an `http:` address is loaded as written. NH5: the
        // computer itself and the local network are never asked about.
        if !navigation.https_only || class != HostClass::Public {
            return decided(Ends::LoadedWithoutEncryption, false);
        }
    }
    // A bare public name, or an `http:` address where encryption is tried first.
    match (navigation.met, navigation.asked) {
        (Met::Answer, _) => decided(Ends::LoadedWithEncryption, true),
        // NH6: a certificate that cannot be checked brings the warning when the person asked for
        // encryption, and the page that asks when they did not.
        (Met::BadCertificate, Asked::Bare) => decided(Ends::CertificateWarning, true),
        _ => decided(
            Ends::Ask(if navigation.asked == Asked::Bare {
                Why::Typed
            } else {
                Why::Setting
            }),
            true,
        ),
    }
}

/// NH7: the page that asks. What the try met, why the person is asked, what going on means, how
/// long the answer holds; the buttons are "Go back" (with focus), "Try again" and the button that
/// names the address it will open; under them, when to report.
pub fn ask_page(host: &str, why: Why, met: Met, window: WindowKind) -> Warning {
    let met_sentence = match met {
        Met::BadCertificate => words::HTTP_B_CERT,
        Met::CutOff => words::HTTP_B_CUT,
        Met::Answer | Met::NoAnswer => words::HTTP_B_NONE,
    };
    let why_sentence = match why {
        Why::Typed => words::HTTP_WHY_TYPED,
        Why::Setting => words::HTTP_WHY_SETTING,
    };
    Warning {
        heading: words::fill(words::HTTP_H, &[("host", host)]),
        lines: vec![
            words::fill(met_sentence, &[("host", host)]),
            why_sentence.to_owned(),
            words::HTTP_RISK.to_owned(),
            words::fill(
                words::HTTP_HOLDS,
                &[("host", host), ("until", window.until())],
            ),
        ],
        buttons: vec![
            Button::GoBack,
            Button::TryAgain,
            Button::GoOnWithoutEncryption(host.to_owned()),
            Button::Report,
        ],
        items: vec![
            Item::Line(words::fill(words::HTTP_REPORT, &[("host", host)])),
            Item::Button(Button::Report),
        ],
        go_on: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn certificate() -> Certificate {
        Certificate {
            names: vec!["example.org".to_owned(), "www.example.org".to_owned()],
            issuer: "Example Trust Services".to_owned(),
            from: "3 March 2026".to_owned(),
            until: "3 June 2026".to_owned(),
        }
    }

    fn dates() -> Reason {
        Reason::Dates {
            from: "3 March 2026".to_owned(),
            until: "3 June 2026".to_owned(),
        }
    }

    fn input(host: &str, reason: Reason, always: bool, window: WindowKind) -> CertificateInput {
        CertificateInput {
            host: host.to_owned(),
            reason,
            certificate: Some(certificate()),
            today: "11 December 2026".to_owned(),
            always_encrypted: always,
            open: true,
            engine_said: None,
            window,
        }
    }

    const DATES: &str = "Its certificate is not valid today: it runs from 3 March 2026 to 3 June \
                         2026. This computer's clock says that today is 11 December 2026. If that \
                         is wrong, set the clock and try again.";

    /// The seven rows of section 6.2: the reason that reads, and what is last under "More".
    #[test]
    fn the_seven_warnings_of_section_6_2() {
        let corporate = || Reason::Issuer {
            issuer: "Corporate Filter CA".to_owned(),
        };
        type Row<'a> = (&'a str, Reason, bool, WindowKind, String, Option<&'a str>);
        let table: [Row; 7] = [
            (
                "example.org",
                dates(),
                false,
                WindowKind::Ordinary,
                DATES.to_owned(),
                Some("Open example.org anyway"),
            ),
            (
                "example.org",
                Reason::Name {
                    names: vec!["other.example".to_owned()],
                },
                false,
                WindowKind::Ordinary,
                "Its certificate was issued for another name: other.example.".to_owned(),
                Some("Open example.org anyway"),
            ),
            (
                "router.home.arpa",
                Reason::SelfIssued,
                false,
                WindowKind::Ordinary,
                "Its certificate was issued by the site itself, so nobody vouches for it."
                    .to_owned(),
                Some("Open router.home.arpa anyway"),
            ),
            (
                "example.org",
                corporate(),
                false,
                WindowKind::Private,
                "Its certificate was issued by someone this computer does not know: Corporate \
                 Filter CA."
                    .to_owned(),
                Some("Open example.org anyway"),
            ),
            (
                "example.org",
                Reason::Other,
                false,
                WindowKind::Ordinary,
                "Its certificate was refused.".to_owned(),
                Some("Open example.org anyway"),
            ),
            (
                "bank.example",
                corporate(),
                true,
                WindowKind::Ordinary,
                "Its certificate was issued by someone this computer does not know: Corporate \
                 Filter CA."
                    .to_owned(),
                None,
            ),
            (
                "bank.example",
                dates(),
                true,
                WindowKind::Private,
                DATES.to_owned(),
                None,
            ),
        ];
        for (host, reason, always, window, reads, last) in table {
            let warning = certificate_warning(&input(host, reason, always, window));
            assert_eq!(
                warning.heading,
                format!("This browser could not check that this is really {host}")
            );
            assert_eq!(warning.lines[1], reads, "{host}");
            assert_eq!(warning.lines[2], "Nothing of yours has been sent to it.");
            assert_eq!(
                warning.lines[0],
                format!(
                    "A site proves who it is with a certificate. The one that arrived could not \
                     be checked, so this may be another computer standing in for {host}, or the \
                     site may be set up wrongly."
                )
            );
            let last_button = warning.buttons.last().unwrap();
            match last {
                Some(words) => assert_eq!(last_button.words(), words),
                // No way past: the last button is "Report this site", and a sentence says why.
                None => {
                    assert_eq!(*last_button, Button::Report);
                    assert!(warning.items.contains(&Item::Line(format!(
                        "{host} has told browsers never to open it without a certificate that \
                         can be checked, so there is no way past this page."
                    ))));
                },
            }
        }
    }

    /// The whole of the second drawing of section 6.3, which is the warning with "More" open.
    #[test]
    fn the_warning_with_more_open_holds_what_section_6_3_draws() {
        let warning =
            certificate_warning(&input("example.org", dates(), false, WindowKind::Ordinary));
        assert_eq!(
            warning.items,
            [
                Item::Line(
                    "The certificate that arrived: issued to example.org, www.example.org, by \
                     Example Trust Services, valid from 3 March 2026 to 3 June 2026."
                        .to_owned()
                ),
                Item::Line(
                    "If example.org opens without a warning in another browser on this computer, \
                     report the site."
                        .to_owned()
                ),
                Item::Button(Button::Report),
                Item::Line(
                    "If you go on, this browser accepts this certificate for example.org until \
                     you close the browser. Whoever is standing in for the site could read and \
                     change what you send and receive, passwords included."
                        .to_owned()
                ),
                Item::Button(Button::GoOn("example.org".to_owned())),
            ]
        );
        assert_eq!(
            warning.buttons,
            [
                Button::GoBack,
                Button::TryAgain,
                Button::More,
                Button::Report,
                Button::GoOn("example.org".to_owned()),
            ]
        );
    }

    /// 384 warnings in the document; here every reason, every kind of host and window, closed and
    /// open, with and without the certificate's fields and the engine's words.
    #[test]
    fn every_warning_keeps_the_rules_of_nc1_to_nc4() {
        let reasons = [
            dates(),
            Reason::Name {
                names: vec!["a.example".to_owned()],
            },
            Reason::SelfIssued,
            Reason::Issuer {
                issuer: "Corporate Filter CA".to_owned(),
            },
            Reason::Other,
        ];
        let mut count = 0;
        for reason in reasons {
            for always in [false, true] {
                for open in [false, true] {
                    for host in ["example.org", "router.home.arpa", "bank.example"] {
                        for fields in [false, true] {
                            for said in [None, Some("invalid peer certificate: Expired")] {
                                for window in [WindowKind::Ordinary, WindowKind::Private] {
                                    let mut given = input(host, reason.clone(), always, window);
                                    given.open = open;
                                    given.engine_said = said.map(str::to_owned);
                                    if !fields {
                                        given.certificate = None;
                                    }
                                    let warning = certificate_warning(&given);
                                    count += 1;
                                    // The way back is first and has focus (NC2).
                                    assert_eq!(*warning.focus(), Button::GoBack);
                                    assert_eq!(
                                        warning.buttons[..3],
                                        [Button::GoBack, Button::TryAgain, Button::More]
                                    );
                                    // The button to go on is anywhere but last under an open
                                    // "More", never there when closed, and never there for a site
                                    // of NC4, in the list of buttons or among the items (NC3,
                                    // NC4).
                                    let goes_on =
                                        |button: &Button| matches!(button, Button::GoOn(_));
                                    let there = warning.buttons.iter().any(goes_on);
                                    assert_eq!(there, open && !always);
                                    if there {
                                        assert!(goes_on(warning.buttons.last().unwrap()));
                                        assert!(matches!(
                                            warning.items.last(),
                                            Some(Item::Button(Button::GoOn(_)))
                                        ));
                                    }
                                    assert!(
                                        warning
                                            .items
                                            .iter()
                                            .all(|item| !matches!(item, Item::Button(button) if goes_on(button))) ||
                                            (open && !always)
                                    );
                                    // The sentence that there is no way past is there for a
                                    // site of NC4, once "More" is open.
                                    let hsts = warning.items.iter().any(|item| matches!(
                                        item,
                                        Item::Line(line) if line.contains("so there is no way past this page")
                                    ));
                                    assert_eq!(hsts, open && always);
                                    // The heading says what the browser could not do, and does
                                    // not say that the site is dangerous (NC1).
                                    assert!(!warning.heading.to_lowercase().contains("danger"));
                                    // The engine's words are under "More" and nowhere else.
                                    let in_items = warning.items.iter().any(|item| {
                                        matches!(
                                        item, Item::Line(line) if line.contains("Expired"))
                                    });
                                    assert_eq!(in_items, open && said.is_some());
                                    assert!(
                                        warning.lines.iter().all(|line| !line.contains("Expired"))
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(count, 5 * 2 * 2 * 3 * 2 * 2 * 2);
    }

    #[test]
    fn where_a_certificate_has_more_than_one_fault_the_first_of_the_order_is_shown() {
        let faults = vec![
            Reason::Other,
            Reason::Issuer {
                issuer: "x".to_owned(),
            },
            Reason::SelfIssued,
            Reason::Name {
                names: vec!["y".to_owned()],
            },
            dates(),
        ];
        // In whichever order they arrive.
        for turn in 0..faults.len() {
            let mut turned = faults.clone();
            turned.rotate_left(turn);
            assert_eq!(choose_reason(turned), dates());
        }
        let mut reversed = faults;
        reversed.reverse();
        assert_eq!(choose_reason(reversed), dates());
        assert_eq!(
            choose_reason(vec![Reason::Other, Reason::SelfIssued]),
            Reason::SelfIssued
        );
        assert_eq!(choose_reason(Vec::new()), Reason::Other);
    }

    /// The table of section 7.3: 58 hosts.
    #[test]
    fn the_hosts_that_are_never_asked_about() {
        use HostClass::{LocalNetwork as N, Public as P, ThisComputer as C};
        let table = [
            ("localhost", C),
            ("LOCALHOST", C),
            ("localhost.", C),
            ("app.localhost", C),
            ("127.0.0.1", C),
            ("127.255.255.254", C),
            ("[::1]", C),
            ("10.0.0.5", N),
            ("10.255.255.255", N),
            ("172.16.0.1", N),
            ("172.31.255.255", N),
            ("192.168.0.1", N),
            ("192.168.255.255", N),
            ("169.254.10.2", N),
            ("[fc00::1]", N),
            ("[FD00::1]", N),
            ("[fe80::1]", N),
            ("[febf::1]", N),
            ("printer", N),
            ("Printer", N),
            ("nas.local", N),
            ("nas.local.", N),
            ("router.home.arpa", N),
            ("build.internal", N),
            ("site.test", N),
            ("9.255.255.255", P),
            ("11.0.0.1", P),
            ("126.0.0.1", P),
            ("128.0.0.1", P),
            ("172.15.255.255", P),
            ("172.32.0.1", P),
            ("192.167.1.1", P),
            ("192.169.1.1", P),
            ("169.253.1.1", P),
            ("169.255.1.1", P),
            ("203.0.113.7", P),
            ("[2001:db8::1]", P),
            ("[fec0::1]", P),
            ("[fb00::1]", P),
            ("[fd::1]", P),
            ("example.org", P),
            ("localhost.example.org", P),
            ("local.example", P),
            ("site.contest", P),
            ("home.arpa.example", P),
            ("example.dev", P),
            ("ns.example.arpa", P),
            ("a.localhost.example.org", P),
            ("www.test.example.org", P),
            ("10.1.2.3.example.org", P),
            ("0.0.0.0", P),
            ("100.64.0.1", P),
            ("170.254.1.1", P),
            ("173.16.0.1", P),
            ("193.168.1.1", P),
            ("198.168.1.1", P),
            ("[fe7f::1]", P),
            ("[fd0::1]", P),
        ];
        assert_eq!(table.len(), 58);
        for (host, class) in table {
            assert_eq!(host_class(host), class, "{host}");
        }
    }

    fn go(
        asked: Asked,
        host: &str,
        https_only: bool,
        met: Met,
        agreed: &[&str],
        always: bool,
    ) -> Decision {
        navigate(&Navigation {
            asked,
            host: host.to_owned(),
            https_only,
            met,
            agreed: agreed.iter().map(|host| (*host).to_owned()).collect(),
            always_encrypted: always,
            window: WindowKind::Ordinary,
        })
        .unwrap()
    }

    /// The 21 rows of section 7.2.
    #[test]
    fn the_twenty_one_navigations_of_section_7_2() {
        use Asked::{Bare, Http, Https};
        use Met::{Answer, BadCertificate as Bad, NoAnswer as No};
        let loaded = Ends::LoadedWithEncryption;
        let plain = Ends::LoadedWithoutEncryption;
        let ask_typed = Ends::Ask(Why::Typed);
        let ask_setting = Ends::Ask(Why::Setting);
        let warn = Ends::CertificateWarning;
        let failed = Ends::CouldNotBeLoaded;
        // The `tried` column says whether a try with encryption is made.
        #[rustfmt::skip]
        let table = [
            (Bare, "example.org", false, Answer, vec![], false, loaded.clone(), true),
            (Bare, "example.org", false, No, vec![], false, ask_typed.clone(), true),
            (Bare, "example.org", false, Bad, vec![], false, warn.clone(), true),
            (Bare, "example.org", false, Answer, vec!["example.org"], false, plain.clone(), false),
            (Bare, "example.org", false, No, vec!["example.net", "www.example.org"], false, ask_typed, true),
            (Https, "example.org", true, No, vec!["example.org"], false, failed.clone(), true),
            (Https, "example.org", false, Bad, vec![], false, warn.clone(), true),
            (Http, "example.org", false, Answer, vec![], false, plain.clone(), false),
            (Http, "example.org", true, Answer, vec![], false, loaded.clone(), true),
            (Http, "example.org", true, No, vec![], false, ask_setting.clone(), true),
            (Http, "example.org", true, Bad, vec![], false, ask_setting.clone(), true),
            (Http, "example.org", true, Answer, vec!["example.org"], false, plain.clone(), false),
            (Http, "localhost", true, Answer, vec![], false, plain.clone(), false),
            (Http, "192.168.1.1", true, Answer, vec![], false, plain.clone(), false),
            (Http, "printer", true, Answer, vec![], false, plain.clone(), false),
            (Http, "203.0.113.7", true, No, vec![], false, ask_setting, true),
            (Http, "203.0.113.7", false, Answer, vec![], false, plain, false),
            (Http, "bank.example", false, Answer, vec![], true, loaded, true),
            (Http, "bank.example", false, No, vec![], true, failed.clone(), true),
            (Bare, "bank.example", true, No, vec!["bank.example"], true, failed, true),
            (Http, "bank.example", true, Bad, vec![], true, warn, true),
        ];
        for (n, (asked, host, https_only, met, agreed, always, result, tried)) in
            table.into_iter().enumerate()
        {
            let decision = go(asked, host, https_only, met, &agreed, always);
            assert_eq!(decision.result, result, "row {}", n + 1);
            assert_eq!(decision.tried, tried, "row {}", n + 1);
        }
    }

    /// NH5 and rule S8: a name typed with no scheme is never a numeric address or a host of the
    /// local network. Those arrive as `http:` addresses.
    #[test]
    fn a_numeric_address_or_a_local_host_is_never_a_bare_name() {
        for host in [
            "localhost",
            "192.168.1.1",
            "203.0.113.7",
            "printer",
            "[::1]",
            "nas.local",
        ] {
            for https_only in [false, true] {
                let navigation = Navigation {
                    asked: Asked::Bare,
                    host: host.to_owned(),
                    https_only,
                    met: Met::NoAnswer,
                    agreed: Vec::new(),
                    always_encrypted: false,
                    window: WindowKind::Ordinary,
                };
                assert_eq!(navigate(&navigation), Err(NotBare), "{host}");
            }
        }
    }

    /// The rules NH1 to NH8, written out a second time, a different way, and compared with
    /// [`navigate`] for every combination (the document works 5,472).
    #[test]
    fn every_navigation_ends_as_the_rules_say() {
        let hosts = [
            "example.org",
            "www.example.org",
            "example.net",
            "localhost",
            "127.0.0.1",
            "10.0.0.5",
            "192.168.1.1",
            "printer",
            "nas.local",
            "203.0.113.7",
            "bank.example",
            "[2001:db8::1]",
            "[fe80::1]",
            "172.31.0.1",
            "172.32.0.1",
        ];
        let sets: [&[&str]; 4] = [
            &[],
            &["example.org"],
            &["example.net", "www.example.org"],
            &["bank.example", "203.0.113.7", "printer"],
        ];
        let mut worked = 0;
        for asked in [Asked::Bare, Asked::Https, Asked::Http] {
            for host in hosts {
                for https_only in [false, true] {
                    for met in [Met::Answer, Met::NoAnswer, Met::BadCertificate, Met::CutOff] {
                        for agreed in sets {
                            for always in [false, true] {
                                for window in [WindowKind::Ordinary, WindowKind::Private] {
                                    let navigation = Navigation {
                                        asked,
                                        host: host.to_owned(),
                                        https_only,
                                        met,
                                        agreed: agreed
                                            .iter()
                                            .map(|host| (*host).to_owned())
                                            .collect(),
                                        always_encrypted: always,
                                        window,
                                    };
                                    let Ok(decision) = navigate(&navigation) else {
                                        // Only a bare name that rule S8 loads with `http:`.
                                        assert_eq!(asked, Asked::Bare, "{host}");
                                        assert!(
                                            host_class(host) != HostClass::Public ||
                                                host.starts_with('[') ||
                                                host.chars()
                                                    .all(|c| c.is_ascii_digit() || c == '.')
                                        );
                                        continue;
                                    };
                                    worked += 1;
                                    let public = host_class(host) == HostClass::Public;
                                    let agreed_here = agreed.contains(&host);
                                    // NH1 and NH8: encryption, whatever else.
                                    let must_encrypt = asked == Asked::Https || always;
                                    // Whether the browser opens it without asking and without a try.
                                    let plain_at_once = !must_encrypt &&
                                        (agreed_here ||
                                            (asked == Asked::Http &&
                                                (!https_only || !public)));
                                    let expected = if plain_at_once {
                                        (Ends::LoadedWithoutEncryption, false)
                                    } else {
                                        let result = match (met, asked, must_encrypt) {
                                            (Met::Answer, _, _) => Ends::LoadedWithEncryption,
                                            (Met::BadCertificate, Asked::Bare, _) |
                                            (Met::BadCertificate, Asked::Https, _) => {
                                                Ends::CertificateWarning
                                            },
                                            (Met::BadCertificate, Asked::Http, true) => {
                                                Ends::CertificateWarning
                                            },
                                            (Met::NoAnswer | Met::CutOff, _, true) => {
                                                Ends::CouldNotBeLoaded
                                            },
                                            (Met::BadCertificate, Asked::Http, false) => {
                                                Ends::Ask(Why::Setting)
                                            },
                                            (Met::NoAnswer | Met::CutOff, Asked::Bare, false) => {
                                                Ends::Ask(Why::Typed)
                                            },
                                            (Met::NoAnswer | Met::CutOff, Asked::Http, false) => {
                                                Ends::Ask(Why::Setting)
                                            },
                                            (Met::NoAnswer | Met::CutOff, Asked::Https, false) => {
                                                Ends::CouldNotBeLoaded
                                            },
                                        };
                                        (result, true)
                                    };
                                    assert_eq!(
                                        (decision.result.clone(), decision.tried),
                                        expected,
                                        "{navigation:?}"
                                    );
                                    // NH8: the page that asks is never shown for a host that asked
                                    // always to be reached with encryption, and nothing reaches it
                                    // without encryption.
                                    if always {
                                        assert!(
                                            !matches!(decision.result, Ends::Ask(_)),
                                            "{navigation:?}"
                                        );
                                        assert_ne!(decision.result, Ends::LoadedWithoutEncryption);
                                        assert!(decision.tried);
                                    }
                                    // NH1: an `https:` address never ends without encryption or
                                    // on the page that asks.
                                    if asked == Asked::Https {
                                        assert!(!matches!(decision.result, Ends::Ask(_)));
                                        assert_ne!(decision.result, Ends::LoadedWithoutEncryption);
                                    }
                                    // NH5: the computer itself and the local network are never
                                    // asked about, though a try with encryption may still be made
                                    // for a typed name.
                                    if !public && asked == Asked::Http && !always {
                                        assert_eq!(decision.result, Ends::LoadedWithoutEncryption);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(worked > 3000, "{worked}");
    }

    /// The two drawings of section 7.4.
    #[test]
    fn the_page_that_asks_holds_what_section_7_4_draws() {
        let typed = ask_page(
            "example.org",
            Why::Typed,
            Met::NoAnswer,
            WindowKind::Ordinary,
        );
        assert_eq!(
            typed.heading,
            "example.org could not be reached with encryption"
        );
        assert_eq!(
            typed.lines,
            [
                "This browser asked for https://example.org and got no answer. The site may have \
                 no encryption, or someone on the network may be blocking it.",
                "You typed no http:// or https://, so this browser tried encryption first.",
                "Without encryption, anyone on the network between you and this site can read \
                 and change what you send and receive.",
                "If you open it, this browser goes on opening example.org without encryption \
                 until you close the browser.",
            ]
        );
        assert_eq!(
            typed.buttons.iter().map(Button::words).collect::<Vec<_>>(),
            [
                "Go back",
                "Try again",
                "Open http://example.org without encryption",
                "Report this site"
            ]
        );
        assert_eq!(
            typed.items,
            [
                Item::Line(
                    "If https://example.org opens in another browser on this computer, report the \
                     site."
                        .to_owned()
                ),
                Item::Button(Button::Report),
            ]
        );
        assert_eq!(*typed.focus(), Button::GoBack);
        let setting = ask_page(
            "example.org",
            Why::Setting,
            Met::BadCertificate,
            WindowKind::Private,
        );
        assert_eq!(
            setting.lines,
            [
                "This browser asked for https://example.org, and the certificate that arrived \
                 could not be checked. The site may have no working encryption, or someone on the \
                 network may be standing in for it.",
                "You are asked because this browser is set to try encryption first.",
                "Without encryption, anyone on the network between you and this site can read \
                 and change what you send and receive.",
                "If you open it, this browser goes on opening example.org without encryption \
                 until the last private window is closed.",
            ]
        );
    }

    #[test]
    fn the_try_with_encryption_is_given_ten_seconds() {
        assert_eq!(TRY_SECONDS, 10);
    }
}
