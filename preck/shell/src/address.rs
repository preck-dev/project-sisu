// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Turning what a person types in the address bar into an address to load.
//!
//! Text typed in the address field is read by [`read_typed`] (rules S1 to S9 of
//! `docs/design/ux/address-field.md`): an address, a search, or something that is refused.
//! Nothing here uses the network: whether a word names a machine is never looked up.
//! [`parse_address`] reads an address that did not come from the field (the command line, the
//! tabs of last time) and never searches.

use std::fmt;
use std::net::IpAddr;
use std::path::Path;

use url::{Host, Url};

use crate::broken::line;
use crate::strings;

/// Why a typed address could not be used.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AddressError {
    /// Nothing was typed.
    Empty,
    /// The text is not an address this window can load.
    NotAnAddress,
    /// The address is of a kind that the browser cannot open (`ftp`, `mailto`, and the others of
    /// rule S5 of the address field and NM8 of the broken-site specification): the kind, in small
    /// letters. The window says so with the sentence of the line under the toolbar.
    CannotOpen(String),
    /// A `javascript:` address, which the field never runs and never searches for (rule S3).
    Script,
}

impl fmt::Display for AddressError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AddressError::Empty => f.write_str(strings::NOTHING_TYPED),
            AddressError::NotAnAddress => f.write_str(strings::NOT_AN_ADDRESS),
            AddressError::CannotOpen(kind) => f.write_str(&line::scheme_sentence(kind)),
            AddressError::Script => f.write_str(strings::NO_SCRIPTS),
        }
    }
}

/// Whether the address is one that is fetched without encryption, which the window says in
/// words next to the field.
pub fn is_unencrypted(address: &str) -> bool {
    Url::parse(address.trim()).is_ok_and(|url| url.scheme() == "http")
}

impl std::error::Error for AddressError {}

/// What the window writes to its output when it refuses an address that was handed in from
/// outside (the command line, a second start, another program). It is given the error and not
/// the address: of that, only the kind is named (issue #2029).
pub fn refused_line(error: &AddressError) -> String {
    format!("preck-shell: an address given from outside was refused: {error}")
}

/// The schemes that are loaded as they are typed.
const SCHEMES: [&str; 5] = ["http", "https", "file", "about", "data"];

/// Reads typed text as an address.
///
/// * A full address with a scheme the window knows (`http`, `https`, `file`, `about`, `data`) is
///   used as it is.
/// * The absolute path of a file becomes a `file:` address.
/// * A host name, with or without a port and a path, gets `https://` in front, or `http://` for
///   `localhost` and for numeric addresses, which seldom have a certificate.
pub fn parse_address(typed: &str) -> Result<Url, AddressError> {
    read(typed).map(without_user)
}

/// The address without a user name and a password (rules D3 and S4 of the address field): they
/// can be mistaken for the host, so they are neither loaded nor shown.
fn without_user(mut url: Url) -> Url {
    if !url.username().is_empty() || url.password().is_some() {
        // Both fail only for an address with no host, which has no user name either.
        let _ = url.set_username("");
        let _ = url.set_password(None);
    }
    url
}

/// The address of a page as the field keeps it: the same text, unless it carries a user name or
/// a password.
pub fn shown_address(address: &str) -> String {
    match Url::parse(address) {
        Ok(url) if !url.username().is_empty() || url.password().is_some() => {
            without_user(url).into()
        },
        _ => address.to_owned(),
    }
}

/// What a page that has no title is called: the host of its address and the last part of its
/// path (`example.org/report.pdf`), or the host alone. Both stay as the address holds them, so
/// that the name says nothing that the address field would not. An address with no host is the
/// file's name, or, with no file either, the whole address. No name is longer than
/// [`MAX_PAGE_NAME`] characters: a `data:` address can be megabytes long.
pub fn page_name(address: &str) -> String {
    // A `data:` address has no host and no file to be named by, and it can be megabytes long:
    // it is not parsed, which would read and copy the whole of it.
    if address
        .get(..5)
        .is_some_and(|start| start.eq_ignore_ascii_case("data:"))
    {
        return name_start(address);
    }
    let Ok(url) = Url::parse(address) else {
        return name_start(address);
    };
    let last = url
        .path_segments()
        .and_then(|mut parts| parts.rfind(|part| !part.is_empty()));
    match (url.host_str(), last) {
        (Some(host), last) => {
            let port = url
                .port()
                .map(|port| format!(":{port}"))
                .unwrap_or_default();
            match last {
                Some(last) => name_start(&format!("{host}{port}/{}", name_start(last))),
                None => name_start(&format!("{host}{port}")),
            }
        },
        (None, Some(last)) if url.scheme() == "file" => name_start(last),
        // With no host there is no user name or password to take out.
        _ => name_start(address),
    }
}

/// The most characters of a name made from an address.
const MAX_PAGE_NAME: usize = 200;

/// The first [`MAX_PAGE_NAME`] characters, copying no more than those.
fn name_start(text: &str) -> String {
    text.chars().take(MAX_PAGE_NAME).collect()
}

/// The search address of the engine, with the text in its parameter `q` (section 5.3). Nothing
/// else is added: no code that names this browser or a partner (section 5.5). Qwant is the one
/// engine there is so far, and the setting `search.engine` has no other value.
const SEARCH_ADDRESS: &str = "https://www.qwant.com/";

/// The name of that engine, as the Enter line says it.
pub const ENGINE_NAME: &str = "Qwant";

/// The endings of names that are on the person's own machine or network (rule S8c).
const LOCAL_ENDINGS: [&str; 5] = ["localhost", "local", "internal", "test", "home.arpa"];

/// What the text in the address field is (section 5 of the address field).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Typed {
    /// Nothing to go to and nothing to search for.
    Nothing,
    Address {
        url: Url,
        /// Whether a user name or a password was taken out of it (rule S4).
        dropped_user: bool,
    },
    Search(String),
    Refused(AddressError),
}

/// The address that a search for `text` loads.
pub fn search_address(text: &str) -> Url {
    let mut url = Url::parse(SEARCH_ADDRESS).expect("the engine's address is one");
    url.query_pairs_mut().append_pair("q", text);
    url
}

fn address(url: Url) -> Typed {
    Typed::Address {
        url,
        dropped_user: false,
    }
}

/// Reads the text of the address field: rules S1 to S9, tried in order. None of them uses the
/// network.
pub fn read_typed(typed: &str) -> Typed {
    // S1
    let text: String = typed.chars().filter(|c| !c.is_control()).collect();
    let text = text.trim();
    if text.is_empty() {
        return Typed::Nothing;
    }
    // S2
    if let Some(rest) = text.strip_prefix('?') {
        return match rest.trim() {
            "" => Typed::Nothing,
            rest => Typed::Search(rest.to_owned()),
        };
    }
    let scheme = text
        .split_once(':')
        .map(|(scheme, rest)| (scheme.to_ascii_lowercase(), rest));
    if let Some((scheme, rest)) = &scheme {
        // S3
        if scheme == "javascript" {
            return Typed::Refused(AddressError::Script);
        }
        // S4: a full address. One that the parser refuses is left to the later rules.
        let full = match scheme.as_str() {
            "http" | "https" | "file" => rest.starts_with("//"),
            "about" => {
                !rest.is_empty() && rest.chars().all(|c| c.is_ascii_alphabetic() || c == '-')
            },
            "data" => true,
            _ => false,
        };
        if full && let Ok(url) = Url::parse(text) {
            let dropped_user = !url.username().is_empty() || url.password().is_some();
            return Typed::Address {
                url: without_user(url),
                dropped_user,
            };
        }
    }
    // S5
    if let Some(kind) = line::cannot_open(text) {
        return Typed::Refused(AddressError::CannotOpen(kind));
    }
    let search = || Typed::Search(text.to_owned());
    // S6
    if let Some(url) = file_address(text) {
        return address(url);
    }
    // S7
    let before_path = text.split(['/', '?', '#']).next().unwrap_or_default();
    if text.chars().any(char::is_whitespace) || before_path.contains('@') {
        return search();
    }
    // S8
    let Ok(url) = Url::parse(&format!("https://{text}")) else {
        return search();
    };
    let plain = || match with_scheme("http", text) {
        Ok(url) => address(url),
        Err(_) => search(),
    };
    let typed_host = before_path
        .rsplit_once(':')
        .filter(|(_, port)| port.chars().all(|c| c.is_ascii_digit()))
        .map_or(before_path, |(host, _)| host);
    let domain = match url.host() {
        // S8a, and S8b: a number that was not written as four is not meant as an address.
        Some(Host::Ipv6(_)) => return plain(),
        Some(Host::Ipv4(_)) if is_four_numbers(typed_host) => return plain(),
        Some(Host::Domain(domain)) => domain.trim_end_matches('.'),
        _ => return search(),
    };
    // S8c
    if LOCAL_ENDINGS.iter().any(|ending| {
        domain
            .strip_suffix(ending)
            .is_some_and(|front| front.ends_with('.'))
    }) || domain == "localhost"
    {
        return plain();
    }
    let labels: Vec<&str> = domain.split('.').collect();
    // S8d
    if labels.len() >= 2 && labels.iter().all(|label| !label.is_empty()) && is_known_ending(domain)
    {
        return address(without_user(url));
    }
    // S8e
    if labels.len() == 1 && (text.contains('/') || typed_host.len() < before_path.len()) {
        return plain();
    }
    // S9
    search()
}

/// Rule S6: the full path of a file, of either kind of system.
fn file_address(text: &str) -> Option<Url> {
    let mut letters = text.chars();
    let first = letters.next()?;
    let drive = first.is_ascii_alphabetic() &&
        letters.next() == Some(':') &&
        matches!(letters.next(), Some('/' | '\\'));
    let rooted = first == '/' && !text.starts_with("//");
    if !drive && !rooted {
        return None;
    }
    // Built on a `file:` address, so that `?`, `#` and spaces in a name are coded, and so that
    // a path reads the same on every system.
    let mut url = Url::parse("file:///").ok()?;
    if drive {
        url.set_path(&text.replace('\\', "/"));
    } else {
        url.set_path(text);
    }
    Some(url)
}

fn is_four_numbers(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4 &&
        parts.iter().all(|part| {
            !part.is_empty() && part.len() <= 3 && part.chars().all(|c| c.is_ascii_digit())
        })
}

/// Rule S8d: a top-level ending on the Public Suffix List, or one reserved for documents. The
/// host is as the parser gives it. The list is asked about the whole of it: some countries are
/// on it only as `*.np`, which says nothing of `np` alone.
fn is_known_ending(host: &str) -> bool {
    let last = host.rsplit('.').next().unwrap_or_default();
    matches!(last, "example" | "invalid") ||
        psl::suffix(host.as_bytes()).is_some_and(|suffix| suffix.is_known())
}

fn read(typed: &str) -> Result<Url, AddressError> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Err(AddressError::Empty);
    }
    // A kind of address that the browser cannot open has its own sentence, whatever else is
    // wrong with the text (NM8).
    if let Some(kind) = line::cannot_open(typed) {
        return Err(AddressError::CannotOpen(kind));
    }
    if typed.chars().any(char::is_whitespace) {
        return Err(AddressError::NotAnAddress);
    }

    if let Ok(url) = Url::parse(typed) &&
        SCHEMES.contains(&url.scheme())
    {
        return Ok(url);
    }

    if Path::new(typed).is_absolute() {
        return Url::from_file_path(typed).map_err(|()| AddressError::NotAnAddress);
    }

    // Text that carries some other scheme (`ftp://x`, `javascript:alert(1)`) is not guessed at.
    if typed.contains("://") {
        return Err(AddressError::NotAnAddress);
    }

    let candidate =
        Url::parse(&format!("https://{typed}")).map_err(|_| AddressError::NotAnAddress)?;
    match candidate.host() {
        Some(Host::Ipv4(_)) | Some(Host::Ipv6(_)) => with_scheme("http", typed),
        Some(Host::Domain(domain)) if domain.eq_ignore_ascii_case("localhost") => {
            with_scheme("http", typed)
        },
        Some(Host::Domain(domain)) if looks_like_domain(domain) => Ok(candidate),
        _ => Err(AddressError::NotAnAddress),
    }
}

fn with_scheme(scheme: &str, typed: &str) -> Result<Url, AddressError> {
    Url::parse(&format!("{scheme}://{typed}")).map_err(|_| AddressError::NotAnAddress)
}

/// A name with at least one dot and a last part of letters (`example.org`, not `example` and not
/// `1.2.3`). A single word is far more likely to be a mistake than a machine on the local network.
fn looks_like_domain(domain: &str) -> bool {
    if domain.parse::<IpAddr>().is_ok() {
        return true;
    }
    let mut parts = domain.rsplit('.');
    let last = parts.next().unwrap_or_default();
    let has_more = parts.next().is_some();
    has_more && last.len() >= 2 && last.chars().all(|c| c.is_ascii_alphabetic())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(typed: &str) -> String {
        parse_address(typed)
            .unwrap_or_else(|error| panic!("{typed:?} should be an address: {error}"))
            .to_string()
    }

    #[test]
    fn a_name_made_from_an_address_has_a_bound() {
        let long = "é".repeat(3 * MAX_PAGE_NAME);
        let data = format!("data:text/html,{long}");
        let start: String = data.chars().take(MAX_PAGE_NAME).collect();
        assert_eq!(page_name(&data), start);
        // A `data:` address is not parsed at all: one that a parser would find a host in is
        // named by its start too.
        for address in ["data://example.org/file", "DATA://example.org/file"] {
            assert_eq!(page_name(address), address);
        }
        // What is not an address at all is bounded too.
        assert_eq!(page_name(&long).chars().count(), MAX_PAGE_NAME);
        let part = "a".repeat(3 * MAX_PAGE_NAME);
        for address in [
            format!("https://example.org/{part}"),
            format!("file:///tmp/{part}"),
            format!("https://{part}/"),
        ] {
            assert_eq!(page_name(&address).chars().count(), MAX_PAGE_NAME);
        }
    }

    #[test]
    fn full_addresses_are_kept() {
        assert_eq!(
            ok("https://example.org/a?b=c#d"),
            "https://example.org/a?b=c#d"
        );
        assert_eq!(ok("http://example.org"), "http://example.org/");
        assert_eq!(ok("  about:blank  "), "about:blank");
        assert_eq!(ok("file:///tmp/page.html"), "file:///tmp/page.html");
    }

    #[test]
    fn host_names_get_https() {
        assert_eq!(ok("example.org"), "https://example.org/");
        assert_eq!(ok("www.example.org/a/b"), "https://www.example.org/a/b");
        assert_eq!(ok("example.org:8443/x"), "https://example.org:8443/x");
    }

    #[test]
    fn local_machines_get_http() {
        assert_eq!(ok("localhost"), "http://localhost/");
        assert_eq!(
            ok("localhost:8000/index.html"),
            "http://localhost:8000/index.html"
        );
        assert_eq!(ok("127.0.0.1:3000"), "http://127.0.0.1:3000/");
        assert_eq!(ok("[::1]:3000"), "http://[::1]:3000/");
    }

    #[cfg(unix)]
    #[test]
    fn absolute_paths_become_file_addresses() {
        assert_eq!(ok("/tmp/page.html"), "file:///tmp/page.html");
    }

    #[cfg(windows)]
    #[test]
    fn absolute_paths_become_file_addresses() {
        assert_eq!(ok(r"C:\temp\page.html"), "file:///C:/temp/page.html");
    }

    #[test]
    fn a_user_name_is_neither_loaded_nor_shown() {
        assert_eq!(ok("https://example.com@evil.test/a"), "https://evil.test/a");
        assert_eq!(
            ok("https://ana:secret@example.org/"),
            "https://example.org/"
        );
        assert_eq!(ok("example.com@evil.test"), "https://evil.test/");
        assert_eq!(
            shown_address("https://:secret@example.org/"),
            "https://example.org/"
        );
        // Anything else is left exactly as it is.
        for address in ["https://example.org", "about:blank", "not an address"] {
            assert_eq!(shown_address(address), address);
        }
    }

    fn loads(typed: &str) -> String {
        match read_typed(typed) {
            Typed::Address { url, .. } => url.to_string(),
            other => panic!("{typed:?} should be an address, and is {other:?}"),
        }
    }

    /// The table of section 5.2 of `docs/design/ux/address-field.md`, which the model of
    /// `docs/design/ux/address-field/model` produced.
    #[test]
    fn the_examples_of_the_specification() {
        for (typed, url) in [
            ("example.org", "https://example.org/"),
            ("EXAMPLE.org/Path", "https://example.org/Path"),
            ("example.org:8443/x", "https://example.org:8443/x"),
            ("bücher.example", "https://xn--bcher-kva.example/"),
            ("social.example/@ana", "https://social.example/@ana"),
            ("localhost:8000", "http://localhost:8000/"),
            ("printer.local", "http://printer.local/"),
            ("192.168.1.1:8080/admin", "http://192.168.1.1:8080/admin"),
            ("[::1]:3000", "http://[::1]:3000/"),
            ("readme.md", "https://readme.md/"),
            ("rust.rs", "https://rust.rs/"),
            ("intranet/", "http://intranet/"),
            ("intranet:8080", "http://intranet:8080/"),
            ("https://example.org/a b", "https://example.org/a%20b"),
            ("about:settings", "about:settings"),
            ("data:text/html,<p>hi</p>", "data:text/html,<p>hi</p>"),
            ("/home/ana/page.html", "file:///home/ana/page.html"),
            (r"C:\Users\ana\page.html", "file:///C:/Users/ana/page.html"),
            ("www.example.gov.np", "https://www.example.gov.np/"),
            ("example.com.bd", "https://example.com.bd/"),
        ] {
            assert_eq!(loads(typed), url, "{typed:?}");
        }
        for (typed, text) in [
            ("rust programming", "rust programming"),
            ("2026", "2026"),
            ("1.5", "1.5"),
            ("0x7f.1", "0x7f.1"),
            ("3232235777", "3232235777"),
            ("index.html", "index.html"),
            ("node.js", "node.js"),
            ("a.b", "a.b"),
            ("intranet", "intranet"),
            ("c++", "c++"),
            ("define:rust", "define:rust"),
            ("what is 2+2", "what is 2+2"),
            ("user@example.org", "user@example.org"),
            ("? example.org", "example.org"),
            ("? rust.rs", "rust.rs"),
            ("https://example.org is down", "https://example.org is down"),
        ] {
            assert_eq!(
                read_typed(typed),
                Typed::Search(text.to_owned()),
                "{typed:?}"
            );
        }
        for typed in ["javascript:alert(1)", "JaVaScRiPt:alert(1)"] {
            assert_eq!(read_typed(typed), Typed::Refused(AddressError::Script));
        }
        for (typed, kind) in [
            ("ftp://example.org/", "ftp"),
            ("mailto:ana@example.org", "mailto"),
        ] {
            let refused = Typed::Refused(AddressError::CannotOpen(kind.to_owned()));
            assert_eq!(read_typed(typed), refused, "{typed:?}");
        }
        for typed in ["", "   ", "?", "?  "] {
            assert_eq!(read_typed(typed), Typed::Nothing, "{typed:?}");
        }
    }

    #[test]
    fn the_line_of_a_refused_address_names_the_kind_and_not_the_address() {
        for typed in [
            "mailto:madeupword@example.org",
            "madeupword://madeupword.example/madeupword",
            "ftp://madeupword.example/madeupword.txt",
            "javascript:madeupword()",
        ] {
            let error = parse_address(typed).expect_err(typed);
            let line = refused_line(&error);
            // Of the second one the made-up word is the kind itself, which is named.
            let rest = line.replace("open madeupword addresses", "");
            assert!(line.starts_with("preck-shell: "), "{line}");
            assert!(!rest.contains("madeupword"), "{line}");
        }
        let error = parse_address("mailto:ana@example.org").expect_err("mailto");
        assert!(refused_line(&error).contains("mailto"));
    }

    #[test]
    fn line_breaks_are_taken_out_and_a_user_name_is_said_to_be_dropped() {
        // Two pasted lines (rule S1), which then have a space.
        assert_eq!(
            read_typed("example.org\n /second line\r\n"),
            Typed::Search("example.org /second line".to_owned())
        );
        assert_eq!(loads("example\n.org"), "https://example.org/");
        assert_eq!(
            read_typed("https://***@evil.test/"),
            Typed::Address {
                url: Url::parse("https://evil.test/").expect("an address"),
                dropped_user: true,
            }
        );
        // Rule S8 takes the endings of the list from the list, also those in another script.
        assert_eq!(loads("пример.рф"), "https://xn--e1afmkfd.xn--p1ai/");
        // A `?`, a `#` and a space in the name of a file stay in the name.
        assert_eq!(loads("/tmp/a b?#.html"), "file:///tmp/a%20b%3F%23.html");
    }

    #[test]
    fn a_search_is_the_engines_address_with_the_text_and_nothing_else() {
        assert_eq!(
            search_address("rust programming").as_str(),
            "https://www.qwant.com/?q=rust+programming"
        );
        assert_eq!(
            search_address("a&b=c #d").as_str(),
            "https://www.qwant.com/?q=a%26b%3Dc+%23d"
        );
    }

    #[test]
    fn nothing_typed_is_refused() {
        assert_eq!(parse_address(""), Err(AddressError::Empty));
        assert_eq!(parse_address("   "), Err(AddressError::Empty));
    }

    #[test]
    fn text_that_is_not_an_address_is_refused() {
        for typed in [
            "hello world",
            "hello",
            "javascript:alert(1)",
            "example.o_rg",
        ] {
            assert_eq!(
                parse_address(typed),
                Err(AddressError::NotAnAddress),
                "{typed:?} should be refused"
            );
        }
    }

    #[test]
    fn a_kind_of_address_that_the_browser_cannot_open_has_its_own_sentence() {
        for (typed, kind) in [
            ("ftp://example.org/", "ftp"),
            ("ftp://files.example/a.zip", "ftp"),
            ("mailto:ana@example.org", "mailto"),
            ("TEL:112", "tel"),
            ("magnet:?xt=urn:btih:abc", "magnet"),
            ("steam://run/440", "steam"),
            ("view-source:https://example.org/", "view-source"),
        ] {
            let error = parse_address(typed).expect_err(typed);
            assert_eq!(error, AddressError::CannotOpen(kind.to_owned()), "{typed}");
            assert_eq!(
                error.to_string(),
                format!("This browser cannot open {kind} addresses.")
            );
        }
        // The other refusals keep their own words.
        assert_eq!(
            AddressError::NotAnAddress.to_string(),
            strings::NOT_AN_ADDRESS
        );
        assert_eq!(AddressError::Empty.to_string(), strings::NOTHING_TYPED);
        // An address with a port is not a kind of address.
        assert!(parse_address("localhost:8080").is_ok());
        assert!(parse_address("example.org:8443/x").is_ok());
    }
}
