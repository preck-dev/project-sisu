// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// Parts of this file are taken from Servo's components/net/connector.rs
// (the Servo Project Developers), under the same licence.

//! The door (`docs/design/proxy.md`, rule XP1): the one place that opens a connection to another
//! computer, that looks up the name it connects to, and that reads the proxy configuration.
//! The HTTP connector and WebSocket both come through here, and so do the datagrams of calls
//! ([`DatagramSocket`]).
//!
//! While a proxy is configured there is no other way out: a proxy that fails, or a configuration
//! that cannot be read, fails the request (XP2, XP3).

use std::ffi::OsString;
use std::fmt;
use std::io::IoSlice;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use futures::task::{Context, Poll};
use futures::{Future, TryFutureExt};
use http::HeaderValue;
use http::uri::{Authority, Uri as Destination};
use hyper::rt::{Read, ReadBufCursor, Write};
use hyper_util::client::legacy::connect::proxy::{SocksV5, Tunnel};
use hyper_util::client::legacy::connect::{
    Connected, Connection, HttpConnector as HyperHttpConnector,
};
use hyper_util::rt::TokioIo;
use ipnet::IpNet;
use log::warn;
use parking_lot::Mutex;
use percent_encoding::percent_decode_str;
use rustc_hash::FxHashMap;
use servo_config::{pref, prefs};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::Notify;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};
use tower::Service;
use url::{Host, Url};

use crate::connections::{Asker, ConnectionLimits, Counted, Target};
use crate::connector::ConnectionError;
use crate::hosts::replace_host;
use crate::proxy_login::{LoginKey, Logins};

/// Why nothing may leave for a scheme (XP3). The texts name no address: it may hold a password.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    /// The mode is `refuse`, or a value that is not known.
    Mode,
    /// The environment names a proxy, but none for this scheme.
    NotNamed,
    /// The address has no host, no usable port, or cannot be read at all.
    Unreadable,
    /// A scheme of proxy address that is not offered.
    UnknownScheme,
    /// `https://`: TLS to the proxy is not built.
    TlsToProxy,
    /// A password in the address of the preference, where none is allowed (XP9).
    PasswordInPreference,
    /// The configuration changed while the request was under way (XP10).
    Changed,
    /// A `.onion` name that only the system's resolver could be asked for (XP8).
    Onion,
    /// A `file:` address that names another computer, while the connection is not direct (XP16).
    FileOfAnotherComputer,
    /// The proxy did not open the tunnel within the time limit.
    NoAnswer,
    /// The proxy did not accept the user name and password.
    PasswordRejected,
    /// No connection to the proxy itself could be opened.
    Unreachable,
}

/// What a person is told when a request is refused.
impl fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let why = match self {
            Self::Mode => {
                "the proxy setting says to send nothing, or is not one this browser knows"
            },
            Self::NotNamed => "the system names a proxy, but none for this kind of address",
            Self::Unreadable => "the address of the proxy that is set cannot be read",
            Self::UnknownScheme => {
                "the proxy that is set is of a kind that this browser cannot use"
            },
            Self::TlsToProxy => {
                "the proxy that is set asks for an encrypted connection to it, which this \
                 browser cannot use yet"
            },
            Self::PasswordInPreference => {
                "the proxy setting holds a password, which is not allowed there"
            },
            // Something may have been sent, so this one has its own sentence.
            Self::Changed => {
                return formatter
                    .write_str("The connection was closed, because the proxy setting changed.");
            },
            Self::Onion => {
                "an .onion name is never looked up by this computer, and only a proxy can reach it"
            },
            Self::FileOfAnotherComputer => {
                "a file on another computer cannot be opened while a proxy is set"
            },
            Self::NoAnswer => "the proxy did not answer in time",
            Self::PasswordRejected => "the proxy did not accept the user name and password",
            Self::Unreachable => "the proxy could not be reached",
        };
        write!(formatter, "Nothing was sent, because {why}.")
    }
}

impl std::error::Error for Refusal {}

/// A proxy that can be used.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProxyAddress {
    /// The host and port of the proxy itself. The scheme is `http` whatever the proxy speaks,
    /// since the URI only says where to connect to.
    pub uri: Destination,
    pub protocol: Protocol,
    /// The configured user name, empty where there is none, when a password may be asked for.
    /// `None` when one is written in the environment: it is used, and not asked for (XP9).
    pub ask: Option<String>,
}

impl ProxyAddress {
    fn login_key(&self) -> Option<LoginKey> {
        Some(LoginKey {
            server: self.uri.authority()?.to_string(),
            socks: matches!(self.protocol, Protocol::Socks5 { .. }),
            user: self.ask.clone()?,
        })
    }

    /// What to speak to the proxy now: what is configured, or what the person has answered.
    fn protocol_now(&self, logins: &Logins) -> Protocol {
        let Some(answer) = self.login_key().and_then(|key| logins.answer(&key)) else {
            return self.protocol.clone();
        };
        let credentials = Credentials {
            user: answer.user,
            password: answer.password,
        };
        match self.protocol {
            Protocol::Http { .. } => Protocol::Http {
                authorization: Some(basic_authorization(credentials)),
            },
            // RFC 1929 gives the length of each one byte: a longer one cannot be sent.
            Protocol::Socks5 { .. }
                if credentials.user.len() > 255 || credentials.password.len() > 255 =>
            {
                self.protocol.clone()
            },
            Protocol::Socks5 { .. } => Protocol::Socks5 {
                credentials: Some(credentials),
            },
        }
    }
}

/// What a proxy speaks, with what it takes to log in to it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Protocol {
    /// HTTP. The proxy is asked to forward `http:` requests, and to open a `CONNECT` tunnel for
    /// everything else.
    Http {
        /// The `Proxy-Authorization` value. Marked sensitive, so it is not printed.
        authorization: Option<HeaderValue>,
    },
    /// SOCKS5, which opens a tunnel for everything.
    Socks5 { credentials: Option<Credentials> },
}

/// A user name and password for a SOCKS5 proxy.
#[derive(Clone, Eq, PartialEq)]
pub struct Credentials {
    user: String,
    password: String,
}

/// Neither is printed (XP9).
impl fmt::Debug for Credentials {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Credentials(..)")
    }
}

/// What happens to the requests of one of the two pairs of schemes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Route {
    Direct,
    Proxy(ProxyAddress),
    Refuse(Refusal),
}

/// A destination that the person wrote down as not using the proxy (XP7).
#[derive(Clone, Debug, Eq, PartialEq)]
enum Exception {
    /// A host name, which covers the names under it.
    Name(String),
    /// An address, or a range of addresses.
    Range(IpNet),
}

impl Exception {
    /// `None` for an entry that is none of the forms of XP7; `*` is one of those.
    fn parse(entry: &str) -> Option<Self> {
        let entry = entry.trim();
        let entry = entry
            .strip_prefix("*.")
            .or_else(|| entry.strip_prefix('.'))
            .unwrap_or(entry);
        if let Ok(range) = entry.parse::<IpNet>() {
            return Some(Self::Range(range));
        }
        if let Ok(address) = without_brackets(entry).parse::<IpAddr>() {
            return Some(Self::Range(address.into()));
        }
        if entry.contains('*') {
            return None;
        }
        match Host::parse(entry) {
            Ok(Host::Domain(name)) => Some(Self::Name(name)),
            _ => None,
        }
    }

    /// Whether this covers the host of a destination. A name is matched as text and is never
    /// looked up to see whether it falls in a range.
    fn covers(&self, host: &str) -> bool {
        match (self, without_brackets(host).parse::<IpAddr>()) {
            (Self::Range(range), Ok(address)) => range.contains(&address),
            (Self::Name(name), Err(_)) => {
                let host = host.to_ascii_lowercase();
                host.strip_suffix(name.as_str())
                    .is_some_and(|under| under.is_empty() || under.ends_with('.'))
            },
            _ => false,
        }
    }
}

/// Whether the last part of the name is `onion` (RFC 7686), with or without the closing dot.
fn is_onion(host: &str) -> bool {
    host.trim_end_matches('.')
        .rsplit('.')
        .next()
        .is_some_and(|last| last.eq_ignore_ascii_case("onion"))
}

/// Whether the configuration that the preferences and the environment name is direct, for the
/// parts of the engine that do not hold the configuration (XP12, XP15).
pub fn configured_as_direct() -> bool {
    ProxyConfig::new(
        &pref!(network_proxy_mode),
        &pref!(network_proxy_url),
        &pref!(network_proxy_bypass),
        |name| std::env::var_os(name),
    )
    .is_direct()
}

/// What section 5 of the design reads from the environment, for a page that shows it to the
/// person. It holds no password.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SystemProxy {
    /// The host and port of each proxy that is named and can be used, once each.
    pub servers: Vec<String>,
    /// Something is refused: an address cannot be used, or a scheme has none.
    pub unusable: bool,
    /// The exceptions hold `*`, which is ignored.
    pub star: bool,
    /// The kind of address, `http:` or `https:`, for which alone a proxy can be used: nothing is
    /// sent to the other.
    pub only: Option<&'static str>,
}

/// `None` when the environment names no proxy. What is read is what the mode `system` reads.
pub fn system_proxy(variable: impl Fn(&str) -> Option<OsString>) -> Option<SystemProxy> {
    let config = ProxyConfig::from_variables(&variable);
    if config.is_direct() {
        return None;
    }
    let mut servers = Vec::new();
    let mut unusable = false;
    for route in [&config.plain, &config.secure] {
        match route {
            Route::Proxy(address) => {
                let server = address
                    .uri
                    .authority()
                    .map(ToString::to_string)
                    .unwrap_or_default();
                if !servers.contains(&server) {
                    servers.push(server);
                }
            },
            Route::Refuse(_) => unusable = true,
            Route::Direct => {},
        }
    }
    let only = match (&config.plain, &config.secure) {
        (Route::Proxy(_), Route::Refuse(_)) => Some("http:"),
        (Route::Refuse(_), Route::Proxy(_)) => Some("https:"),
        _ => None,
    };
    let star = ["no_proxy", "NO_PROXY"].iter().any(|name| {
        variable(name)
            .and_then(|value| value.into_string().ok())
            .is_some_and(|list| list.split(',').any(|entry| entry.trim() == "*"))
    });
    Some(SystemProxy {
        servers,
        unusable,
        star,
        only,
    })
}

fn without_brackets(host: &str) -> &str {
    host.strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host)
}

/// Read `[scheme://][user[:password]@]host[:port]`, where the scheme is `http` (the usual one),
/// `socks5` or `socks5h`. The last two mean the same: the proxy looks the names up (XP5).
fn parse_address(value: &str) -> Result<ProxyAddress, Refusal> {
    let value = value.trim();
    let (scheme, rest) = value.split_once("://").unwrap_or(("http", value));
    let socks = match scheme.to_ascii_lowercase().as_str() {
        "http" => false,
        "socks5" | "socks5h" => true,
        "https" => return Err(Refusal::TlsToProxy),
        _ => return Err(Refusal::UnknownScheme),
    };
    // The URL parser skips extra slashes, and would take a path for the host.
    if rest.starts_with(['/', '\\']) {
        return Err(Refusal::Unreadable);
    }
    let url = Url::parse(&format!("http://{rest}")).map_err(|_| Refusal::Unreadable)?;
    let host = url.host_str().ok_or(Refusal::Unreadable)?;
    // The parser drops a port that is the usual one of its scheme. Read as `https:` too, a
    // port 80 that was written is told apart from no port.
    let written = url.port().or_else(|| {
        Url::parse(&format!("https://{rest}"))
            .ok()
            .and_then(|url| url.port())
    });
    // The proxy's own host is looked up by the system, which is never asked for such a name.
    if is_onion(host) {
        return Err(Refusal::Onion);
    }
    let port = written.unwrap_or(if socks { 1080 } else { 80 });
    if port == 0 {
        return Err(Refusal::Unreadable);
    }
    let uri = format!("http://{host}:{port}/")
        .parse()
        .map_err(|_| Refusal::Unreadable)?;

    let credentials = (!url.username().is_empty() || url.password().is_some()).then(|| {
        let decode = |part| percent_decode_str(part).decode_utf8_lossy().into_owned();
        Credentials {
            user: decode(url.username()),
            password: decode(url.password().unwrap_or_default()),
        }
    });
    let protocol = if socks {
        // RFC 1929 gives the length of each one byte, and hyper-util does not check it.
        if credentials.as_ref().is_some_and(|credentials| {
            credentials.user.len() > 255 || credentials.password.len() > 255
        }) {
            return Err(Refusal::Unreadable);
        }
        Protocol::Socks5 { credentials }
    } else {
        Protocol::Http {
            authorization: credentials.map(basic_authorization),
        }
    };

    // A password that is written is used and not asked for.
    let ask = url.password().is_none().then(|| {
        percent_decode_str(url.username())
            .decode_utf8_lossy()
            .into_owned()
    });

    Ok(ProxyAddress { uri, protocol, ask })
}

/// The address of the preference holds a user name at most: the proxy is sent nothing before the
/// person has given the password.
fn without_login(mut address: ProxyAddress) -> ProxyAddress {
    match &mut address.protocol {
        Protocol::Http { authorization } => *authorization = None,
        Protocol::Socks5 { credentials } => *credentials = None,
    }
    address
}

fn basic_authorization(credentials: Credentials) -> HeaderValue {
    let credentials = format!("{}:{}", credentials.user, credentials.password);
    let mut value = HeaderValue::from_str(&format!("Basic {}", STANDARD.encode(credentials)))
        .expect("base64 is a valid header value");
    value.set_sensitive(true);
    value
}

/// The proxy configuration (section 2 of the design). The first process holds it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProxyConfig {
    /// For `http:` and `ws:`.
    plain: Route,
    /// For `https:` and `wss:`.
    secure: Route,
    exceptions: Vec<Exception>,
    /// How long a proxy may take to open a tunnel, the connection to it included.
    handshake_limit: Duration,
    /// The passwords that were asked for (XP9). No part of what makes two configurations equal.
    logins: Logins,
}

impl ProxyConfig {
    /// No proxy.
    pub fn direct() -> Self {
        Self::both(Route::Direct)
    }

    fn both(route: Route) -> Self {
        Self {
            plain: route.clone(),
            secure: route,
            exceptions: Vec::new(),
            handshake_limit: Duration::from_secs(pref!(network_connection_timeout)),
            logins: Logins::default(),
        }
    }

    /// How long setting up a connection may take, the tunnel and the TLS handshake included.
    pub(crate) fn setup_limit(&self) -> Duration {
        self.handshake_limit.saturating_mul(2)
    }

    /// The same configuration with another time limit for a proxy that opens a tunnel.
    pub fn with_handshake_limit(mut self, limit: Duration) -> Self {
        self.handshake_limit = limit;
        self
    }

    /// The configuration that the preferences and, in the mode `system`, the environment name.
    pub fn from_preferences() -> Self {
        // One reading of the three, so that a change never gives the address of one setting
        // with the exceptions of another. The lock is let go before the environment is read.
        let (mode, url, bypass) = {
            let prefs = prefs::get();
            (
                prefs.network_proxy_mode.clone(),
                prefs.network_proxy_url.clone(),
                prefs.network_proxy_bypass.clone(),
            )
        };
        let mut config = Self::new(&mode, &url, &bypass, |name| std::env::var_os(name));
        config.logins = Logins::of_the_process();
        for (schemes, route) in [
            ("http: and ws:", &config.plain),
            ("https: and wss:", &config.secure),
        ] {
            if let Route::Refuse(reason) = route {
                warn!("For {schemes}: {reason}");
            }
        }
        config
    }

    /// The configuration for the values of the three preferences. `variable` reads the
    /// environment, and is asked only in the mode `system`.
    pub fn new(
        mode: &str,
        url: &str,
        bypass: &str,
        variable: impl Fn(&str) -> Option<OsString>,
    ) -> Self {
        match mode {
            "none" => Self::direct(),
            "manual" => {
                let route = match parse_address(url) {
                    Ok(_) if has_password(url) => Route::Refuse(Refusal::PasswordInPreference),
                    Ok(address) => Route::Proxy(without_login(address)),
                    Err(reason) => Route::Refuse(reason),
                };
                Self {
                    exceptions: parse_exceptions(bypass),
                    ..Self::both(route)
                }
            },
            // Empty is the built-in value of the preference, which nobody has set.
            "system" | "" => Self::from_variables(variable),
            _ => Self::both(Route::Refuse(Refusal::Mode)),
        }
    }

    /// Section 5, the environment. An empty variable counts as not set.
    fn from_variables(variable: impl Fn(&str) -> Option<OsString>) -> Self {
        let read = |name: &str| {
            [name.to_owned(), name.to_ascii_uppercase()]
                .iter()
                .find_map(|name| variable(name).filter(|value| !value.is_empty()))
        };
        let (http, https, all) = (read("http_proxy"), read("https_proxy"), read("all_proxy"));
        if http.is_none() && https.is_none() && all.is_none() {
            return Self::direct();
        }

        let route = |own: Option<OsString>| {
            let Some(value) = own.or_else(|| all.clone()) else {
                return Route::Refuse(Refusal::NotNamed);
            };
            match value
                .to_str()
                .ok_or(Refusal::Unreadable)
                .and_then(parse_address)
            {
                Ok(address) => Route::Proxy(address),
                Err(reason) => Route::Refuse(reason),
            }
        };
        let exceptions = read("no_proxy")
            .and_then(|value| value.into_string().ok())
            .map(|value| parse_exceptions(&value))
            .unwrap_or_default();

        Self {
            plain: route(http),
            secure: route(https),
            exceptions,
            ..Self::direct()
        }
    }

    /// Whether the connection is direct in the sense of section 2: both pairs of schemes go
    /// straight to their destination. A refused one is not direct, and exceptions do not count.
    pub fn is_direct(&self) -> bool {
        self.plain == Route::Direct && self.secure == Route::Direct
    }

    /// What happens to a request for `host`. An exception does not open a way for a scheme that
    /// is refused, nor for a `.onion` name, which only a proxy may be given (XP8).
    pub fn route(&self, secure: bool, host: &str) -> &Route {
        let route = if secure { &self.secure } else { &self.plain };
        let onion = is_onion(host);
        match route {
            Route::Direct if onion => &Route::Refuse(Refusal::Onion),
            Route::Proxy(_) if !onion && self.exceptions.iter().any(|entry| entry.covers(host)) => {
                &Route::Direct
            },
            route => route,
        }
    }

    /// The HTTP proxy that is asked to fetch `url` itself: an `http:` request is sent to it in
    /// absolute form, and not through a tunnel (XP6). `ws:` is tunnelled and does not ask this.
    pub(crate) fn forwarding_proxy(&self, url: &Destination) -> Option<ForwardingProxy<'_>> {
        if url.scheme_str() != Some("http") {
            return None;
        }
        match self.route(false, url.host()?) {
            Route::Proxy(address) => match address.protocol_now(&self.logins) {
                Protocol::Http { authorization } => Some(ForwardingProxy {
                    uri: &address.uri,
                    authorization,
                }),
                Protocol::Socks5 { .. } => None,
            },
            _ => None,
        }
    }

    /// What it takes to ask for the password of the proxy that a request for this host goes to.
    /// `None` where it goes to none, or to one whose password is written.
    pub(crate) fn login(&self, secure: bool, host: &str) -> Option<ProxyLogin> {
        let Route::Proxy(address) = self.route(secure, host) else {
            return None;
        };
        let key = address.login_key()?;
        // The address that the person is shown: the proxy and the user name, never a password.
        let mut url = Url::parse(&format!("http://{}/", key.server)).ok()?;
        if !key.user.is_empty() {
            url.set_username(&key.user).ok()?;
        }
        Some(ProxyLogin {
            generation: self.logins.generation(&key),
            logins: self.logins.clone(),
            key,
            url,
        })
    }
}

/// The login of one request to one proxy, as it was when the request was sent.
pub(crate) struct ProxyLogin {
    pub(crate) logins: Logins,
    pub(crate) key: LoginKey,
    pub(crate) generation: u64,
    pub(crate) url: Url,
}

/// What it takes to have an HTTP proxy forward a request.
pub(crate) struct ForwardingProxy<'a> {
    uri: &'a Destination,
    pub(crate) authorization: Option<HeaderValue>,
}

fn has_password(value: &str) -> bool {
    let value = value.trim();
    let rest = value.split_once("://").map_or(value, |(_, rest)| rest);
    Url::parse(&format!("http://{rest}")).is_ok_and(|url| url.password().is_some())
}

fn parse_exceptions(list: &str) -> Vec<Exception> {
    list.split(',')
        .filter_map(|entry| {
            if entry.trim() == "*" {
                warn!("The proxy exception \"*\" is ignored: the proxy is used.");
            }
            Exception::parse(entry)
        })
        .collect()
}

/// Every connection that was opened under one configuration, so that all of them can be closed
/// when the configuration changes (XP10). A closed gate opens nothing again.
#[derive(Clone, Default)]
pub struct Gate(Arc<GateState>);

#[derive(Default)]
struct GateState {
    closed: CancellationToken,
    next: AtomicU64,
    /// A second handle on the socket of each open connection, to shut it down with.
    sockets: Mutex<FxHashMap<u64, std::net::TcpStream>>,
}

impl Gate {
    /// Shut down every connection, and give up every attempt to open one. When this returns,
    /// nothing more can be written to any of them, whenever their tasks are next run. What was
    /// written before and is still waiting in the system is thrown away when the connection's
    /// [`Guarded`] is dropped, which closing the gate wakes its task to do. Until then the
    /// system may go on sending it.
    pub(crate) fn close(&self) {
        let mut sockets = self.0.sockets.lock();
        // Before the sockets, so that the end of a stream is never taken for the end of an answer.
        self.0.closed.cancel();
        for (_, socket) in sockets.drain() {
            // It fails on a connection that the other end has already reset.
            let _ = socket.shutdown(Shutdown::Both);
        }
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.0.closed.is_cancelled()
    }

    /// Ready when the gate is closed.
    pub(crate) fn closed(&self) -> WaitForCancellationFutureOwned {
        self.0.closed.clone().cancelled_owned()
    }

    /// `connecting`, given up when the gate is closed.
    fn until_closed<T: Send + 'static>(&self, connecting: Connecting<T>) -> Connecting<T> {
        let closed = self.0.closed.clone();
        Box::pin(async move {
            tokio::select! {
                biased;
                _ = closed.cancelled() => {
                    Err(ConnectionError::ProxyError(Box::new(Refusal::Changed)))
                },
                result = connecting => result,
            }
        })
    }

    /// Take note of a new connection. It fails, and the connection is dropped, when the gate has
    /// been closed in the meantime.
    fn guard(&self, stream: TcpStream) -> std::io::Result<Guarded> {
        let handle = second_handle(&stream)?;
        let id = self.0.next.fetch_add(1, Ordering::Relaxed);
        let mut sockets = self.0.sockets.lock();
        if self.is_closed() {
            return Err(std::io::Error::other(Refusal::Changed));
        }
        sockets.insert(id, handle);
        Ok(Guarded {
            stream,
            gate: self.clone(),
            id,
            read_closed: Box::pin(self.0.closed.clone().cancelled_owned()),
            write_closed: Box::pin(self.0.closed.clone().cancelled_owned()),
        })
    }
}

fn second_handle(stream: &TcpStream) -> std::io::Result<std::net::TcpStream> {
    #[cfg(unix)]
    let handle = std::os::fd::AsFd::as_fd(stream).try_clone_to_owned()?;
    #[cfg(windows)]
    let handle = std::os::windows::io::AsSocket::as_socket(stream).try_clone_to_owned()?;
    Ok(std::net::TcpStream::from(handle))
}

/// A UDP socket, on the way that web pages take. There is none while the connection is not
/// direct (`docs/design/proxy.md`, XP12). What may be sent on it, and to whom, is decided by
/// [`crate::datagrams`].
pub(crate) struct DatagramSocket(tokio::net::UdpSocket);

impl DatagramSocket {
    pub(crate) async fn bind(ipv6: bool, gate: &Gate) -> std::io::Result<Self> {
        if gate.is_closed() {
            return Err(std::io::Error::other(Refusal::Changed));
        }
        let any: IpAddr = if ipv6 {
            Ipv6Addr::UNSPECIFIED.into()
        } else {
            Ipv4Addr::UNSPECIFIED.into()
        };
        tokio::net::UdpSocket::bind((any, 0)).await.map(Self)
    }

    pub(crate) async fn send_to(&self, data: &[u8], to: SocketAddr) -> std::io::Result<usize> {
        self.0.send_to(data, to).await
    }

    pub(crate) async fn recv_from(
        &self,
        buffer: &mut [u8],
    ) -> std::io::Result<(usize, SocketAddr)> {
        self.0.recv_from(buffer).await
    }
}

/// The address of this computer that datagrams to the internet leave from. Asking for it sends
/// nothing: connecting a UDP socket only chooses the way. It is never told to a page.
pub(crate) fn own_address(ipv6: bool) -> Option<IpAddr> {
    // Addresses that are set apart for documentation, so they are no one's.
    let (any, elsewhere): (IpAddr, IpAddr) = if ipv6 {
        (
            Ipv6Addr::UNSPECIFIED.into(),
            Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1).into(),
        )
    } else {
        (
            Ipv4Addr::UNSPECIFIED.into(),
            Ipv4Addr::new(192, 0, 2, 1).into(),
        )
    };
    let socket = std::net::UdpSocket::bind((any, 0)).ok()?;
    socket.connect((elsewhere, 9)).ok()?;
    Some(socket.local_addr().ok()?.ip())
}

/// A TCP connection that ends when its [`Gate`] is closed: reading and writing then fail.
pub struct Guarded {
    stream: TcpStream,
    gate: Gate,
    id: u64,
    /// Ready when the gate is closed. One for each direction, since each wakes its own task.
    read_closed: Pin<Box<WaitForCancellationFutureOwned>>,
    write_closed: Pin<Box<WaitForCancellationFutureOwned>>,
}

impl Drop for Guarded {
    fn drop(&mut self) {
        self.gate.0.sockets.lock().remove(&self.id);
        // A shutdown leaves what was already written to be sent. With no time to linger, closing
        // the socket throws it away and resets the connection (XP10).
        if self.gate.is_closed() {
            // It fails on a connection that is gone, which has nothing left to send.
            let _ = self.stream.set_zero_linger();
        }
    }
}

/// Run one operation on the socket, unless `gate` is closed before or during it. Waiting for
/// `closed` wakes the task when the gate is closed, which the socket alone may not do.
fn unless_closed<T>(
    gate: &Gate,
    closed: &mut Pin<Box<WaitForCancellationFutureOwned>>,
    stream: &mut TcpStream,
    cx: &mut Context<'_>,
    operation: impl FnOnce(Pin<&mut TcpStream>, &mut Context<'_>) -> Poll<std::io::Result<T>>,
) -> Poll<std::io::Result<T>> {
    let failed = || {
        Poll::Ready(Err(std::io::Error::new(
            std::io::ErrorKind::ConnectionAborted,
            Refusal::Changed,
        )))
    };
    if closed.as_mut().poll(cx).is_ready() {
        return failed();
    }
    let result = operation(Pin::new(stream), cx);
    // The shutdown may be what ended the operation.
    if result.is_ready() && gate.is_closed() {
        return failed();
    }
    result
}

impl Connection for Guarded {
    fn connected(&self) -> Connected {
        self.stream.connected()
    }
}

impl AsyncRead for Guarded {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        unless_closed(
            &this.gate,
            &mut this.read_closed,
            &mut this.stream,
            cx,
            |stream, cx| stream.poll_read(cx, buf),
        )
    }
}

impl AsyncWrite for Guarded {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let this = self.get_mut();
        unless_closed(
            &this.gate,
            &mut this.write_closed,
            &mut this.stream,
            cx,
            |stream, cx| stream.poll_write(cx, buf),
        )
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        unless_closed(
            &this.gate,
            &mut this.write_closed,
            &mut this.stream,
            cx,
            |stream, cx| stream.poll_flush(cx),
        )
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        unless_closed(
            &this.gate,
            &mut this.write_closed,
            &mut this.stream,
            cx,
            |stream, cx| stream.poll_shutdown(cx),
        )
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[IoSlice<'_>],
    ) -> Poll<std::io::Result<usize>> {
        let this = self.get_mut();
        unless_closed(
            &this.gate,
            &mut this.write_closed,
            &mut this.stream,
            cx,
            |stream, cx| stream.poll_write_vectored(cx, bufs),
        )
    }
}

/// Opens a TCP connection to the host and port of the URI, looking the name up with the system.
/// Every socket of the browser is made here, and takes its place among the open ones here.
#[derive(Clone)]
struct DirectConnector {
    inner: HyperHttpConnector,
    limits: Arc<ConnectionLimits>,
    /// The site that the next connection counts under, when it is not that of the address: the
    /// destination, for a connection to a proxy.
    site: Option<Target>,
    /// Told when the next connection has its place, so that what limits its time can start then.
    admitted: Option<Arc<Notify>>,
    /// Who the next connection is for.
    asker: Asker,
    gate: Gate,
}

impl DirectConnector {
    fn new(gate: Gate, limits: Arc<ConnectionLimits>) -> Self {
        let mut inner = HyperHttpConnector::new();
        inner.enforce_http(false);
        inner.set_happy_eyeballs_timeout(None);
        inner.set_connect_timeout(Some(Duration::from_secs(pref!(network_connection_timeout))));
        Self {
            inner,
            limits,
            site: None,
            admitted: None,
            asker: Asker::default(),
            gate,
        }
    }

    /// Call this while the task of the asker is being polled: what connects may run later.
    fn for_destination(&self, dest: &Destination) -> Self {
        let asker = Asker::current();
        Self {
            site: Some(Target::of(dest.host().unwrap_or_default(), &asker)),
            asker,
            ..self.clone()
        }
    }
}

/// A TCP connection that the door opened, counted until it is dropped.
pub(crate) type Socket = TokioIo<Counted<Guarded>>;

type Connecting<T> = Pin<Box<dyn Future<Output = Result<T, ConnectionError>> + Send>>;

/// A connection was closed, while it was being opened, so that another one had a place.
#[derive(Debug)]
struct ClosedToMakeRoom;

impl fmt::Display for ClosedToMakeRoom {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("the connection was closed to make room")
    }
}

impl std::error::Error for ClosedToMakeRoom {}

/// Opens the connection to a proxy itself, and notes when it cannot: the person is told that the
/// proxy could not be reached, and not that a site could not.
#[derive(Clone)]
struct ToProxy {
    direct: DirectConnector,
    failed: Arc<AtomicBool>,
}

impl ToProxy {
    fn new(direct: DirectConnector) -> Self {
        Self {
            direct,
            failed: Arc::default(),
        }
    }
}

impl Service<Destination> for ToProxy {
    type Response = Socket;
    type Error = ConnectionError;
    type Future = Connecting<Socket>;

    fn call(&mut self, dest: Destination) -> Self::Future {
        let connecting = self.direct.call(dest);
        let failed = self.failed.clone();
        Box::pin(async move {
            connecting.await.map_err(|error| match error {
                // What the gate refuses keeps its own reason, and so does a connection that was
                // closed to make room: that says nothing of the proxy.
                ConnectionError::HttpError(inner) if !inner.is::<ClosedToMakeRoom>() => {
                    failed.store(true, Ordering::Relaxed);
                    ConnectionError::ProxyError(Box::new(Refusal::Unreachable))
                },
                other => other,
            })
        })
    }

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.direct.poll_ready(cx)
    }
}

impl Service<Destination> for DirectConnector {
    type Response = Socket;
    type Error = ConnectionError;
    type Future = Connecting<Socket>;

    fn call(&mut self, dest: Destination) -> Self::Future {
        let site = self
            .site
            .clone()
            .unwrap_or_else(|| Target::of(dest.host().unwrap_or_default(), &self.asker));
        let limits = self.limits.clone();

        // Perform host replacement when making the actual TCP connection.
        let mut new_dest = dest.clone();
        let mut parts = dest.into_parts();

        if let Some(auth) = parts.authority {
            let host = auth.host();
            let host = replace_host(host);

            let authority = if let Some(port) = auth.port() {
                format!("{}:{}", host, port.as_str())
            } else {
                (*host).to_string()
            };

            if let Ok(authority) = Authority::from_maybe_shared(authority) {
                parts.authority = Some(authority);
                if let Ok(dest) = Destination::from_parts(parts) {
                    new_dest = dest
                }
            }
        }

        let gate = self.gate.clone();
        let admitted = self.admitted.clone();
        let mut inner = self.inner.clone();
        let asker = self.asker.clone();
        Box::pin(async move {
            // The connect timeout starts after the wait.
            let setup = asker.admitted.clone();
            let place = limits.place_for(site, asker).await;
            for admitted in [admitted, setup].into_iter().flatten() {
                admitted.notify_one();
            }
            let stream = tokio::select! {
                biased;
                () = place.closed() => {
                    return Err(ConnectionError::HttpError(Box::new(ClosedToMakeRoom)));
                },
                stream = inner.call(new_dest) => {
                    stream.map_err(|error| ConnectionError::HttpError(Box::new(error)))?
                },
            };
            let stream = gate
                .guard(stream.into_inner())
                .map_err(|error| ConnectionError::ProxyError(Box::new(error)))?;
            Ok(TokioIo::new(Counted::new(stream, place)))
        })
    }

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Ok(()).into()
    }
}

/// A connection that the door opened for the HTTP connector.
pub struct DoorStream {
    stream: Socket,
    /// Whether the other end is a proxy that requests are sent to, rather than the destination or
    /// a tunnel to it. hyper then writes the whole address in the request line.
    to_forwarding_proxy: bool,
}

impl Connection for DoorStream {
    fn connected(&self) -> Connected {
        // hyper asks this once, when the connection is set up (TLS included).
        let handle = self.stream.inner().handle();
        handle.established();
        self.stream
            .connected()
            .proxy(self.to_forwarding_proxy)
            .extra(handle)
    }
}

impl Read for DoorStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: ReadBufCursor<'_>,
    ) -> Poll<Result<(), std::io::Error>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl Write for DoorStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<Result<usize, std::io::Error>> {
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn poll_flush(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<(), std::io::Error>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<(), std::io::Error>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[IoSlice<'_>],
    ) -> Poll<Result<usize, std::io::Error>> {
        Pin::new(&mut self.stream).poll_write_vectored(cx, bufs)
    }
}

/// The door: connects to a destination directly, through the proxy, or not at all.
#[derive(Clone)]
pub struct Door {
    direct: DirectConnector,
    config: Arc<ProxyConfig>,
}

impl Door {
    pub(crate) fn with_limits(
        config: Arc<ProxyConfig>,
        gate: Gate,
        limits: Arc<ConnectionLimits>,
    ) -> Self {
        Self {
            direct: DirectConnector::new(gate, limits),
            config,
        }
    }

    /// A connection that carries bytes to the destination and back: direct, or a tunnel through
    /// the proxy. `dest` has the scheme `http` or `https`, which stands for `ws` and `wss` as
    /// well. For an HTTP proxy it writes out its port unless it is 443.
    pub(crate) fn tunnel(&mut self, dest: Destination) -> Connecting<Socket> {
        let connecting = self.open_tunnel(dest);
        self.direct.gate.until_closed(connecting)
    }

    fn open_tunnel(&mut self, dest: Destination) -> Connecting<Socket> {
        let mut direct = self.direct.for_destination(&dest);
        let admitted = Arc::new(Notify::new());
        direct.admitted = Some(admitted.clone());
        let secure = dest.scheme_str() == Some("https");
        let route = match self.config.route(secure, dest.host().unwrap_or_default()) {
            Route::Proxy(address) => Route::Proxy(ProxyAddress {
                uri: address.uri.clone(),
                protocol: address.protocol_now(&self.config.logins),
                ask: address.ask.clone(),
            }),
            route => route.clone(),
        };
        match &route {
            Route::Direct => direct.call(dest),
            // Either kind of proxy is given the name and looks it up (XP5).
            Route::Proxy(ProxyAddress {
                uri,
                protocol: Protocol::Http { authorization },
                ..
            }) => {
                let to_proxy = ToProxy::new(direct);
                let failed = to_proxy.failed.clone();
                let mut tunnel = Tunnel::new(uri.clone(), to_proxy);
                if let Some(authorization) = authorization {
                    tunnel = tunnel.with_auth(authorization.clone());
                }
                within(
                    self.config.handshake_limit,
                    admitted,
                    tunnel.call(dest).map_err(move |error| {
                        // hyper-util does not export the type of its error, only the words.
                        ConnectionError::ProxyError(if failed.load(Ordering::Relaxed) {
                            Box::new(Refusal::Unreachable)
                        } else if error.to_string() == "tunnel error: proxy authorization required"
                        {
                            Box::new(Refusal::PasswordRejected)
                        } else {
                            Box::new(error)
                        })
                    }),
                )
            },
            Route::Proxy(ProxyAddress {
                uri,
                protocol: Protocol::Socks5 { credentials },
                ..
            }) => {
                let to_proxy = ToProxy::new(direct);
                let failed = to_proxy.failed.clone();
                let mut socks = SocksV5::new(uri.clone(), to_proxy);
                let anonymous = credentials.is_none();
                if let Some(credentials) = credentials {
                    socks = socks.with_auth(credentials.user.clone(), credentials.password.clone());
                }
                within(
                    self.config.handshake_limit,
                    admitted,
                    socks.call(with_port(dest)).map_err(move |error| {
                        // hyper-util does not export the type of its error, only the words.
                        ConnectionError::ProxyError(if failed.load(Ordering::Relaxed) {
                            Box::new(Refusal::Unreachable)
                        } else if error.to_string() == "SOCKS error: credentials not accepted" ||
                            // What a proxy that wants a password says to one that offers none.
                            anonymous &&
                                error.to_string() ==
                                    "SOCKS error: server does not support user/pass \
                                     authentication"
                        {
                            Box::new(Refusal::PasswordRejected)
                        } else {
                            Box::new(error)
                        })
                    }),
                )
            },
            Route::Refuse(reason) => Box::pin(std::future::ready(Err(
                ConnectionError::ProxyError(Box::new(*reason)),
            ))),
        }
    }
}

/// `tunnel`, which fails when the proxy has not opened it within `limit`. A proxy that accepts the
/// connection and then says nothing would leave the request waiting for ever. The time counts from
/// when `admitted` says that the connection has its place: the wait for one is not the proxy's.
fn within<T: Send + 'static>(
    limit: Duration,
    admitted: Arc<Notify>,
    tunnel: impl Future<Output = Result<T, ConnectionError>> + Send + 'static,
) -> Connecting<T> {
    Box::pin(async move {
        let too_long = async move {
            admitted.notified().await;
            tokio::time::sleep(limit).await;
        };
        tokio::select! {
            result = tunnel => result,
            () = too_long => Err(ConnectionError::ProxyError(Box::new(Refusal::NoAnswer))),
        }
    })
}

/// `dest` with the usual port of its scheme written out, when it names none. hyper-util's
/// `SocksV5` takes 443 for every address without a port.
fn with_port(dest: Destination) -> Destination {
    if dest.port().is_some() || dest.scheme_str() != Some("http") {
        return dest;
    }
    let mut parts = dest.clone().into_parts();
    parts.authority = dest
        .host()
        .and_then(|host| Authority::try_from(format!("{host}:80")).ok());
    Destination::from_parts(parts).unwrap_or(dest)
}

/// For the HTTP connector, which asks a proxy to forward `http:` requests.
impl Service<Destination> for Door {
    type Response = DoorStream;
    type Error = ConnectionError;
    type Future = Connecting<DoorStream>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.direct.poll_ready(cx)
    }

    fn call(&mut self, dest: Destination) -> Self::Future {
        let (connecting, to_forwarding_proxy) = match self.config.forwarding_proxy(&dest) {
            Some(proxy) => {
                let connecting =
                    ToProxy::new(self.direct.for_destination(&dest)).call(proxy.uri.clone());
                (self.direct.gate.until_closed(connecting), true)
            },
            None => (self.tunnel(dest), false),
        };
        Box::pin(connecting.map_ok(move |stream| DoorStream {
            stream,
            to_forwarding_proxy,
        }))
    }
}

/// Each way a closed gate stops something, on its own. In a whole request the shutdown of the
/// sockets gets there first, at least on Linux.
#[cfg(test)]
mod tests {
    use std::future::poll_fn;
    use std::io::Read as _;
    use std::net::TcpListener;

    use tokio::net::TcpSocket;

    use super::*;

    const WAIT: Duration = Duration::from_secs(20);

    /// A connection to a server that never says anything, and the server's side of it.
    async fn connection() -> (TcpStream, std::net::TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let stream = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        (stream, listener.accept().unwrap().0)
    }

    #[tokio::test]
    async fn test_a_connection_closed_to_make_room_is_not_a_proxy_that_cannot_be_reached() {
        let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/", proxy.local_addr().unwrap());
        let limits = ConnectionLimits::new(1, 1);
        let mut to_proxy = ToProxy::new(DirectConnector::new(Gate::default(), limits.clone()));
        let failed = to_proxy.failed.clone();
        let mut connecting = to_proxy.call(address.parse().unwrap());
        // It has its place and is connecting.
        assert!(poll_fn(|cx| Poll::Ready(connecting.as_mut().poll(cx).is_pending())).await);
        limits.close_all();

        let Err(ConnectionError::HttpError(error)) = connecting.await else {
            panic!("the connection was not closed as one to a site is");
        };
        assert_eq!(error.to_string(), "the connection was closed to make room");
        assert!(!failed.load(Ordering::Relaxed));
    }

    #[tokio::test]
    async fn test_a_closed_gate_takes_no_new_connection() {
        let gate = Gate::default();
        let (stream, _server) = connection().await;
        gate.close();
        assert!(gate.guard(stream).is_err());
    }

    #[tokio::test]
    async fn test_a_closed_gate_gives_up_what_is_being_opened() {
        let gate = Gate::default();
        let connecting = gate.until_closed::<()>(Box::pin(std::future::pending()));
        gate.close();
        let result = tokio::time::timeout(WAIT, connecting).await.unwrap();
        assert!(matches!(result, Err(ConnectionError::ProxyError(_))));
    }

    /// Only the gate is closed here, and the socket is left open: waiting for the gate has to
    /// wake the reader by itself.
    #[tokio::test]
    async fn test_closing_a_gate_wakes_a_waiting_reader() {
        let gate = Gate::default();
        let (stream, _server) = connection().await;
        let mut guarded = gate.guard(stream).unwrap();
        let reader = tokio::spawn(async move {
            let mut bytes = [0; 1];
            let mut buffer = ReadBuf::new(&mut bytes);
            poll_fn(|cx| Pin::new(&mut guarded).poll_read(cx, &mut buffer)).await
        });
        // Let the reader get to waiting.
        tokio::time::sleep(Duration::from_millis(100)).await;
        gate.0.closed.cancel();
        let result = tokio::time::timeout(WAIT, reader).await.unwrap().unwrap();
        assert_eq!(
            result.unwrap_err().kind(),
            std::io::ErrorKind::ConnectionAborted
        );
    }

    #[tokio::test]
    async fn test_a_closed_gate_throws_away_what_was_not_sent() {
        let gate = Gate::default();
        // A large send buffer and a small receive buffer, so that what is written waits on the
        // sending side. With the buffers as the system sets them, Windows takes so little that
        // all of it can be at the server already.
        let listening = TcpSocket::new_v4().unwrap();
        listening.set_recv_buffer_size(16 * 1024).unwrap();
        listening.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let listener = listening.listen(1).unwrap();
        let connecting = TcpSocket::new_v4().unwrap();
        connecting.set_send_buffer_size(4 * 1024 * 1024).unwrap();
        let stream = connecting
            .connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let mut server = listener.accept().await.unwrap().0.into_std().unwrap();
        server.set_nonblocking(false).unwrap();
        let mut guarded = gate.guard(stream).unwrap();
        // Fill the connection, to a server that does not read, until it takes no more.
        let bytes = [0; 64 * 1024];
        let mut written = 0;
        while let Ok(result) = tokio::time::timeout(
            Duration::from_millis(500),
            poll_fn(|cx| Pin::new(&mut guarded).poll_write(cx, &bytes)),
        )
        .await
        {
            written += result.unwrap();
        }
        gate.close();
        drop(guarded);

        server.set_read_timeout(Some(WAIT)).unwrap();
        let mut buffer = [0; 64 * 1024];
        let mut received = 0;
        // The end is a reset, or the end of the stream when everything was sent after all.
        loop {
            match server.read(&mut buffer) {
                Ok(0) => break,
                Ok(length) => received += length,
                Err(error) => {
                    assert_eq!(error.kind(), std::io::ErrorKind::ConnectionReset);
                    break;
                },
            }
        }
        assert!(received < written, "{received} of {written} bytes arrived");
    }

    #[tokio::test]
    async fn test_an_operation_that_the_close_ended_fails() {
        let gate = Gate::default();
        let (mut stream, _server) = connection().await;
        let mut closed = Box::pin(gate.0.closed.clone().cancelled_owned());
        // The gate is closed while the socket is at work, which then reports the end.
        let result = poll_fn(|cx| {
            unless_closed(&gate, &mut closed, &mut stream, cx, |_, _| {
                gate.close();
                Poll::Ready(Ok(()))
            })
        })
        .await;
        assert_eq!(
            result.unwrap_err().kind(),
            std::io::ErrorKind::ConnectionAborted
        );
    }

    #[tokio::test]
    async fn test_a_closed_gate_gives_back_the_places_and_empties_the_queue() {
        // A proxy that takes the connection and never answers.
        let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("socks5://{}", proxy.local_addr().unwrap());
        let config = ProxyConfig::new("manual", &address, "", |_| None)
            .with_handshake_limit(Duration::from_secs(600));
        let gate = Gate::default();
        let limits = ConnectionLimits::new(1, 1);
        let mut door = Door::with_limits(Arc::new(config), gate.clone(), limits.clone());
        let tunnels = ["http://one.invalid:80/", "http://two.invalid:80/"]
            .map(|site| tokio::spawn(door.tunnel(site.parse().unwrap())));
        let until = async |held: (usize, usize)| {
            tokio::time::timeout(WAIT, async {
                while (limits.open(), limits.waiting()) != held {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
        };
        until((1, 1)).await;
        gate.close();
        for tunnel in tunnels {
            let result = tokio::time::timeout(WAIT, tunnel).await.unwrap().unwrap();
            let Err(ConnectionError::ProxyError(error)) = result else {
                panic!("the tunnel did not end with the refusal of a proxy");
            };
            assert_eq!(error.downcast_ref::<Refusal>(), Some(&Refusal::Changed));
        }
        until((0, 0)).await;
    }
}
