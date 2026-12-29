// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of the broken-site flow's engine side (issue #291, sections 5, 6 and 16 of
//! `docs/design/ux/broken-site.md`): what the engine tells the window of a load that failed, and
//! of an address that a page sent the tab to and that the browser cannot open.
//!
//! The engine does not say that a load failed: it shows a page of its own and reports that the
//! load completed. The window reads that page (`PageState::failure`). This test loads, in one
//! engine and one after the other:
//!
//! 1. a plain `http:` page from a server on the loopback address: no failure;
//! 2. a host that cannot be found: the engine's error page, whose words say nothing of a kind, so
//!    the window's page is "unknown" (rule NP7);
//! 3. a connection that is refused: the same;
//! 4. a secure address whose certificate has expired, from a TLS server on the loopback address:
//!    the engine's page for a certificate that was not accepted, and nothing of the site's page
//!    was shown (the server never read a request);
//!    4a and 4b are the same from a server that resets connections during the handshake, once
//!    and always (issue #506);
//!    4c to 4e are a reload of a failed page, and Back to one from a failed page and from a
//!    page that loaded (issue #1306);
//!    4f is a reload of a failed page whose answer now comes slowly (issue #1620);
//! 5. the plain page again: the failure is gone;
//! 6. a page with two links: one to a `mailto:` address, which is refused, so that the tab stays
//!    where it is and the window can say so, and one to a page of the same server, which loads.
//! 10. the window's page for a failure stays while an answer is held back (issue #1467): after
//!     another address, with Stop, with a new document that has no body yet, and after Reload.
//!     Back and Forward from it lead to a page, and it goes.
//!
//! Only one engine can be made in a process, so this is one test that goes through the steps in
//! order.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

#[path = "support/processes.rs"]
mod processes;

use dpi::PhysicalSize;
use preck_shell::broken::failure::{self, Facts, Kind};
use preck_shell::broken::memory::Memory;
use preck_shell::engine::{Engine, PageButton};
use preck_shell::notice::{State, Which, screen_for};
use preck_shell::page::{LoadFailureKind, PageState};
use preck_shell::site::{Connection, Tls};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::{ServerConfig, ServerConnection, Stream};
use socket2::{Domain, Socket, Type};
use url::Url;

/// How long one step may take. The whole test has to finish within about a minute.
const STEP: Duration = Duration::from_secs(30);

/// While set, the server does not answer for `/slow` and `/flaky`, and keeps back the body of
/// `/head`.
static HOLD: AtomicBool = AtomicBool::new(false);
/// Whether `/flaky` was asked for: its first answer is not HTTP.
static FLAKY_ASKED: AtomicBool = AtomicBool::new(false);

fn wait_while_held() {
    let started = Instant::now();
    while HOLD.load(Ordering::SeqCst) && started.elapsed() < STEP {
        thread::sleep(Duration::from_millis(10));
    }
}

/// The plain server: a page, a page with two links, and the page that one link leads to.
fn serve(listener: TcpListener) {
    for stream in listener.incoming().flatten() {
        thread::spawn(move || answer(stream));
    }
}

fn answer(mut stream: TcpStream) {
    let mut reader = BufReader::new(stream.try_clone().expect("a second handle"));
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    let path = request_line.split_whitespace().nth(1).unwrap_or("/");
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
    }
    if path == "/flaky" && !FLAKY_ASKED.swap(true, Ordering::SeqCst) {
        let _ = stream.write_all(b"this is not HTTP\r\n\r\n");
        return;
    }
    // A head that is long enough for the engine to make the document, and no body yet.
    if path == "/head" {
        let head = format!(
            "<!doctype html><html><head><title>head first</title>{}",
            "<meta name=part content=part>".repeat(1000)
        );
        let body = "</head><body><p>the body</p></body></html>";
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{head}",
            head.len() + body.len()
        );
        let _ = stream.flush();
        wait_while_held();
        let _ = stream.write_all(body.as_bytes());
        return;
    }
    if path == "/slow" || path == "/flaky" {
        wait_while_held();
    }
    let (status, body) = match path {
        "/slow" | "/flaky" => (
            "200 OK",
            "<!doctype html><html><head><title>came late</title></head>\
             <body><p>came late</p></body></html>",
        ),
        // A page of which only the first part comes, long enough for the engine to show it.
        "/held" => {
            let part = format!(
                "<!doctype html><title>held</title><body><p>{}</p>",
                "part ".repeat(1000)
            );
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{part}",
                part.len() + 1
            );
            thread::sleep(STEP * 4);
            return;
        },
        "/" => (
            "200 OK",
            "<!doctype html><html><head><title>a plain page</title></head>\
             <body><p>a plain page</p></body></html>",
        ),
        // Two links that fill the top of the page, one above the other: the first starts at
        // 8 px (the body's margin) and is 100 px high, the second follows it.
        "/links" => (
            "200 OK",
            "<!doctype html><html><head><title>two links</title></head><body>\
             <a id=a href=\"mailto:ana@example.org\" \
              style=\"display:block;width:300px;height:100px\">mail</a>\
             <a id=b href=\"/next\" \
              style=\"display:block;width:300px;height:100px\">next</a>\
             </body></html>",
        ),
        // A page with a frame, and the frame's page, which has a link to a `mailto:` address that
        // fills its top: a part of a page that asks for such an address shows nothing (NM8).
        "/framed" => (
            "200 OK",
            "<!doctype html><html><head><title>a framed page</title></head><body style=\"margin:0\">\
             <iframe src=\"/inner\" style=\"border:0;display:block;width:400px;height:300px\">\
             </iframe></body></html>",
        ),
        "/inner" => (
            "200 OK",
            "<!doctype html><html><head><title>the frame</title></head><body style=\"margin:0\">\
             <a id=c href=\"mailto:ana@example.org\" \
              style=\"display:block;width:300px;height:200px\">mail</a></body></html>",
        ),
        "/next" => (
            "200 OK",
            "<!doctype html><html><head><title>the next page</title></head>\
             <body><p>the next page</p></body></html>",
        ),
        _ => ("404 Not Found", ""),
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// The TLS server: its certificate expired in January 2020 (`pages/localhost-cert.pem`). If a
/// client got as far as asking for a page, it is counted in `served` and given a body that the
/// test looks for.
const SECRET_BODY: &str = "the body of a page behind a certificate that has expired";

fn serve_tls(listener: TcpListener, served: Arc<AtomicUsize>) {
    let directory = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/pages");
    let certificates: Vec<CertificateDer<'static>> =
        CertificateDer::pem_file_iter(format!("{directory}/localhost-cert.pem"))
            .expect("the certificate file")
            .collect::<Result<_, _>>()
            .expect("the certificate");
    let key = PrivateKeyDer::from_pem_file(format!("{directory}/localhost-key.pem"))
        .expect("the key file");
    let config = ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .expect("protocol versions")
    .with_no_client_auth()
    .with_single_cert(certificates, key)
    .expect("a certificate and a key that belong together");
    let config = Arc::new(config);
    for tcp in listener.incoming().flatten() {
        let config = Arc::clone(&config);
        let served = Arc::clone(&served);
        thread::spawn(move || answer_tls(tcp, config, served));
    }
}

fn answer_tls(mut tcp: TcpStream, config: Arc<ServerConfig>, served: Arc<AtomicUsize>) {
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(10)));
    let Ok(mut connection) = ServerConnection::new(config) else {
        return;
    };
    let mut stream = Stream::new(&mut connection, &mut tcp);
    // Reading finishes the handshake. It fails when the client turns the certificate down.
    let mut request = [0_u8; 4096];
    if stream.read(&mut request).unwrap_or(0) == 0 {
        return;
    }
    served.fetch_add(1, Ordering::SeqCst);
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{SECRET_BODY}",
        SECRET_BODY.len()
    );
    let _ = stream.flush();
}

/// A TLS server that resets the first `resets` connections it gets, with the client's hello
/// unread, and treats every later one as [`serve_tls`] does.
fn serve_resetting(listener: TcpListener, resets: usize, served: Arc<AtomicUsize>) {
    let inner = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
    let inner_address = inner.local_addr().unwrap();
    thread::spawn(move || serve_tls(inner, served));
    for (n, client) in listener.incoming().flatten().enumerate() {
        if n < resets {
            let _ = client.peek(&mut [0]);
            continue;
        }
        thread::spawn(move || {
            let server = TcpStream::connect(inner_address).expect("the TLS server");
            let mut up = (client.try_clone().unwrap(), server.try_clone().unwrap());
            let up = thread::spawn(move || {
                let _ = std::io::copy(&mut up.0, &mut up.1);
                let _ = up.1.shutdown(Shutdown::Write);
            });
            let (mut server, mut client) = (server, client);
            let _ = std::io::copy(&mut server, &mut client);
            let _ = client.shutdown(Shutdown::Write);
            let _ = up.join();
        });
    }
}

/// An address whose server is [`serve_resetting`].
fn resetting_address(resets: usize, served: &Arc<AtomicUsize>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
    let port = listener.local_addr().unwrap().port();
    let served = Arc::clone(served);
    thread::spawn(move || serve_resetting(listener, resets, served));
    format!("https://127.0.0.1:{port}/")
}

/// A port on the loopback address where nobody is, for as long as the socket lives: it is bound
/// and never listens, so a connection is refused, and no server that asks for a free port is
/// given it (issue #2295).
fn nobody_there() -> (Socket, u16) {
    let socket = Socket::new(Domain::IPV4, Type::STREAM, None).expect("a socket");
    socket
        .bind(&SocketAddr::from(([127, 0, 0, 1], 0)).into())
        .expect("a port on the loopback address");
    let address = socket.local_addr().expect("an address").as_socket();
    (socket, address.expect("an internet address").port())
}

/// A server that closes every connection without an answer until `up` is set. From then on it
/// sends the head of an answer and the start of a page, with no `<body>` yet, and holds the rest
/// back until `finish` is set.
fn serve_late(listener: TcpListener, up: Arc<AtomicBool>, finish: Arc<AtomicBool>) {
    for mut stream in listener.incoming().flatten() {
        let up = Arc::clone(&up);
        let finish = Arc::clone(&finish);
        thread::spawn(move || {
            let mut request = [0_u8; 4096];
            if stream.read(&mut request).unwrap_or(0) == 0 || !up.load(Ordering::SeqCst) {
                return;
            }
            // Long enough for the engine to start on the document.
            let start = format!(
                "<!doctype html><html><head><title>slow</title><!--{}-->",
                "part ".repeat(1000)
            );
            let rest = "</head><body><p>slow</p></body></html>";
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{start}",
                start.len() + rest.len()
            );
            while !finish.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(10));
            }
            let _ = write!(stream, "{rest}");
        });
    }
}

/// Lets the engine work until `done` holds for the page, and returns the page.
fn until(engine: &Engine, what: &str, mut done: impl FnMut(&PageState) -> bool) -> PageState {
    let started = Instant::now();
    while started.elapsed() < STEP {
        engine.spin();
        // Painting, as the window does, builds what a click is tested against.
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

/// Waits for a page that has loaded, with `title` at `address`. The title and the address reach
/// the window in separate messages, and either can come first (issue #1206).
fn shows(engine: &Engine, what: &str, title: &str, address: &str) -> PageState {
    until(engine, what, |page| {
        page.loaded && page.title.as_deref() == Some(title) && page.url.as_deref() == Some(address)
    })
}

/// Lets the engine work for `time` more, for what is not to happen.
fn keep_going(engine: &Engine, time: Duration) {
    let started = Instant::now();
    while started.elapsed() < time {
        engine.spin();
        let _ = engine.take_frame();
        thread::sleep(Duration::from_millis(10));
    }
}

/// Loads `address` and waits for the engine's page for a failure to be read.
fn fails(engine: &Engine, address: &str, kind: LoadFailureKind) -> PageState {
    engine.load(Url::parse(address).unwrap());
    let page = until(engine, address, |page| {
        page.failure
            .as_ref()
            .is_some_and(|failure| failure.address == address)
    });
    let failure = page.failure.clone().unwrap();
    assert_eq!(failure.kind, kind, "{address}: {failure:?}");
    assert!(!failure.reason.trim().is_empty(), "{address}: no reason");
    assert_eq!(
        failure.address, address,
        "{address}: the address that failed"
    );
    page
}

#[test]
fn what_the_window_learns_of_a_load_that_failed_and_of_an_address_it_cannot_open() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || serve(listener));
    let tls = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
    let tls_port = tls.local_addr().unwrap().port();
    let served = Arc::new(AtomicUsize::new(0));
    {
        let served = Arc::clone(&served);
        thread::spawn(move || serve_tls(tls, served));
    }

    let plain = format!("http://127.0.0.1:{port}/");
    processes::as_asked();
    let engine = Engine::new(
        || {},
        PhysicalSize::new(800, 600),
        1.0,
        Url::parse(&plain).unwrap(),
    )
    .expect("the engine starts");

    // 1. A plain page loads, and there is no failure. The site button calls it "this computer"
    // (rule SC2): the address is on the loopback address, over `http:`.
    let page = until(&engine, "the plain page", |page| page.loads >= 1);
    keep_going(&engine, Duration::from_secs(1));
    let page = engine.page().loads.max(page.loads);
    assert_eq!(engine.page().failure, None);
    assert_eq!(engine.page().title.as_deref(), Some("a plain page"));
    assert!(engine.page().loaded);
    assert_eq!(
        Connection::of(&plain, Tls::Checked, false),
        Connection::ThisComputer
    );
    assert!(engine.take_refused().is_empty());
    assert!(page >= 1);

    // 2. A host that cannot be found. The engine says it in one text of the HTTP library, with
    // no kind, so the window's page is "unknown", and says nothing that may not be so.
    let page = fails(&engine, "http://nohost.invalid/", LoadFailureKind::Error);
    let failure = page.failure.unwrap();
    println!("a host that cannot be found: {failure:?}");
    assert_eq!(page.title.as_deref(), Some("Error loading page"));
    assert_eq!(
        failure::kind_from_words(&failure.reason, "http"),
        Kind::Unknown
    );
    let shown = failure::page(
        Kind::Unknown,
        &Facts {
            host: "nohost.invalid".to_owned(),
            status: None,
            port: failure::port_of(&failure.address),
            engine_said: Some(failure.reason.clone()),
        },
    );
    assert_eq!(shown.heading, "This page could not be loaded");
    assert!(
        !shown.details.is_empty(),
        "the engine's words are behind \"Details\""
    );
    assert_eq!(
        Connection::of(&failure.address, Tls::Checked, true),
        Connection::Failed
    );

    // 3. A connection that is refused: a port that has nobody on it, to the end of the test.
    let (_held, closed) = nobody_there();
    let address = format!("http://127.0.0.1:{closed}/");
    let page = fails(&engine, &address, LoadFailureKind::Error);
    let failure = page.failure.unwrap();
    println!("a connection that is refused: {failure:?}");
    assert_eq!(
        failure::kind_from_words(&failure.reason, "http"),
        Kind::Unknown
    );
    assert_eq!(
        failure::page(Kind::Unknown, &Facts::default()).heading,
        "This page could not be loaded"
    );

    // 4. A certificate that expired in 2020. The engine shows its page for a certificate that it
    // did not accept, and the site's own page was never asked for.
    let address = format!("https://127.0.0.1:{tls_port}/");
    let page = fails(&engine, &address, LoadFailureKind::Certificate);
    let failure = page.failure.unwrap();
    println!("a certificate that expired: {failure:?}");
    assert_eq!(page.title.as_deref(), Some("Certificate error"));
    assert!(!failure.reason.contains(SECRET_BODY));
    assert_eq!(served.load(Ordering::SeqCst), 0, "a page was asked for");
    assert_eq!(
        Connection::of(&failure.address, Tls::Checked, true),
        Connection::Failed
    );

    // 4a. The same certificate, from a server that resets the first connection during the
    // handshake (issue #506): the engine tries once more, and the person gets the warning about
    // the certificate, not the page that asks, although the name counts as typed bare.
    let address = resetting_address(1, &served);
    let page = fails(&engine, &address, LoadFailureKind::Certificate);
    let failure = page.failure.unwrap();
    println!("reset once, then a certificate that expired: {failure:?}");
    assert_eq!(
        screen_for(&failure, true, &Memory::default(), false).which,
        Which::Certificate
    );
    assert_eq!(served.load(Ordering::SeqCst), 0, "a page was asked for");

    // 4b. A server that resets every connection: the engine's error has a kind of its own, and
    // the window's page says that the connection was cut off.
    let address = resetting_address(usize::MAX, &served);
    let page = fails(&engine, &address, LoadFailureKind::Error);
    let failure = page.failure.unwrap();
    println!("always reset: {failure:?}");
    assert_eq!(
        failure::kind_from_words(&failure.reason, "https"),
        Kind::Handshake
    );

    // 4c. A reload of a failed page: at no turn until it is read again does the window take
    // the engine's page for a page that has loaded.
    let first = format!("http://127.0.0.1:{closed}/");
    let loads = fails(&engine, &first, LoadFailureKind::Error).loads;
    engine.reload();
    until(&engine, "the failed page, reloaded", |page| {
        assert!(
            !page.loaded || page.failure.is_some() || page.reading_failure,
            "the engine's page was taken for a page: {page:?}"
        );
        page.loads > loads && page.failure.is_some()
    });

    // 4d. Back from one failed page to another, which has the same title and load status.
    let second = "http://nohost.invalid/";
    fails(&engine, second, LoadFailureKind::Error);
    engine.go_back();
    until(&engine, "back to the first failed page", |page| {
        page.failure
            .as_ref()
            .is_some_and(|failure| failure.address == first)
    });

    // 4e. Back from a page that loaded to a failed one.
    fails(&engine, second, LoadFailureKind::Error);
    engine.load(Url::parse(&plain).unwrap());
    shows(&engine, "a page after a failed one", "a plain page", &plain);
    engine.go_back();
    until(&engine, "back to the failed page", |page| {
        page.failure
            .as_ref()
            .is_some_and(|failure| failure.address == second)
    });

    // 4f. A failed page that loads again, slowly: the new document does not have the status of
    // the engine's page before it, so it has not loaded until its body has ended.
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
    let late = format!(
        "http://127.0.0.1:{}/",
        listener.local_addr().unwrap().port()
    );
    let up = Arc::new(AtomicBool::new(false));
    let finish = Arc::new(AtomicBool::new(false));
    {
        let (up, finish) = (Arc::clone(&up), Arc::clone(&finish));
        thread::spawn(move || serve_late(listener, up, finish));
    }
    fails(&engine, &late, LoadFailureKind::Error);
    up.store(true, Ordering::SeqCst);
    engine.reload();
    // A reload says nothing of its start: the page stops being loaded when the new document is
    // there.
    until(&engine, "the new document of a slow reload", |page| {
        !page.loaded
    });
    let started = Instant::now();
    until(&engine, "a slow page, while its body is held", |page| {
        assert!(!page.loaded, "loaded before the body ended: {page:?}");
        started.elapsed() >= Duration::from_secs(1)
    });
    finish.store(true, Ordering::SeqCst);
    let page = shows(&engine, "the slow page", "slow", &late);
    assert_eq!(page.failure, None);

    // 5. The plain page again: the failure is gone.
    engine.load(Url::parse(&plain).unwrap());
    let page = until(&engine, "the plain page again", |page| {
        page.title.as_deref() == Some("a plain page") && page.loaded
    });
    assert_eq!(page.failure, None);
    keep_going(&engine, Duration::from_secs(1));
    assert_eq!(engine.page().failure, None);

    // 6. A page of two links. A click on the second, to a page of the same server, is let go.
    let links = format!("http://127.0.0.1:{port}/links");
    engine.load(Url::parse(&links).unwrap());
    shows(&engine, "the page of links", "two links", &links);
    keep_going(&engine, Duration::from_millis(500));
    click(&engine, 50.0, 150.0);
    let next = format!("http://127.0.0.1:{port}/next");
    let page = shows(&engine, "the next page", "the next page", &next);
    assert!(engine.take_refused().is_empty());
    assert_eq!(page.failure, None);

    // 7. Back on the page of links, a click on the first sends the tab to a `mailto:` address,
    // which the browser cannot open: it is refused, the tab stays where it is, and the address
    // is there for the window to say so.
    engine.go_back();
    shows(&engine, "back on the page of links", "two links", &links);
    keep_going(&engine, Duration::from_millis(500));
    let loads = engine.page().loads;
    click(&engine, 50.0, 50.0);
    let mut refused = Vec::new();
    let started = Instant::now();
    while refused.is_empty() && started.elapsed() < STEP {
        engine.spin();
        let _ = engine.take_frame();
        refused.extend(engine.take_refused());
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(refused, ["mailto:ana@example.org"], "{:?}", engine.page());
    keep_going(&engine, Duration::from_secs(1));
    refused.extend(engine.take_refused());
    assert_eq!(refused.len(), 1, "{refused:?}");
    let page = engine.page();
    assert_eq!(page.url.as_deref(), Some(links.as_str()));
    assert_eq!(page.title.as_deref(), Some("two links"));
    assert_eq!(page.loads, loads, "the tab loaded something");
    assert_eq!(page.failure, None);

    // 8. A frame of a page whose link goes to a `mailto:` address: the frame's own matter. The
    // window is told nothing, so it shows no line, and the page stays as it was (rule NM8).
    let framed = format!("http://127.0.0.1:{port}/framed");
    engine.load(Url::parse(&framed).unwrap());
    shows(&engine, "the framed page", "a framed page", &framed);
    keep_going(&engine, Duration::from_secs(1));
    click(&engine, 50.0, 50.0);
    keep_going(&engine, Duration::from_secs(2));
    assert_eq!(
        engine.take_refused(),
        Vec::<String>::new(),
        "a frame's link to a mailto: address brought a line"
    );
    assert_eq!(engine.page().url.as_deref(), Some(framed.as_str()));

    // 9. Back while the body of the next page is held back (issue #1245): the sign for loading,
    // which the window draws while the engine says that the tab is loading, goes at once. It is
    // there again on that page, which is still loading.
    engine.load(Url::parse(&plain).unwrap());
    shows(&engine, "the plain page once more", "a plain page", &plain);
    let held = format!("http://127.0.0.1:{port}/held");
    let loading_the_held_page = |what: &str| {
        until(&engine, what, |page| {
            engine.is_loading() && page.url.as_deref() == Some(held.as_str())
        });
    };
    engine.load(Url::parse(&held).unwrap());
    loading_the_held_page("the held page");
    for _ in 0..2 {
        engine.go_back();
        shows(&engine, "back from the held page", "a plain page", &plain);
        assert!(!engine.is_loading(), "{:?}", engine.page());
        engine.go_forward();
        loading_the_held_page("forward to the held page");
    }

    // 10. Issue #1467: the window's page for a failure stays until the next page has something
    // to show.
    let slow = format!("http://127.0.0.1:{port}/slow");
    let head = format!("http://127.0.0.1:{port}/head");
    let refused_address = format!("http://127.0.0.1:{closed}/");
    let read = fails(&engine, &refused_address, LoadFailureKind::Error).failure_read;

    // Another address, with the answer held back, and Stop.
    HOLD.store(true, Ordering::SeqCst);
    engine.load(Url::parse(&slow).unwrap());
    stays_covered(&engine, "another address is waited for");
    assert!(engine.is_loading());
    engine.stop();
    stays_covered(&engine, "that load was stopped");

    // A new document that has its address and no body yet has nothing to show.
    engine.load(Url::parse(&head).unwrap());
    until(
        &engine,
        "the address of the page with no body yet",
        |page| {
            assert!(covered(page), "{page:?}");
            // A new document alone does not make it another failure (`PageNotice::asked`).
            assert_eq!(page.failure_read, read, "{page:?}");
            page.url.as_deref() == Some(head.as_str())
        },
    );
    stays_covered(&engine, "the new document has no body yet");
    assert_eq!(engine.page().failure_read, read);
    HOLD.store(false, Ordering::SeqCst);
    let page = shows(&engine, "the page whose body came", "head first", &head);
    assert!(!covered(&page), "{page:?}");

    // Reload, held back, stopped, and then answered.
    let flaky = format!("http://127.0.0.1:{port}/flaky");
    fails(&engine, &flaky, LoadFailureKind::Error);
    HOLD.store(true, Ordering::SeqCst);
    engine.reload();
    stays_covered(&engine, "Reload is waited for");
    engine.stop();
    stays_covered(&engine, "Reload was stopped");
    engine.reload();
    stays_covered(&engine, "Reload is waited for again");
    HOLD.store(false, Ordering::SeqCst);
    let page = shows(&engine, "the page that came late", "came late", &flaky);
    assert!(!covered(&page), "{page:?}");

    // Back and Forward from the page for a failure lead to pages, and it goes.
    fails(&engine, &refused_address, LoadFailureKind::Error);
    engine.go_back();
    let page = shows(&engine, "back from the failure", "came late", &flaky);
    assert!(!covered(&page), "{page:?}");
    engine.load(Url::parse(&plain).unwrap());
    shows(&engine, "a page after it", "a plain page", &plain);
    engine.go_back();
    shows(&engine, "back once more", "came late", &flaky);
    fails(&engine, &refused_address, LoadFailureKind::Error);
    engine.go_back();
    shows(&engine, "back to go forward", "came late", &flaky);
    engine.load(Url::parse(&slow).unwrap());
    shows(&engine, "the last page", "came late", &slow);

    // Forward from the page for a failure too: a reload of the page before fails.
    engine.go_back();
    shows(&engine, "back before the last page", "came late", &flaky);
    FLAKY_ASKED.store(false, Ordering::SeqCst);
    engine.reload();
    until(&engine, "a reload that fails", |page| {
        page.failure.is_some()
    });
    engine.go_forward();
    let page = shows(&engine, "forward from the failure", "came late", &slow);
    assert!(!covered(&page), "{page:?}");
}

/// Whether the window shows a page of its own in the place of the engine's.
fn covered(page: &PageState) -> bool {
    State::default().screen(page).is_some()
}

/// Lets the engine work for a while, in which the window's page is to stay all the time.
fn stays_covered(engine: &Engine, what: &str) {
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(1) {
        engine.spin();
        let _ = engine.take_frame();
        assert!(covered(&engine.page()), "{what}: {:?}", engine.page());
        thread::sleep(Duration::from_millis(10));
    }
}

/// A click of the left button at `x`, `y`, as the window passes it on.
fn click(engine: &Engine, x: f32, y: f32) {
    engine.mouse_moved(x, y);
    keep_going(engine, Duration::from_millis(100));
    engine.mouse_button(true, PageButton::Left, x, y);
    keep_going(engine, Duration::from_millis(100));
    engine.mouse_button(false, PageButton::Left, x, y);
}
