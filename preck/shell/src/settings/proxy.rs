// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The settings of the group "Network" (`docs/design/proxy.md`, rule XP3 and section 5;
//! `docs/design/ux/settings.md`, rule EG6): what the profile holds of the proxy, and what the
//! engine is told of it. Nothing here knows of the engine or reads the environment.
//!
//! The rule that everything here keeps: what is not clearly a choice of "no proxy" never
//! becomes a direct connection.

use std::net::IpAddr;

use url::Host;

use super::profile::{Context, Profile};

/// The names of the three settings.
pub const CHOICE: &str = "network.proxy";
pub const SERVER: &str = "network.proxy_server";
pub const BYPASS: &str = "network.proxy_bypass";

/// The values of [`CHOICE`].
pub const NONE: &str = "none";
pub const SYSTEM: &str = "system";
pub const MANUAL: &str = "manual";
/// What [`CHOICE`] holds in a run whose settings cannot be read: no value is chosen. It is no
/// value of the file, and a file with such a value is one that cannot be read.
pub const UNCHOSEN: &str = "";

/// What the system says of a proxy, as this run found it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Environment {
    /// What the environment names; `None` where it names no proxy.
    pub named: Option<Named>,
    /// The system is Windows, whose own settings are not read yet: "The system's proxy
    /// settings" is offered there only with a variable.
    pub windows: bool,
    /// The system is Linux, where the page says that the desktop's settings are not read.
    pub linux: bool,
}

/// What the variables of the environment name, without any password.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Named {
    pub servers: Vec<String>,
    /// Something of it is refused.
    pub unusable: bool,
    /// The exceptions hold `*`, which is ignored.
    pub star: bool,
    /// The kind of address, `http:` or `https:`, for which alone a proxy can be used.
    pub only: Option<&'static str>,
}

/// The three preferences of the engine (section 2 of the design).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Preferences {
    pub mode: &'static str,
    pub url: String,
    pub bypass: String,
}

/// What the engine is told for a profile. A choice that is not known, and none in a run whose
/// settings cannot be read, is "refuse", whatever the environment says (rule XP3).
pub fn preferences(context: &Context, profile: &Profile) -> Preferences {
    let without = |mode| Preferences {
        mode,
        url: String::new(),
        bypass: String::new(),
    };
    match profile.in_force(context, CHOICE).as_str() {
        NONE => without("none"),
        // Windows' own settings are what "the system's" means there, and they are not read yet:
        // without a variable it cannot be carried out, so nothing is sent.
        SYSTEM if context.system.windows && context.system.named.is_none() => without("refuse"),
        SYSTEM => without("system"),
        MANUAL => Preferences {
            mode: "manual",
            url: Server::of(profile).url(),
            bypass: profile.lists.bypass.join(","),
        },
        _ => without("refuse"),
    }
}

/// The kinds of proxy that can be set.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Kind {
    #[default]
    Http,
    Socks5,
}

impl Kind {
    /// The scheme of the stored address, which is also the value in the list of kinds.
    pub fn id(self) -> &'static str {
        match self {
            Kind::Http => "http",
            Kind::Socks5 => "socks5",
        }
    }

    pub fn from_id(id: &str) -> Option<Kind> {
        [Kind::Http, Kind::Socks5]
            .into_iter()
            .find(|kind| kind.id() == id)
    }
}

/// The server of "A proxy you set", as the person typed it (rule EG6: one that is not complete
/// is kept as typed). Stored as `kind://[user@]server:port`, with the colon also where one of
/// the two is missing.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Server {
    pub kind: Kind,
    /// Empty where there is none.
    pub user: String,
    pub host: String,
    pub port: String,
}

impl Server {
    pub fn of(profile: &Profile) -> Server {
        profile
            .own
            .get(SERVER)
            .map(|stored| Server::read(stored))
            .unwrap_or_default()
    }

    /// Reads the stored form. An address of a scheme that is not offered has no server, so that
    /// it is not complete and nothing is sent under it.
    pub fn read(stored: &str) -> Server {
        let Some((scheme, rest)) = stored.split_once("://") else {
            return Server::default();
        };
        let Some(kind) = Kind::from_id(scheme) else {
            return Server::default();
        };
        let (user, rest) = rest.rsplit_once('@').unwrap_or(("", rest));
        let (host, port) = rest.rsplit_once(':').unwrap_or((rest, ""));
        Server {
            kind,
            user: user.to_owned(),
            host: host.to_owned(),
            port: port.to_owned(),
        }
    }

    pub fn stored(&self) -> String {
        let at = if self.user.is_empty() { "" } else { "@" };
        format!(
            "{}://{}{at}{}:{}",
            self.kind.id(),
            self.user,
            self.host,
            self.port
        )
    }

    /// The host as it stands in an address, if it can be one: an IPv6 address in brackets.
    fn authority_host(&self) -> Option<String> {
        if let Ok(address) = self.host.parse::<IpAddr>() {
            return Some(match address {
                IpAddr::V4(address) => address.to_string(),
                IpAddr::V6(address) => format!("[{address}]"),
            });
        }
        // The parser takes no `@`, `/` or space, and no colon outside brackets.
        Host::parse(&self.host).ok().map(|host| host.to_string())
    }

    fn port_number(&self) -> Option<u16> {
        self.port.parse().ok().filter(|port| *port != 0)
    }

    /// Whether the server and the port are filled in, each with something that can be used.
    pub fn is_complete(&self) -> bool {
        self.authority_host().is_some() && self.port_number().is_some()
    }

    /// The address for the engine; empty where the server is not complete, which the engine
    /// refuses.
    pub fn url(&self) -> String {
        let (Some(host), Some(port)) = (self.authority_host(), self.port_number()) else {
            return String::new();
        };
        let at = if self.user.is_empty() { "" } else { "@" };
        format!(
            "{}://{}{at}{host}:{port}",
            self.kind.id(),
            encode_user(&self.user)
        )
    }
}

/// What is kept of the text of the field "Server": nothing that would read as another part of
/// the address.
pub fn typed_host(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '@' | '/' | '\\' | '?' | '#'))
        .collect()
}

/// What is kept of the text of the field "User name". A name has no colon (RFC 7617): what
/// stands after one would be a password, which is in no file (rule XP9).
pub fn typed_user(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() && *c != ':')
        .collect()
}

/// The user name as it stands in an address.
fn encode_user(user: &str) -> String {
    user.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

/// The user name of an address, as it was typed.
pub fn decode_user(encoded: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = encoded.as_bytes();
    while let Some((&byte, after)) = rest.split_first() {
        let escaped = (byte == b'%')
            .then(|| after.get(..2))
            .flatten()
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match escaped {
            Some(escaped) => {
                bytes.push(escaped);
                rest = &after[2..];
            },
            None => {
                bytes.push(byte);
                rest = after;
            },
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The server and the port, where both were typed into the field "Server" as `server:port`. An
/// IPv6 address has its port only after brackets: without them its colons are its own.
pub fn host_and_port(text: &str) -> Option<(&str, &str)> {
    let (host, port) = text.rsplit_once(':')?;
    let whole = !host.contains(':') || (host.starts_with('[') && host.ends_with(']'));
    let digits = (1..=5).contains(&port.len()) && port.bytes().all(|b| b.is_ascii_digit());
    (whole && !host.is_empty() && digits).then_some((host, port))
}

/// What is kept of the text of the field "Port": its digits, at most five.
pub fn typed_port(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).take(5).collect()
}

/// An entry of the list of sites that do not use the proxy, in one of the forms of rule XP7: a
/// name, an address or a range of addresses. `None` for anything else, `*` among it.
pub fn exception(text: &str) -> Option<String> {
    let text = text.trim();
    let entry = text
        .strip_prefix("*.")
        .or_else(|| text.strip_prefix('.'))
        .unwrap_or(text);
    if entry.contains([',', '*']) || entry.chars().any(char::is_whitespace) {
        return None;
    }
    let bare = entry
        .strip_prefix('[')
        .and_then(|entry| entry.strip_suffix(']'))
        .unwrap_or(entry);
    if bare.parse::<IpAddr>().is_ok() {
        return Some(text.to_owned());
    }
    if let Some((address, length)) = entry.split_once('/') {
        let most = match address.parse::<IpAddr>().ok()? {
            IpAddr::V4(_) => 32,
            IpAddr::V6(_) => 128,
        };
        return length
            .parse::<u8>()
            .is_ok_and(|length| length <= most)
            .then(|| text.to_owned());
    }
    matches!(Host::parse(entry), Ok(Host::Domain(_))).then(|| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::profile::change;

    fn context() -> Context {
        Context::model()
    }

    fn named(context: &mut Context) {
        context.system.named = Some(Named {
            servers: vec!["proxy.example:3128".to_owned()],
            unusable: false,
            star: false,
            only: None,
        });
    }

    fn mode(context: &Context, profile: &Profile) -> &'static str {
        preferences(context, profile).mode
    }

    #[test]
    fn no_choice_is_no_proxy_unless_the_environment_names_one() {
        let mut context = context();
        let profile = Profile::new(&context);
        assert_eq!(mode(&context, &profile), "none");
        named(&mut context);
        assert_eq!(profile.in_force(&context, CHOICE), SYSTEM);
        assert_eq!(mode(&context, &profile), "system");
        // It is what the person had already, and no change of theirs.
        assert!(profile.changed_by_you(&context).is_empty());
    }

    #[test]
    fn a_chosen_no_proxy_is_kept_and_wins_over_the_environment() {
        let mut context = context();
        let profile = Profile::new(&context);
        let chosen = change(&context, &profile, CHOICE, NONE).after;
        assert_eq!(chosen.own.get(CHOICE).map(String::as_str), Some(NONE));
        named(&mut context);
        assert_eq!(mode(&context, &chosen), "none");
    }

    #[test]
    fn a_value_that_is_not_known_sends_nothing() {
        let mut context = context();
        named(&mut context);
        for value in [UNCHOSEN, "automatic", "None"] {
            let profile = Profile::new(&context).with_own(&[(CHOICE, value)]);
            assert_eq!(mode(&context, &profile), "refuse", "{value}");
        }
    }

    #[test]
    fn the_systems_settings_of_windows_are_not_guessed() {
        let mut context = context();
        context.system.windows = true;
        let profile = Profile::new(&context).with_own(&[(CHOICE, SYSTEM)]);
        assert_eq!(mode(&context, &profile), "refuse");
        named(&mut context);
        assert_eq!(mode(&context, &profile), "system");
    }

    #[test]
    fn a_server_that_is_not_complete_is_kept_as_typed_and_sends_nothing() {
        for (stored, url) in [
            ("http://proxy.example:3128", "http://proxy.example:3128"),
            ("socks5://127.0.0.1:1080", "socks5://127.0.0.1:1080"),
            ("socks5://::1:1080", "socks5://[::1]:1080"),
            ("http://ana@proxy.example:80", "http://ana@proxy.example:80"),
            ("http://proxy.example:", ""),
            ("http://:3128", ""),
            ("http://proxy.example:0", ""),
            ("http://proxy.example:65536", ""),
            ("http://pro:xy:3128", ""),
            ("https://proxy.example:3128", ""),
            ("proxy.example:3128", ""),
            ("", ""),
        ] {
            assert_eq!(Server::read(stored).url(), url, "{stored}");
        }
        let typed = Server::read("socks5://proxy.exam:");
        assert_eq!(typed.stored(), "socks5://proxy.exam:");
        let context = context();
        let profile =
            Profile::new(&context).with_own(&[(CHOICE, MANUAL), (SERVER, "http://proxy.example:")]);
        let told = preferences(&context, &profile);
        assert_eq!((told.mode, told.url.as_str()), ("manual", ""));
    }

    #[test]
    fn a_user_name_goes_into_the_address_as_typed_and_never_a_password() {
        assert_eq!(typed_user("ana: secret\n"), "ana secret");
        for name in ["ana", "ana@example.org", "a b/c?d#e%41", "Åsa"] {
            let server = Server {
                user: name.to_owned(),
                host: "proxy.example".to_owned(),
                port: "3128".to_owned(),
                ..Server::default()
            };
            assert_eq!(Server::read(&server.stored()), server, "{name}");
            let url = url::Url::parse(&server.url()).unwrap();
            assert_eq!(url.host_str(), Some("proxy.example"), "{name}");
            assert_eq!(url.password(), None, "{name}");
            assert_eq!(decode_user(url.username()), name);
        }
    }

    #[test]
    fn a_port_typed_with_the_server_is_told_apart_from_it() {
        for (typed, host, port) in [
            ("proxy.example:3128", "proxy.example", "3128"),
            ("127.0.0.1:1080", "127.0.0.1", "1080"),
            ("[::1]:1080", "[::1]", "1080"),
        ] {
            assert_eq!(host_and_port(typed), Some((host, port)), "{typed}");
        }
        for whole in [
            "proxy.example",
            "proxy.example:",
            ":3128",
            "proxy.example:http",
            "proxy.example:123456",
            "::1",
            "fd00::1:80",
            "[::1]",
            "http:proxy.example:3128",
        ] {
            assert_eq!(host_and_port(whole), None, "{whole}");
        }
    }

    #[test]
    fn the_exceptions_go_with_a_proxy_that_is_set_and_with_nothing_else() {
        let context = context();
        let mut profile = Profile::new(&context).with_own(&[(CHOICE, MANUAL)]);
        profile.lists.bypass = vec!["example.org".to_owned(), "10.0.0.0/8".to_owned()];
        assert_eq!(
            preferences(&context, &profile).bypass,
            "example.org,10.0.0.0/8"
        );
        profile.own.insert(CHOICE.to_owned(), SYSTEM.to_owned());
        assert_eq!(preferences(&context, &profile).bypass, "");
    }

    #[test]
    fn an_exception_is_a_name_an_address_or_a_range() {
        for good in [
            "example.org",
            ".example.org",
            "*.example.org",
            "intranet",
            "192.168.1.1",
            "[::1]",
            "10.0.0.0/8",
            "fd00::/8",
        ] {
            assert_eq!(exception(good).as_deref(), Some(good), "{good}");
        }
        for bad in [
            "",
            "*",
            "a b",
            "a,b",
            "ex*ple.org",
            "10.0.0.0/33",
            "x/8",
            "http://a",
        ] {
            assert_eq!(exception(bad), None, "{bad}");
        }
    }
}
