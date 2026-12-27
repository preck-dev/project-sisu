// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of the proxy's password (issue #589, rule XP9 of `docs/design/proxy.md`): what
//! the engine tells the window of a load that the proxy refuses, and which proxy is given what
//! was typed. A tab has loaded a page, a proxy that wants a password is then set, and another
//! address is loaded: the failure and the question are both there. A password that was typed
//! for another proxy is not given to this one, a wrong one is refused, and the right one loads
//! the page. A change of the proxy takes the question away.
//!
//! Only one engine can be made in a process, so this is one test that goes through the steps in
//! order.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

#[path = "support/processes.rs"]
mod processes;

use dpi::PhysicalSize;
use preck_shell::engine::Engine;
use preck_shell::page::{PageState, Secret};
use preck_shell::settings::proxy::Preferences;
use url::Url;

/// How long one step may take.
const STEP: Duration = Duration::from_secs(30);

/// `ana:right` and `ana:wrong`, as `Proxy-Authorization` carries them.
const RIGHT: &str = "Basic YW5hOnJpZ2h0";
const WRONG: &str = "Basic YW5hOndyb25n";

/// An address whose site wants a sign-in of the kind that only a proxy may ask for.
const SITE_ASKS: &str = "http://site-asks.invalid/";

/// Answers one request with a page of this title. With `wants`, it is a proxy that answers 407
/// unless the request carries that login, and reports every login that it is sent. To a request
/// for `SITE_ASKS` it passes on the site's own 407, whatever the login.
fn answer(stream: TcpStream, title: &str, wants: Option<(&str, Sender<String>)>) {
    let mut reader = BufReader::new(stream.try_clone().expect("a second handle"));
    let mut login = None;
    let mut site_asks = false;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        site_asks |= line.starts_with("GET ") && line.contains(SITE_ASKS);
        if line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') &&
            name.eq_ignore_ascii_case("proxy-authorization")
        {
            login = Some(value.trim().to_owned());
        }
    }
    let mut status = "200 OK";
    if let Some((wanted, sent)) = wants {
        if let Some(login) = &login {
            let _ = sent.send(login.clone());
        }
        if login.as_deref() != Some(wanted) || site_asks {
            status = "407 Proxy Authentication Required\r\nProxy-Authenticate: Basic";
        }
    }
    let body = format!("<!doctype html><title>{title}</title><p>{title}</p>");
    let mut stream = stream;
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// Lets the engine work until `done` holds for the page, and returns the page.
fn until(engine: &Engine, what: &str, mut done: impl FnMut(&PageState) -> bool) -> PageState {
    let started = Instant::now();
    while started.elapsed() < STEP {
        engine.spin();
        let _ = engine.take_frame();
        let page = engine.page();
        assert!(page.crashed.is_none(), "{what}: {:?}", page.crashed);
        if done(&page) {
            return page;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("{what}: not within {STEP:?}: {:?}", engine.page());
}

/// Waits for one more load than `before` had, which failed, with the question beside it.
fn refused(engine: &Engine, what: &str, before: u64) -> PageState {
    until(engine, what, |page| {
        page.loads > before && page.failure.is_some() && page.proxy_asks.is_some()
    })
}

#[test]
fn the_proxys_refusal_asks_and_only_that_proxy_is_given_the_password() {
    let site = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
    let plain = format!("http://127.0.0.1:{}/", site.local_addr().unwrap().port());
    thread::spawn(move || {
        for stream in site.incoming().flatten() {
            thread::spawn(move || answer(stream, "a plain page", None));
        }
    });
    let proxy = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
    let proxy_address = proxy.local_addr().unwrap();
    let (sender, logins) = channel();
    thread::spawn(move || {
        for stream in proxy.incoming().flatten() {
            let sender = sender.clone();
            thread::spawn(move || answer(stream, "through the proxy", Some((RIGHT, sender))));
        }
    });

    processes::as_asked();
    let engine = Engine::new(
        || {},
        PhysicalSize::new(800, 600),
        1.0,
        Url::parse(&plain).unwrap(),
    )
    .expect("the engine starts");
    let page = until(&engine, "the plain page", |page| {
        page.loaded && page.title.as_deref() == Some("a plain page")
    });
    assert_eq!(page.proxy_asks, None);

    engine.set_proxy(&Preferences {
        mode: "manual",
        url: format!("http://ana@{proxy_address}"),
        bypass: String::new(),
    });
    let before = engine.page().loads;
    engine.load(Url::parse("http://destination.invalid/").unwrap());
    let page = refused(&engine, "the load that the proxy refuses", before);
    let asks = page.proxy_asks.unwrap();
    assert_eq!(asks.user, "ana");
    assert!(!asks.refused);

    // What was typed for another proxy stays here.
    let other = Url::parse("http://ana@proxy.invalid:3128/").unwrap();
    engine.use_proxy_password(other, Secret("right".to_owned()));
    engine.reload();
    let page = refused(&engine, "another proxy's password", page.loads);
    assert_eq!(logins.try_iter().collect::<Vec<_>>(), Vec::<String>::new());
    assert!(!page.proxy_asks.unwrap().refused);

    engine.use_proxy_password(asks.proxy.clone(), Secret("wrong".to_owned()));
    engine.reload();
    let page = until(&engine, "a wrong password", |now| {
        now.loads > page.loads &&
            now.failure.is_some() &&
            now.proxy_asks.as_ref().is_some_and(|asks| asks.refused)
    });
    assert_eq!(logins.try_iter().collect::<Vec<_>>(), [WRONG]);

    engine.use_proxy_password(asks.proxy, Secret("right".to_owned()));
    engine.reload();
    until(&engine, "the right password", |now| {
        now.loads > page.loads &&
            now.loaded &&
            now.failure.is_none() &&
            now.title.as_deref() == Some("through the proxy")
    });
    assert!(logins.try_iter().any(|login| login == RIGHT));
    assert_eq!(engine.page().proxy_asks, None);

    // The proxy took the login: a 407 that it passes on now is the site's and asks nothing.
    let before = engine.page().loads;
    engine.load(Url::parse(SITE_ASKS).unwrap());
    let page = until(&engine, "a site's own 407", |now| {
        now.loads > before && now.failure.is_some()
    });
    assert!(
        page.failure.unwrap().reason.contains("The proxy asks for"),
        "the failure of a forwarded 407"
    );
    assert_eq!(page.proxy_asks, None);
    assert!(logins.try_iter().any(|login| login == RIGHT));

    // Another user has no password yet, so there is a question for the change below to take.
    engine.set_proxy(&Preferences {
        mode: "manual",
        url: format!("http://bob@{proxy_address}"),
        bypass: String::new(),
    });
    let before = engine.page().loads;
    engine.load(Url::parse("http://destination.invalid/").unwrap());
    refused(&engine, "another user of the proxy", before);

    engine.set_proxy(&Preferences {
        mode: "direct",
        url: String::new(),
        bypass: String::new(),
    });
    assert_eq!(engine.page().proxy_asks, None);
}
