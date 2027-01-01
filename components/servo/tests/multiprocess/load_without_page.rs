// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Loads that are answered without a page: 204, 205, or a file to download (issue #1388).

use std::cell::{Cell, RefCell};
use std::io::{Read, Write};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use servo::{LoadStatus, WebView, WebViewBuilder, WebViewDelegate};
use servo_config::opts;
use servo_config::prefs::Preferences;
use url::Url;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{BUSY_MACHINE_LIMIT, first_page_seen, spin_for_at_most, wait_for_title_within};

tests![
    test_tab_load_without_page_in_one_process,
    test_tab_load_without_page_in_several_processes,
    test_first_load_without_page_in_one_process,
    test_first_load_without_page_in_several_processes,
    test_frame_load_without_page_in_one_process,
    test_frame_load_without_page_in_several_processes,
];

/// A server on the loopback address. The last part of a path names the answer without a page:
/// `/none/...` is always answered with it, and `/later/...` from the second request on.
struct Server {
    port: u16,
    requests: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn new() -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("A listener");
        let port = listener
            .local_addr()
            .expect("The listener's address")
            .port();
        let requests = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen = requests.clone();
        std::thread::spawn(move || {
            // The requests that are never answered.
            let held = Arc::new(Mutex::new(Vec::new()));
            for mut stream in listener.incoming().flatten() {
                let seen = seen.clone();
                let held = held.clone();
                std::thread::spawn(move || {
                    let mut request = [0; 4096];
                    let length = stream.read(&mut request).unwrap_or(0);
                    let request = String::from_utf8_lossy(&request[..length]);
                    let Some(path) = request.split(' ').nth(1) else {
                        return;
                    };
                    let before = {
                        let mut seen = seen.lock().unwrap();
                        let before = seen.iter().filter(|seen| *seen == path).count();
                        seen.push(path.to_owned());
                        before
                    };
                    if path == "/held" {
                        held.lock().unwrap().push(stream);
                        return;
                    }
                    let without_page =
                        path.starts_with("/none/") || (path.starts_with("/later/") && before > 0);
                    let answer = if without_page && path.contains("/204") {
                        "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n".to_owned()
                    } else if without_page && path.contains("/205") {
                        "HTTP/1.1 205 Reset Content\r\nContent-Length: 0\r\n\
                         Connection: close\r\n\r\n"
                            .to_owned()
                    } else if without_page {
                        "HTTP/1.1 200 OK\r\nContent-Disposition: attachment\r\n\
                         Content-Length: 4\r\nConnection: close\r\n\r\nfile"
                            .to_owned()
                    } else {
                        let body = page(path, port);
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\
                             Cache-Control: no-store\r\nContent-Length: {}\r\n\
                             Connection: close\r\n\r\n{body}",
                            body.len()
                        )
                    };
                    let _ = stream.write_all(answer.as_bytes());
                });
            }
        });
        Self { port, requests }
    }

    fn url(&self, path: &str) -> Url {
        Url::parse(&format!("http://localhost:{}{path}", self.port)).expect("A URL")
    }

    fn requests_for(&self, path: &str) -> usize {
        let requests = self.requests.lock().unwrap();
        requests.iter().filter(|seen| *seen == path).count()
    }
}

/// The page at `path`. `/around/...` has a frame of another site (`127.0.0.1`, the page itself
/// being at `localhost`) that loads the rest of the path.
fn page(path: &str, port: u16) -> String {
    let other = format!("http://127.0.0.1:{port}");
    if let Some(frame) = path.strip_prefix("/around") {
        format!(
            "<!DOCTYPE html><title>loading</title>\
             <body onload=\"document.title = 'loaded'\"><iframe src='{other}{frame}'></iframe>"
        )
    } else if let Some(kind) = path.strip_prefix("/goes-on/") {
        // Never loaded itself, so that only the load it starts can end the wait around it.
        format!("<!DOCTYPE html><img src='/held'><script>location.href = '/none/{kind}'</script>")
    } else {
        let kind = path.rsplit('/').next().unwrap_or_default();
        format!("<!DOCTYPE html><title>page</title><a href='/none/{kind}'>a link</a>")
    }
}

/// Keeps each address that the tab said it waits for.
#[derive(Default)]
struct PendingLoads {
    said: RefCell<Vec<Option<Url>>>,
    status: Cell<Option<LoadStatus>>,
}

impl WebViewDelegate for PendingLoads {
    fn notify_new_frame_ready(&self, webview: WebView) {
        webview.paint();
    }

    fn notify_load_status_changed(&self, _webview: WebView, status: LoadStatus) {
        self.status.set(Some(status));
    }

    fn notify_pending_load_changed(&self, _webview: WebView, url: Option<Url>) {
        self.said.borrow_mut().push(url);
    }
}

fn servo_test_with(multiprocess: bool) -> ServoTest {
    ServoTest::new_with_builder(move |builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        // Back asks the server again.
        preferences.session_history_max_length = 0;
        builder.opts(opts).preferences(preferences)
    })
}

/// A tab that shows `url`.
fn tab_showing(servo_test: &ServoTest, url: &Url) -> (WebView, Rc<PendingLoads>) {
    let delegate = Rc::new(PendingLoads::default());
    let tab = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.clone())
        .delegate(delegate.clone())
        .build();
    wait_for_page(servo_test, &tab, url);
    (tab, delegate)
}

fn wait_for_page(servo_test: &ServoTest, tab: &WebView, url: &Url) {
    let failed = spin_for_at_most(servo_test, BUSY_MACHINE_LIMIT, || {
        tab.url().as_ref() != Some(url) ||
            tab.load_status() != LoadStatus::Complete ||
            tab.pending_load_url().is_some()
    });
    assert!(!failed, "{url} did not load: {:?}", tab.load_status());
    first_page_seen();
}

/// Makes the load with `act`, which the server answers without a page, and checks that the tab
/// stays on `shown` and no longer loads.
fn check_load_ends(
    servo_test: &ServoTest,
    server: &Server,
    (tab, delegate): (&WebView, &PendingLoads),
    path: &str,
    shown: &Url,
    how: &str,
    act: impl FnOnce(),
) {
    let requests = server.requests_for(path);
    let said = delegate.said.borrow().len();
    act();
    let failed = spin_for_at_most(servo_test, BUSY_MACHINE_LIMIT, || {
        let waited = delegate.said.borrow()[said..].iter().any(Option::is_some);
        server.requests_for(path) == requests ||
            !waited ||
            tab.pending_load_url().is_some() ||
            tab.load_status() != LoadStatus::Complete
    });
    assert!(
        !failed,
        "{how}, {path}: {:?}, waits for {:?}, {} requests",
        tab.load_status(),
        tab.pending_load_url(),
        server.requests_for(path) - requests
    );
    assert_eq!(tab.url().as_ref(), Some(shown), "{how}, {path}");
    assert_ne!(
        delegate.status.get(),
        Some(LoadStatus::Started),
        "{how}, {path}"
    );
}

fn test_tab_load_without_page(multiprocess: bool) {
    let servo_test = servo_test_with(multiprocess);
    let server = Server::new();

    for kind in ["204", "205", "download"] {
        let reloaded = format!("/later/reload/{kind}");
        let shown = server.url(&reloaded);
        let (tab, delegate) = tab_showing(&servo_test, &shown);
        check_load_ends(
            &servo_test,
            &server,
            (&tab, &delegate),
            &reloaded,
            &shown,
            "reload",
            || tab.reload(),
        );
        assert_eq!(delegate.status.get(), Some(LoadStatus::Complete), "{kind}");

        let nothing = format!("/none/{kind}");
        check_load_ends(
            &servo_test,
            &server,
            (&tab, &delegate),
            &nothing,
            &shown,
            "typed address",
            || tab.load(server.url(&nothing)),
        );
        check_load_ends(
            &servo_test,
            &server,
            (&tab, &delegate),
            &nothing,
            &shown,
            "link",
            || {
                let script = "document.querySelector('a').click()";
                let _ = evaluate_javascript(&servo_test, tab.clone(), script);
            },
        );

        let left = format!("/later/back/{kind}");
        let second = server.url("/second");
        let (tab, delegate) = tab_showing(&servo_test, &server.url(&left));
        tab.load(second.clone());
        wait_for_page(&servo_test, &tab, &second);
        check_load_ends(
            &servo_test,
            &server,
            (&tab, &delegate),
            &left,
            &second,
            "Back",
            || {
                tab.go_back(1);
            },
        );
    }
}

fn test_tab_load_without_page_in_one_process() {
    test_tab_load_without_page(false);
}

fn test_tab_load_without_page_in_several_processes() {
    test_tab_load_without_page(true);
}

/// A tab whose first load is answered without a page has no page, and still loads the next
/// address (issue #1508).
fn test_first_load_without_page(multiprocess: bool) {
    let servo_test = servo_test_with(multiprocess);
    let server = Server::new();

    for kind in ["204", "205", "download"] {
        let nothing = format!("/none/{kind}");
        let delegate = Rc::new(PendingLoads::default());
        let tab = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .url(server.url(&nothing))
            .delegate(delegate.clone())
            .build();
        let failed = spin_for_at_most(&servo_test, Duration::from_secs(10), || {
            delegate.status.get() != Some(LoadStatus::Stopped)
        });
        assert!(!failed, "{kind}: {:?}", delegate.status.get());

        // Twice, so that a second address without a page does not use the tab up either.
        let requests = server.requests_for(&nothing);
        tab.load(server.url(&nothing));
        let failed = spin_for_at_most(&servo_test, Duration::from_secs(10), || {
            server.requests_for(&nothing) == requests || tab.pending_load_url().is_some()
        });
        assert!(!failed, "{kind}: the second address was not asked for");

        let next = server.url("/next");
        tab.load(next.clone());
        wait_for_page(&servo_test, &tab, &next);
    }
}

fn test_first_load_without_page_in_one_process() {
    test_first_load_without_page(false);
}

fn test_first_load_without_page_in_several_processes() {
    test_first_load_without_page(true);
}

/// The page around a frame of another site gets its `load` event when the frame's load is
/// answered without a page: the load of its `src`, and one that the frame starts itself.
fn test_frame_load_without_page(multiprocess: bool) {
    let servo_test = servo_test_with(multiprocess);
    let server = Server::new();

    for path in [
        "/around/none/204",
        "/around/none/205",
        "/around/goes-on/204",
        "/around/goes-on/205",
    ] {
        let tab = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .url(server.url(path))
            .delegate(Rc::new(PendingLoads::default()))
            .build();
        let limit = BUSY_MACHINE_LIMIT;
        let failed = spin_for_at_most(&servo_test, limit, || {
            tab.load_status() != LoadStatus::Complete
        });
        assert!(!failed, "{path}: {:?}", tab.load_status());
        first_page_seen();
        assert!(
            wait_for_title_within(&servo_test, &tab, "loaded", BUSY_MACHINE_LIMIT),
            "{path}: the page got no `load` event"
        );
    }
}

fn test_frame_load_without_page_in_one_process() {
    test_frame_load_without_page(false);
}

fn test_frame_load_without_page_in_several_processes() {
    test_frame_load_without_page(true);
}
