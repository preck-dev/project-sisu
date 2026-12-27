// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Back before a page with an `unload` listener has said that it is to be discarded (issue
//! #1619): it is loaded again, and what the person asks for meanwhile is not lost. A page that
//! is destroyed because its window closes is not loaded again.
//!
//! The first page's `unload` listener takes [`UNLOAD`]. The next page is of another site and so
//! of another content process: it is there, and the person goes back, before the first page has
//! said that it is to be discarded. Where the machine takes longer than [`UNLOAD`] for that,
//! the tests pass without showing anything.

use std::cell::{Cell, RefCell};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use servo::{
    CreateNewWebViewRequest, LoadStatus, RenderingContext, WebView, WebViewBuilder, WebViewDelegate,
};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};
use crate::spin_for_at_most;

tests![
    test_back_before_the_left_page_is_discarded_in_several_processes,
    test_address_while_the_page_is_loaded_again_in_several_processes,
    test_address_before_the_left_page_is_discarded_in_several_processes,
    test_a_window_that_closes_does_not_load_its_page_again_in_several_processes,
];

const UNLOAD: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Server {
    requests: Mutex<Vec<String>>,
}

impl Server {
    fn count(&self, path: &str) -> usize {
        let requests = self.requests.lock().unwrap();
        requests.iter().filter(|request| *request == path).count()
    }
}

/// `/first` has the slow `unload` listener, and asks for `/state-` and its history state if it
/// is loaded with one; `/opener` opens a tab with `/kept`. `delay` says how
/// long the answer to the given request (the path, and how often it has been asked for) waits.
fn server(delay: impl Fn(&str, usize) -> Duration + Send + Sync + 'static) -> (u16, Arc<Server>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("A listener");
    let port = listener
        .local_addr()
        .expect("The listener's address")
        .port();
    let server = Arc::new(Server::default());
    let noted = server.clone();
    let delay = Arc::new(delay);
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let (server, delay) = (noted.clone(), delay.clone());
            std::thread::spawn(move || {
                let mut request = [0; 4096];
                let length = stream.read(&mut request).unwrap_or(0);
                let request = String::from_utf8_lossy(&request[..length]).into_owned();
                let Some(path) = request.split(' ').nth(1) else {
                    return;
                };
                server.requests.lock().unwrap().push(path.to_owned());
                std::thread::sleep(delay(path, server.count(path)));
                let script = match path {
                    "/first" => format!(
                        "<script>onunload = () => {{ const end = Date.now() + {}; \
                         while (Date.now() < end) {{}} }}; \
                         if (history.state) fetch('/state-' + history.state)</script>",
                        UNLOAD.as_millis()
                    ),
                    "/opener" => "<script>open('/kept')</script>".to_owned(),
                    _ => String::new(),
                };
                let body = format!("<!DOCTYPE html><title>{}</title>{script}", &path[1..]);
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n\
                     Connection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    (port, server)
}

fn address(host: &str, port: u16, path: &str) -> Url {
    Url::parse(&format!("http://{host}:{port}{path}")).expect("A URL")
}

fn servo_test() -> ServoTest {
    ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        builder.opts(opts)
    })
}

fn wait_until(servo_test: &ServoTest, what: &str, there: impl Fn() -> bool) {
    assert!(
        !spin_for_at_most(servo_test, Duration::from_secs(30), || !there()),
        "gave up waiting for {what}"
    );
}

/// The address too: a title can be there before the tab shows its page, while the status is
/// still the old page's (see `loaded_again.rs`).
fn wait_for_page(servo_test: &ServoTest, tab: &WebView, title: &str) {
    wait_until(servo_test, title, || {
        tab.page_title().as_deref() == Some(title) &&
            tab.load_status() == LoadStatus::Complete &&
            tab.url().is_some_and(|url| url.path()[1..] == *title)
    });
}

/// A tab that has shown `/first`, then `/next` of another site, and is asked to go back.
fn went_back(servo_test: &ServoTest, port: u16) -> WebView {
    let tab = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(address("localhost", port, "/first"))
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .build();
    wait_for_page(servo_test, &tab, "first");
    let _ = evaluate_javascript(servo_test, tab.clone(), "history.replaceState('kept', '')");
    tab.load(address("127.0.0.1", port, "/next"));
    wait_for_page(servo_test, &tab, "next");
    tab.go_back(1);
    tab
}

fn test_back_before_the_left_page_is_discarded_in_several_processes() {
    let (port, server) = server(|_, _| Duration::ZERO);
    let servo_test = servo_test();
    let tab = went_back(&servo_test, port);
    wait_until(&servo_test, "the second request", || {
        server.count("/first") == 2
    });
    // With the history state that it had.
    wait_until(&servo_test, "the history state", || {
        server.count("/state-kept") == 1
    });
    wait_for_page(&servo_test, &tab, "first");
}

/// The page is being loaded again, and the server is slow about it.
fn test_address_while_the_page_is_loaded_again_in_several_processes() {
    let (port, server) = server(|path, time| match (path, time) {
        ("/first", 2) => Duration::from_secs(60),
        _ => Duration::ZERO,
    });
    let servo_test = servo_test();
    let tab = went_back(&servo_test, port);
    wait_until(&servo_test, "the second request", || {
        server.count("/first") == 2
    });
    tab.load(address("127.0.0.1", port, "/other"));
    wait_for_page(&servo_test, &tab, "other");
    tab.go_back(1);
    wait_until(&servo_test, "the third request", || {
        server.count("/first") == 3
    });
    wait_for_page(&servo_test, &tab, "first");
}

/// The next address is on its way when the page says that it is to be discarded.
fn test_address_before_the_left_page_is_discarded_in_several_processes() {
    let (port, server) = server(|path, _| match path {
        "/other" => UNLOAD * 2,
        _ => Duration::ZERO,
    });
    let servo_test = servo_test();
    let tab = went_back(&servo_test, port);
    tab.load(address("127.0.0.1", port, "/other"));
    wait_for_page(&servo_test, &tab, "other");
    // Nothing is loaded again while another page is on its way here.
    assert_eq!(server.count("/first"), 1);
    tab.go_back(1);
    wait_until(&servo_test, "another request", || {
        server.count("/first") >= 2
    });
    wait_for_page(&servo_test, &tab, "first");
}

#[derive(Default)]
struct Opened {
    tab: RefCell<Option<WebView>>,
    closed: Cell<bool>,
}

/// The delegate of the opener and of the tab it opens.
struct Opens {
    opened: Rc<Opened>,
    rendering_context: Rc<dyn RenderingContext>,
}

impl WebViewDelegate for Opens {
    fn notify_new_frame_ready(&self, webview: WebView) {
        webview.paint();
    }

    fn request_create_new(&self, _parent: WebView, request: CreateNewWebViewRequest) {
        let tab = request
            .builder(self.rendering_context.clone())
            .delegate(Rc::new(Opens {
                opened: self.opened.clone(),
                rendering_context: self.rendering_context.clone(),
            }))
            .build();
        *self.opened.tab.borrow_mut() = Some(tab);
    }

    fn notify_closed(&self, _webview: WebView) {
        self.opened.closed.set(true);
    }
}

/// A page without an `unload` listener is kept when it is left, and is shown again without a
/// request. Closing its window destroys it, which is no reason to load it again.
fn test_a_window_that_closes_does_not_load_its_page_again_in_several_processes() {
    let (port, server) = server(|_, _| Duration::ZERO);
    let servo_test = servo_test();
    let opened = Rc::new(Opened::default());
    let _opener = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(Opens {
            opened: opened.clone(),
            rendering_context: servo_test.rendering_context.clone(),
        }))
        .url(address("localhost", port, "/opener"))
        .build();
    wait_until(&servo_test, "the opened tab", || {
        opened.tab.borrow().is_some()
    });
    let tab = opened.tab.borrow().clone().expect("The opened tab");
    wait_for_page(&servo_test, &tab, "kept");
    tab.load(address("localhost", port, "/next"));
    wait_for_page(&servo_test, &tab, "next");
    tab.go_back(1);
    wait_for_page(&servo_test, &tab, "kept");
    assert_eq!(server.count("/kept"), 1);

    let _ = evaluate_javascript(&servo_test, tab.clone(), "window.close()");
    wait_until(&servo_test, "the tab to close", || opened.closed.get());
    spin_for_at_most(&servo_test, Duration::from_secs(2), || true);
    assert_eq!(server.count("/kept"), 1);
    // The opened tab holds Servo, which must shut down before the program ends.
    opened.tab.borrow_mut().take();
}
