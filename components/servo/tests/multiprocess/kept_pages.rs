// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A tab does not keep the process of every site that it has left (issue #1170): the first
//! address takes the place of `about:blank`, the pages that the histories keep alive have a bound
//! for the whole browser, and one that was let go comes back where it was.

use std::cell::RefCell;
use std::path::PathBuf;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use http::header::{CACHE_CONTROL, CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Body, Bytes, Frame, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{Server, make_body, make_server};
use servo::{
    CreateNewWebViewRequest, JSValue, RenderingContext, WebView, WebViewBuilder, WebViewDelegate,
};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, evaluate_javascript};
use crate::multiprocess::process_end::is_running;
use crate::{
    CONTENT_PROCESS_LIST_VARIABLE, comes_true, content_processes, spin_for_at_most, wait_for_title,
};

tests![
    test_the_first_address_takes_the_place_of_about_blank,
    test_a_link_on_a_written_blank_page_adds_to_the_history,
    test_a_written_window_keeps_its_page,
    test_a_page_scrolled_while_it_loads_again_stays_there,
    test_a_page_left_before_it_has_loaded_again_keeps_its_place,
    test_the_saved_place_goes_before_the_fragment,
    test_the_tab_left_longest_ago_gives_up_its_page_first,
    test_three_left_pages_are_kept_by_default,
    test_a_page_let_go_at_once_comes_back_where_it_was_in_one_process,
    test_a_page_let_go_at_once_comes_back_where_it_was_in_several_processes,
];

fn engine(multiprocess: bool, kept_pages: i64) -> ServoTest {
    ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.session_history_max_kept_pages = kept_pages;
        builder.opts(opts).preferences(preferences)
    })
}

/// Every page has its path as its title, is long enough to scroll and has a place `#mark`.
fn server() -> (Server, Url) {
    let (server, url, _) = holding_server();
    (server, url)
}

/// The body of a picture, which does not end while the flag is set, without holding a thread of
/// the server.
struct HeldBody {
    hold: Arc<AtomicBool>,
    begun: Instant,
    ended: bool,
}

impl Body for HeldBody {
    type Data = Bytes;
    type Error = hyper::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, hyper::Error>>> {
        if self.hold.load(Ordering::SeqCst) && self.begun.elapsed() < Duration::from_secs(8) {
            let waker = context.waker().clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(10));
                waker.wake();
            });
            return Poll::Pending;
        }
        if self.ended {
            return Poll::Ready(None);
        }
        self.ended = true;
        Poll::Ready(Some(Ok(Frame::data(Bytes::from_static(b"no picture")))))
    }
}

/// As [`server`]. `/slow` has a picture, which is not answered while the flag is set. Each answer
/// names a picture of its own: one that the engine has already would not be waited for.
fn holding_server() -> (Server, Url, Arc<AtomicBool>) {
    let hold = Arc::new(AtomicBool::new(false));
    let held = hold.clone();
    let pictures = AtomicUsize::new(0);
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let path = request.uri().path();
            if path == "/picture" {
                *response.body_mut() = BoxBody::new(HeldBody {
                    hold: held.clone(),
                    begun: Instant::now(),
                    ended: false,
                });
                return;
            }
            let picture = if path == "/slow" {
                let number = pictures.fetch_add(1, Ordering::SeqCst);
                format!("<img src='/picture?{number}'>")
            } else {
                String::new()
            };
            let body = format!(
                "<!DOCTYPE html><title>{path}</title><body style='height: 3000px'>\
                 <div id='mark' style='position: absolute; top: 1000px'>mark</div>{picture}"
            );
            let headers = response.headers_mut();
            headers.insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
            *response.body_mut() = make_body(body.into_bytes());
        },
    );
    (server, url.url().into_url(), hold)
}

/// Run `script` in a page that may still be loading.
fn run_while_loading(servo_test: &ServoTest, tab: &WebView, script: &str) -> Option<JSValue> {
    let result = Rc::new(RefCell::new(None));
    let answer = result.clone();
    tab.evaluate_javascript(script, move |value| *answer.borrow_mut() = Some(value));
    spin_for_at_most(servo_test, Duration::from_secs(5), || {
        result.borrow().is_none()
    });
    result.take().and_then(Result::ok)
}

/// Leave `/slow`, let go at once, and go back to it with its picture held.
fn back_to_a_slow_page(servo_test: &ServoTest, url: &Url, hold: &AtomicBool) -> WebView {
    let tab = open(servo_test, address(url, "127.0.0.1", "/slow"), "/slow");
    mark(servo_test, &tab);
    tab.load(address(url, "localhost", "/away"));
    assert!(wait_for_title(servo_test, &tab, "/away"));
    hold.store(true, Ordering::SeqCst);
    tab.go_back(1);
    // Not `wait_for_title`: it waits until the page has loaded.
    let state = "location.pathname + ' ' + (document.readyState == 'complete')";
    let begun = Instant::now();
    loop {
        let answer = run_while_loading(servo_test, &tab, state);
        if answer == Some(JSValue::String("/slow false".into())) {
            return tab;
        }
        assert!(
            begun.elapsed() < Duration::from_secs(5),
            "the picture does not hold the page: {answer:?}"
        );
        spin_for_at_most(servo_test, Duration::from_millis(50), || true);
    }
}

fn test_a_page_scrolled_while_it_loads_again_stays_there() {
    let servo_test = engine(false, 0);
    let (_server, url, hold) = holding_server();
    let tab = back_to_a_slow_page(&servo_test, &url, &hold);
    let begun = Instant::now();
    while run_while_loading(&servo_test, &tab, "scrollTo(0, 200); scrollY") !=
        Some(JSValue::Number(200.))
    {
        assert!(begun.elapsed() < Duration::from_secs(5), "cannot scroll");
    }
    hold.store(false, Ordering::SeqCst);
    assert!(comes_true(
        &servo_test,
        &tab,
        "document.readyState == 'complete'"
    ));
    // The place is sent once the page has loaded: give it the time to arrive.
    spin_for_at_most(&servo_test, Duration::from_secs(1), || true);
    assert_eq!(
        evaluate_javascript(&servo_test, tab.clone(), "scrollY"),
        Ok(JSValue::Number(200.))
    );
}

fn test_a_page_left_before_it_has_loaded_again_keeps_its_place() {
    let servo_test = engine(false, 0);
    let (_server, url, hold) = holding_server();
    let tab = back_to_a_slow_page(&servo_test, &url, &hold);
    tab.load(address(&url, "localhost", "/elsewhere"));
    assert!(wait_for_title(&servo_test, &tab, "/elsewhere"));
    hold.store(false, Ordering::SeqCst);
    tab.go_back(1);
    assert!(wait_for_title(&servo_test, &tab, "/slow"));
    assert!(comes_true(&servo_test, &tab, LOADED_AGAIN));
}

fn test_the_saved_place_goes_before_the_fragment() {
    let servo_test = engine(false, 0);
    let (_server, url) = server();
    let mut first = address(&url, "127.0.0.1", "/first");
    first.set_fragment(Some("mark"));
    let tab = open(&servo_test, first, "/first");
    assert!(comes_true(&servo_test, &tab, "scrollY == 1000"));
    mark(&servo_test, &tab);
    tab.load(address(&url, "localhost", "/away"));
    assert!(wait_for_title(&servo_test, &tab, "/away"));
    tab.go_back(1);
    assert!(wait_for_title(&servo_test, &tab, "/first"));
    assert!(comes_true(&servo_test, &tab, LOADED_AGAIN));
}

/// Writes a page with a link to `next` into `document`, and nothing else.
fn written(document: &str, next: &Url) -> String {
    format!(
        "{document}.open(); {document}.write(\"<title>written</title><a href='{next}'>next</a>\"); \
         {document}.close();"
    )
}

/// The link of a written page was followed: the written page is still behind.
fn assert_added(servo_test: &ServoTest, tab: &WebView) {
    assert!(wait_for_title(servo_test, tab, "/next"));
    assert!(comes_true(servo_test, tab, "history.length == 2"));
    spin_for_at_most(servo_test, Duration::from_secs(5), || !tab.can_go_back());
    assert!(tab.can_go_back(), "the written page is gone");
}

fn test_a_link_on_a_written_blank_page_adds_to_the_history() {
    let servo_test = engine(false, 8);
    let (_server, url) = server();
    let tab = open(&servo_test, Url::parse("about:blank").expect("a URL"), "");
    let next = address(&url, "127.0.0.1", "/next");
    let write = written("document", &next) + " 0";
    evaluate_javascript(&servo_test, tab.clone(), write).expect("a written page");
    assert!(wait_for_title(&servo_test, &tab, "written"));
    let click = "document.querySelector('a').click(); 0";
    evaluate_javascript(&servo_test, tab.clone(), click).expect("a click");
    assert_added(&servo_test, &tab);
}

struct Popups {
    rendering_context: Rc<dyn RenderingContext>,
    opened: RefCell<Vec<WebView>>,
}

impl WebViewDelegate for Popups {
    fn request_create_new(&self, parent: WebView, request: CreateNewWebViewRequest) {
        let webview = request
            .builder(self.rendering_context.clone())
            .delegate(parent.delegate())
            .build();
        self.opened.borrow_mut().push(webview);
    }
}

fn test_a_written_window_keeps_its_page() {
    let servo_test = engine(false, 8);
    let (_server, url) = server();
    let delegate = Rc::new(Popups {
        rendering_context: servo_test.rendering_context.clone(),
        opened: Default::default(),
    });
    let opener = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(address(&url, "127.0.0.1", "/first"))
        .build();
    assert!(wait_for_title(&servo_test, &opener, "/first"));
    let next = address(&url, "127.0.0.1", "/next");
    let open_written = |name: &str| {
        let script = format!(
            "window.{name} = open(''); {} 0",
            written(&format!("{name}.document"), &next)
        );
        evaluate_javascript(&servo_test, opener.clone(), script).expect("a written window");
        let popup = delegate.opened.borrow().last().cloned().expect("a window");
        assert!(wait_for_title(&servo_test, &popup, "written"));
        popup
    };

    let followed = open_written("followed");
    let click = "followed.document.querySelector('a').click(); 0";
    evaluate_javascript(&servo_test, opener.clone(), click).expect("a click");
    assert_added(&servo_test, &followed);

    // An address that the person gives such a window is added too.
    let typed = open_written("typed");
    typed.load(next.clone());
    assert_added(&servo_test, &typed);

    // Each window holds the delegate, which holds the windows: without this the engine is never
    // shut down, and the process crashes as it ends.
    delegate.opened.borrow_mut().clear();
}

/// The page `path` of the site of `host`.
fn address(server: &Url, host: &str, path: &str) -> Url {
    let mut url = server.join(path).expect("a path");
    url.set_host(Some(host)).expect("a host");
    url
}

fn open(servo_test: &ServoTest, url: Url, title: &str) -> WebView {
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url)
        .build();
    assert!(wait_for_title(servo_test, &webview, title));
    webview
}

fn process_list() -> PathBuf {
    PathBuf::from(
        std::env::var(CONTENT_PROCESS_LIST_VARIABLE)
            .expect("The test program should have been started with a list of processes"),
    )
}

fn assert_ends(servo_test: &ServoTest, process: u32) {
    // Less than the time after which the first process ends one that does not end by itself.
    spin_for_at_most(servo_test, Duration::from_secs(5), || is_running(process));
    assert!(
        !is_running(process),
        "the process of the page is still there"
    );
}

fn test_the_first_address_takes_the_place_of_about_blank() {
    let list = process_list();
    let servo_test = engine(true, 8);
    let (_server, url) = server();
    let tab = open(&servo_test, Url::parse("about:blank").expect("a URL"), "");
    assert!(comes_true(
        &servo_test,
        &tab,
        "document.readyState == 'complete'"
    ));
    let processes = content_processes(&list);
    assert_eq!(processes.len(), 1, "{processes:?}");

    tab.load(address(&url, "127.0.0.1", "/first"));
    assert!(wait_for_title(&servo_test, &tab, "/first"));
    assert!(comes_true(&servo_test, &tab, "history.length == 1"));
    assert!(!tab.can_go_back());
    assert_ends(&servo_test, processes[0]);

    // Only the first one: the next is added.
    tab.load(address(&url, "127.0.0.1", "/second"));
    assert!(wait_for_title(&servo_test, &tab, "/second"));
    assert!(comes_true(&servo_test, &tab, "history.length == 2"));
}

/// Leave the page of `tab` scrolled, with a state and a mark that only the document itself has.
fn mark(servo_test: &ServoTest, tab: &WebView) {
    let script = "history.replaceState('kept', ''); scrollTo(0, 500); window.old = 1; scrollY";
    assert_eq!(
        evaluate_javascript(servo_test, tab.clone(), script),
        Ok(JSValue::Number(500.))
    );
}

/// The page that [`mark`] marked is loaded again, where it was.
const LOADED_AGAIN: &str = "window.old === undefined && history.state === 'kept' && scrollY == 500";

fn test_the_tab_left_longest_ago_gives_up_its_page_first() {
    let list = process_list();
    let servo_test = engine(true, 1);
    let (_server, url) = server();
    let first = open(&servo_test, address(&url, "127.0.0.1", "/first"), "/first");
    let second = open(
        &servo_test,
        address(&url, "127.0.0.1", "/second"),
        "/second",
    );
    let processes = content_processes(&list);
    assert_eq!(processes.len(), 2, "{processes:?}");

    for tab in [&first, &second] {
        mark(&servo_test, tab);
        tab.load(address(&url, "localhost", "/away"));
        assert!(wait_for_title(&servo_test, tab, "/away"));
    }
    assert_ends(&servo_test, processes[0]);
    assert!(is_running(processes[1]), "one page is kept");

    second.go_back(1);
    assert!(wait_for_title(&servo_test, &second, "/second"));
    assert!(comes_true(
        &servo_test,
        &second,
        "window.old === 1 && scrollY == 500"
    ));
    first.go_back(1);
    assert!(wait_for_title(&servo_test, &first, "/first"));
    assert!(comes_true(&servo_test, &first, LOADED_AGAIN));
}

/// A browser whose preference nobody has set keeps the last three pages that were left, and
/// loads the one before them again, where it was (issue #2638).
fn test_three_left_pages_are_kept_by_default() {
    let servo_test = engine(
        false,
        servo::Preferences::default().session_history_max_kept_pages,
    );
    let (_server, url) = server();
    let tab = open(&servo_test, address(&url, "127.0.0.1", "/0"), "/0");
    for path in ["/1", "/2", "/3", "/4"] {
        mark(&servo_test, &tab);
        tab.load(address(&url, "127.0.0.1", path));
        assert!(wait_for_title(&servo_test, &tab, path));
    }
    for path in ["/3", "/2", "/1"] {
        tab.go_back(1);
        assert!(wait_for_title(&servo_test, &tab, path));
        assert!(
            comes_true(&servo_test, &tab, "window.old === 1 && scrollY == 500"),
            "{path} was not kept"
        );
    }
    tab.go_back(1);
    assert!(wait_for_title(&servo_test, &tab, "/0"));
    assert!(comes_true(&servo_test, &tab, LOADED_AGAIN));
}

/// With no page kept, the page is closed before it has said where it was left.
fn let_go_at_once(multiprocess: bool) {
    let servo_test = engine(multiprocess, 0);
    let (_server, url) = server();
    let tab = open(&servo_test, address(&url, "127.0.0.1", "/first"), "/first");
    mark(&servo_test, &tab);
    tab.load(address(&url, "localhost", "/away"));
    assert!(wait_for_title(&servo_test, &tab, "/away"));
    tab.go_back(1);
    assert!(wait_for_title(&servo_test, &tab, "/first"));
    assert!(comes_true(&servo_test, &tab, LOADED_AGAIN));
}

fn test_a_page_let_go_at_once_comes_back_where_it_was_in_one_process() {
    let_go_at_once(false);
}

fn test_a_page_let_go_at_once_comes_back_where_it_was_in_several_processes() {
    let_go_at_once(true);
}
