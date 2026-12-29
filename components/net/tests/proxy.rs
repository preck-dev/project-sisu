// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The proxy configuration and the door (`docs/design/proxy.md`, XT6).

use std::ffi::OsString;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use embedder_traits::AuthenticationResponse;
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::connector::{CACertificates, VerifierChoice, choose_verifier};
use net::door::{Protocol, ProxyAddress, ProxyConfig, Refusal, Route, SystemProxy, system_proxy};
use net::embedder::NetToEmbedderMsg;
use net::fetch::methods::{FetchContext, WebSocketChannel};
use net::http_loader::change_proxy;
use net::test_util::{Server, make_server, make_ssl_server};
use net_traits::NetworkError;
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{
    CredentialsMode, Destination, Referrer, RequestBuilder, RequestMode, TraversableForUserPrompts,
};
use net_traits::response::Response;
use parking_lot::Mutex;
use servo_base::generic_channel::lazy_callback;
use servo_base::id::{TEST_PIPELINE_ID, TEST_WEBVIEW_ID};
use servo_url::ServoUrl;
use socket2::{Domain, Socket, Type};

use crate::{
    create_generic_embedder_proxy_and_receiver, fetch_with_context, mock_origin, new_fetch_context,
    set_proxy,
};

/// A configuration in the mode `system`, with these environment variables and no others.
fn system(variables: &[(&str, &str)]) -> ProxyConfig {
    ProxyConfig::new("system", "", "", |name| {
        variables
            .iter()
            .find(|(variable, _)| *variable == name)
            .map(|(_, value)| OsString::from(value))
    })
}

fn manual(url: &str, bypass: &str) -> ProxyConfig {
    ProxyConfig::new("manual", url, bypass, |_| {
        panic!("the environment is read in the mode `system` only")
    })
}

/// The route of `http:` and of `https:`.
fn routes(config: &ProxyConfig) -> (Route, Route) {
    (
        config.route(false, "example.org").clone(),
        config.route(true, "example.org").clone(),
    )
}

fn proxy(uri: &str) -> Route {
    Route::Proxy(ProxyAddress {
        uri: uri.parse().unwrap(),
        protocol: Protocol::Http {
            authorization: None,
        },
        ask: Some(String::new()),
    })
}

/// A SOCKS5 proxy at `uri`, which is written with `http:` as it is only connected to.
fn socks(uri: &str) -> Route {
    Route::Proxy(ProxyAddress {
        uri: uri.parse().unwrap(),
        protocol: Protocol::Socks5 { credentials: None },
        ask: Some(String::new()),
    })
}

fn both(route: Route) -> (Route, Route) {
    (route.clone(), route)
}

#[test]
fn test_proxy_modes() {
    let environment = |name: &str| (name == "http_proxy").then(|| OsString::from("env:1"));
    let config = |mode, url| routes(&ProxyConfig::new(mode, url, "", environment));

    assert_eq!(config("none", "http://pref:2"), both(Route::Direct));
    assert_eq!(
        config("manual", "http://pref:2"),
        both(proxy("http://pref:2"))
    );
    assert_eq!(
        config("manual", ""),
        both(Route::Refuse(Refusal::Unreadable))
    );
    assert_eq!(
        config("manual", "http://user:secret@pref:2"),
        both(Route::Refuse(Refusal::PasswordInPreference))
    );
    for mode in ["system", ""] {
        assert_eq!(
            config(mode, "http://pref:2"),
            (proxy("http://env:1"), Route::Refuse(Refusal::NotNamed))
        );
    }
    for mode in ["refuse", "Manual", "direct"] {
        assert_eq!(
            config(mode, "http://pref:2"),
            both(Route::Refuse(Refusal::Mode)),
            "{mode}"
        );
    }
    assert_eq!(routes(&ProxyConfig::direct()), both(Route::Direct));
}

#[test]
fn test_proxy_environment() {
    let not_named = Route::Refuse(Refusal::NotNamed);

    // No proxy variable.
    assert_eq!(routes(&system(&[])), both(Route::Direct));
    assert_eq!(routes(&system(&[("no_proxy", "a")])), both(Route::Direct));
    assert_eq!(routes(&system(&[("http_proxy", "")])), both(Route::Direct));

    // Any variable: each pair takes its own, or else `all_proxy`, or else nothing leaves.
    assert_eq!(
        routes(&system(&[("http_proxy", "h:1")])),
        (proxy("http://h:1"), not_named.clone())
    );
    assert_eq!(
        routes(&system(&[("https_proxy", "s:2")])),
        (not_named, proxy("http://s:2"))
    );
    assert_eq!(
        routes(&system(&[("all_proxy", "a:3")])),
        both(proxy("http://a:3"))
    );
    assert_eq!(
        routes(&system(&[("all_proxy", "a:3"), ("http_proxy", "h:1")])),
        (proxy("http://h:1"), proxy("http://a:3"))
    );
    assert_eq!(
        routes(&system(&[("all_proxy", "a:3"), ("https_proxy", "s:2")])),
        (proxy("http://a:3"), proxy("http://s:2"))
    );
    // A value of its own that cannot be read is not replaced by `all_proxy`.
    assert_eq!(
        routes(&system(&[
            ("all_proxy", "a:3"),
            ("http_proxy", "socks://h")
        ])),
        (Route::Refuse(Refusal::UnknownScheme), proxy("http://a:3"))
    );

    // Either case; the small letters win, unless that variable is empty.
    assert_eq!(
        routes(&system(&[("HTTP_PROXY", "h:1"), ("HTTPS_PROXY", "s:2")])),
        (proxy("http://h:1"), proxy("http://s:2"))
    );
    assert_eq!(
        routes(&system(&[("ALL_PROXY", "a:3")])),
        both(proxy("http://a:3"))
    );
    assert_eq!(
        routes(&system(&[("all_proxy", "low:1"), ("ALL_PROXY", "up:2")])),
        both(proxy("http://low:1"))
    );
    assert_eq!(
        routes(&system(&[("all_proxy", ""), ("ALL_PROXY", "up:2")])),
        both(proxy("http://up:2"))
    );
}

#[cfg(unix)]
#[test]
fn test_proxy_environment_that_is_not_text() {
    use std::os::unix::ffi::OsStringExt;

    let config = ProxyConfig::new("system", "", "", |name| {
        (name == "http_proxy").then(|| OsString::from_vec(vec![b'h', 0xff]))
    });
    assert_eq!(
        routes(&config),
        (
            Route::Refuse(Refusal::Unreadable),
            Route::Refuse(Refusal::NotNamed)
        )
    );
}

#[test]
fn test_proxy_addresses() {
    let read = |value| routes(&manual(value, "")).0;

    for (value, uri) in [
        ("proxy:3128", "http://proxy:3128"),
        ("http://proxy:3128/", "http://proxy:3128"),
        ("HTTP://Proxy:3128", "http://proxy:3128"),
        ("http://proxy", "http://proxy:80"),
        (" proxy:80 ", "http://proxy:80"),
        ("192.0.2.1:8080", "http://192.0.2.1:8080"),
        ("http://[2001:db8::1]:8080", "http://[2001:db8::1]:8080"),
    ] {
        assert_eq!(read(value), proxy(uri), "{value}");
    }

    for (value, reason) in [
        ("https://proxy:3128", Refusal::TlsToProxy),
        ("socks4://proxy", Refusal::UnknownScheme),
        ("socks://proxy", Refusal::UnknownScheme),
        ("ftp://proxy", Refusal::UnknownScheme),
        ("http://", Refusal::Unreadable),
        ("http:///proxy", Refusal::Unreadable),
        ("http://:3128", Refusal::Unreadable),
        ("proxy:65536", Refusal::Unreadable),
        ("proxy:0", Refusal::Unreadable),
        ("proxy:port", Refusal::Unreadable),
        ("pro xy:3128", Refusal::Unreadable),
    ] {
        assert_eq!(read(value), Route::Refuse(reason), "{value}");
    }
}

#[test]
fn test_proxy_password_of_a_variable_is_used_and_not_printed() {
    let authorization = |value| match routes(&system(&[("all_proxy", value)])).0 {
        Route::Proxy(ProxyAddress {
            protocol: Protocol::Http { authorization },
            ..
        }) => authorization,
        route => panic!("{route:?}"),
    };

    // "user:p@ss", and a user name alone.
    let with_password = authorization("http://user:p%40ss@proxy:1").unwrap();
    assert_eq!(with_password, "Basic dXNlcjpwQHNz");
    assert!(with_password.is_sensitive());
    assert_eq!(authorization("user@proxy:1").unwrap(), "Basic dXNlcjo=");
    assert_eq!(authorization("proxy:1"), None);

    let printed = format!(
        "{:?}",
        system(&[("all_proxy", "http://user:secret@proxy:1")])
    );
    assert!(
        !printed.contains("secret") && !printed.contains("dXNlcjpzZWNyZXQ"),
        "{printed}"
    );
}

#[test]
fn test_proxy_exceptions() {
    let list = "example.com, .dot.test,*.star.test,192.0.2.7,198.51.100.0/24,[2001:db8::1],\
                2001:db8:1::/48,bücher.test,*,a.*,10.1.*,host:80";
    let config = manual("proxy:1", list);
    let direct = |host: &str| *config.route(false, host) == Route::Direct;

    for host in [
        "example.com",
        "a.b.EXAMPLE.com",
        "dot.test",
        "a.dot.test",
        "star.test",
        "a.star.test",
        "192.0.2.7",
        "198.51.100.200",
        "[2001:db8::1]",
        "[2001:db8:1::5]",
        "xn--bcher-kva.test",
    ] {
        assert!(direct(host), "{host}");
        assert_eq!(*config.route(true, host), Route::Direct, "{host}");
    }
    for host in [
        "notexample.com",
        "example.com.invalid",
        "192.0.2.8",
        "198.51.101.1",
        "[2001:db8::2]",
        "a.b",
        "10.1.2.3",
        "host",
        // Nothing covers these unless the person wrote it.
        "localhost",
        "127.0.0.1",
        "[::1]",
        "192.168.1.1",
        // An entry with `*` is ignored, not taken as a name.
        "*",
        "a.*",
        "b.a.*",
    ] {
        assert!(!direct(host), "{host}");
    }

    // A range is never filled by looking a name up, and a name never covers an address.
    let config = manual("proxy:1", "127.0.0.0/8,1");
    assert_ne!(*config.route(false, "localhost"), Route::Direct);
    assert_ne!(*config.route(false, "10.0.0.1"), Route::Direct);

    // `no_proxy` is read in the same way, and `*` does not send everything directly.
    let config = system(&[("all_proxy", "proxy:1"), ("NO_PROXY", "*,example.com")]);
    assert_eq!(*config.route(false, "example.com"), Route::Direct);
    assert_eq!(*config.route(false, "example.org"), proxy("http://proxy:1"));

    // An exception opens no way for a scheme that is refused.
    let config = system(&[("http_proxy", "proxy:1"), ("no_proxy", "example.com")]);
    assert_eq!(
        *config.route(true, "example.com"),
        Route::Refuse(Refusal::NotNamed)
    );
}

/// A proxy that reads one request head for each reply, and records it.
fn fake_proxy(replies: &'static [&'static str]) -> (String, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let (sender, receiver) = channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            for reply in replies {
                let Some(head) = read_head(&mut stream) else {
                    break;
                };
                let _ = sender.send(head);
                let _ = stream.write_all(reply.as_bytes());
            }
        }
    });
    (address, receiver)
}

fn read_head(stream: &mut TcpStream) -> Option<String> {
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).ok()?;
        head.push(byte[0]);
    }
    String::from_utf8(head).ok()
}

/// A destination that can be reached directly, and counts how often somebody does.
fn trap() -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let count = Arc::new(AtomicUsize::new(0));
    let counted = count.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            counted.fetch_add(1, Ordering::SeqCst);
            drop(stream);
        }
    });
    (port, count)
}

/// An address on this computer where nothing listens. The port is bound and never listens, to
/// the end of the program, so that no server of another test is given it (issue #2295).
fn nothing_listens() -> String {
    let socket = Socket::new(Domain::IPV4, Type::STREAM, None).unwrap();
    socket
        .bind(&SocketAddr::from((Ipv4Addr::LOCALHOST, 0)).into())
        .unwrap();
    let address = socket.local_addr().unwrap().as_socket().unwrap();
    std::mem::forget(socket);
    address.to_string()
}

fn context(config: ProxyConfig) -> FetchContext {
    let mut context = new_fetch_context(None, None, None);
    let state = Arc::get_mut(&mut context.state).unwrap();
    set_proxy(state, config, CACertificates::Default);
    context
}

fn get(config: ProxyConfig, url: &str) -> Response {
    let url = ServoUrl::parse(url).unwrap();
    let request = RequestBuilder::new(
        None,
        UrlWithBlobClaim::from_url_without_having_claimed_blob(url),
        Referrer::NoReferrer,
    )
    .origin(mock_origin())
    .policy_container(Default::default())
    .build();
    fetch_with_context(request, &mut context(config))
}

fn open_websocket(config: ProxyConfig, url: &str) -> Response {
    let url = ServoUrl::parse(url).unwrap();
    // As `resource_thread` hands it to fetch: `ws:` as `http:`, `wss:` as `https:`.
    let mut as_http = url.clone();
    let scheme = if url.scheme() == "ws" {
        "http"
    } else {
        "https"
    };
    as_http.as_mut_url().set_scheme(scheme).unwrap();
    let request = RequestBuilder::new(
        None,
        UrlWithBlobClaim::from_url_without_having_claimed_blob(as_http),
        Referrer::NoReferrer,
    )
    .origin(mock_origin())
    .policy_container(Default::default())
    .mode(RequestMode::WebSocket {
        protocols: vec![],
        original_url: url,
    })
    .build();

    let mut context = context(config);
    // Kept until the fetch is over: without it the page would seem to have closed the socket.
    let (_from_page, to_network) = lazy_callback();
    context.websocket_chan = Some(Arc::new(Mutex::new(WebSocketChannel::new(
        profile_traits::generic_callback::GenericCallback::new(|_| {}).unwrap(),
        Some(to_network),
    ))));
    fetch_with_context(request, &mut context)
}

const TUNNEL: &str = "HTTP/1.1 200 Connection established\r\n\r\n";

const OK: &str = "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

/// The lines of a request head that start with one of `names`, in any case. They are sorted:
/// the order of the headers means nothing.
fn lines_named<'a>(head: &'a str, names: &[&str]) -> Vec<&'a str> {
    let mut lines: Vec<&str> = head
        .split("\r\n")
        .filter(|line| {
            names.iter().any(|name| {
                line.split_once(':')
                    .is_some_and(|(found, _)| found.eq_ignore_ascii_case(name))
            })
        })
        .collect();
    lines.sort_unstable();
    lines
}

#[test]
fn test_http_is_asked_of_the_proxy_in_absolute_form() {
    for (url, line, host) in [
        (
            "http://destination.invalid/page?q=1",
            "GET http://destination.invalid/page?q=1 HTTP/1.1",
            "destination.invalid",
        ),
        (
            "http://destination.invalid:8001/",
            "GET http://destination.invalid:8001/ HTTP/1.1",
            "destination.invalid:8001",
        ),
        // Neither the user name and password of the address nor the fragment is for the proxy.
        (
            "http://name:word@destination.invalid/page#part",
            "GET http://destination.invalid/page HTTP/1.1",
            "destination.invalid",
        ),
    ] {
        let (address, heads) = fake_proxy(&[OK]);
        let proxy = format!("http://user:secret@{address}");
        // Only the proxy can answer for this name.
        let response = get(system(&[("http_proxy", &proxy)]), url);
        assert!(response.get_network_error().is_none(), "{response:?}");

        let head = heads.recv().unwrap();
        assert_eq!(head.split("\r\n").next(), Some(line), "{head}");
        assert_eq!(
            lines_named(&head, &["host", "proxy-authorization"]),
            [
                format!("Host: {host}").as_str(),
                "Proxy-Authorization: Basic dXNlcjpzZWNyZXQ="
            ],
            "{head}"
        );
    }
}

#[test]
fn test_https_is_tunnelled_to_the_port_of_the_destination() {
    for (url, authority) in [
        (
            "https://destination.invalid/page",
            "destination.invalid:443",
        ),
        (
            "https://destination.invalid:8443/page",
            "destination.invalid:8443",
        ),
    ] {
        let (address, heads) = fake_proxy(&[TUNNEL]);
        let proxy = format!("http://user:secret@{address}");
        get(system(&[("https_proxy", &proxy)]), url);

        assert_eq!(
            heads.recv().unwrap(),
            format!(
                "CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n\
                 Proxy-Authorization: Basic dXNlcjpzZWNyZXQ=\r\n\r\n"
            )
        );
    }
}

#[test]
fn test_the_password_of_the_proxy_is_not_given_to_a_destination() {
    // The destination is an exception, so the request goes to it directly.
    let (address, heads) = fake_proxy(&[OK]);
    let dead = format!("http://user:secret@{}", nothing_listens());
    let response = get(
        system(&[("http_proxy", &dead), ("no_proxy", "127.0.0.1")]),
        &format!("http://{address}/page"),
    );
    assert!(response.get_network_error().is_none(), "{response:?}");

    let head = heads.recv().unwrap();
    assert!(head.starts_with("GET /page HTTP/1.1\r\n"), "{head}");
    assert!(
        lines_named(&head, &["proxy-authorization", "authorization"]).is_empty(),
        "{head}"
    );
}

/// A 407 to a request that the proxy was asked to forward is the proxy's own. It fails the
/// request: it is not a page, and nobody is there to ask.
#[test]
fn test_a_407_of_the_proxy_fails_a_forwarded_request() {
    let (address, _heads) = fake_proxy(&["HTTP/1.1 407 Proxy Authentication Required\r\n\
         Proxy-Authenticate: Basic\r\nContent-Length: 0\r\n\r\n"]);
    let response = get(manual(&address, ""), "http://destination.invalid/");
    assert_eq!(
        response.get_network_error(),
        Some(&NetworkError::HttpError(
            "The proxy asks for a user name and password, or did not accept them, so the \
             page was not loaded."
                .into()
        ))
    );
}

/// A proxy that opens a tunnel to `port` on this computer, whatever it is asked for.
fn tunnel_to(port: u16) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut from_browser = stream.unwrap();
            let head = read_head(&mut from_browser).unwrap();
            assert!(head.starts_with("CONNECT "), "{head}");
            let mut to_site = TcpStream::connect(("localhost", port)).unwrap();
            from_browser.write_all(TUNNEL.as_bytes()).unwrap();
            let mut from_site = to_site.try_clone().unwrap();
            let mut to_browser = from_browser.try_clone().unwrap();
            std::thread::spawn(move || std::io::copy(&mut from_browser, &mut to_site));
            std::thread::spawn(move || std::io::copy(&mut from_site, &mut to_browser));
        }
    });
    address
}

/// A site that answers 407 to everything, and how often it was asked.
fn site_of_407(tls: bool) -> (Server, UrlWithBlobClaim, Arc<AtomicUsize>) {
    let count = Arc::new(AtomicUsize::new(0));
    let counted = count.clone();
    let handler =
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            counted.fetch_add(1, Ordering::SeqCst);
            *response.status_mut() = http::StatusCode::PROXY_AUTHENTICATION_REQUIRED;
            response.headers_mut().insert(
                http::header::PROXY_AUTHENTICATE,
                http::HeaderValue::from_static("Basic"),
            );
        };
    let (server, url) = if tls {
        let (server, url) = make_ssl_server(handler);
        let mut url = url.url();
        url.as_mut_url().set_scheme("https").unwrap();
        (
            server,
            UrlWithBlobClaim::from_url_without_having_claimed_blob(url),
        )
    } else {
        make_server(handler)
    };
    (server, url, count)
}

/// A navigation to a site that answers 407, by somebody who would type a password at the first
/// prompt. Returns the response, how many prompts were opened, and the context.
fn navigate_to_407(
    config: ProxyConfig,
    server: &Server,
    url: UrlWithBlobClaim,
    traversable: TraversableForUserPrompts,
) -> (Response, usize, FetchContext) {
    let mut request = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url, Referrer::NoReferrer)
        .destination(Destination::Document)
        .mode(RequestMode::Navigate)
        .origin(mock_origin())
        .pipeline_id(Some(TEST_PIPELINE_ID))
        .credentials_mode(CredentialsMode::Include)
        .policy_container(Default::default())
        .build();
    request.traversable_for_user_prompts = traversable;

    let mut context = context(config);
    let (embedder_proxy, messages) = create_generic_embedder_proxy_and_receiver();
    let state = Arc::get_mut(&mut context.state).unwrap();
    state.embedder_proxy = embedder_proxy;
    // The certificate of the test server is self-signed.
    for certificate in server.certificates.iter().flatten() {
        state.override_manager.add_override(certificate);
    }
    let prompts = Arc::new(AtomicUsize::new(0));
    let counted = prompts.clone();
    std::thread::spawn(move || {
        while let Ok(message) = messages.recv() {
            if let NetToEmbedderMsg::RequestAuthentication(_, _, _, sender) = message {
                // Only once, so that a browser that prompts does not do it for ever.
                let first = counted.fetch_add(1, Ordering::SeqCst) == 0;
                let _ = sender.send(first.then(|| AuthenticationResponse {
                    username: "name".into(),
                    password: "secret".into(),
                }));
            }
        }
    });

    let response = fetch_with_context(request, &mut context);
    (response, prompts.load(Ordering::SeqCst), context)
}

fn assert_a_407_of_a_site_is_an_ordinary_answer(
    tls: bool,
    config: impl FnOnce(u16) -> ProxyConfig,
) {
    let (server, url, asked) = site_of_407(tls);
    let config = config(url.url().port().unwrap());
    let traversable = TraversableForUserPrompts::TraversableNavigable(Default::default());
    let (response, prompts, context) = navigate_to_407(config, &server, url, traversable);
    server.close();

    assert_eq!(prompts, 0);
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert!(context.state.auth_cache.read().entries.is_empty());
    assert!(response.get_network_error().is_none(), "{response:?}");
    assert_eq!(
        response.actual_response().status,
        http::StatusCode::PROXY_AUTHENTICATION_REQUIRED
    );
}

#[test]
fn test_a_407_of_a_site_opens_no_prompt_without_a_proxy() {
    assert_a_407_of_a_site_is_an_ordinary_answer(false, |_| ProxyConfig::direct());
}

#[test]
fn test_a_407_of_a_site_opens_no_prompt_with_an_exception() {
    assert_a_407_of_a_site_is_an_ordinary_answer(false, |_| {
        manual(&nothing_listens(), "localhost")
    });
}

#[test]
fn test_a_407_of_a_site_opens_no_prompt_inside_a_tunnel() {
    assert_a_407_of_a_site_is_an_ordinary_answer(true, |port| manual(&tunnel_to(port), ""));
}

/// Step 15.1 of HTTP-network-or-cache fetch: without a window to prompt in, it is an error.
#[test]
fn test_a_407_of_a_site_is_a_network_error_without_a_window() {
    let (server, url, _) = site_of_407(false);
    let traversable = TraversableForUserPrompts::NoTraversable;
    let (response, prompts, _) = navigate_to_407(ProxyConfig::direct(), &server, url, traversable);
    server.close();

    assert_eq!(prompts, 0);
    assert!(response.get_network_error().is_some(), "{response:?}");
}

/// What the proxy answers for an `http:` address, an error too, is the answer to the request.
#[test]
fn test_an_error_of_the_proxy_to_a_forwarded_request_is_its_answer() {
    let (address, _heads) =
        fake_proxy(&["HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"]);
    let (port, reached) = trap();
    let response = get(manual(&address, ""), &format!("http://127.0.0.1:{port}/"));
    assert_eq!(
        response.actual_response().status,
        http::StatusCode::BAD_GATEWAY
    );
    assert_eq!(reached.load(Ordering::SeqCst), 0);
}

#[test]
fn test_fetch_of_an_exception_is_direct() {
    let (port, reached) = trap();
    let dead = nothing_listens();
    get(
        manual(&dead, "127.0.0.1"),
        &format!("http://127.0.0.1:{port}/"),
    );
    assert!(reached.load(Ordering::SeqCst) > 0);
}

#[test]
fn test_a_proxy_that_fails_never_leads_to_a_direct_connection() {
    let failing = [
        nothing_listens(),
        fake_proxy(&["HTTP/1.1 407 Proxy Authentication Required\r\n\r\n"]).0,
        fake_proxy(&["this is not HTTP\r\n\r\n"]).0,
        fake_proxy(&[""]).0,
    ];
    let (port, reached) = trap();
    let mut configs: Vec<ProxyConfig> = failing.iter().map(|proxy| manual(proxy, "")).collect();
    // SOCKS5 proxies that fail: not there, or at each step of the greeting and the request.
    configs.push(manual(&format!("socks5://{}", nothing_listens()), ""));
    let answers: [Vec<&[u8]>; 4] = [
        // Closes, or answers something else.
        vec![],
        vec![b"HTTP/1.1 200 OK\r\n\r\n"],
        // Takes none of the ways to log in.
        vec![&[5, 0xff]],
        // Cannot reach the destination.
        vec![&[5, 0], &[5, 4, 0, 1, 0, 0, 0, 0, 0, 0]],
    ];
    for replies in answers {
        let proxy = format!("socks5://{}", failing_socks(&replies));
        configs.push(manual(&proxy, ""));
    }
    // And nothing to use at all: refused, or no proxy named for the scheme.
    configs.push(manual("socks4://127.0.0.1:1", "127.0.0.1"));
    configs.push(ProxyConfig::new("refuse", "", "", |_| None));

    for config in configs {
        for scheme in ["http", "https"] {
            let url = format!("{scheme}://127.0.0.1:{port}/");
            let response = get(config.clone(), &url);
            assert!(response.get_network_error().is_some(), "{config:?} {url}");
        }
        for scheme in ["ws", "wss"] {
            let url = format!("{scheme}://127.0.0.1:{port}/");
            let response = open_websocket(config.clone(), &url);
            assert!(response.get_network_error().is_some(), "{config:?} {url}");
        }
    }
    for url in [
        format!("https://127.0.0.1:{port}/"),
        format!("wss://127.0.0.1:{port}/"),
    ] {
        let config = system(&[("http_proxy", "127.0.0.1:1")]);
        if url.starts_with("wss") {
            open_websocket(config, &url);
        } else {
            get(config, &url);
        }
    }
    assert_eq!(reached.load(Ordering::SeqCst), 0);
}

#[test]
fn test_a_proxy_that_is_not_there_is_named_as_such() {
    // The window says that the proxy did not answer by these words, not that the site did not.
    let words = "Nothing was sent, because the proxy could not be reached.";
    for proxy in [nothing_listens(), format!("socks5://{}", nothing_listens())] {
        for url in ["http://page.invalid/", "https://page.invalid/"] {
            let response = get(manual(&proxy, ""), url);
            assert_eq!(
                response.get_network_error(),
                Some(&NetworkError::HttpError(words.into())),
                "{proxy} {url}"
            );
        }
    }
}

/// What the page of settings shows of the environment (section 5 of the design).
#[test]
fn test_proxy_of_the_system_for_the_page_of_settings() {
    let read = |variables: &[(&str, &str)]| {
        system_proxy(|name| {
            variables
                .iter()
                .find(|(variable, _)| *variable == name)
                .map(|(_, value)| OsString::from(value))
        })
    };
    assert_eq!(read(&[]), None);
    assert_eq!(
        read(&[("all_proxy", "http://user:secret@proxy.example:3128")]),
        Some(SystemProxy {
            servers: vec!["proxy.example:3128".to_owned()],
            unusable: false,
            star: false,
            only: None,
        })
    );
    // One variable names a proxy for its own kind of address, and nothing is sent to the other.
    for (variable, only) in [("http_proxy", "http:"), ("https_proxy", "https:")] {
        assert_eq!(
            read(&[(variable, "proxy.example:1")]),
            Some(SystemProxy {
                servers: vec!["proxy.example:1".to_owned()],
                unusable: true,
                star: false,
                only: Some(only),
            })
        );
    }
    assert_eq!(
        read(&[
            ("http_proxy", "socks4://proxy.example"),
            ("https_proxy", "proxy.example:1"),
            ("no_proxy", "a.example, *"),
        ]),
        Some(SystemProxy {
            servers: vec!["proxy.example:1".to_owned()],
            unusable: true,
            star: true,
            only: Some("https:"),
        })
    );
}

#[test]
fn test_a_refused_request_says_why() {
    for (config, words) in [
        (
            system(&[("all_proxy", "socks4://user:secret@127.0.0.1:1")]),
            "Nothing was sent, because the proxy that is set is of a kind that this browser \
             cannot use.",
        ),
        (
            manual("http://user:secret@127.0.0.1:1", ""),
            "Nothing was sent, because the proxy setting holds a password, which is not allowed \
             there.",
        ),
    ] {
        for url in ["http://page.invalid/", "https://page.invalid/"] {
            let response = get(config.clone(), url);
            assert_eq!(
                response.get_network_error(),
                Some(&NetworkError::HttpError(words.into())),
                "{url}"
            );
        }
    }
}

#[test]
fn test_websocket_goes_through_the_proxy() {
    // The connector looks only at the scheme to choose between the two values.
    for (url, variable, connect) in [
        (
            "ws://destination.invalid/chat",
            "http_proxy",
            "CONNECT destination.invalid:80 ",
        ),
        (
            "wss://destination.invalid/chat",
            "https_proxy",
            "CONNECT destination.invalid:443 ",
        ),
        (
            "ws://destination.invalid:8001/chat",
            "http_proxy",
            "CONNECT destination.invalid:8001 ",
        ),
    ] {
        let (address, heads) = fake_proxy(&[TUNNEL, "HTTP/1.1 403 Forbidden\r\n\r\n"]);
        open_websocket(system(&[(variable, &address)]), url);
        let head = heads.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(head.starts_with(connect), "{url}: {head}");
        if url.starts_with("ws:") {
            let handshake = heads.recv_timeout(Duration::from_secs(10)).unwrap();
            assert!(handshake.starts_with("GET /chat "), "{handshake}");
        }
    }
}

/// A proxy that opens one tunnel. It gives the head of the `CONNECT`, and then what comes through
/// the tunnel first: the head of a request, or the single byte that starts a TLS handshake.
fn tunnelling_proxy() -> (String, Receiver<String>, Receiver<Vec<u8>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let (connect_sender, connects) = channel();
    let (inside_sender, inside) = channel();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let _ = connect_sender.send(read_head(&mut stream).unwrap());
        stream.write_all(TUNNEL.as_bytes()).unwrap();
        let mut first = vec![0];
        stream.read_exact(&mut first).unwrap();
        // 0x16 is a TLS handshake record; anything else is read on as a request head.
        if first[0] != 0x16 {
            first.extend(read_head(&mut stream).unwrap().into_bytes());
        }
        let _ = inside_sender.send(first);
    });
    (address, connects, inside)
}

/// The whole of a WebSocket goes to the proxy, to a destination that could be reached directly and
/// to one whose name only the proxy is given: the `ws:` handshake and the TLS of `wss:` are inside
/// the tunnel. The password of the proxy is in the `CONNECT` and not in the tunnel.
#[test]
fn test_websocket_reaches_only_the_proxy() {
    let (port, reached) = trap();
    for scheme in ["ws", "wss"] {
        for host in ["127.0.0.1", "destination.invalid"] {
            let (address, connects, inside) = tunnelling_proxy();
            let proxy = format!("http://user:secret@{address}");
            open_websocket(
                system(&[("all_proxy", &proxy)]),
                &format!("{scheme}://{host}:{port}/chat"),
            );

            let connect = connects.recv_timeout(Duration::from_secs(10)).unwrap();
            assert!(
                connect.starts_with(&format!("CONNECT {host}:{port} HTTP/1.1\r\n")),
                "{connect}"
            );
            assert_eq!(
                lines_named(&connect, &["proxy-authorization"]),
                ["Proxy-Authorization: Basic dXNlcjpzZWNyZXQ="],
            );

            let inside = inside.recv_timeout(Duration::from_secs(10)).unwrap();
            if scheme == "wss" {
                assert_eq!(inside, [0x16]);
            } else {
                let handshake = String::from_utf8(inside).unwrap();
                assert!(handshake.starts_with("GET /chat "), "{handshake}");
                assert!(
                    lines_named(&handshake, &["proxy-authorization", "authorization"]).is_empty(),
                    "{handshake}"
                );
            }
        }
    }
    assert_eq!(reached.load(Ordering::SeqCst), 0);
}

#[test]
fn test_websocket_without_a_proxy_is_direct() {
    let (port, reached) = trap();
    open_websocket(ProxyConfig::direct(), &format!("ws://127.0.0.1:{port}/"));
    assert!(reached.load(Ordering::SeqCst) > 0);
}

#[test]
fn test_proxy_configuration_of_the_preferences() {
    let before = servo_config::prefs::get().clone();
    let mut preferences = before.clone();
    preferences.network_proxy_mode = "manual".into();
    preferences.network_proxy_url = "proxy:1".into();
    preferences.network_proxy_bypass = "example.com".into();
    servo_config::prefs::set(preferences);
    let config = ProxyConfig::from_preferences();
    servo_config::prefs::set(before);

    assert_eq!(routes(&config), both(proxy("http://proxy:1")));
    assert_eq!(*config.route(false, "example.com"), Route::Direct);
}

#[test]
fn test_socks5_addresses() {
    let read = |value: &str| routes(&manual(value, "")).0;

    for (value, uri) in [
        ("socks5://proxy", "http://proxy:1080"),
        ("socks5h://proxy", "http://proxy:1080"),
        ("SOCKS5://Proxy:9050/", "http://proxy:9050"),
        // The ports that are usual for web addresses are kept when they are written.
        ("socks5://proxy:80", "http://proxy:80"),
        ("socks5://proxy:443", "http://proxy:443"),
        ("socks5://[2001:db8::1]", "http://[2001:db8::1]:1080"),
    ] {
        assert_eq!(read(value), socks(uri), "{value}");
    }

    // RFC 1929 gives the user name and the password one byte each for their length.
    let long = "a".repeat(256);
    for value in [
        "socks5://proxy:0".to_owned(),
        "socks5:///proxy".to_owned(),
        format!("socks5://{long}@proxy"),
    ] {
        assert_eq!(read(&value), Route::Refuse(Refusal::Unreadable), "{value}");
    }
    let config = system(&[("all_proxy", &format!("socks5://user:{long}@proxy"))]);
    assert_eq!(routes(&config), both(Route::Refuse(Refusal::Unreadable)));
}

/// What one connection to the fake SOCKS5 proxy asked for.
#[derive(Debug)]
struct Asked {
    /// The ways to log in that were offered.
    methods: Vec<u8>,
    credentials: Option<(String, String)>,
    /// 1: an IPv4 address, 3: a name, 4: an IPv6 address.
    address_type: u8,
    host: String,
    port: u16,
}

fn read_bytes(stream: &mut TcpStream, length: usize) -> Vec<u8> {
    let mut bytes = vec![0; length];
    stream.read_exact(&mut bytes).unwrap();
    bytes
}

/// A field that begins with its length in one byte.
fn read_counted(stream: &mut TcpStream) -> Vec<u8> {
    let length = read_bytes(stream, 1)[0];
    read_bytes(stream, length.into())
}

/// A SOCKS5 proxy that opens every tunnel it is asked for. It reports what was asked, and then
/// the first request head of the tunnel, which it answers with `reply`. A tunnel that carries
/// TLS has no head to report, and is closed.
fn fake_socks(reply: &'static str) -> (String, Receiver<Asked>, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let (asked_sender, asked) = channel();
    let (head_sender, heads) = channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            assert_eq!(read_bytes(&mut stream, 1), [5]);
            let methods = read_counted(&mut stream);
            let method = if methods.contains(&2) { 2 } else { 0 };
            stream.write_all(&[5, method]).unwrap();
            let credentials = (method == 2).then(|| {
                assert_eq!(read_bytes(&mut stream, 1), [1]);
                let user = String::from_utf8(read_counted(&mut stream)).unwrap();
                let password = String::from_utf8(read_counted(&mut stream)).unwrap();
                stream.write_all(&[1, 0]).unwrap();
                (user, password)
            });

            let request = read_bytes(&mut stream, 4);
            assert_eq!(request[..3], [5, 1, 0]);
            let host = match request[3] {
                1 => Ipv4Addr::from(<[u8; 4]>::try_from(read_bytes(&mut stream, 4)).unwrap())
                    .to_string(),
                3 => String::from_utf8(read_counted(&mut stream)).unwrap(),
                4 => Ipv6Addr::from(<[u8; 16]>::try_from(read_bytes(&mut stream, 16)).unwrap())
                    .to_string(),
                other => panic!("address type {other}"),
            };
            let port = read_bytes(&mut stream, 2);
            let _ = asked_sender.send(Asked {
                methods,
                credentials,
                address_type: request[3],
                host,
                port: u16::from_be_bytes([port[0], port[1]]),
            });
            stream.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).unwrap();

            let mut first = [0];
            // 22 is the first byte of a TLS handshake.
            if stream.peek(&mut first).is_ok_and(|read| read == 1) &&
                first[0] != 22 &&
                let Some(head) = read_head(&mut stream)
            {
                let _ = head_sender.send(head);
                let _ = stream.write_all(reply.as_bytes());
            }
        }
    });
    (address, asked, heads)
}

/// A SOCKS5 proxy that answers each message with the next of `replies`, and then closes.
fn failing_socks(replies: &[&[u8]]) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let replies: Vec<Vec<u8>> = replies.iter().map(|reply| reply.to_vec()).collect();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut message = [0; 512];
            for reply in &replies {
                if !stream.read(&mut message).is_ok_and(|read| read > 0) {
                    break;
                }
                let _ = stream.write_all(reply);
            }
            // Read what was sent, so that closing does not reset the connection.
            let _ = stream.read(&mut message);
        }
    });
    address
}

fn next<T>(receiver: &Receiver<T>) -> T {
    receiver.recv_timeout(Duration::from_secs(10)).unwrap()
}

/// The names end in `.invalid`, which the system's resolver cannot answer: a door that asked it
/// would fail, and `localhost`, which it can answer, would arrive as an address.
#[test]
fn test_socks5_is_given_names_for_all_four_schemes() {
    for (url, host, port) in [
        ("http://destination.invalid/page", "destination.invalid", 80),
        (
            "http://destination.invalid:8001/page",
            "destination.invalid",
            8001,
        ),
        (
            "https://destination.invalid/page",
            "destination.invalid",
            443,
        ),
        (
            "https://destination.invalid:8443/page",
            "destination.invalid",
            8443,
        ),
        ("ws://destination.invalid/page", "destination.invalid", 80),
        (
            "ws://destination.invalid:8001/page",
            "destination.invalid",
            8001,
        ),
        ("wss://destination.invalid/page", "destination.invalid", 443),
        ("http://localhost:8001/page", "localhost", 8001),
        ("https://localhost/page", "localhost", 443),
        ("ws://localhost:8001/page", "localhost", 8001),
        ("wss://localhost/page", "localhost", 443),
    ] {
        for scheme in ["socks5", "socks5h"] {
            let (address, asked, heads) = fake_socks(OK);
            let config = system(&[("all_proxy", &format!("{scheme}://{address}"))]);
            if url.starts_with("ws") {
                open_websocket(config, url);
            } else {
                let response = get(config, url);
                // TLS is not answered, so only `http:` gets a response.
                assert_eq!(
                    response.get_network_error().is_none(),
                    url.starts_with("http:"),
                    "{url}: {response:?}"
                );
            }

            let asked = next(&asked);
            assert_eq!(asked.methods, [0], "{url}");
            assert_eq!(
                (asked.address_type, asked.host.as_str(), asked.port),
                (3, host, port),
                "{url}"
            );
            // The tunnel leads to the destination, which is asked for a path, not an address.
            if url.starts_with("http:") || url.starts_with("ws:") {
                let head = next(&heads);
                assert!(head.starts_with("GET /page HTTP/1.1\r\n"), "{url}: {head}");
            }
        }
    }
}

#[test]
fn test_socks5_is_given_an_address_that_was_typed_as_numbers() {
    for (url, address_type, host) in [
        ("http://192.0.2.1:8001/", 1, "192.0.2.1"),
        ("http://[2001:db8::1]:8001/", 4, "2001:db8::1"),
    ] {
        let (address, asked, _heads) = fake_socks(OK);
        get(manual(&format!("socks5://{address}"), ""), url);
        let asked = next(&asked);
        assert_eq!(
            (asked.address_type, asked.host.as_str(), asked.port),
            (address_type, host, 8001)
        );
    }
}

/// What the certificates are checked with is made anew with each configuration (XP14). On Linux
/// the system's own check fetches nothing, so the test takes the choice of a system where it does.
#[test]
fn test_a_change_of_the_proxy_takes_the_verifier_of_the_new_one() {
    let mut context = context(ProxyConfig::direct());
    let state = Arc::get_mut(&mut context.state).unwrap();
    state.verifier_for = |config| choose_verifier(config.is_direct(), true, false);

    for (config, verifier) in [
        (
            manual("127.0.0.1:1", ""),
            VerifierChoice::BuiltInAndLocalRoots,
        ),
        (ProxyConfig::direct(), VerifierChoice::Platform),
        (
            manual("socks5://127.0.0.1:1", ""),
            VerifierChoice::BuiltInAndLocalRoots,
        ),
    ] {
        let before = state.road();
        change_proxy(&[state], || config.clone(), CACertificates::Default, false);
        let road = state.road();
        assert_eq!(*road.proxy, config);
        assert_eq!(road.verifier, verifier, "{config:?}");
        assert!(!Arc::ptr_eq(&before, &road), "{config:?}");

        // The same configuration again changes nothing.
        change_proxy(&[state], || config.clone(), CACertificates::Default, false);
        assert!(Arc::ptr_eq(&road, &state.road()), "{config:?}");
    }
}

#[test]
fn test_socks5_password_of_a_variable_is_given_to_the_proxy_only() {
    let (address, asked, heads) = fake_socks(OK);
    let config = system(&[("all_proxy", &format!("socks5://user:p%40ss@{address}"))]);
    let printed = format!("{config:?}");
    assert!(
        !printed.contains("p@ss") && !printed.contains("p%40ss"),
        "{printed}"
    );

    let response = get(config, "http://destination.invalid/");
    assert!(response.get_network_error().is_none(), "{response:?}");
    let asked = next(&asked);
    assert_eq!(asked.methods, [2]);
    assert_eq!(asked.credentials, Some(("user".into(), "p@ss".into())));
    let head = next(&heads);
    assert!(
        lines_named(&head, &["proxy-authorization", "authorization"]).is_empty(),
        "{head}"
    );
}

#[test]
fn test_a_onion_name_without_a_proxy_is_refused() {
    let words = NetworkError::HttpError(
        "Nothing was sent, because an .onion name is never looked up by this computer, and only \
         a proxy can reach it."
            .into(),
    );
    let refused = Route::Refuse(Refusal::Onion);
    for host in ["abc.onion", "ABC.Onion", "www.abc.onion.", "onion"] {
        for secure in [false, true] {
            assert_eq!(
                ProxyConfig::direct().route(secure, host),
                &refused,
                "{host}"
            );
        }
    }
    for host in ["onion.invalid", "abc-onion", "abc.onion.invalid"] {
        assert_eq!(
            ProxyConfig::direct().route(true, host),
            &Route::Direct,
            "{host}"
        );
    }
    // A lookup by the system would fail with words of its own.
    for scheme in ["http", "https"] {
        let response = get(ProxyConfig::direct(), &format!("{scheme}://abc.onion/"));
        assert_eq!(response.get_network_error(), Some(&words), "{scheme}");
    }
    for url in ["ws://abc.onion/", "wss://abc.onion/"] {
        let response = open_websocket(ProxyConfig::direct(), url);
        let error = format!("{:?}", response.get_network_error());
        assert!(error.contains("Onion"), "{url}: {error}");
    }
}

#[test]
fn test_a_onion_name_goes_to_the_proxy_whatever_the_exceptions_say() {
    let (proxy_address, heads) = fake_proxy(&[OK]);
    let config = manual(&proxy_address, "onion, abc.onion");
    assert_eq!(
        config.route(false, "abc.onion"),
        &proxy(&format!("http://{proxy_address}"))
    );
    get(config, "http://abc.onion/");
    let head = heads.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(head.starts_with("GET http://abc.onion/ "), "{head}");
}

/// The system looks up the proxy's own host, so it must not be such a name either.
#[test]
fn test_a_proxy_at_a_onion_name_is_refused() {
    for url in ["http://abc.onion:3128", "socks5://abc.onion"] {
        assert_eq!(
            routes(&manual(url, "")),
            both(Route::Refuse(Refusal::Onion)),
            "{url}"
        );
    }
}

#[test]
fn test_a_file_of_another_computer_is_refused_while_not_direct() {
    let words = NetworkError::HttpError(
        "Nothing was sent, because a file on another computer cannot be opened while a proxy is \
         set."
            .into(),
    );
    let not_direct = [
        manual("127.0.0.1:1", ""),
        // An exception does not make the connection direct.
        manual("127.0.0.1:1", "server.invalid"),
        system(&[("https_proxy", "127.0.0.1:1")]),
        system(&[("http_proxy", "127.0.0.1:1")]),
        ProxyConfig::new("refuse", "", "", |_| None),
    ];
    for config in not_direct {
        assert!(!config.is_direct(), "{config:?}");
        for url in [
            "file://server.invalid/share/a.txt",
            "file://192.0.2.1/a.txt",
        ] {
            let response = get(config.clone(), url);
            assert_eq!(
                response.get_network_error(),
                Some(&words),
                "{config:?} {url}"
            );
        }
        // A file of this computer is not refused. It does not exist, which is another error.
        let response = get(config.clone(), "file:///no/such/file");
        assert_ne!(response.get_network_error(), Some(&words), "{config:?}");
    }
    assert!(ProxyConfig::direct().is_direct());
    let response = get(ProxyConfig::direct(), "file://server.invalid/share/a.txt");
    assert_ne!(response.get_network_error(), Some(&words));
}

/// A proxy that takes the connection and then says nothing, or stops after `replies`.
fn silent_proxy(replies: &'static [&'static [u8]]) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut message = [0; 512];
            for reply in replies {
                let _ = stream.read(&mut message);
                let _ = stream.write_all(reply);
            }
            held.push(stream);
        }
    });
    address
}

#[test]
fn test_a_silent_proxy_fails_the_request_after_the_time_limit() {
    let words = NetworkError::HttpError(
        "Nothing was sent, because the proxy did not answer in time.".into(),
    );
    let (port, reached) = trap();
    let proxies = [
        // `CONNECT`: no answer, and half of one.
        silent_proxy(&[]),
        silent_proxy(&[b"HTTP/1.1 200 "]),
        // SOCKS5: silent at the greeting, and at the request.
        format!("socks5://{}", silent_proxy(&[])),
        format!("socks5://{}", silent_proxy(&[&[5, 0]])),
    ];
    for address in proxies {
        let config = manual(&address, "").with_handshake_limit(Duration::from_millis(500));
        let response = get(config.clone(), &format!("https://127.0.0.1:{port}/"));
        assert_eq!(response.get_network_error(), Some(&words), "{address}");
        let response = open_websocket(config, &format!("ws://127.0.0.1:{port}/"));
        assert!(response.get_network_error().is_some(), "{address}");
    }
    assert_eq!(reached.load(Ordering::SeqCst), 0);
}

#[test]
fn test_a_socks5_proxy_that_rejects_the_password_is_named() {
    let (port, reached) = trap();
    // Asks for a user name and password, and then says no.
    let address = failing_socks(&[&[5, 2], &[1, 1]]);
    let config = system(&[("all_proxy", &format!("socks5://user:wrong@{address}"))]);
    for scheme in ["http", "https"] {
        let response = get(config.clone(), &format!("{scheme}://127.0.0.1:{port}/"));
        assert_eq!(
            response.get_network_error(),
            Some(&NetworkError::HttpError(
                "Nothing was sent, because the proxy did not accept the user name and password."
                    .into()
            )),
            "{scheme}"
        );
    }
    assert_eq!(reached.load(Ordering::SeqCst), 0);
}

/// A redirect takes the request away from the proxy that was given the password: to a destination
/// that is reached directly.
#[test]
fn test_the_password_is_not_carried_from_the_proxy_to_a_direct_destination() {
    let (site, site_heads) = fake_proxy(&[OK]);
    let redirect: &'static str = format!(
        "HTTP/1.1 302 Found\r\nLocation: http://{site}/next\r\nContent-Length: 0\r\n\
         Connection: close\r\n\r\n"
    )
    .leak();
    let (address, proxy_heads) = fake_proxy(vec![redirect].leak());
    let proxy = format!("http://user:secret@{address}");
    let response = get(
        system(&[("http_proxy", &proxy), ("no_proxy", "127.0.0.1")]),
        "http://destination.invalid/",
    );
    assert!(response.get_network_error().is_none(), "{response:?}");

    let first = proxy_heads.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(
        !lines_named(&first, &["proxy-authorization"]).is_empty(),
        "{first}"
    );
    let next = site_heads.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(next.starts_with("GET /next "), "{next}");
    assert!(
        lines_named(&next, &["proxy-authorization", "authorization"]).is_empty(),
        "{next}"
    );
}

/// From `http:`, which the proxy forwards, to `https:`, where what the request says is read by
/// the destination and not by the proxy.
#[test]
fn test_the_password_is_not_carried_from_http_to_https() {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let noted = sent.clone();
    let (server, url) = make_ssl_server(
        move |request: HyperRequest<Incoming>,
              _: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            noted.lock().push(request.headers().clone());
        },
    );
    let port = url.url().port().unwrap();
    let redirect: &'static str = format!(
        "HTTP/1.1 302 Found\r\nLocation: https://localhost:{port}/next\r\nContent-Length: 0\r\n\
         Connection: close\r\n\r\n"
    )
    .leak();
    let (address, proxy_heads) = fake_proxy(vec![redirect].leak());
    let plain = format!("http://user:secret@{address}");
    let secure = format!("http://user:secret@{}", tunnel_to(port));
    let mut context = context(system(&[("http_proxy", &plain), ("https_proxy", &secure)]));
    let state = Arc::get_mut(&mut context.state).unwrap();
    for certificate in server.certificates.iter().flatten() {
        state.override_manager.add_override(certificate);
    }
    let url = ServoUrl::parse("http://destination.invalid/").unwrap();
    let request = RequestBuilder::new(
        None,
        UrlWithBlobClaim::from_url_without_having_claimed_blob(url),
        Referrer::NoReferrer,
    )
    .origin(mock_origin())
    .policy_container(Default::default())
    .build();
    let response = fetch_with_context(request, &mut context);
    server.close();
    assert!(response.get_network_error().is_none(), "{response:?}");

    let first = proxy_heads.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(
        !lines_named(&first, &["proxy-authorization"]).is_empty(),
        "{first}"
    );
    let sent = sent.lock();
    assert_eq!(sent.len(), 1);
    assert!(
        !sent[0].contains_key(http::header::PROXY_AUTHORIZATION),
        "{sent:?}"
    );
    assert!(
        !sent[0].contains_key(http::header::AUTHORIZATION),
        "{sent:?}"
    );
}

/// The password is for the proxy: a WebSocket that goes past it directly does not say it.
#[test]
fn test_the_password_is_not_in_the_handshake_of_a_direct_websocket() {
    let (site, heads) = fake_proxy(&["HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n"]);
    let dead = format!("http://user:secret@{}", nothing_listens());
    open_websocket(
        system(&[("all_proxy", &dead), ("no_proxy", "127.0.0.1")]),
        &format!("ws://{site}/chat"),
    );
    let head = heads.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(head.starts_with("GET /chat "), "{head}");
    assert!(
        lines_named(&head, &["proxy-authorization", "authorization"]).is_empty(),
        "{head}"
    );
}

/// The password that the proxies of these tests want.
const SECRET: &str = "s3cret-Pa55-of-the-proxy";

/// A password that they refuse.
const REFUSED: &str = "refused-Pa55-of-the-proxy";

/// `name` and `password`, as `Proxy-Authorization` carries them.
fn basic(password: &str) -> String {
    STANDARD.encode(format!("name:{password}"))
}

fn secret_basic() -> String {
    basic(SECRET)
}

/// Whether `words` hold a password of these tests, as it is typed or as it is sent.
fn tells(words: &str) -> bool {
    [SECRET, REFUSED]
        .iter()
        .any(|password| words.contains(password) || words.contains(&basic(password)))
}

/// An HTTP proxy that wants `name` and [`SECRET`] of every request, forwarded or `CONNECT`. It
/// answers a forwarded request with 200 itself and opens a tunnel to `site` on this computer.
/// It reports every request head.
fn picky_proxy(site: u16) -> (String, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let (sender, heads) = channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut from_browser = stream.unwrap();
            let sender = sender.clone();
            std::thread::spawn(move || {
                let Some(head) = read_head(&mut from_browser) else {
                    return;
                };
                let _ = sender.send(head.clone());
                if !head.contains(&secret_basic()) {
                    let _ = from_browser.write_all(
                        b"HTTP/1.1 407 Proxy Authentication Required\r\n\
                          Proxy-Authenticate: Basic\r\nContent-Length: 0\r\n\
                          Connection: close\r\n\r\n",
                    );
                } else if head.starts_with("CONNECT ") {
                    let mut to_site = TcpStream::connect(("localhost", site)).unwrap();
                    from_browser.write_all(TUNNEL.as_bytes()).unwrap();
                    let mut from_site = to_site.try_clone().unwrap();
                    let mut to_browser = from_browser.try_clone().unwrap();
                    std::thread::spawn(move || std::io::copy(&mut from_browser, &mut to_site));
                    std::io::copy(&mut from_site, &mut to_browser).ok();
                } else {
                    let _ = from_browser.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nCache-Control: no-store\r\n\
                          Connection: close\r\n\r\nok",
                    );
                }
            });
        }
    });
    (address, heads)
}

/// Has the questions for a password of `context` answered with `passwords`, one each, and no
/// answer when they are used up. Reports of each question whether it is the proxy's, and the
/// address that it shows.
fn answering(
    context: &mut FetchContext,
    passwords: &'static [Option<&'static str>],
) -> Receiver<(bool, String)> {
    let (embedder_proxy, messages) = create_generic_embedder_proxy_and_receiver();
    Arc::get_mut(&mut context.state).unwrap().embedder_proxy = embedder_proxy;
    let (sender, questions) = channel();
    std::thread::spawn(move || {
        let mut passwords = passwords.iter();
        while let Ok(message) = messages.recv() {
            if let NetToEmbedderMsg::RequestAuthentication(_, url, for_proxy, responder) = message {
                let _ = sender.send((for_proxy, url.to_string()));
                let answer = passwords.next().copied().flatten();
                let _ = responder.send(answer.map(|password| AuthenticationResponse {
                    username: "name".into(),
                    password: password.into(),
                }));
            }
        }
    });
    questions
}

/// A request of a web view, by a navigation or not.
fn ask_for(context: &mut FetchContext, url: &str, navigation: bool) -> Response {
    let url = ServoUrl::parse(url).unwrap();
    let mut request = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::from_url_without_having_claimed_blob(url),
        Referrer::NoReferrer,
    )
    .destination(if navigation {
        Destination::Document
    } else {
        Destination::Image
    })
    .mode(if navigation {
        RequestMode::Navigate
    } else {
        RequestMode::NoCors
    })
    .origin(mock_origin())
    .pipeline_id(Some(TEST_PIPELINE_ID))
    .policy_container(Default::default())
    .build();
    request.traversable_for_user_prompts =
        TraversableForUserPrompts::TraversableNavigable(Default::default());
    fetch_with_context(request, context)
}

fn served(response: &Response) -> bool {
    response.get_network_error().is_none() &&
        response.actual_response().status == http::StatusCode::OK
}

/// The proxy's own 407 asks for the password, to a request that it forwards and to `CONNECT`,
/// and the request goes again. The next one is sent with it, and nobody is asked twice.
#[test]
fn test_a_407_of_the_proxy_asks_for_the_password() {
    for scheme in ["http", "https"] {
        let handler =
            |_: HyperRequest<Incoming>, _: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {};
        let (server, url) = make_ssl_server(handler);
        let site = url.url().port().unwrap();
        let (address, heads) = picky_proxy(site);
        let mut context = context(manual(&format!("http://name@{address}"), ""));
        for certificate in server.certificates.iter().flatten() {
            context.state.override_manager.add_override(certificate);
        }
        let questions = answering(&mut context, &[Some(SECRET)]);
        let url = format!("{scheme}://localhost:{site}/");

        let response = ask_for(&mut context, &url, true);
        assert!(served(&response), "{scheme}: {response:?}");
        assert_eq!(
            questions.try_iter().collect::<Vec<_>>(),
            [(true, format!("http://name@{address}/"))],
            "{scheme}"
        );
        let sent: Vec<String> = heads.try_iter().collect();
        assert_eq!(sent.len(), 2, "{scheme}: {sent:?}");
        assert!(
            !sent[0].contains("Proxy-Authorization"),
            "{scheme}: {sent:?}"
        );

        let response = ask_for(&mut context, &url, true);
        assert!(served(&response), "{scheme}: {response:?}");
        assert_eq!(questions.try_iter().count(), 0, "{scheme}");
        assert!(
            context.state.auth_cache.read().entries.is_empty(),
            "{scheme}"
        );
        server.close();
    }
}

#[test]
fn test_a_password_that_the_proxy_refuses_is_asked_for_again() {
    let (address, _heads) = picky_proxy(1);
    let mut context = context(manual(&format!("http://name@{address}"), ""));
    let questions = answering(&mut context, &[Some("wrong"), Some(SECRET)]);
    let response = ask_for(&mut context, "http://destination.invalid/", true);
    assert!(served(&response), "{response:?}");
    assert_eq!(questions.try_iter().count(), 2);
}

#[test]
fn test_after_no_answer_only_a_navigation_asks_again() {
    let (address, _heads) = picky_proxy(1);
    let mut context = context(manual(&format!("http://name@{address}"), ""));
    let questions = answering(&mut context, &[None, Some(SECRET)]);
    let url = "http://destination.invalid/";

    assert!(
        ask_for(&mut context, url, false)
            .get_network_error()
            .is_some()
    );
    assert_eq!(questions.try_iter().count(), 1);
    assert!(
        ask_for(&mut context, url, false)
            .get_network_error()
            .is_some()
    );
    assert_eq!(questions.try_iter().count(), 0);
    let response = ask_for(&mut context, url, true);
    assert!(served(&response), "{response:?}");
    assert_eq!(questions.try_iter().count(), 1);
}

#[test]
fn test_a_password_that_is_written_is_never_asked_for() {
    let (address, _heads) = picky_proxy(1);
    let mut context = context(system(&[(
        "all_proxy",
        &format!("http://name:old@{address}"),
    )]));
    let questions = answering(&mut context, &[Some(SECRET)]);
    let response = ask_for(&mut context, "http://destination.invalid/", true);
    assert!(response.get_network_error().is_some(), "{response:?}");
    assert_eq!(questions.try_iter().count(), 0);
}

/// An HTTP proxy that gives the next of `replies` to each request, one request to a
/// connection, and reports every request head.
fn proxy_in_turn(replies: &'static [&'static str]) -> (String, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let (sender, heads) = channel();
    std::thread::spawn(move || {
        for (stream, reply) in listener.incoming().zip(replies) {
            let mut stream = stream.unwrap();
            let Some(head) = read_head(&mut stream) else {
                return;
            };
            let _ = sender.send(head);
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    (address, heads)
}

const SERVED: &str = "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nCache-Control: no-store\r\n\
                      Connection: close\r\n\r\n";

const WANTS_PASSWORD: &str = "HTTP/1.1 407 Proxy Authentication Required\r\n\
                              Proxy-Authenticate: Basic\r\nContent-Length: 0\r\n\
                              Connection: close\r\n\r\n";

/// A proxy that lets some sites through without a password still asks for it: what it served
/// without one says nothing about the next 407.
#[test]
fn test_a_407_after_a_request_served_without_a_password_asks() {
    let (address, heads) = proxy_in_turn(&[SERVED, WANTS_PASSWORD, SERVED]);
    let mut context = context(manual(&format!("http://name@{address}"), ""));
    let questions = answering(&mut context, &[Some(SECRET)]);
    let url = "http://destination.invalid/";
    assert!(served(&ask_for(&mut context, url, true)));
    assert_eq!(questions.try_iter().count(), 0);
    let response = ask_for(&mut context, url, true);
    assert!(served(&response), "{response:?}");
    assert_eq!(questions.try_iter().count(), 1);
    let sent: Vec<String> = heads.try_iter().collect();
    assert_eq!(sent.len(), 3, "{sent:?}");
    assert!(sent[2].contains(&secret_basic()), "{sent:?}");
}

/// A proxy that has forwarded a request with the given password wants no other one: a 407 that
/// comes later is taken for the site's.
#[test]
fn test_a_later_407_through_a_proxy_that_served_asks_nothing() {
    let (address, _heads) = proxy_in_turn(&[WANTS_PASSWORD, SERVED, WANTS_PASSWORD]);
    let mut context = context(manual(&format!("http://name@{address}"), ""));
    let questions = answering(&mut context, &[Some(SECRET)]);
    let url = "http://destination.invalid/";
    assert!(served(&ask_for(&mut context, url, true)));
    assert_eq!(questions.try_iter().count(), 1);
    assert!(
        ask_for(&mut context, url, true)
            .get_network_error()
            .is_some()
    );
    assert_eq!(questions.try_iter().count(), 0);
}

/// A SOCKS5 proxy that wants `name` and [`SECRET`], and answers what comes through it itself.
fn picky_socks() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            assert_eq!(read_bytes(&mut stream, 1), [5]);
            if !read_counted(&mut stream).contains(&2) {
                stream.write_all(&[5, 0xff]).unwrap();
                continue;
            }
            stream.write_all(&[5, 2]).unwrap();
            assert_eq!(read_bytes(&mut stream, 1), [1]);
            let user = read_counted(&mut stream);
            let password = read_counted(&mut stream);
            if user != b"name" || password != SECRET.as_bytes() {
                stream.write_all(&[1, 1]).unwrap();
                continue;
            }
            stream.write_all(&[1, 0]).unwrap();
            assert_eq!(read_bytes(&mut stream, 4), [5, 1, 0, 3]);
            read_counted(&mut stream);
            read_bytes(&mut stream, 2);
            stream.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).unwrap();
            read_head(&mut stream).unwrap();
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .unwrap();
        }
    });
    address
}

#[test]
fn test_a_socks5_proxy_is_asked_for_the_password() {
    let address = picky_socks();
    let mut context = context(manual(&format!("socks5://name@{address}"), ""));
    let questions = answering(&mut context, &[Some("wrong"), Some(SECRET)]);
    let response = ask_for(&mut context, "http://destination.invalid/", true);
    assert!(served(&response), "{response:?}");
    assert_eq!(questions.try_iter().count(), 2);
}

/// Every record of the log that holds the password, and how many records there were.
struct Log {
    records: AtomicUsize,
    telling: Mutex<Vec<String>>,
}

impl log::Log for Log {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        self.records.fetch_add(1, Ordering::SeqCst);
        let line = record.args().to_string();
        if tells(&line) {
            self.telling.lock().push(line);
        }
    }

    fn flush(&self) {}
}

/// The password is in no log, developer tool or answer to a page, and not among the sign-ins to
/// servers, which are written to a file (XP9): forwarded, through `CONNECT` and over SOCKS5,
/// accepted and refused. All that a content process is sent of a load (`FetchResponseMsg`) is
/// made from the `Response`. One test, because a process has one logger.
#[test]
fn test_the_answered_password_is_told_to_the_proxy_alone() {
    static LOG: Log = Log {
        records: AtomicUsize::new(0),
        telling: Mutex::new(Vec::new()),
    };
    log::set_logger(&LOG).unwrap();
    log::set_max_level(log::LevelFilter::Trace);

    let handler =
        |_: HyperRequest<Incoming>, _: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {};
    let (server, url) = make_ssl_server(handler);
    let site = url.url().port().unwrap();
    let (address, heads) = picky_proxy(site);
    let forwarding = format!("http://name@{address}");
    let socks = format!("socks5://name@{}", picky_socks());
    let plain = "http://destination.invalid/".to_owned();
    let secure = format!("https://localhost:{site}/");

    for (case, proxy, url) in [
        ("forwarded", &forwarding, &plain),
        ("CONNECT", &forwarding, &secure),
        ("SOCKS5", &socks, &plain),
    ] {
        // Each answer, and how often the person is asked: a refused password asks again.
        let answers: [(&'static [Option<&'static str>], usize); 2] =
            [(&[Some(SECRET)], 1), (&[Some(REFUSED)], 2)];
        for (passwords, asked) in answers {
            let mut context = context(manual(proxy, ""));
            for certificate in server.certificates.iter().flatten() {
                context.state.override_manager.add_override(certificate);
            }
            let (devtools, tools) = crossbeam_channel::unbounded();
            context.devtools_chan = Some(devtools);
            let questions = answering(&mut context, passwords);
            let response = ask_for(&mut context, url, true);
            assert_eq!(served(&response), asked == 1, "{case}: {response:?}");
            assert_eq!(questions.try_iter().count(), asked, "{case}");

            let told: Vec<String> = tools
                .try_iter()
                .map(|message| format!("{message:?}"))
                .collect();
            assert!(asked == 2 || !told.is_empty(), "{case}");
            for words in told.iter().chain([
                &format!("{response:?}"),
                &format!("{:?}", context.state.road().proxy),
            ]) {
                assert!(!tells(words), "{case}: {words}");
            }
            assert!(context.state.auth_cache.read().entries.is_empty(), "{case}");
        }
    }
    // Both were sent, so that the checks look for something that was there.
    let sent: Vec<String> = heads.try_iter().collect();
    for password in [SECRET, REFUSED] {
        assert!(sent.iter().any(|head| head.contains(&basic(password))));
    }
    assert!(LOG.records.load(Ordering::SeqCst) > 0);
    assert_eq!(*LOG.telling.lock(), Vec::<String>::new());
    server.close();
}
