// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of the requests that the content blocker could miss (issue #787): beacons,
//! policy reports, the pictures of a notification, `fetch` with `keepalive` and the requests of
//! workers, also after their page's tab has been closed. A server of its own on the loopback
//! address says what reached it.
//!
//! The pages are on `127.0.0.1` and one frame on `127.0.0.2`; `localhost` is the other site,
//! which the one made-up rule stops. Everything is served with `Referrer-Policy: no-referrer`,
//! so that the only thing that names the page of a request is what the engine says
//! (`WebResourceRequest::page_url`), and what the window remembers of a closed tab.
//!
//! Each kind of request is made twice: with blocking switched off for the site, when it must
//! arrive (which shows that the pages make it), and with blocking on, when it must not.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[path = "support/processes.rs"]
mod processes;

use dpi::PhysicalSize;
use preck_blocker::hook::Hook;
use preck_blocker::request::UNKNOWN_PAGE;
use preck_blocker::{Answer, Blocker, RequestKind};
use preck_shell::engine::Engine;
use preck_shell::site_state::Seen;
use url::Url;

#[derive(Default)]
struct Server {
    /// The path of every request that reached the server.
    reached: Mutex<Vec<String>>,
    /// The requests under `/held-` wait while this is false.
    released: AtomicBool,
    /// The pictures of `/away` and of the frames of `/leave`, and with them the loads of those
    /// pages, wait while this is false.
    pictures_may_load: AtomicBool,
}

impl Server {
    fn reached(&self, path: &str) -> bool {
        self.times(path) > 0
    }

    fn times(&self, path: &str) -> usize {
        let reached = self.reached.lock().unwrap();
        reached.iter().filter(|seen| *seen == path).count()
    }
}

fn answer(mut stream: TcpStream, port: u16, server: Arc<Server>) {
    let mut reader = BufReader::new(stream.try_clone().expect("a second handle"));
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    let target = request_line
        .split_whitespace()
        .nth(1)
        .unwrap_or("/")
        .to_owned();
    let mut length = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    // A request whose body does not come has not reached the server.
    if reader.read_exact(&mut vec![0; length]).is_err() {
        return;
    }
    server.reached.lock().unwrap().push(target.clone());

    let (path, run) = target.split_once('?').unwrap_or((&target, ""));
    let other = format!("http://localhost:{port}");
    let mut status = "200 OK";
    let mut extra = String::new();
    let mut kind = "text/plain";
    let body = match path {
        // Every kind of request that a page with an open tab can make.
        "/all" => {
            kind = "text/html";
            extra = format!(
                "Content-Security-Policy: style-src 'self'; report-uri {other}/csp-{run}\r\n\
                 Content-Security-Policy: img-src http://localhost:{port}; report-to ep\r\n\
                 Reporting-Endpoints: ep=\"{other}/report-to-{run}\"\r\n"
            );
            format!(
                "<!doctype html><title>all</title>\
                 <style>p {{ color: red }}</style>\
                 <script>\
                 new Image().src = 'data:image/gif;base64,AAAA';\
                 navigator.sendBeacon('{other}/beacon-{run}', 'x');\
                 fetch('{other}/keepalive-{run}', {{ keepalive: true, mode: 'no-cors' }});\
                 new Worker('/worker.js?{run}');\
                 new SharedWorker('/shared.js?{run}', 'all-{run}');\
                 Notification.requestPermission().then(() => new Notification('n', {{\
                   icon: '{other}/icon-{run}', image: '{other}/image-{run}',\
                   badge: '{other}/badge-{run}' }}));\
                 </script>"
            )
        },
        "/worker.js" => {
            kind = "text/javascript";
            format!("fetch('{other}/worker-{run}', {{ mode: 'no-cors' }});")
        },
        "/shared.js" => {
            kind = "text/javascript";
            format!(
                "fetch('{other}/shared-{run}', {{ mode: 'no-cors' }});\
                 onconnect = event => {{\
                   const port = event.ports[0];\
                   port.onmessage = () => fetch('{other}/shared-after-{run}', {{ mode: 'no-cors' }});\
                   port.postMessage('connected');\
                 }};"
            )
        },
        // A page that leaves requests on the way, which the server holds until the tab is closed
        // and then sends on to the other site. It also starts the shared worker that the second
        // tab goes on using.
        "/leave" => {
            kind = "text/html";
            format!(
                "<!doctype html><title>leave</title>\
                 <iframe src='http://127.0.0.2:{port}/framed?{run}'></iframe>\
                 <iframe sandbox='allow-scripts' src='/boxed?{run}'></iframe>\
                 <script>\
                 navigator.sendBeacon('/held-beacon-{run}', 'x');\
                 fetch('/held-keepalive-{run}', {{ method: 'POST', body: 'x', keepalive: true,\
                   mode: 'no-cors' }});\
                 addEventListener('pageshow', () => fetch('/shown-{run}', {{ keepalive: true }}));\
                 addEventListener('pagehide', () => fetch('{other}/closing-{run}', {{\
                   method: 'POST', body: new Blob(['x']), keepalive: true, mode: 'no-cors' }}));\
                 const shared = new SharedWorker('/shared.js?{run}', 'kept-{run}');\
                 shared.port.onmessage = () => document.title = 'connected';\
                 </script>"
            )
        },
        // A page that sends a request as it is left for another.
        "/away" => {
            kind = "text/html";
            "<!doctype html><title>away</title><script>\
             addEventListener('pageshow', () => fetch('/shown-away', { keepalive: true }));\
             addEventListener('pagehide', () => fetch('/left', {\
               method: 'POST', body: new Blob(['x']), keepalive: true }));\
             </script><img src='/picture?away'>"
                .to_owned()
        },
        // The frames of `/leave`, one of another site and one sandboxed: neither knows the
        // address of the tab's page, and under `no-referrer` neither names it.
        "/framed" | "/boxed" => {
            kind = "text/html";
            format!(
                "<!doctype html><script>navigator.sendBeacon('/held-{}-{run}', 'x');</script>\
                 <img src='/picture?{run}'>",
                path.trim_start_matches('/')
            )
        },
        "/picture" => {
            while !server.pictures_may_load.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(10));
            }
            String::new()
        },
        // The second tab: it connects to the shared worker of `/leave`, and asks it for a
        // request when the test says so (the server changes what `/go` answers). Its title
        // names the run: until this page has loaded, its tab shows the title of the run before.
        "/stay" => {
            kind = "text/html";
            format!(
                "<!doctype html><title>stay</title><script>\
                 const shared = new SharedWorker('/shared.js?{run}', 'kept-{run}');\
                 shared.port.onmessage = () => {{\
                   document.title = 'connected-{run}';\
                   const wait = () => fetch('/go?{run}', {{ cache: 'no-store' }})\
                     .then(answer => answer.text())\
                     .then(text => text == 'go' ? shared.port.postMessage('go') \
                       : setTimeout(wait, 100));\
                   wait();\
                 }};\
                 </script>"
            )
        },
        "/go" => {
            if server.released.load(Ordering::SeqCst) {
                "go".to_owned()
            } else {
                "wait".to_owned()
            }
        },
        _ if path.starts_with("/held-") => {
            while !server.released.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(10));
            }
            status = "307 Temporary Redirect";
            extra = format!(
                "Location: {other}/after-{}\r\n",
                path.trim_start_matches("/held-")
            );
            String::new()
        },
        _ => String::new(),
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\n{extra}Content-Type: {kind}\r\nReferrer-Policy: no-referrer\r\n\
         Access-Control-Allow-Origin: *\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// One turn of the window's work. Every request for a permission is allowed.
fn pump(engine: &Engine, seen: &mut Vec<Seen>) {
    engine.spin();
    for ask in engine.take_permission_asks() {
        ask.allow();
    }
    engine.take_notifications();
    seen.extend(engine.take_seen());
    let crashed = engine.page().crashed;
    assert!(crashed.is_none(), "{crashed:?}");
}

/// Works until `done`, or for `limit`. Says whether `done` was reached.
fn work(engine: &Engine, seen: &mut Vec<Seen>, limit: Duration, done: impl Fn() -> bool) -> bool {
    let started = Instant::now();
    while started.elapsed() < limit {
        pump(engine, seen);
        if done() {
            return true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    false
}

#[test]
fn requests_that_are_easy_to_miss_go_through_the_blocker() {
    // A failed check ends the process at once: stopping the engine after a panic with work on
    // the way may not come back. The message goes straight to standard error, which the test
    // harness does not hold back (`eprintln!` would be lost with the process), and `abort` runs
    // none of the engine's exit handlers, which crash with its threads still at work.
    std::panic::set_hook(Box::new(|info| {
        let _ = writeln!(std::io::stderr(), "{info}");
        std::process::abort();
    }));
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
    let port = listener.local_addr().unwrap().port();
    // The same port on a second loopback address, which is another site: for a frame.
    let second = TcpListener::bind(("127.0.0.2", port)).expect("the port on 127.0.0.2");
    let server: Arc<Server> = Arc::default();
    for listener in [listener, second] {
        let server = Arc::clone(&server);
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let server = Arc::clone(&server);
                thread::spawn(move || answer(stream, port, server));
            }
        });
    }
    let address = |path: &str| Url::parse(&format!("http://127.0.0.1:{port}{path}")).unwrap();

    // The site button's switch: it can be turned off, and it keeps what it was asked about.
    let off = Arc::new(AtomicBool::new(true));
    let switch_asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let lists = "||localhost^$third-party\n";
    let hook = Hook::new(Blocker::from_list_texts(&[lists])).with_exception({
        let (off, switch_asked) = (off.clone(), switch_asked.clone());
        Arc::new(move |page: &str| {
            switch_asked.lock().unwrap().push(page.to_owned());
            off.load(Ordering::SeqCst)
        })
    });
    processes::as_asked();
    let mut engine = Engine::with_blocker(
        || {},
        PhysicalSize::new(800, 600),
        1.0,
        address("/blank"),
        Some(hook.clone()),
        None,
        false,
    )
    .expect("the engine starts");
    let mut seen = Vec::new();

    let kinds = [
        ("beacon", RequestKind::Background),
        ("keepalive", RequestKind::Background),
        ("csp", RequestKind::Report),
        ("report-to", RequestKind::Report),
        ("icon", RequestKind::Image),
        ("image", RequestKind::Image),
        ("badge", RequestKind::Image),
        ("worker", RequestKind::Background),
        ("shared", RequestKind::Background),
    ];

    // The first page is waited for: a load that is asked for before it has loaded can be lost.
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(60) && !engine.page().loaded {
        pump(&engine, &mut seen);
        thread::sleep(Duration::from_millis(10));
    }
    assert!(engine.page().loaded, "the first page did not load");

    // Part 1, blocking off for the site: every one of them arrives.
    engine.load(address("/all?off"));
    work(&engine, &mut seen, Duration::from_secs(90), || {
        kinds
            .iter()
            .all(|(name, _)| server.reached(&format!("/{name}-off")))
    });
    let missing: Vec<_> = kinds
        .iter()
        .filter(|(name, _)| !server.reached(&format!("/{name}-off")))
        .collect();
    assert!(
        missing.is_empty(),
        "with blocking off these did not arrive: {missing:?}; reached: {:?}",
        server.reached.lock().unwrap()
    );
    assert!(hook.asked().is_empty(), "{:?}", hook.asked());

    // Part 2, blocking on: none of them arrives, each is asked about as a request of the page,
    // and each stop is counted for the page.
    off.store(false, Ordering::SeqCst);
    let page = address("/all?on").to_string();
    seen.clear();
    switch_asked.lock().unwrap().clear();
    engine.load(address("/all?on"));
    let counted = |seen: &[Seen], path: &str| {
        seen.iter().any(|seen| {
            matches!(seen, Seen::Answered { answer: Answer::Stop, address, .. }
                if address.ends_with(path))
        })
    };
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(60) &&
        !kinds
            .iter()
            .all(|(name, _)| counted(&seen, &format!("/{name}-on")))
    {
        pump(&engine, &mut seen);
        thread::sleep(Duration::from_millis(10));
    }
    // Longer, for a request that was let go to arrive.
    work(&engine, &mut seen, Duration::from_secs(3), || false);
    let arrived: Vec<_> = kinds
        .iter()
        .filter(|(name, _)| server.reached(&format!("/{name}-on")))
        .collect();
    assert!(
        arrived.is_empty(),
        "with blocking on these reached the server: {arrived:?}"
    );
    let asked = hook.asked();
    for (name, kind) in kinds {
        let path = format!("/{name}-on");
        let entries: Vec<_> = asked
            .iter()
            .filter(|entry| entry.question.address.ends_with(&path))
            .collect();
        assert!(
            !entries.is_empty(),
            "{name} was not asked about: {asked:#?}"
        );
        for entry in entries {
            assert_eq!(entry.answer, Answer::Stop, "{name}");
            assert_eq!(entry.question.kind, kind, "{name}");
            assert_eq!(entry.question.page, page, "the source of {name}");
        }
        assert!(
            counted(&seen, &path),
            "{name} was not counted for the page: {seen:?}"
        );
    }
    assert!(
        switch_asked
            .lock()
            .unwrap()
            .iter()
            .all(|asked| *asked == page),
        "{:?}",
        switch_asked.lock().unwrap()
    );

    // The window's own request for a file is no page's, and is not stopped.
    let _download = engine
        .fetch_download(
            &format!("http://localhost:{port}/download"),
            Some(&page),
            None,
            None,
            None,
        )
        .expect("the download is asked for");
    assert!(
        work(&engine, &mut seen, Duration::from_secs(30), || server
            .reached("/download")),
        "the window's own download was stopped: {:?}",
        hook.asked()
    );

    // A `fetch` with `keepalive` sent while the page is being left.
    off.store(true, Ordering::SeqCst);
    engine.load(address("/away"));
    assert!(
        work(&engine, &mut seen, Duration::from_secs(60), || {
            engine.page().title.as_deref() == Some("away")
        }),
        "the page to go away from"
    );
    // It hears `pagehide` only once it has been shown, as `/leave` below. Its title can be there
    // before that, when `loaded` may still be that of the page before (issue #2464). Its picture
    // keeps it so here, until the test lets it go.
    assert!(
        !server.reached("/shown-away"),
        "the page has loaded too early"
    );
    server.pictures_may_load.store(true, Ordering::SeqCst);
    assert!(
        work(&engine, &mut seen, Duration::from_secs(60), || server
            .reached("/shown-away")),
        "the page to go away from was not shown"
    );
    engine.load(address("/elsewhere"));
    assert!(
        work(&engine, &mut seen, Duration::from_secs(30), || server
            .reached("/left")),
        "the request of a page that was left did not arrive: {:?}",
        server.reached.lock().unwrap()
    );

    // Part 3, after the tab has been closed, first with blocking off and then on, and then on
    // with the history cleared after the tab was closed.
    let stay = 0;
    for (run, switched_off, cleared) in [
        ("late-off", true, false),
        ("late-on", false, false),
        ("late-cleared", false, true),
    ] {
        off.store(switched_off, Ordering::SeqCst);
        server.released.store(false, Ordering::SeqCst);
        server.pictures_may_load.store(false, Ordering::SeqCst);
        let leave = engine.open_tab(address(&format!("/leave?{run}")));
        engine.select_tab(leave);
        let title = |engine: &Engine| engine.page().title.unwrap_or_default();
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(60) &&
            !(title(&engine) == "connected" &&
                ["beacon", "framed", "boxed", "keepalive"]
                    .iter()
                    .all(|name| server.reached(&format!("/held-{name}-{run}"))))
        {
            pump(&engine, &mut seen);
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(title(&engine), "connected", "the page to leave");
        for name in ["beacon", "framed", "boxed", "keepalive"] {
            assert!(
                server.reached(&format!("/held-{name}-{run}")),
                "the {name} request to hold back was not made"
            );
        }

        // A page hears `pagehide` only if it has been shown, which is when it has loaded (HTML,
        // "page showing"). All of the above can be there before that: it was, now and then, on a
        // busy machine, and the closed page sent nothing (issue #2464). The frames' pictures
        // keep it so here, until the test lets them go.
        let shown = format!("/shown-{run}");
        assert!(!server.reached(&shown), "the page has loaded too early");
        server.pictures_may_load.store(true, Ordering::SeqCst);
        assert!(
            work(&engine, &mut seen, Duration::from_secs(60), || server
                .reached(&shown)),
            "the page to leave was not shown"
        );

        // The second tab joins the shared worker before the first is closed.
        engine.select_tab(stay);
        engine.load(address(&format!("/stay?{run}")));
        let joined = format!("connected-{run}");
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(60) && title(&engine) != joined {
            pump(&engine, &mut seen);
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(title(&engine), joined, "the page that stays");
        // One worker for both tabs: the script of a second one would have been asked for too.
        assert_eq!(
            server.times(&format!("/shared.js?{run}")),
            1,
            "the shared worker is not shared: {:?}",
            server.reached.lock().unwrap()
        );
        assert!(engine.close_tab(leave, stay), "the tab is closed");
        work(&engine, &mut seen, Duration::from_secs(1), || false);
        if cleared {
            engine.forget_closed_tabs();
        }
        seen.clear();
        switch_asked.lock().unwrap().clear();
        server.released.store(true, Ordering::SeqCst);

        let late = [
            "after-beacon",
            "after-framed",
            "after-boxed",
            // A `fetch` with `keepalive` goes on without its tab: one that was under way, and
            // one that the page sent as the tab was closed.
            "after-keepalive",
            "closing",
            "shared-after",
        ];
        if switched_off {
            work(&engine, &mut seen, Duration::from_secs(60), || {
                late.iter()
                    .all(|name| server.reached(&format!("/{name}-{run}")))
            });
            for name in late {
                assert!(
                    server.reached(&format!("/{name}-{run}")),
                    "{name} did not arrive with blocking off: {:?}",
                    server.reached.lock().unwrap()
                );
            }
        } else {
            let asked_about = |name: &str| {
                hook.asked()
                    .into_iter()
                    .filter(|entry| entry.question.address.ends_with(&format!("/{name}-{run}")))
                    .collect::<Vec<_>>()
            };
            work(&engine, &mut seen, Duration::from_secs(60), || {
                late.iter().all(|name| !asked_about(name).is_empty())
            });
            work(&engine, &mut seen, Duration::from_secs(3), || false);
            let left = address(&format!("/leave?{run}")).to_string();
            let arrived: Vec<_> = late
                .iter()
                .filter(|name| server.reached(&format!("/{name}-{run}")))
                .collect();
            assert!(
                arrived.is_empty(),
                "these reached the server after their tab was closed: {arrived:?}"
            );
            // The switch is asked about the page of a tab: the closed one, or the one that stays.
            // Once the history is cleared, the frames' requests have no known page in one process.
            let stays = address(&format!("/stay?{run}")).to_string();
            let switched = switch_asked.lock().unwrap().clone();
            assert!(
                switched.iter().all(|page| *page == left ||
                    *page == stays ||
                    (cleared && page == UNKNOWN_PAGE)),
                "{switched:?}"
            );
            assert!(switched.contains(&left), "{switched:?}");
            for name in late {
                let entries = asked_about(name);
                assert!(!entries.is_empty(), "{name} was not asked about");
                // The beacon and the worker were told the page by their document; the frames
                // were not, and had it only from what the window remembered. With content
                // processes the first process writes the page into every request as it is
                // sent, so the frames' requests keep it too.
                let forgotten = cleared && !processes::asked();
                let source = if forgotten && ["after-framed", "after-boxed"].contains(&name) {
                    UNKNOWN_PAGE
                } else {
                    &left
                };
                for entry in entries {
                    assert_eq!(entry.answer, Answer::Stop, "{name}");
                    assert_eq!(entry.question.page, source, "the source of {name}");
                }
                // Its page is gone: nothing is counted for the page that is open.
                assert!(
                    !counted(&seen, &format!("/{name}-{run}")),
                    "{name} was counted for another tab: {seen:?}"
                );
            }
        }
    }
}
