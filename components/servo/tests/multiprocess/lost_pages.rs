// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a lost content process takes with it (issue #1241): a frame, a page of the history, or
//! the page of a tab with what it added to the history.

use std::cell::{Cell, RefCell};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{Server, make_body, make_server};
use servo::{JSValue, TraversalId, UserContentManager, WebView, WebViewBuilder, WebViewDelegate};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{
    CONTENT_PROCESS_LIST_VARIABLE, FIRST_PAGE_LIMIT, content_processes, content_processes_since,
    first_page_seen, kill, page_limit, spin_for_at_most,
};

tests![
    test_a_lost_frame_shows_the_crash_page_in_its_place,
    test_a_lost_sandboxed_srcdoc_frame_has_its_text_again,
    test_a_frame_whose_first_page_is_lost_shows_the_crash_page,
    test_a_lost_page_of_the_history_is_loaded_again_by_back,
    test_history_pages_stay_when_the_page_of_a_tab_is_lost,
    test_back_and_forward_load_the_pushed_entries_of_a_lost_page_again,
    test_stop_leaves_the_crash_page,
    test_an_address_just_after_a_crash_keeps_the_pushed_entries_apart,
    test_reload_just_after_a_crash_keeps_the_pushed_entries_apart,
    test_back_just_after_a_crash_is_not_undone_by_the_crash_page,
    test_a_frame_whose_load_from_history_is_lost_keeps_the_crash_page_in_that_entry,
    test_a_tab_sent_to_about_srcdoc_shows_an_error,
];

/// Run in every page of the tab. A frame tells the page around it what it is, and presses its
/// button when that page asks.
const TELL: &str = "
if (self !== parent) {
    addEventListener('load', () => parent.postMessage(
        document.body.textContent.includes('Servo crashed!') ? 'crashed' :
            document.getElementById('text')?.textContent ?? 'frame', '*'));
    addEventListener('message', () => document.querySelector('button').click());
}";

#[derive(Default)]
pub(crate) struct Delegate {
    pub(crate) crashes: Cell<u32>,
    /// The address of the tab when it was last told of a crash.
    pub(crate) url_at_crash: RefCell<Option<Url>>,
    stop_on_crash: Cell<bool>,
    back_on_crash: Cell<bool>,
    pub(crate) reload_on_crash: Cell<bool>,
    load_on_crash: RefCell<Option<Url>>,
    /// The Back and Forward that the engine has said are over.
    pub(crate) traversed: RefCell<Vec<TraversalId>>,
}

impl WebViewDelegate for Delegate {
    fn notify_traversal_complete(&self, _webview: WebView, traversal: TraversalId) {
        self.traversed.borrow_mut().push(traversal);
    }

    fn notify_crashed(&self, webview: WebView, _reason: String, _backtrace: Option<String>) {
        self.crashes.set(self.crashes.get() + 1);
        *self.url_at_crash.borrow_mut() = webview.url();
        if self.stop_on_crash.get() {
            webview.stop();
        }
        if self.back_on_crash.get() {
            webview.go_back(1);
        }
        if self.reload_on_crash.get() {
            webview.reload();
        }
        if let Some(url) = self.load_on_crash.take() {
            webview.load(url);
        }
    }
}

/// A tab in several processes, with a server whose pages have their path as title. `localhost`
/// and `127.0.0.1` are two sites of it.
pub(crate) struct Tab {
    servo_test: ServoTest,
    pub(crate) webview: WebView,
    pub(crate) delegate: Rc<Delegate>,
    _server: Server,
    port: u16,
    asked: Arc<Mutex<Vec<String>>>,
    pub(crate) list: PathBuf,
}

impl Tab {
    /// A tab that shows `/first` of `localhost`.
    pub(crate) fn open() -> Tab {
        let list = PathBuf::from(
            std::env::var(CONTENT_PROCESS_LIST_VARIABLE)
                .expect("The test program should have been started with a list of processes"),
        );
        let servo_test = ServoTest::new_with_builder(|builder| {
            let mut opts = opts::Opts::default();
            opts.multiprocess = true;
            opts.hard_fail = false;
            builder.opts(opts)
        });
        // `nextest` ends a test without its message: after 20 seconds, in CI on Windows after
        // 60. There a busy machine took more than 34 for one of these tests (issue #2816).
        servo_test.set_deadline(
            FIRST_PAGE_LIMIT + Duration::from_secs(if cfg!(windows) { 20 } else { 4 }),
        );
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let record = asked.clone();
        let (server, url) = make_server(
            move |request: HyperRequest<Incoming>,
                  response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
                let path = request.uri().path().to_owned();
                let body = format!("<!DOCTYPE html><title>{path}</title><body>{path}");
                record.lock().unwrap().push(path);
                response
                    .headers_mut()
                    .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
                *response.body_mut() = make_body(body.into_bytes());
            },
        );
        let port = url.port().expect("the port of the server");
        let delegate = Rc::new(Delegate::default());
        let user_content_manager = Rc::new(UserContentManager::new(servo_test.servo()));
        user_content_manager.add_script(Rc::new(TELL.into()));
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .user_content_manager(user_content_manager)
            .delegate(delegate.clone())
            .url(on("localhost", port, "/first"))
            .build();
        let tab = Tab {
            servo_test,
            webview,
            delegate,
            _server: server,
            port,
            asked,
            list,
        };
        tab.shows("/first");
        tab
    }

    pub(crate) fn url(&self, host: &str, path: &str) -> Url {
        on(host, self.port, path)
    }

    pub(crate) fn until(&self, what: &str, done: impl Fn() -> bool) {
        let timed_out = spin_for_at_most(
            &self.servo_test,
            page_limit(Duration::from_secs(10)),
            || !done(),
        );
        assert!(!timed_out, "gave up waiting for {what}");
    }

    /// Waits until `script` gives `true` in the page of the tab.
    pub(crate) fn comes_true(&self, script: &str) {
        let start = Instant::now();
        let limit = page_limit(Duration::from_secs(10));
        while evaluate_javascript(&self.servo_test, self.webview.clone(), script) !=
            Ok(JSValue::Boolean(true))
        {
            assert!(start.elapsed() < limit, "never true: {script}");
            spin_for_at_most(&self.servo_test, Duration::from_millis(50), || true);
        }
        first_page_seen();
    }

    pub(crate) fn shows(&self, path: &str) {
        self.comes_true(&format!(
            "location.pathname === '{path}' && document.title === '{path}'"
        ));
    }

    pub(crate) fn shows_the_crash_page(&self) {
        self.comes_true("!!document.body?.textContent.includes('Servo crashed!')");
    }

    pub(crate) fn run(&self, script: &str) {
        let result = evaluate_javascript(&self.servo_test, self.webview.clone(), script);
        assert!(result.is_ok(), "{script}: {result:?}");
    }

    pub(crate) fn times_asked(&self, path: &str) -> usize {
        self.asked
            .lock()
            .unwrap()
            .iter()
            .filter(|asked| *asked == path)
            .count()
    }

    /// The content processes that were started by `step`.
    pub(crate) fn processes_started_by(&self, step: impl FnOnce()) -> Vec<u32> {
        let before = content_processes(&self.list);
        step();
        self.until("a new content process", || {
            content_processes(&self.list).len() > before.len()
        });
        content_processes_since(&self.list, &before)
    }

    /// Kills the one process that was started by `step`, after `ready` has happened.
    pub(crate) fn lose(&self, started: &[u32]) {
        let [process] = started[..] else {
            panic!("one process should have been started: {started:?}");
        };
        kill(process);
    }

    /// A time in which anything that is on its way arrives.
    pub(crate) fn settle(&self) {
        spin_for_at_most(&self.servo_test, Duration::from_secs(1), || true);
    }

    /// Adds a frame at `url`, and keeps what it says in `said`.
    pub(crate) fn add_frame(&self, url: &str) {
        self.run(&format!(
            "window.said = []; onmessage = event => said.push(event.data);
             const frame = document.createElement('iframe');
             frame.onload = () => window.loaded = true;
             frame.src = '{url}';
             document.body.append(frame); null"
        ));
    }
}

fn on(host: &str, port: u16, path: &str) -> Url {
    Url::parse(&format!("http://{host}:{port}{path}")).expect("a URL")
}

fn test_a_lost_frame_shows_the_crash_page_in_its_place() {
    let tab = Tab::open();
    let frame = tab.url("127.0.0.1", "/frame");
    let started = tab.processes_started_by(|| tab.add_frame(frame.as_str()));
    tab.comes_true("said.join() === 'frame'");

    tab.lose(&started);
    tab.comes_true("said.join() === 'frame,crashed'");
    // The page around the frame is the one that was there, and the tab has not crashed.
    tab.shows("/first");
    assert_eq!(tab.times_asked("/first"), 1);
    assert_eq!(tab.delegate.crashes.get(), 0);

    // The button in the frame brings its page back.
    tab.run("frames[0].postMessage('press', '*'); null");
    tab.comes_true("said.join() === 'frame,crashed,frame'");
    assert_eq!(tab.times_asked("/frame"), 2);
    assert_eq!(tab.times_asked("/first"), 1);
}

/// The page around a sandboxed frame has no part in what its crash page asks for, and the text
/// of the `srcdoc` attribute is what the frame has again (issue #1347).
fn test_a_lost_sandboxed_srcdoc_frame_has_its_text_again() {
    let tab = Tab::open();
    let started = tab.processes_started_by(|| {
        tab.run(
            "window.said = []; onmessage = event => said.push(event.data);
             const frame = document.createElement('iframe');
             frame.sandbox = 'allow-scripts';
             frame.srcdoc = '<p id=text>kept</p>';
             document.body.append(frame); null",
        )
    });
    tab.comes_true("said.join() === 'kept'");

    tab.lose(&started);
    tab.comes_true("said.join() === 'kept,crashed'");
    tab.run("frames[0].postMessage('press', '*'); null");
    tab.comes_true("said.join() === 'kept,crashed,kept'");
    assert_eq!(tab.times_asked("/first"), 1);
}

fn test_a_frame_whose_first_page_is_lost_shows_the_crash_page() {
    let tab = Tab::open();
    // A server that never answers: the frame's page is still on its way when its process ends.
    let silent = TcpListener::bind("127.0.0.1:0").expect("a port");
    let url = format!("http://{}/never", silent.local_addr().expect("the address"));
    let started = tab.processes_started_by(|| tab.add_frame(&url));

    tab.lose(&started);
    tab.comes_true("said.join() === 'crashed' && window.loaded === true");
    tab.shows("/first");
    assert_eq!(tab.delegate.crashes.get(), 0);
}

fn test_a_lost_page_of_the_history_is_loaded_again_by_back() {
    // The first page is the only one of its process.
    let tab = Tab::open();
    let started = content_processes(&tab.list);
    tab.webview.load(tab.url("127.0.0.1", "/second"));
    tab.shows("/second");

    tab.lose(&started);
    tab.settle();
    assert_eq!(tab.delegate.crashes.get(), 0);
    tab.shows("/second");
    assert_eq!(tab.times_asked("/second"), 1);

    tab.webview.go_back(1);
    tab.shows("/first");
    assert_eq!(tab.times_asked("/first"), 2);
    tab.webview.go_forward(1);
    tab.shows("/second");
    assert_eq!(tab.delegate.crashes.get(), 0);
}

fn test_history_pages_stay_when_the_page_of_a_tab_is_lost() {
    let tab = Tab::open();
    let started = tab.processes_started_by(|| {
        tab.webview.load(tab.url("127.0.0.1", "/second"));
    });
    tab.shows("/second");

    tab.lose(&started);
    tab.until("the crash", || tab.delegate.crashes.get() == 1);
    tab.shows_the_crash_page();
    // The page before was not lost, and is still there.
    tab.webview.go_back(1);
    tab.shows("/first");
    assert_eq!(tab.times_asked("/first"), 1);
}

fn test_back_and_forward_load_the_pushed_entries_of_a_lost_page_again() {
    let tab = Tab::open();
    let started = content_processes(&tab.list);
    tab.run("history.pushState(null, '', '/pushed'); history.pushState(null, '', '/last'); null");
    let last = tab.url("localhost", "/last");
    tab.until("the pushed entries", || {
        tab.webview.url().as_ref() == Some(&last)
    });

    tab.lose(&started);
    tab.until("the crash", || tab.delegate.crashes.get() == 1);
    tab.shows_the_crash_page();

    tab.webview.go_back(1);
    tab.shows("/pushed");
    tab.webview.go_back(1);
    tab.shows("/first");
    tab.webview.go_forward(1);
    tab.shows("/pushed");
    assert_eq!(tab.times_asked("/first"), 2);
    assert_eq!(tab.delegate.crashes.get(), 1);
}

fn test_stop_leaves_the_crash_page() {
    let tab = Tab::open();
    let started = content_processes(&tab.list);
    tab.delegate.stop_on_crash.set(true);

    tab.lose(&started);
    tab.until("the crash", || tab.delegate.crashes.get() == 1);
    tab.shows_the_crash_page();
}

/// A tab at `/pushed`, an entry that `/first` added itself, and its content process.
fn pushed_tab() -> (Tab, Vec<u32>) {
    let tab = Tab::open();
    let started = content_processes(&tab.list);
    tab.run("history.pushState(null, '', '/pushed'); null");
    let pushed = tab.url("localhost", "/pushed");
    tab.until("the pushed entry", || {
        tab.webview.url().as_ref() == Some(&pushed)
    });
    (tab, started)
}

fn test_an_address_just_after_a_crash_keeps_the_pushed_entries_apart() {
    let (tab, started) = pushed_tab();
    *tab.delegate.load_on_crash.borrow_mut() = Some(tab.url("localhost", "/other"));

    tab.lose(&started);
    // A script sent to the process before its loss is known is never answered.
    tab.until("the crash", || tab.delegate.crashes.get() == 1);
    tab.shows("/other");
    tab.webview.go_back(1);
    tab.shows("/pushed");
    tab.webview.go_back(1);
    tab.shows("/first");
}

fn test_reload_just_after_a_crash_keeps_the_pushed_entries_apart() {
    let (tab, started) = pushed_tab();
    tab.delegate.reload_on_crash.set(true);

    tab.lose(&started);
    tab.until("the crash", || tab.delegate.crashes.get() == 1);
    tab.shows("/pushed");
    tab.webview.go_back(1);
    tab.shows("/first");
}

fn test_back_just_after_a_crash_is_not_undone_by_the_crash_page() {
    let tab = Tab::open();
    let started = tab.processes_started_by(|| {
        tab.webview.load(tab.url("127.0.0.1", "/second"));
    });
    tab.shows("/second");
    tab.delegate.back_on_crash.set(true);

    tab.lose(&started);
    tab.until("the crash", || tab.delegate.crashes.get() == 1);
    tab.settle();
    tab.shows("/first");
}

/// The address of a server whose page `/once` is answered only the first time, and how often it
/// was asked for.
fn answers_once() -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let url = format!(
        "http://{}/once",
        listener.local_addr().expect("the address")
    );
    let asked: Arc<AtomicUsize> = Arc::default();
    let count = asked.clone();
    thread::spawn(move || {
        let mut unanswered = Vec::new();
        for mut stream in listener.incoming().flatten() {
            let mut request = [0; 4096];
            let length = stream.read(&mut request).unwrap_or(0);
            if !request[..length].starts_with(b"GET /once ") {
                continue;
            }
            if count.fetch_add(1, Ordering::SeqCst) > 0 {
                unanswered.push(stream);
                continue;
            }
            let body = "<!DOCTYPE html><title>/once</title><body>/once";
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (url, asked)
}

fn test_a_frame_whose_load_from_history_is_lost_keeps_the_crash_page_in_that_entry() {
    let tab = Tab::open();
    let (url, asked) = answers_once();
    tab.add_frame(&url);
    tab.comes_true("said.join() === 'frame'");
    // The frame goes on to a page of the tab's process, and its first one is only in the history.
    // A left document of a frame is not kept, so the first page's process ends by itself.
    tab.run("document.querySelector('iframe').src = '/other'; null");
    tab.comes_true("said.join() === 'frame,frame'");
    tab.settle();

    // Back loads the first page again, and its process is lost before the page has come.
    let started = tab.processes_started_by(|| {
        tab.webview.go_back(1);
    });
    tab.until("the second request", || asked.load(Ordering::SeqCst) == 2);
    tab.lose(&started);
    tab.comes_true("said.join() === 'frame,frame,crashed'");

    // The crash page is in the entry: coming back to it does not load the page once more.
    tab.webview.go_forward(1);
    tab.comes_true("frames[0].location.pathname === '/other'");
    tab.webview.go_back(1);
    tab.settle();
    assert_eq!(asked.load(Ordering::SeqCst), 2);
}

fn test_a_tab_sent_to_about_srcdoc_shows_an_error() {
    let tab = Tab::open();
    tab.run("location.href = 'about:srcdoc'; null");
    tab.comes_true(
        "location.href === 'about:srcdoc' && self.origin === 'null' &&
         !!document.body?.textContent.includes('Could not load the requested page')",
    );
    assert_eq!(tab.delegate.crashes.get(), 0);
}
