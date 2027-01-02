// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of clearing cookies, site data and the cache on the engine (issue #358,
//! `docs/design/ux/history.md`, rules CL1 and CL2): a server on the loopback address sets a
//! cookie and a page keeps a value in `localStorage` and in `sessionStorage`; a page of the same
//! site then reads all three, and the server says which `Cookie` header each request carried.
//! After `Engine::clear_cookies_and_site_data` the site no longer sees its cookie (the page reads
//! none and the next request carries no `Cookie` header), nor the two values; a cookie that the
//! site sets afterwards is seen again, so that what was cleared is not a broken store. A resource
//! that the server lets be cached is asked for once, then served from the cache, and after
//! `Engine::clear_cache` is asked for again. It needs no display.
//!
//! The engine starts once in a process, so this is one test.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[path = "support/processes.rs"]
mod processes;

use dpi::PhysicalSize;
use preck_shell::engine::Engine;
use url::Url;

/// What the pages of the server say in their title: the number of the load, then what the page
/// read. A title that starts with the number is the page of that load.
const READ: &str = "var n = location.search.slice(1);\
    function value(store) { var v = store.getItem('kept'); return v === null ? 'none' : v; }";

/// A page that keeps a value in both kinds of storage, and whose answer carries a cookie.
const SET_PAGE: &str = "<!doctype html><html><head><title>pending</title></head><body><script>\
    var n = location.search.slice(1);\
    localStorage.setItem('kept', 'yes'); sessionStorage.setItem('kept', 'yes');\
    document.title = n + '|set';</script></body></html>";

/// What was asked of the server: the path, and the `Cookie` header the request carried.
type Seen = Arc<Mutex<Vec<(String, Option<String>)>>>;

fn show_page() -> String {
    format!(
        "<!doctype html><html><head><title>pending</title></head><body><script>{READ}\
         document.title = n + '|cookie=' + document.cookie + '|local=' + value(localStorage) +\
         '|session=' + value(sessionStorage);</script></body></html>"
    )
}

/// A page that asks for `/data`, which the server lets be cached, and writes the answer in its
/// title.
fn cached_page() -> String {
    format!(
        "<!doctype html><html><head><title>pending</title></head><body><script>{READ}\
         fetch('/data').then(function (r) {{ return r.text(); }})\
         .then(function (t) {{ document.title = n + '|data=' + t; }});</script></body></html>"
    )
}

fn serve(listener: TcpListener, seen: Seen, data_asked: Arc<AtomicUsize>) {
    for stream in listener.incoming().flatten() {
        let seen = seen.clone();
        let data_asked = data_asked.clone();
        thread::spawn(move || answer(stream, &seen, &data_asked));
    }
}

fn answer(mut stream: TcpStream, seen: &Seen, data_asked: &AtomicUsize) {
    let mut reader = BufReader::new(stream.try_clone().expect("a second handle"));
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    let mut cookie = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') &&
            name.eq_ignore_ascii_case("cookie")
        {
            cookie = Some(value.trim().to_owned());
        }
    }
    let target = request_line.split_whitespace().nth(1).unwrap_or("/");
    let path = target.split('?').next().unwrap_or("/").to_owned();
    seen.lock().expect("the list").push((path.clone(), cookie));
    let (status, extra, kind, body) = match path.as_str() {
        "/set" => (
            "200 OK",
            "Set-Cookie: seen=yes; Path=/\r\nCache-Control: no-store\r\n",
            "text/html",
            SET_PAGE.to_owned(),
        ),
        "/show" => (
            "200 OK",
            "Cache-Control: no-store\r\n",
            "text/html",
            show_page(),
        ),
        "/cached" => (
            "200 OK",
            "Cache-Control: no-store\r\n",
            "text/html",
            cached_page(),
        ),
        // The number of the time it was asked for is the body; the cache may answer for it.
        "/data" => (
            "200 OK",
            "Cache-Control: max-age=600\r\n",
            "text/plain",
            (data_asked.fetch_add(1, Ordering::SeqCst) + 1).to_string(),
        ),
        _ => ("404 Not Found", "", "text/plain", String::new()),
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\n{extra}Content-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
}

struct Run {
    engine: Engine,
    base: String,
    seen: Seen,
    loads: u32,
}

impl Run {
    /// Waits for the title that starts with the number of a load, and returns the rest of it.
    fn wait_for(&self, path: &str, number: u32) -> String {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(60) {
            self.engine.spin();
            let page = self.engine.page();
            assert!(page.crashed.is_none(), "{:?}", page.crashed);
            if let Some(title) = page.title &&
                let Some(rest) = title.strip_prefix(&format!("{number}|"))
            {
                return rest.to_owned();
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!(
            "{path}: the page of load {number} did not say what it read: {:?}",
            self.engine.page()
        );
    }

    /// Loads a page of the server, and waits for the title that starts with the number of this
    /// load. Returns the rest of the title.
    fn load(&mut self, path: &str) -> String {
        self.loads += 1;
        let number = self.loads;
        let url = Url::parse(&format!("{}{path}?{number}", self.base)).expect("an address");
        self.engine.load(url);
        self.wait_for(path, number)
    }

    /// The `Cookie` headers that the requests for this path carried, in the order they were made.
    fn cookies_of(&self, path: &str) -> Vec<Option<String>> {
        self.seen
            .lock()
            .expect("the list")
            .iter()
            .filter(|(asked, _)| asked == path)
            .map(|(_, cookie)| cookie.clone())
            .collect()
    }
}

#[test]
fn a_site_no_longer_sees_its_cookie_or_its_storage_after_clearing_and_the_cache_is_emptied() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("an address").port();
    let seen: Seen = Arc::default();
    let data_asked = Arc::new(AtomicUsize::new(0));
    {
        let (seen, data_asked) = (seen.clone(), data_asked.clone());
        thread::spawn(move || serve(listener, seen, data_asked));
    }
    let base = format!("http://127.0.0.1:{port}");
    // The engine starts on the first page of the test, as the window starts on its address.
    processes::as_asked();
    let engine = Engine::new(
        || {},
        PhysicalSize::new(800, 600),
        1.0,
        Url::parse(&format!("{base}/set?1")).expect("an address"),
    )
    .unwrap_or_else(|error| panic!("{}", error.0));
    let mut run = Run {
        engine,
        base,
        seen,
        loads: 1,
    };

    // The site sets a cookie and keeps a value in both kinds of storage.
    assert_eq!(run.wait_for("/set", 1), "set");
    // The page of the same site reads all three, and the request carried the cookie.
    assert_eq!(
        run.load("/show"),
        "cookie=seen=yes|local=yes|session=yes",
        "before clearing"
    );
    assert_eq!(run.cookies_of("/show"), [Some("seen=yes".to_owned())]);
    assert!(
        run.engine
            .sites_with_data()
            .iter()
            .any(|site| site == "127.0.0.1"),
        "the engine lists the site: {:?}",
        run.engine.sites_with_data()
    );

    // Clearing: the engine lists no data for the site, and the site sees nothing, in the page and
    // on the wire.
    let cleared = run
        .engine
        .clear_cookies_and_site_data()
        .expect("the cookie file could be written");
    assert!(cleared >= 1, "the storage of at least one site was cleared");
    assert!(
        run.engine
            .sites_with_data()
            .iter()
            .all(|site| site != "127.0.0.1"),
        "the engine lists no data for the site: {:?}",
        run.engine.sites_with_data()
    );
    assert_eq!(
        run.load("/show"),
        "cookie=|local=none|session=none",
        "after clearing"
    );
    assert_eq!(
        run.cookies_of("/show"),
        [Some("seen=yes".to_owned()), None],
        "the request after clearing carried no Cookie header"
    );

    // The stores still work: the site sets its cookie again and sees it.
    assert_eq!(run.load("/set"), "set");
    assert_eq!(
        run.load("/show"),
        "cookie=seen=yes|local=yes|session=yes",
        "after the site set them again"
    );

    // The cache: asked for once, served again from the cache, and asked for again after clearing.
    assert_eq!(run.load("/cached"), "data=1");
    assert_eq!(run.load("/cached"), "data=1", "served from the cache");
    assert_eq!(data_asked.load(Ordering::SeqCst), 1);
    run.engine.clear_cache();
    assert_eq!(run.load("/cached"), "data=2", "asked for again");
    assert_eq!(data_asked.load(Ordering::SeqCst), 2);

    // Not about clearing, and last because nothing is drawn after it (issue #968): the window
    // hears that the engine's drawing has ended, which is what its message stands on.
    assert!(!run.engine.drawing_stopped());
    // The panic that is wanted prints no backtrace: reading a test build's symbols can take
    // longer than the time that is allowed here.
    std::panic::set_hook(Box::new(|info| eprintln!("{info}")));
    run.engine.break_drawing_for_testing();
    let started = Instant::now();
    while !run.engine.drawing_stopped() {
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "the window was not told that drawing has ended"
        );
        run.engine.spin();
        thread::sleep(Duration::from_millis(5));
    }
}
