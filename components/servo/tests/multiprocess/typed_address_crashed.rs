// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Issue #1499: an address that the person asks for cuts a tab's ties also when the tab's page
//! has crashed, or when a redirect leads to another site. A crash while the address loads ends
//! the load (issue #1383).
//! The two sites are one server under its two names, `localhost` and `127.0.0.1`.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use http::StatusCode;
use http::header::{CONTENT_TYPE, HeaderValue, LOCATION};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{Server, make_body, make_server};
use servo::{
    CreateNewWebViewRequest, JSValue, RenderingContext, WebView, WebViewBuilder, WebViewDelegate,
};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{
    CONTENT_PROCESS_LIST_VARIABLE, FIRST_PAGE_LIMIT, content_processes, first_page_seen, kill,
    page_limit, spin_for_at_most,
};

tests![
    test_a_typed_address_over_a_crashed_page_cuts_its_ties,
    test_an_address_of_the_crashed_pages_site_keeps_its_ties,
    test_a_crash_ends_a_typed_address_on_its_way_and_typing_it_again_cuts_ties,
    test_a_typed_address_that_is_redirected_to_another_site_cuts_ties,
    test_a_page_that_is_redirected_to_another_site_keeps_its_ties,
    test_a_reload_after_a_crash_that_is_redirected_keeps_its_ties,
];

#[derive(Default)]
struct ServerState {
    /// The requests for `/held`, which is answered when `released` is set.
    held: AtomicUsize,
    released: AtomicBool,
    /// The requests for `/once`, which redirects from the second one on.
    once: AtomicUsize,
}

/// What the tabs share: what to do when one of them crashes, and the tabs that pages opened.
struct Tabs {
    rendering_context: Rc<dyn RenderingContext>,
    opened: RefCell<Vec<WebView>>,
    crashes: Cell<u32>,
    load_on_crash: RefCell<Option<Url>>,
    reload_on_crash: Cell<bool>,
}

struct Delegate(Rc<Tabs>);

impl WebViewDelegate for Delegate {
    fn notify_new_frame_ready(&self, webview: WebView) {
        webview.paint();
    }

    fn notify_crashed(&self, webview: WebView, _reason: String, _backtrace: Option<String>) {
        self.0.crashes.set(self.0.crashes.get() + 1);
        if let Some(url) = self.0.load_on_crash.take() {
            webview.load(url);
        }
        if self.0.reload_on_crash.get() {
            webview.reload();
        }
    }

    fn request_create_new(&self, _parent: WebView, request: CreateNewWebViewRequest) {
        let webview = request
            .builder(self.0.rendering_context.clone())
            .delegate(Rc::new(Delegate(self.0.clone())))
            .build();
        self.0.opened.borrow_mut().push(webview);
    }
}

/// A tab of `localhost`, and the server.
struct Test {
    servo_test: ServoTest,
    tabs: Rc<Tabs>,
    opener: WebView,
    server: Arc<ServerState>,
    _http: Server,
    port: u16,
}

impl Drop for Test {
    fn drop(&mut self) {
        // The delegates hold this list, and so would keep the tabs, and Servo, for ever.
        let opened = std::mem::take(&mut *self.tabs.opened.borrow_mut());
        drop(opened);
    }
}

impl Test {
    fn new() -> Self {
        let servo_test = ServoTest::new_with_builder(|builder| {
            let mut opts = opts::Opts::default();
            opts.multiprocess = true;
            opts.hard_fail = false;
            builder.opts(opts)
        });
        // `nextest` ends a test after 20 seconds, without its message.
        servo_test.set_deadline(FIRST_PAGE_LIMIT + Duration::from_secs(4));
        let server = Arc::new(ServerState::default());
        let state = server.clone();
        let (http, url) = make_server(
            move |request: HyperRequest<Incoming>,
                  response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
                let path = request.uri().path().to_owned();
                let port = request
                    .headers()
                    .get("host")
                    .and_then(|host| host.to_str().ok()?.rsplit(':').next().map(str::to_owned))
                    .unwrap_or_default();
                let mut redirect = |host: &str| {
                    *response.status_mut() = StatusCode::FOUND;
                    let to = format!("http://{host}:{port}/landed");
                    response
                        .headers_mut()
                        .insert(LOCATION, HeaderValue::from_str(&to).expect("an address"));
                };
                match path.as_str() {
                    "/away" => return redirect("127.0.0.1"),
                    "/once" if state.once.fetch_add(1, Ordering::SeqCst) > 0 => {
                        return redirect("localhost");
                    },
                    "/held" => {
                        state.held.fetch_add(1, Ordering::SeqCst);
                        let start = Instant::now();
                        while !state.released.load(Ordering::SeqCst) &&
                            start.elapsed() < Duration::from_secs(15)
                        {
                            thread::sleep(Duration::from_millis(10));
                        }
                    },
                    _ => {},
                }
                response
                    .headers_mut()
                    .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
                let body = format!("<!DOCTYPE html><title>{path}</title><body>{path}");
                *response.body_mut() = make_body(body.into_bytes());
            },
        );
        let port = url.port().expect("the port of the server");
        let tabs = Rc::new(Tabs {
            rendering_context: servo_test.rendering_context.clone(),
            opened: Default::default(),
            crashes: Default::default(),
            load_on_crash: Default::default(),
            reload_on_crash: Default::default(),
        });
        let opener = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(Rc::new(Delegate(tabs.clone())))
            .url(on("localhost", port, "/opener"))
            .build();
        let test = Test {
            servo_test,
            tabs,
            opener,
            server,
            _http: http,
            port,
        };
        test.shows(&test.opener, "localhost", "/opener");
        test
    }

    fn url(&self, host: &str, path: &str) -> Url {
        on(host, self.port, path)
    }

    fn until(&self, what: &str, done: impl Fn() -> bool) {
        let timed_out = spin_for_at_most(
            &self.servo_test,
            page_limit(Duration::from_secs(10)),
            || !done(),
        );
        assert!(!timed_out, "gave up waiting for {what}");
    }

    fn comes_true(&self, webview: &WebView, script: &str) {
        let start = Instant::now();
        let limit = page_limit(Duration::from_secs(10));
        while evaluate_javascript(&self.servo_test, webview.clone(), script) !=
            Ok(JSValue::Boolean(true))
        {
            assert!(start.elapsed() < limit, "never true: {script}");
            spin_for_at_most(&self.servo_test, Duration::from_millis(50), || true);
        }
        first_page_seen();
    }

    fn shows(&self, webview: &WebView, host: &str, path: &str) {
        self.comes_true(
            webview,
            &format!(
                "location.hostname === '{host}' && location.pathname === '{path}' && \
                 document.title === '{path}'"
            ),
        );
    }

    /// The tab that the opener opens with the page of `path` of `host`, as `window.popup`.
    fn popup(&self, host: &str, path: &str) -> WebView {
        let url = self.url(host, path);
        let result = evaluate_javascript(
            &self.servo_test,
            self.opener.clone(),
            format!("window.popup = open('{url}'); null"),
        );
        assert!(result.is_ok(), "{result:?}");
        self.until("the pop-up", || !self.tabs.opened.borrow().is_empty());
        let popup = self.tabs.opened.borrow()[0].clone();
        self.shows(&popup, host, path);
        popup
    }

    /// A pop-up of another site, and the process that was started for it.
    fn popup_in_its_own_process(&self, path: &str) -> (WebView, u32) {
        let list = PathBuf::from(
            std::env::var(CONTENT_PROCESS_LIST_VARIABLE)
                .expect("The test program should have been started with a list of processes"),
        );
        let before = content_processes(&list);
        let popup = self.popup("127.0.0.1", path);
        let started: Vec<u32> = content_processes(&list)
            .into_iter()
            .filter(|process| !before.contains(process))
            .collect();
        let [process] = started[..] else {
            panic!("one process should have been started: {started:?}");
        };
        (popup, process)
    }

    /// Neither the pop-up nor the opener has a hold on the other.
    fn is_cut(&self, popup: &WebView) {
        self.comes_true(popup, "window.opener === null");
        self.comes_true(&self.opener, "window.popup.closed");
    }

    /// A time in which anything that is on its way arrives.
    fn settle(&self) {
        spin_for_at_most(&self.servo_test, Duration::from_secs(1), || true);
    }
}

fn on(host: &str, port: u16, path: &str) -> Url {
    Url::parse(&format!("http://{host}:{port}{path}")).expect("a URL")
}

fn test_a_typed_address_over_a_crashed_page_cuts_its_ties() {
    let test = Test::new();
    let (popup, process) = test.popup_in_its_own_process("/popup");
    // Asked for before the crash page is there, and judged by the lost page: the opener's
    // site is another one than the pop-up showed.
    *test.tabs.load_on_crash.borrow_mut() = Some(test.url("localhost", "/typed"));
    kill(process);
    test.shows(&popup, "localhost", "/typed");
    test.is_cut(&popup);
}

fn test_an_address_of_the_crashed_pages_site_keeps_its_ties() {
    let test = Test::new();
    let (popup, process) = test.popup_in_its_own_process("/popup");
    *test.tabs.load_on_crash.borrow_mut() = Some(test.url("127.0.0.1", "/same"));
    kill(process);
    test.shows(&popup, "127.0.0.1", "/same");
    test.comes_true(&popup, "window.opener !== null");
    test.comes_true(&test.opener, "!window.popup.closed");
}

fn test_a_crash_ends_a_typed_address_on_its_way_and_typing_it_again_cuts_ties() {
    let test = Test::new();
    let (popup, process) = test.popup_in_its_own_process("/popup");
    popup.load(test.url("localhost", "/held"));
    test.until("the request", || {
        test.server.held.load(Ordering::SeqCst) == 1
    });
    kill(process);
    test.until("the crash", || test.tabs.crashes.get() == 1);
    test.comes_true(
        &popup,
        "!!document.body?.textContent.includes('Servo crashed!')",
    );
    // The answer comes after all, and nothing waits for it.
    test.server.released.store(true, Ordering::SeqCst);
    test.settle();
    test.comes_true(
        &popup,
        "!!document.body?.textContent.includes('Servo crashed!')",
    );
    test.comes_true(&test.opener, "!window.popup.closed");

    popup.load(test.url("localhost", "/typed"));
    test.shows(&popup, "localhost", "/typed");
    test.is_cut(&popup);
}

fn test_a_typed_address_that_is_redirected_to_another_site_cuts_ties() {
    let test = Test::new();
    let popup = test.popup("localhost", "/popup");
    popup.load(test.url("localhost", "/away"));
    test.shows(&popup, "127.0.0.1", "/landed");
    test.is_cut(&popup);
}

fn test_a_page_that_is_redirected_to_another_site_keeps_its_ties() {
    let test = Test::new();
    let popup = test.popup("localhost", "/popup");
    let result = evaluate_javascript(&test.servo_test, popup.clone(), "location = '/away'; null");
    assert!(result.is_ok(), "{result:?}");
    test.shows(&popup, "127.0.0.1", "/landed");
    test.comes_true(&popup, "window.opener !== null");
    test.comes_true(&test.opener, "!window.popup.closed");
}

fn test_a_reload_after_a_crash_that_is_redirected_keeps_its_ties() {
    let test = Test::new();
    let (popup, process) = test.popup_in_its_own_process("/once");
    test.tabs.reload_on_crash.set(true);
    kill(process);
    test.shows(&popup, "localhost", "/landed");
    assert_eq!(test.tabs.crashes.get(), 1);
    test.comes_true(&test.opener, "!window.popup.closed");
}
