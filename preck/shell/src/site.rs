// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! This site, and the connection that brought the page (sections 2 and 4 of
//! `docs/design/ux/site-button.md`, rules SC1 to SC6).
//!
//! The functions here turn an address into the site it belongs to, into one of the ten kinds of
//! connection, and into the words the panel and the button's description say about it. They
//! know nothing of Iced or of the engine, so the tables of the specification (3.4 and 4.2) are
//! unit tests of them.

use url::{Host, Url};

use crate::strings;

/// What the engine says about the encryption of an `https:` page that was loaded (rule SC1).
///
/// The engine does not hand this to the window yet (section 12 of the specification, first
/// row), so the window uses [`Tls::Checked`] for every `https:` page, which rule SC1 allows
/// while the window offers no way past a certificate warning and cannot be started with
/// certificate checking switched off. The other two are for the day the engine reports them.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum Tls {
    /// The certificate was checked, and the engine does not call the encryption weak.
    #[default]
    Checked,
    /// The certificate was checked, and the engine reports the encryption as weak.
    Weak,
    /// The page is shown although its certificate could not be checked: the person went on past
    /// a warning, or certificate checking is switched off for the whole program.
    Overridden,
}

/// The ten kinds of connection of rule SC2.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Connection {
    Encrypted,
    NotEncrypted,
    ThisComputer,
    Unverified,
    Weak,
    File,
    Browser,
    Data,
    UnknownMaker,
    Failed,
}

impl Connection {
    /// Every kind, in the order of the table in section 4.2.
    pub const ALL: [Connection; 10] = [
        Connection::Encrypted,
        Connection::NotEncrypted,
        Connection::ThisComputer,
        Connection::Unverified,
        Connection::Weak,
        Connection::File,
        Connection::Browser,
        Connection::Data,
        Connection::UnknownMaker,
        Connection::Failed,
    ];

    /// The kind of connection of the page at `address`. `failed` is true when the window shows a
    /// page of its own because the load failed, whatever the address was.
    pub fn of(address: &str, tls: Tls, failed: bool) -> Connection {
        if failed {
            return Connection::Failed;
        }
        let Ok(url) = Url::parse(address.trim()) else {
            return Connection::Browser;
        };
        match url.scheme() {
            "about" => Connection::Browser,
            "file" => Connection::File,
            "data" => Connection::Data,
            // Rule D11 of the address field: a blob address belongs to its maker.
            "blob" => match maker_of(&url) {
                Some(maker) => Connection::of(maker.as_str(), tls, false),
                None => Connection::UnknownMaker,
            },
            "http" => {
                if is_this_computer(&url) {
                    Connection::ThisComputer
                } else {
                    Connection::NotEncrypted
                }
            },
            "https" => match tls {
                Tls::Overridden => Connection::Unverified,
                Tls::Weak => Connection::Weak,
                Tls::Checked => Connection::Encrypted,
            },
            _ => Connection::Browser,
        }
    }

    /// Whether the page comes from a site (`http:` and `https:`, and blob addresses that a page
    /// of a site made). Everything else is a page that is not from a site (rule SB5).
    pub fn is_from_a_site(self) -> bool {
        matches!(
            self,
            Connection::Encrypted |
                Connection::NotEncrypted |
                Connection::ThisComputer |
                Connection::Unverified |
                Connection::Weak
        )
    }

    /// Whether the button says "Not secure" (rule SC2).
    pub fn is_not_secure(self) -> bool {
        matches!(
            self,
            Connection::NotEncrypted |
                Connection::ThisComputer |
                Connection::Unverified |
                Connection::Weak
        )
    }

    /// The name of the kind, as the specification writes it.
    pub fn name(self) -> &'static str {
        match self {
            Connection::Encrypted => "encrypted",
            Connection::NotEncrypted => "not-encrypted",
            Connection::ThisComputer => "this-computer",
            Connection::Unverified => "unverified",
            Connection::Weak => "weak",
            Connection::File => "file",
            Connection::Browser => "browser",
            Connection::Data => "data",
            Connection::UnknownMaker => "unknown-maker",
            Connection::Failed => "failed",
        }
    }

    /// The two lines of the panel's connection section (section 4.2). `host` is the host that
    /// was asked for, for the last kind.
    pub fn lines(self, host: &str) -> (String, String) {
        let (first, second) = match self {
            Connection::Encrypted => (
                strings::CONNECTION_ENCRYPTED,
                strings::CONNECTION_ENCRYPTED_MORE,
            ),
            Connection::NotEncrypted => (
                strings::CONNECTION_NOT_ENCRYPTED,
                strings::CONNECTION_NOT_ENCRYPTED_MORE,
            ),
            Connection::ThisComputer => (
                strings::CONNECTION_NOT_ENCRYPTED,
                strings::CONNECTION_THIS_COMPUTER_MORE,
            ),
            Connection::Unverified => (
                strings::CONNECTION_UNVERIFIED,
                strings::CONNECTION_UNVERIFIED_MORE,
            ),
            Connection::Weak => (strings::CONNECTION_WEAK, strings::CONNECTION_WEAK_MORE),
            Connection::File => (strings::CONNECTION_FILE, strings::NOT_OVER_A_NETWORK),
            Connection::Browser => (strings::CONNECTION_BROWSER, strings::NOT_OVER_A_NETWORK),
            Connection::Data => (strings::CONNECTION_DATA, strings::CONNECTION_DATA_MORE),
            Connection::UnknownMaker => (
                strings::CONNECTION_UNKNOWN_MAKER,
                strings::CONNECTION_UNKNOWN_MAKER_MORE,
            ),
            Connection::Failed => {
                return (
                    strings::CONNECTION_FAILED.to_owned(),
                    strings::nothing_from_is_on_screen(host),
                );
            },
        };
        (first.to_owned(), second.to_owned())
    }

    /// What the button's description says about the connection, before what it says about
    /// blocking (rule SA1). Empty for an encrypted connection, which needs no sentence. For a
    /// page that is not from a site, it is the first line of section 4.2.
    pub fn description(self) -> String {
        match self {
            Connection::Encrypted => String::new(),
            Connection::NotEncrypted => strings::DESCRIPTION_NOT_ENCRYPTED.to_owned(),
            Connection::ThisComputer => strings::DESCRIPTION_THIS_COMPUTER.to_owned(),
            Connection::Unverified => strings::DESCRIPTION_UNVERIFIED.to_owned(),
            Connection::Weak => strings::DESCRIPTION_WEAK.to_owned(),
            other => other.lines("the site").0,
        }
    }

    /// The heading of the panel for a page that is not from a site (section 5.3).
    pub fn plain_heading(self) -> Option<&'static str> {
        match self {
            Connection::File => Some(strings::HEADING_FILE),
            Connection::Browser => Some(strings::HEADING_BROWSER),
            Connection::Data | Connection::UnknownMaker => Some(strings::HEADING_NO_SITE),
            Connection::Failed => Some(strings::HEADING_NOT_LOADED),
            _ => None,
        }
    }
}

/// The address of the page that made a `blob:` address, if the address names one.
fn maker_of(url: &Url) -> Option<Url> {
    let maker = Url::parse(url.path()).ok()?;
    matches!(maker.scheme(), "http" | "https").then_some(maker)
}

/// Whether an `http:` address is to this computer itself: `localhost`, a name ending in
/// `.localhost`, `127.0.0.1` and its neighbours, and `[::1]` (rule SC2).
fn is_this_computer(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(domain)) => {
            let domain = domain.trim_end_matches('.').to_ascii_lowercase();
            domain == "localhost" || domain.ends_with(".localhost")
        },
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    }
}

/// The host of the page that an address belongs to, as the parser gives it, and the page's site
/// (rule D7 of the address field, and the words of section 2). A blob address belongs to its
/// maker. `None` for a page that is not from a site.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Site {
    /// The whole host, in lower case, in the form the parser gives it.
    pub host: String,
    /// The site name: the public suffix and the one label before it. For a host that has none (a
    /// number, `localhost`, a single word, a public suffix by itself) it is the whole host.
    pub name: String,
}

impl Site {
    /// The site of the page at `address`, if it is a page from a site.
    pub fn of(address: &str) -> Option<Site> {
        let url = Url::parse(address.trim()).ok()?;
        let url = match url.scheme() {
            "http" | "https" => url,
            "blob" => maker_of(&url)?,
            _ => return None,
        };
        let host = url.host_str()?.to_ascii_lowercase();
        let name = name_of_host(&host);
        Some(Site { host, name })
    }

    /// Whether the host is longer than the site name, so that the panel says "You are on" and
    /// the whole host (section 5.3).
    pub fn has_longer_host(&self) -> bool {
        self.host != self.name
    }
}

/// The site name of a host: the public suffix and the one label before it, from the Public
/// Suffix List. A numeric address and a host with no label before its public suffix are their
/// own site name.
pub fn name_of_host(host: &str) -> String {
    let bare = host.trim_end_matches('.');
    if bare.starts_with('[') || bare.parse::<std::net::Ipv4Addr>().is_ok() {
        return host.to_owned();
    }
    psl::domain_str(bare).map_or_else(|| host.to_owned(), str::to_owned)
}

/// Whether what is asked of `address` by the page at `page` goes to another site: another
/// scheme or registered domain, as the engine compares them for cookies of embedded sites
/// (`docs/design/third-party.md`). A connection kept open counts as its page's scheme.
pub fn of_another_site(address: &str, page: &str) -> bool {
    let of = |address: &str| {
        let url = Url::parse(address).ok()?;
        let url = match url.scheme() {
            "http" | "https" | "ws" | "wss" => url,
            "blob" => maker_of(&url)?,
            _ => return None,
        };
        let secure = matches!(url.scheme(), "https" | "wss");
        Some((secure, name_of_host(&url.host_str()?.to_ascii_lowercase())))
    };
    matches!((of(address), of(page)), (Some(asked), Some(page)) if asked != page)
}

/// The key of the switch for the page at `address`: its site name (rule SW1). `None` for a page
/// that is not from a site, which has no switch.
pub fn site_key(address: &str) -> Option<String> {
    Site::of(address).map(|site| site.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_site_is_another_scheme_or_registered_domain() {
        let page = "https://www.example.org/a";
        for same in [
            "https://cdn.example.org/x",
            "wss://example.org/socket",
            "https://example.org:8443/",
            "data:text/plain,x",
            "blob:https://example.org/1",
        ] {
            assert!(!of_another_site(same, page), "{same}");
        }
        for other in [
            "https://example.net/x",
            "http://www.example.org/x",
            "ws://example.org/socket",
            "blob:https://example.net/1",
        ] {
            assert!(of_another_site(other, page), "{other}");
        }
        // Each user of a shared domain is a site of its own.
        assert!(of_another_site(
            "https://b.github.io/",
            "https://a.github.io/"
        ));
        assert!(of_another_site("http://127.0.0.2/", "http://127.0.0.1/"));
        assert!(!of_another_site(
            "https://example.org/",
            "file:///srv/a.html"
        ));
    }

    /// The rows of the table in section 3.4 of the specification: the address, the site name
    /// that the address field's rule D7 gives it (or none), the engine's word, whether the
    /// window shows a page of its own for a failed load, and the kind of connection.
    const PAGES: [(&str, Option<&str>, Tls, bool, Connection); 25] = [
        (
            "https://example.org/guide/start",
            Some("example.org"),
            Tls::Checked,
            false,
            Connection::Encrypted,
        ),
        (
            "https://example.org/guide/start",
            Some("example.org"),
            Tls::Checked,
            false,
            Connection::Encrypted,
        ),
        (
            "https://example.org/guide/start",
            Some("example.org"),
            Tls::Checked,
            false,
            Connection::Encrypted,
        ),
        (
            "https://news.example.co.uk/world",
            Some("example.co.uk"),
            Tls::Checked,
            false,
            Connection::Encrypted,
        ),
        (
            "https://shop.example.net/basket",
            Some("example.net"),
            Tls::Checked,
            false,
            Connection::Encrypted,
        ),
        (
            "http://example.com/login",
            Some("example.com"),
            Tls::Checked,
            false,
            Connection::NotEncrypted,
        ),
        (
            "http://www.example.net/",
            Some("example.net"),
            Tls::Checked,
            false,
            Connection::NotEncrypted,
        ),
        (
            "https://example.org/",
            Some("example.org"),
            Tls::Overridden,
            false,
            Connection::Unverified,
        ),
        (
            "https://example.org/",
            Some("example.org"),
            Tls::Weak,
            false,
            Connection::Weak,
        ),
        (
            "http://192.168.1.1/admin",
            Some("192.168.1.1"),
            Tls::Checked,
            false,
            Connection::NotEncrypted,
        ),
        (
            "http://127.0.0.1:8000/",
            Some("127.0.0.1"),
            Tls::Checked,
            false,
            Connection::ThisComputer,
        ),
        (
            "http://localhost:3000/",
            Some("localhost"),
            Tls::Checked,
            false,
            Connection::ThisComputer,
        ),
        (
            "https://example.org/",
            Some("example.org"),
            Tls::Checked,
            false,
            Connection::Encrypted,
        ),
        (
            "https://example.org/",
            Some("example.org"),
            Tls::Checked,
            false,
            Connection::Encrypted,
        ),
        (
            "https://example.com.evil.test/login",
            Some("evil.test"),
            Tls::Checked,
            false,
            Connection::Encrypted,
        ),
        (
            "https://xn--bcher-kva.example/",
            Some("xn--bcher-kva.example"),
            Tls::Checked,
            false,
            Connection::Encrypted,
        ),
        (
            "blob:https://example.org/3f1c6b1e-8a52-4d0e-9f0b-2f6a1c7d9e10",
            Some("example.org"),
            Tls::Checked,
            false,
            Connection::Encrypted,
        ),
        (
            "blob:http://example.com/3f1c6b1e-8a52-4d0e-9f0b-2f6a1c7d9e10",
            Some("example.com"),
            Tls::Checked,
            false,
            Connection::NotEncrypted,
        ),
        (
            "blob:null/3f1c6b1e-8a52-4d0e-9f0b-2f6a1c7d9e10",
            None,
            Tls::Checked,
            false,
            Connection::UnknownMaker,
        ),
        (
            "file:///home/ana/notes/draft.html",
            None,
            Tls::Checked,
            false,
            Connection::File,
        ),
        (
            "about:settings",
            None,
            Tls::Checked,
            false,
            Connection::Browser,
        ),
        (
            "about:newtab",
            None,
            Tls::Checked,
            false,
            Connection::Browser,
        ),
        (
            "about:blank",
            None,
            Tls::Checked,
            false,
            Connection::Browser,
        ),
        (
            "data:text/html,<h1>https://example.com/login</h1>",
            None,
            Tls::Checked,
            false,
            Connection::Data,
        ),
        (
            "https://example.org/",
            Some("example.org"),
            Tls::Checked,
            true,
            Connection::Failed,
        ),
    ];

    #[test]
    fn every_row_of_the_table_of_section_3_4_has_its_kind_and_its_site() {
        for (address, site, tls, failed, kind) in PAGES {
            assert_eq!(Connection::of(address, tls, failed), kind, "{address}");
            assert_eq!(
                site_key(address).as_deref(),
                site,
                "{address}: the site name"
            );
        }
    }

    #[test]
    fn the_examples_use_every_kind_of_connection() {
        for kind in Connection::ALL {
            assert!(
                PAGES.iter().any(|row| row.4 == kind),
                "no example of {kind:?}"
            );
        }
    }

    #[test]
    fn four_kinds_are_not_secure_and_five_are_from_a_site() {
        let not_secure: Vec<_> = Connection::ALL
            .into_iter()
            .filter(|kind| kind.is_not_secure())
            .collect();
        assert_eq!(
            not_secure,
            [
                Connection::NotEncrypted,
                Connection::ThisComputer,
                Connection::Unverified,
                Connection::Weak
            ]
        );
        let sites = Connection::ALL
            .into_iter()
            .filter(|kind| kind.is_from_a_site())
            .count();
        assert_eq!(sites, 5);
        // A page that is not from a site is never "Not secure", and has no site.
        for kind in Connection::ALL {
            if !kind.is_from_a_site() {
                assert!(!kind.is_not_secure(), "{kind:?}");
            }
        }
    }

    #[test]
    fn the_words_of_section_4_2() {
        let table: [(Connection, &str, &str); 10] = [
            (
                Connection::Encrypted,
                "The connection is encrypted.",
                "What you send and receive cannot be read or changed on the way. This says nothing about who runs the site.",
            ),
            (
                Connection::NotEncrypted,
                "The connection is not encrypted.",
                "Anyone on the network between you and this site can read and change what you send and receive. Do not type passwords or card numbers here.",
            ),
            (
                Connection::ThisComputer,
                "The connection is not encrypted.",
                "This page comes from this computer, so nothing travels over a network.",
            ),
            (
                Connection::Unverified,
                "The connection is encrypted, but the site's certificate could not be checked.",
                "You chose to go on. This site may not be the one its address names.",
            ),
            (
                Connection::Weak,
                "The connection is encrypted with an outdated method.",
                "Someone on the network may be able to read or change what you send and receive.",
            ),
            (
                Connection::File,
                "This page is a file on this computer.",
                "It was not loaded over a network.",
            ),
            (
                Connection::Browser,
                "This page is part of the browser.",
                "It was not loaded over a network.",
            ),
            (
                Connection::Data,
                "This page was written into its own address.",
                "It does not come from a site.",
            ),
            (
                Connection::UnknownMaker,
                "This page was made by another page.",
                "Where that page came from is not known.",
            ),
            (
                Connection::Failed,
                "This page could not be loaded.",
                "Nothing from example.org is on screen.",
            ),
        ];
        for (kind, first, second) in table {
            assert_eq!(
                kind.lines("example.org"),
                (first.to_owned(), second.to_owned()),
                "{kind:?}"
            );
        }
    }

    #[test]
    fn the_description_of_the_connection_is_the_address_fields() {
        // Rule SA2: the four sentences are the ones the address field's description uses.
        assert_eq!(Connection::Encrypted.description(), "");
        assert_eq!(
            Connection::NotEncrypted.description(),
            "Not secure. The connection to this site is not encrypted."
        );
        assert_eq!(
            Connection::ThisComputer.description(),
            "Not secure. The connection is not encrypted. This page comes from this computer."
        );
        assert_eq!(
            Connection::Unverified.description(),
            "Not secure. The site's certificate could not be checked."
        );
        assert_eq!(
            Connection::Weak.description(),
            "Not secure. The connection is encrypted with an outdated method."
        );
        // A page that is not from a site: the first line of its kind.
        assert_eq!(
            Connection::File.description(),
            "This page is a file on this computer."
        );
    }

    #[test]
    fn a_host_longer_than_its_site_name_is_said_in_full() {
        let site = Site::of(
            "https://example.com.account.security.verification.session.login.evil.test/signin",
        )
        .expect("a site");
        assert_eq!(site.name, "evil.test");
        assert!(site.has_longer_host());
        assert_eq!(
            site.host,
            "example.com.account.security.verification.session.login.evil.test"
        );
        let plain = Site::of("https://example.org/").expect("a site");
        assert!(!plain.has_longer_host());
        // A host with no site name is its own.
        let number = Site::of("http://192.168.1.1/admin").expect("a site");
        assert!(!number.has_longer_host());
    }

    #[test]
    fn a_public_suffix_by_itself_and_a_single_word_are_their_own_site() {
        assert_eq!(site_key("https://co.uk/").as_deref(), Some("co.uk"));
        assert_eq!(site_key("http://intranet/").as_deref(), Some("intranet"));
        assert_eq!(site_key("http://[::1]:3000/").as_deref(), Some("[::1]"));
        assert_eq!(
            site_key("https://WWW.Example.ORG./").as_deref(),
            Some("example.org")
        );
    }

    #[test]
    fn every_name_in_a_site_shares_its_key() {
        assert_eq!(
            site_key("https://www.example.org/"),
            site_key("https://shop.example.org/basket")
        );
        assert_ne!(
            site_key("https://example.org/"),
            site_key("https://example.com/")
        );
    }

    #[test]
    fn the_whole_host_of_a_local_name_counts_as_this_computer() {
        for address in [
            "http://localhost/",
            "http://app.localhost/",
            "http://127.0.0.1/",
            "http://127.1.2.3/",
            "http://[::1]/",
            "http://0x7f.1/",
        ] {
            assert_eq!(
                Connection::of(address, Tls::Checked, false),
                Connection::ThisComputer,
                "{address}"
            );
        }
        // A look-alike is not this computer.
        assert_eq!(
            Connection::of("http://localhost.example.org/", Tls::Checked, false),
            Connection::NotEncrypted
        );
    }
}
