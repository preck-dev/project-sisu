// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A worker waits for a server that never answers. Whoever ends the worker must not wait with it:
//! not the shutdown of the engine, not the closing of a tab, not leaving the page and not
//! `terminate()`, and the request is cancelled.
//!
//! And the network goes while a worker waits for a script: the worker must take that as a failed load
//! and end. A worker's thread that panics gives up its script runtime (issue #1883): the engine
//! waits for every runtime that is still there when it shuts down.

use std::cell::RefCell;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use servo::{
    CreateNewWebViewRequest, JSValue, LoadStatus, Opts, RenderingContext, WebView, WebViewBuilder,
    WebViewDelegate,
};
use url::Url;

use crate::common::{ServoTest, evaluate_javascript};

/// The path that the server never answers.
const NEVER: &str = "/never.js";

/// The path that the server answers after half a second.
const LATE: &str = "/late";

/// The path that the server answers at once, and ends the answer 5 milliseconds later.
const QUICK: &str = "/quick";

/// The path, with any query, that the server answers at once but ends only when [`RELEASE`] is
/// asked for.
const HELD: &str = "/held";
const RELEASE: &str = "/release";

type Files = &'static [(&'static str, &'static str)];

/// A server of its own thread: the servers of `net::test_util` run on the engine's async runtime,
/// and end with the engine.
fn serve(files: Files, asked_for_never: Sender<()>, gave_up: Sender<()>) -> Url {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let released = Arc::new(AtomicBool::new(false));
    thread::spawn(move || {
        for stream in listener.incoming() {
            let asked_for_never = asked_for_never.clone();
            let gave_up = gave_up.clone();
            let released = released.clone();
            thread::spawn(move || {
                answer(stream.unwrap(), files, asked_for_never, gave_up, &released)
            });
        }
    });
    Url::parse(&format!("http://localhost:{port}/")).unwrap()
}

fn answer(
    mut stream: TcpStream,
    files: Files,
    asked_for_never: Sender<()>,
    gave_up: Sender<()>,
    released: &AtomicBool,
) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut request = String::new();
    if reader.read_line(&mut request).is_err() {
        return;
    }
    let mut header = String::new();
    while reader.read_line(&mut header).is_ok_and(|read| read > 2) {
        header.clear();
    }
    let path = request.split(' ').nth(1).unwrap_or_default();
    if path == NEVER {
        let _ = asked_for_never.send(());
        // Say nothing, and notice when the browser closes the connection.
        let mut byte = [0];
        while reader.read(&mut byte).is_ok_and(|read| read > 0) {}
        let _ = gave_up.send(());
        return;
    }
    if path == RELEASE {
        released.store(true, Ordering::SeqCst);
    }
    if path.starts_with(HELD) {
        // With no length given, the answer ends when the connection closes. The body is long, so
        // that nothing on the way holds it back to look at its type.
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nCache-Control: no-store\r\n\
             Connection: close\r\n\r\n{}",
            "held ".repeat(1000)
        );
        let _ = asked_for_never.send(());
        while !released.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_micros(100));
        }
        return;
    }
    if path == LATE {
        thread::sleep(Duration::from_millis(500));
    }
    if path == QUICK {
        // With no length given, the answer ends when the connection closes. So the headers and the
        // body are there at once, and the end, at which `load` fires, is waited for.
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\nquick"
        );
        thread::sleep(Duration::from_millis(5));
        return;
    }
    let (content_type, body) = match files.iter().find(|(name, _)| *name == path) {
        Some((_, body)) => ("text/javascript", *body),
        None => ("text/html", "<!DOCTYPE html><title>page</title>"),
    };
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
}

/// Workers that wait for [`NEVER`], in each of the ways a worker can.
const WORKERS: Files = &[
    ("/import.js", "importScripts('/never.js')"),
    ("/xhr.js", SYNC_XHR),
    ("/nested-import.js", "new Worker('/import.js')"),
    ("/nested-xhr.js", "new Worker('/xhr.js')"),
    // Asks again as soon as the load fails.
    (
        "/again.js",
        "for (;;) { try { importScripts('/never.js') } catch (error) {} }",
    ),
    // Has closed itself, so whoever ends it finds the closing flag set already.
    ("/closes-import.js", "close(); importScripts('/never.js')"),
    (
        "/closes-xhr.js",
        "close(); const request = new XMLHttpRequest();\
         request.open('GET', '/never.js', false); request.send();",
    ),
    // Goes on for a while after the load fails, unless its script is aborted.
    (
        "/closes-goes-on.js",
        "close(); try { importScripts('/never.js') } catch (error) {}\
         const until = Date.now() + 500; while (Date.now() < until) {}\
         new BroadcastChannel('went-on').postMessage('went on')",
    ),
    (
        "/closes-answered-then-waits.js",
        "close(); const request = new XMLHttpRequest();\
         request.open('GET', '/late', false); request.send();\
         request.open('GET', '/never.js', false); request.send();",
    ),
    (
        "/timeout.js",
        "const request = new XMLHttpRequest(); request.open('GET', '/never.js', false);\
         request.timeout = 300;\
         try { request.send() } catch (error) { postMessage(error.name) }",
    ),
];

const SYNC_XHR: &str = "const request = new XMLHttpRequest();\
                        request.open('GET', '/never.js', false); request.send();";

/// Ends the process if it is still there after a while: what waits for [`NEVER`] on the thread of
/// the test, or joins a thread that does, cannot fail an assertion.
struct Watchdog(Arc<AtomicBool>);

impl Watchdog {
    fn new(what: &'static str) -> Self {
        let done = Arc::new(AtomicBool::new(false));
        let watched = done.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(12));
            if !watched.load(Ordering::SeqCst) {
                eprintln!("{what}");
                std::process::abort();
            }
        });
        Watchdog(done)
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Keeps the pages that a page opens.
struct Delegate {
    rendering_context: Rc<dyn RenderingContext>,
    opened: RefCell<Option<WebView>>,
}

impl WebViewDelegate for Delegate {
    fn request_create_new(&self, _: WebView, request: CreateNewWebViewRequest) {
        let webview = request.builder(self.rendering_context.clone()).build();
        self.opened.borrow_mut().replace(webview);
    }
}

struct Browser {
    servo_test: ServoTest,
    delegate: Rc<Delegate>,
    webview: WebView,
    url: Url,
    asked_for_never: Receiver<()>,
    gave_up: Receiver<()>,
    panics: Arc<AtomicUsize>,
}

impl Browser {
    /// An engine with one page, of a server that serves `files`.
    fn new(files: Files, history_length: i64) -> Browser {
        Browser::with(files, history_length, None)
    }

    /// With `left_max`, the engine goes on after a panic, the workers have `ServoTestUtils`, and
    /// so many runtimes of panicked threads are left.
    fn with(files: Files, history_length: i64, left_max: Option<u64>) -> Browser {
        let panics = Arc::new(AtomicUsize::new(0));
        let record = panics.clone();
        let report = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            record.fetch_add(1, Ordering::SeqCst);
            // A worker's runtime is given up only after this report. The panics that the tests
            // ask for (`ServoTestUtils`) get no backtrace: on Windows, reading the symbols of a
            // debug build takes seconds (issue #1883).
            if info
                .payload()
                .downcast_ref::<&str>()
                .is_some_and(|message| message.starts_with("explicit panic"))
            {
                eprintln!("{info}");
            } else {
                report(info);
            }
        }));

        let servo_test = ServoTest::new_with_builder(|builder| {
            let mut preferences = servo::Preferences::default();
            preferences.network_proxy_mode = "none".into();
            preferences.dom_serviceworker_enabled = true;
            // Without it there is no storage key, and `register` rejects before a worker starts.
            preferences.dom_indexeddb_enabled = true;
            preferences.session_history_max_length = history_length;
            let mut opts = Opts::default();
            if let Some(left_max) = left_max {
                opts.hard_fail = false;
                preferences.dom_servo_helpers_enabled = true;
                preferences.js_panicked_runtimes_left_max = left_max;
            }
            builder.preferences(preferences).opts(opts)
        });
        let (asked, asked_for_never) = channel();
        let (giving_up, gave_up) = channel();
        let url = serve(files, asked, giving_up);
        let delegate = Rc::new(Delegate {
            rendering_context: servo_test.rendering_context.clone(),
            opened: RefCell::new(None),
        });
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(url.clone())
            .build();
        // Run the script in the loaded page, not in the blank one that is there before it.
        servo_test.spin(|| webview.load_status() != LoadStatus::Complete);
        Browser {
            servo_test,
            delegate,
            webview,
            url,
            asked_for_never,
            gave_up,
            panics,
        }
    }

    fn run(&self, webview: &WebView, script: &str) -> JSValue {
        evaluate_javascript(&self.servo_test, webview.clone(), script).expect(script)
    }

    fn spin_until(&self, what: &str, done: impl Fn() -> bool) {
        let begun = Instant::now();
        while !done() {
            assert!(begun.elapsed() < Duration::from_secs(10), "{what}");
            self.servo_test.servo().spin_event_loop();
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn wait_until_a_worker_asks(&self) {
        self.spin_until("no worker asked for the script", || {
            self.asked_for_never.try_recv().is_ok()
        });
    }

    /// The request is cancelled: the server sees its connection closed, at once.
    fn wait_until_the_request_is_cancelled(&self) {
        let begun = Instant::now();
        self.spin_until("the request was not cancelled", || {
            self.gave_up.try_recv().is_ok()
        });
        assert!(
            begun.elapsed() < Duration::from_secs(2),
            "the request was cancelled late: {:?}",
            begun.elapsed()
        );
    }

    fn wait_until_at(&self, path: &str) {
        let url = self.url.join(path).unwrap();
        self.spin_until("the page did not load", || {
            self.webview.url().as_ref() == Some(&url) &&
                self.webview.load_status() == LoadStatus::Complete
        });
    }

    fn shut_down(self) {
        self.shut_down_after_panics(0);
    }

    /// Shuts the engine down, which takes less than ten seconds. `expected` threads have panicked
    /// since the engine began, and no more.
    fn shut_down_after_panics(self, expected: usize) {
        let Browser {
            servo_test,
            delegate,
            webview,
            panics,
            ..
        } = self;
        let begun = Instant::now();
        let watchdog = Watchdog::new("the engine did not shut down");
        drop(delegate);
        drop(webview);
        drop(servo_test);
        drop(watchdog);
        assert!(
            begun.elapsed() < Duration::from_secs(10),
            "the engine shut down late: {:?}",
            begun.elapsed()
        );
        assert_eq!(
            panics.load(Ordering::SeqCst),
            expected,
            "threads that panicked"
        );
    }
}

/// Run `start` in a page, wait until a worker asks for [`NEVER`], then shut the engine down.
fn shut_down_while_a_worker_loads(files: Files, start: &str) {
    let browser = Browser::new(files, 20);
    browser.run(&browser.webview, start);
    browser.wait_until_a_worker_asks();
    browser.shut_down();
}

fn start(worker: &str) -> String {
    format!("window.worker = new Worker('{worker}'); 'started'")
}

/// `terminate()` ends the wait, and the page goes on.
fn terminate_a_worker_that_loads(worker: &str) {
    let browser = Browser::new(WORKERS, 20);
    browser.run(&browser.webview, &start(worker));
    browser.wait_until_a_worker_asks();
    browser.run(&browser.webview, "window.worker.terminate(); 'ended'");
    browser.wait_until_the_request_is_cancelled();
    browser.shut_down();
}

/// Close a tab whose worker waits, while another page lives on the same script thread.
fn close_a_tab_while_its_worker_loads(worker: &str) {
    let browser = Browser::new(WORKERS, 20);
    browser.run(&browser.webview, "window.open('/tab'); 'opened'");
    browser.spin_until("no tab opened", || {
        browser.delegate.opened.borrow().is_some()
    });
    let tab = browser.delegate.opened.borrow_mut().take().unwrap();
    browser.spin_until("the tab did not load", || {
        tab.url().is_some_and(|url| url.path() == "/tab") &&
            tab.load_status() == LoadStatus::Complete
    });
    browser.run(&tab, &start(worker));
    browser.wait_until_a_worker_asks();

    let watchdog = Watchdog::new("the other page stands still");
    drop(tab);
    browser.wait_until_the_request_is_cancelled();
    assert_eq!(browser.run(&browser.webview, "1 + 1"), JSValue::Number(2.));
    drop(watchdog);
    browser.shut_down();
}

#[test]
fn test_shutdown_while_a_service_worker_loads_its_script() {
    shut_down_while_a_worker_loads(
        &[],
        "navigator.serviceWorker.register('/never.js'); 'started'",
    );
}

#[test]
fn test_shutdown_while_a_service_worker_imports_a_script() {
    shut_down_while_a_worker_loads(
        &[("/worker.js", "importScripts('/never.js')")],
        "navigator.serviceWorker.register('/worker.js'); 'started'",
    );
}

/// The service worker manager joins the thread of the worker it ends. The network is still there,
/// unlike at shutdown, so only the flag ends the wait.
#[test]
fn test_unregister_a_service_worker_that_imports_a_script() {
    let browser = Browser::new(&[("/worker.js", "importScripts('/never.js')")], 20);
    browser.run(
        &browser.webview,
        "navigator.serviceWorker.register('/worker.js')\
             .then(registration => window.registration = registration); 'started'",
    );
    browser.wait_until_a_worker_asks();
    browser.spin_until("the registration did not arrive", || {
        browser.run(&browser.webview, "!!window.registration") == JSValue::Boolean(true)
    });
    browser.run(
        &browser.webview,
        "window.registration.unregister(); 'ended'",
    );
    browser.wait_until_the_request_is_cancelled();
    browser.shut_down();
}

#[test]
fn test_shutdown_while_a_worker_imports_a_script() {
    shut_down_while_a_worker_loads(WORKERS, &start("/import.js"));
}

#[test]
fn test_shutdown_while_a_worker_sends_a_synchronous_request() {
    shut_down_while_a_worker_loads(WORKERS, &start("/xhr.js"));
}

#[test]
fn test_shutdown_while_a_nested_worker_imports_a_script() {
    shut_down_while_a_worker_loads(WORKERS, &start("/nested-import.js"));
}

#[test]
fn test_shutdown_while_a_shared_worker_imports_a_script() {
    shut_down_while_a_worker_loads(WORKERS, "new SharedWorker('/import.js'); 'started'");
}

#[test]
fn test_shutdown_while_a_worker_imports_a_script_again_and_again() {
    shut_down_while_a_worker_loads(WORKERS, &start("/again.js"));
}

#[test]
fn test_terminate_a_worker_that_imports_a_script() {
    terminate_a_worker_that_loads("/import.js");
}

#[test]
fn test_terminate_a_worker_that_sends_a_synchronous_request() {
    terminate_a_worker_that_loads("/xhr.js");
}

#[test]
fn test_terminate_a_worker_whose_worker_imports_a_script() {
    terminate_a_worker_that_loads("/nested-import.js");
}

#[test]
fn test_terminate_a_worker_whose_worker_sends_a_synchronous_request() {
    terminate_a_worker_that_loads("/nested-xhr.js");
}

#[test]
fn test_close_a_tab_while_its_worker_imports_a_script() {
    close_a_tab_while_its_worker_loads("/import.js");
}

#[test]
fn test_close_a_tab_while_its_worker_sends_a_synchronous_request() {
    close_a_tab_while_its_worker_loads("/xhr.js");
}

#[test]
fn test_shutdown_while_a_closed_worker_imports_a_script() {
    shut_down_while_a_worker_loads(WORKERS, &start("/closes-import.js"));
}

#[test]
fn test_shutdown_while_a_closed_worker_sends_a_synchronous_request() {
    shut_down_while_a_worker_loads(WORKERS, &start("/closes-xhr.js"));
}

#[test]
fn test_shutdown_while_a_closed_shared_worker_imports_a_script() {
    shut_down_while_a_worker_loads(WORKERS, "new SharedWorker('/closes-import.js'); 'started'");
}

#[test]
fn test_terminate_a_closed_worker_that_imports_a_script() {
    terminate_a_worker_that_loads("/closes-import.js");
}

#[test]
fn test_terminate_a_closed_worker_that_sends_a_synchronous_request() {
    terminate_a_worker_that_loads("/closes-xhr.js");
}

#[test]
fn test_close_a_tab_while_its_closed_worker_imports_a_script() {
    close_a_tab_while_its_worker_loads("/closes-import.js");
}

#[test]
fn test_close_a_tab_while_its_closed_worker_sends_a_synchronous_request() {
    close_a_tab_while_its_worker_loads("/closes-xhr.js");
}

/// `terminate()` aborts the script of a worker that has closed itself, too.
#[test]
fn test_terminate_aborts_the_script_of_a_closed_worker() {
    let browser = Browser::new(WORKERS, 20);
    browser.run(
        &browser.webview,
        "new BroadcastChannel('went-on').onmessage = event => document.title = event.data;\
         window.worker = new Worker('/closes-goes-on.js'); 'started'",
    );
    browser.wait_until_a_worker_asks();
    browser.run(&browser.webview, "window.worker.terminate(); 'ended'");
    browser.wait_until_the_request_is_cancelled();
    let begun = Instant::now();
    while begun.elapsed() < Duration::from_secs(2) {
        assert_eq!(
            browser.run(&browser.webview, "document.title"),
            JSValue::String("page".into()),
            "the script went on"
        );
    }
    browser.shut_down();
}

/// With no session history kept, leaving a page discards it, and ends its worker.
#[test]
fn test_leave_a_page_by_a_link_while_its_worker_loads() {
    let browser = Browser::new(WORKERS, 0);
    browser.run(&browser.webview, &start("/import.js"));
    browser.wait_until_a_worker_asks();

    let watchdog = Watchdog::new("the next page stands still");
    browser.run(
        &browser.webview,
        "const link = document.createElement('a'); link.href = '/next';\
         document.body.append(link); link.click(); 'left'",
    );
    browser.wait_until_at("/next");
    browser.wait_until_the_request_is_cancelled();
    assert_eq!(browser.run(&browser.webview, "1 + 1"), JSValue::Number(2.));
    drop(watchdog);
    browser.shut_down();
}

#[test]
fn test_go_back_from_a_page_while_its_worker_loads() {
    let browser = Browser::new(WORKERS, 0);
    browser.run(&browser.webview, "location.href = '/next'; 'left'");
    browser.wait_until_at("/next");
    browser.run(&browser.webview, &start("/import.js"));
    browser.wait_until_a_worker_asks();

    let watchdog = Watchdog::new("the page before stands still");
    browser.webview.go_back(1);
    browser.wait_until_at("/");
    browser.wait_until_the_request_is_cancelled();
    assert_eq!(browser.run(&browser.webview, "1 + 1"), JSValue::Number(2.));
    drop(watchdog);
    browser.shut_down();
}

/// `close()` called by the worker itself lets its task run on, and what it imports still arrives.
fn import_after_close(start: &str) {
    const FILES: Files = &[
        (
            "/closes.js",
            "close(); importScripts('/imported.js'); postMessage(imported)",
        ),
        (
            "/shared-closes.js",
            "onconnect = () => { close(); importScripts('/imported.js');\
             new BroadcastChannel('imported').postMessage(imported) }",
        ),
        ("/imported.js", "var imported = 'imported'"),
    ];
    let browser = Browser::new(FILES, 20);
    browser.run(&browser.webview, start);
    browser.spin_until("the closed worker imported nothing", || {
        browser.run(&browser.webview, "document.title") == JSValue::String("imported".into())
    });
    browser.shut_down();
}

#[test]
fn test_a_worker_still_imports_after_it_has_closed_itself() {
    import_after_close(
        "new Worker('/closes.js').onmessage = event => document.title = event.data; 'started'",
    );
}

#[test]
fn test_a_shared_worker_still_imports_after_it_has_closed_itself() {
    import_after_close(
        "new BroadcastChannel('imported').onmessage = event => document.title = event.data;\
         new SharedWorker('/shared-closes.js'); 'started'",
    );
}

/// Run `start` in a page of `files` and wait until the page's title is `expected`.
fn title_becomes(files: Files, start: &str, expected: &str) {
    let browser = Browser::new(files, 20);
    browser.run(&browser.webview, start);
    let begun = Instant::now();
    loop {
        let title = browser.run(&browser.webview, "document.title");
        if title == JSValue::String(expected.into()) {
            break;
        }
        assert!(
            begun.elapsed() < Duration::from_secs(5),
            "the title is {title:?}, not {expected:?}"
        );
        thread::sleep(Duration::from_millis(1));
    }
    browser.shut_down();
}

/// A synchronous request of a script that has called `close()`: the answer, and the events.
macro_rules! request_after_close {
    () => {
        "close(); const request = new XMLHttpRequest(); const seen = [];\
         request.onreadystatechange = () => seen.push(request.readyState);\
         request.onload = () => seen.push('load');\
         request.open('GET', '/late', false);\
         let got; try { request.send(); got = [request.status, ...seen].join() }\
         catch (error) { got = error.name }"
    };
}

#[test]
fn test_a_synchronous_request_after_close_is_answered() {
    title_becomes(
        &[(
            "/closes.js",
            concat!(request_after_close!(), "; postMessage(got)"),
        )],
        "new Worker('/closes.js').onmessage = event => document.title = event.data; 'started'",
        "200,1,4,load",
    );
}

#[test]
fn test_a_synchronous_request_of_a_shared_worker_after_close_is_answered() {
    title_becomes(
        &[(
            "/shared.js",
            concat!(
                "onconnect = () => {",
                request_after_close!(),
                "; new BroadcastChannel('got').postMessage(got) }"
            ),
        )],
        "new BroadcastChannel('got').onmessage = event => document.title = event.data;\
         new SharedWorker('/shared.js'); 'started'",
        "200,1,4,load",
    );
}

/// What a worker posts through a `MessagePort` arrives, whether `close()` comes before or after.
const PORT_FILES: Files = &[
    (
        "/shared.js",
        "onconnect = event => { const port = event.ports[0];\
         port.postMessage('before'); close(); port.postMessage('after') }",
    ),
    (
        "/dedicated.js",
        "onmessage = event => { const port = event.ports[0];\
         port.postMessage('before'); close(); port.postMessage('after') }",
    ),
    // The other end of the port that was posted to leaves the worker only afterwards.
    (
        "/before-transfer.js",
        "const channel = new MessageChannel(); channel.port1.postMessage('before'); close();\
         channel.port1.postMessage('after'); postMessage('port', [channel.port2])",
    ),
    (
        "/after-transfer.js",
        "const channel = new MessageChannel(); close(); postMessage('port', [channel.port2]);\
         channel.port1.postMessage('before'); channel.port1.postMessage('after')",
    ),
    // As `before-transfer.js`, with no `close()` to pass anything on.
    (
        "/no-close.js",
        "const channel = new MessageChannel(); channel.port1.postMessage('before');\
         channel.port1.postMessage('after'); postMessage('port', [channel.port2])",
    ),
];

/// The message is there while the script that has sent it still runs: here it waits for a server
/// that never answers.
fn a_port_gets_while_the_script_runs_on(files: Files) {
    title_becomes(
        files,
        &format!("{LISTEN} listen(new SharedWorker('/shared.js').port); 'started'"),
        "sent",
    );
}

#[test]
fn test_what_was_posted_before_close_does_not_wait_for_the_script_to_end() {
    a_port_gets_while_the_script_runs_on(&[(
        "/shared.js",
        "onconnect = event => { event.ports[0].postMessage('sent'); close();\
         const request = new XMLHttpRequest(); request.open('GET', '/never.js', false);\
         request.send() }",
    )]);
}

#[test]
fn test_what_is_posted_after_close_does_not_wait_for_the_script_to_end() {
    a_port_gets_while_the_script_runs_on(&[(
        "/shared.js",
        "onconnect = event => { close(); event.ports[0].postMessage('sent');\
         const request = new XMLHttpRequest(); request.open('GET', '/never.js', false);\
         request.send() }",
    )]);
}

/// The page's title lists what has arrived at `port`.
const LISTEN: &str = "const got = []; const listen = port =>\
    port.onmessage = event => { got.push(event.data); document.title = got.join() };";

fn what_a_port_gets(start: &str) {
    title_becomes(
        PORT_FILES,
        &format!("{LISTEN} {start}; 'started'"),
        "before,after",
    );
}

#[test]
fn test_a_shared_worker_posts_through_a_port_around_close() {
    what_a_port_gets("listen(new SharedWorker('/shared.js').port)");
}

#[test]
fn test_a_worker_posts_through_a_port_around_close() {
    what_a_port_gets(
        "const channel = new MessageChannel(); listen(channel.port1);\
         new Worker('/dedicated.js').postMessage(0, [channel.port2])",
    );
}

#[test]
fn test_what_a_closing_worker_posted_goes_with_the_transferred_port() {
    what_a_port_gets(
        "new Worker('/before-transfer.js').onmessage = event => listen(event.ports[0])",
    );
}

#[test]
fn test_a_closing_worker_posts_to_a_port_it_has_transferred() {
    what_a_port_gets(
        "new Worker('/after-transfer.js').onmessage = event => listen(event.ports[0])",
    );
}

#[test]
fn test_what_a_worker_posted_goes_with_the_transferred_port() {
    what_a_port_gets("new Worker('/no-close.js').onmessage = event => listen(event.ports[0])");
}

/// `terminate()` still ends the wait of a synchronous request that comes after a finished one.
#[test]
fn test_terminate_a_closed_worker_after_an_answered_request() {
    terminate_a_worker_that_loads("/closes-answered-then-waits.js");
}

/// Workers that send one synchronous request after another, and catch whatever fails. The loop in
/// the handler is there so that an interrupt is noticed inside it.
const POLLS: Files = &[
    (
        "/polls.js",
        "const channel = new BroadcastChannel('went-on'); let refused = 0;\
         postMessage(0); for (;;) { try { const request = new XMLHttpRequest();\
         request.onload = () => { for (let i = 0; i < 20; i++) {} };\
         request.open('GET', '/quick', false); request.send() } catch (error) {\
         if (error.name == 'AbortError' && ++refused == 100) channel.postMessage('went on') } }",
    ),
    (
        "/closes-polls.js",
        "const channel = new BroadcastChannel('went-on'); let refused = 0;\
         postMessage(0); close(); for (;;) { try { const request = new XMLHttpRequest();\
         request.onload = () => { for (let i = 0; i < 20; i++) {} };\
         request.open('GET', '/quick', false); request.send() } catch (error) {\
         if (error.name == 'AbortError' && ++refused == 100) channel.postMessage('went on') } }",
    ),
];

/// `terminate()` comes while answers are on their way. A handler run for one of them takes the
/// interrupt, and the worker's script must not go on for ever for that, every further request
/// refused. Shutting down would interrupt it once more, so this is looked at before. Several
/// workers, so that an answer is on its way for one of them at least.
fn terminate_workers_that_poll(worker: &str) {
    let browser = Browser::new(POLLS, 20);
    browser.run(
        &browser.webview,
        &format!(
            "new BroadcastChannel('went-on').onmessage = event => document.title = event.data;\
             window.begun = 0; window.workers = Array.from({{length: 12}}, () => {{\
             const worker = new Worker('{worker}'); worker.onmessage = () => begun++;\
             return worker }}); 'started'"
        ),
    );
    browser.spin_until("the workers did not begin", || {
        browser.run(&browser.webview, "begun") == JSValue::Number(12.)
    });
    thread::sleep(Duration::from_millis(300));
    browser.run(
        &browser.webview,
        "for (const worker of workers) worker.terminate(); 'ended'",
    );
    let ended = Instant::now();
    while ended.elapsed() < Duration::from_secs(2) {
        assert_eq!(
            browser.run(&browser.webview, "document.title"),
            JSValue::String("page".into()),
            "the script of a worker went on"
        );
    }
    // A worker that did not end keeps this from returning.
    browser.shut_down();
}

#[test]
fn test_terminate_workers_while_answers_are_on_their_way() {
    terminate_workers_that_poll("/polls.js");
}

#[test]
fn test_terminate_closed_workers_while_answers_are_on_their_way() {
    terminate_workers_that_poll("/closes-polls.js");
}

/// Workers that send a synchronous request for [`HELD`], whose handlers for the end of the answer
/// say that they ran. The first handler takes the interrupt that `terminate()` asked for, in its
/// loop, so only one that runs after it can say so.
const HELD_WORKERS: Files = &[
    (
        "/waits.js",
        "const channel = new BroadcastChannel('went-on'); const request = new XMLHttpRequest();\
         request.open('GET', '/held?' + Math.random(), false);\
         request.onreadystatechange = () => { for (let i = 0; i < 20; i++) {} };\
         request.onload = () => channel.postMessage('a handler ran'); request.send();",
    ),
    (
        "/closes-waits.js",
        "close(); const channel = new BroadcastChannel('went-on');\
         const request = new XMLHttpRequest();\
         request.open('GET', '/held?' + Math.random(), false);\
         request.onreadystatechange = () => { for (let i = 0; i < 20; i++) {} };\
         request.onload = () => channel.postMessage('a handler ran'); request.send();",
    ),
];

/// The end of an answer arrives just after `terminate()`: no handler may be started for it.
///
/// A worker that waits looks every 10 milliseconds whether it was ended, so the end has to arrive
/// sooner than that for the worker to receive it at all. The page that ends the workers releases
/// the answers itself, and there are several workers.
fn terminate_workers_as_their_answers_end(worker: &str) {
    const WORKER_COUNT: usize = 4;
    let browser = Browser::new(HELD_WORKERS, 20);
    browser.run(
        &browser.webview,
        &format!(
            "new BroadcastChannel('went-on').onmessage = event => document.title = event.data;\
             window.workers = Array.from({{length: {WORKER_COUNT}}}, () => new Worker('{worker}'));\
             'started'"
        ),
    );
    for _ in 0..WORKER_COUNT {
        browser.wait_until_a_worker_asks();
    }
    // What has arrived of the answers so far is taken in by now; only their ends are to come.
    thread::sleep(Duration::from_millis(300));
    browser.run(
        &browser.webview,
        "for (const worker of workers) worker.terminate(); fetch('/release'); 'ended'",
    );
    let ended = Instant::now();
    while ended.elapsed() < Duration::from_secs(1) {
        assert_eq!(
            browser.run(&browser.webview, "document.title"),
            JSValue::String("page".into()),
            "a handler was started for a worker that was told to end"
        );
    }
    browser.shut_down();
}

#[test]
fn test_no_handler_starts_for_a_terminated_worker() {
    terminate_workers_as_their_answers_end("/waits.js");
}

#[test]
fn test_no_handler_starts_for_a_terminated_closed_worker() {
    terminate_workers_as_their_answers_end("/closes-waits.js");
}

/// The wait for a worker's synchronous request still ends at its timeout.
#[test]
fn test_timeout_of_a_synchronous_request_in_a_worker() {
    let browser = Browser::new(WORKERS, 20);
    browser.run(
        &browser.webview,
        "new Worker('/timeout.js').onmessage = event => document.title = event.data; 'started'",
    );
    let begun = Instant::now();
    loop {
        assert!(
            begun.elapsed() < Duration::from_secs(5),
            "the request did not time out"
        );
        if browser.run(&browser.webview, "document.title") == JSValue::String("TimeoutError".into())
        {
            break;
        }
    }
    browser.shut_down();
}

/// Workers whose threads end by a panic. The first leaves an object that must not be finalized
/// (issue #1816).
const PANICS: Files = &[
    (
        "/unfinished.js",
        "ServoTestUtils.panicWithAnUnfinishedObject()",
    ),
    ("/panics.js", "ServoTestUtils.panic()"),
    ("/nested-panics.js", "new Worker('/unfinished.js')"),
    ("/idle.js", "onmessage = () => {}"),
    // Panics while its own worker runs.
    (
        "/parent-panics.js",
        "new Worker('/idle.js');\
         setTimeout(() => ServoTestUtils.panicWithAnUnfinishedObject(), 200)",
    ),
    // Ends without a panic of its script, and panics in the teardown, its worker still there.
    (
        "/teardown-panics.js",
        "new Worker('/idle.js'); ServoTestUtils.panicWhenTheWorkerEnds(); close()",
    ),
];

/// Runs `start` in a page, in which one worker then panics, and waits until `runtimes` says what
/// became of the runtimes: how many were left, and how many destroyed. On Boa no runtime is
/// counted, so the panic itself is waited for. The page goes on, its thread ends with the engine,
/// and nothing else panics there.
fn a_worker_panics(left_max: u64, start: &str, runtimes: &str) {
    let browser = Browser::with(PANICS, 20, Some(left_max));
    browser.run(&browser.webview, start);
    let expected = JSValue::String(runtimes.into());
    browser.spin_until("the worker's runtime was not given up", || {
        if cfg!(feature = "spidermonkey") {
            browser.run(&browser.webview, "ServoTestUtils.panickedRuntimes()") == expected
        } else {
            browser.panics.load(Ordering::SeqCst) == 1
        }
    });
    assert_eq!(browser.run(&browser.webview, "1 + 1"), JSValue::Number(2.));
    browser.shut_down_after_panics(1);
}

/// The page's runtime cannot be destroyed while the worker's is there, so it is left too.
#[test]
fn test_shutdown_after_a_worker_panicked() {
    a_worker_panics(8, &start("/unfinished.js"), "2,0");
}

#[test]
fn test_shutdown_after_a_nested_worker_panicked() {
    a_worker_panics(8, &start("/nested-panics.js"), "3,0");
}

/// With no room to leave the page's too, the worker's runtime is destroyed.
#[cfg(feature = "spidermonkey")]
#[test]
fn test_shutdown_after_a_worker_panicked_past_the_limit() {
    a_worker_panics(1, &start("/panics.js"), "0,1");
}

#[cfg(feature = "spidermonkey")]
#[test]
fn test_shutdown_after_a_shared_worker_panicked() {
    a_worker_panics(8, "new SharedWorker('/unfinished.js'); 'started'", "1,0");
}

#[cfg(feature = "spidermonkey")]
#[test]
fn test_shutdown_after_a_service_worker_panicked() {
    a_worker_panics(
        8,
        "navigator.serviceWorker.register('/unfinished.js'); 'started'",
        "1,0",
    );
}

#[cfg(feature = "spidermonkey")]
#[test]
fn test_shutdown_after_a_worker_with_a_worker_panicked() {
    a_worker_panics(8, &start("/parent-panics.js"), "2,0");
}

#[cfg(feature = "spidermonkey")]
#[test]
fn test_shutdown_after_the_teardown_of_a_worker_panicked() {
    a_worker_panics(8, &start("/teardown-panics.js"), "2,0");
}

/// No place to leave the runtime in, so it is destroyed, which its worker's must be gone for.
#[cfg(feature = "spidermonkey")]
#[test]
fn test_shutdown_after_a_teardown_panicked_past_the_limit() {
    a_worker_panics(1, &start("/teardown-panics.js"), "0,1");
}

/// The page's runtime is left with the first worker's, and is not counted again for the next.
#[cfg(feature = "spidermonkey")]
#[test]
fn test_shutdown_after_workers_of_one_page_panicked() {
    let browser = Browser::with(PANICS, 20, Some(3));
    for (worker, runtimes) in [
        ("/unfinished.js", "2,0"),
        ("/unfinished.js", "3,0"),
        ("/panics.js", "3,1"),
    ] {
        browser.run(&browser.webview, &start(worker));
        let expected = JSValue::String(runtimes.into());
        browser.spin_until("the worker's runtime was not given up", || {
            browser.run(&browser.webview, "ServoTestUtils.panickedRuntimes()") == expected
        });
    }
    assert_eq!(browser.run(&browser.webview, "1 + 1"), JSValue::Number(2.));
    browser.shut_down_after_panics(3);
}

/// Set for the second run of the test below, which is the one whose workers panic.
const PANIC_OUTPUT: &str = "PRECK_TEST_WORKER_PANIC_OUTPUT";

/// A worker of each kind whose script panics, at an address that no output may hold.
const PANICKING: Files = &[
    ("/seen-by-nobody-dedicated.js", "ServoTestUtils.panic()"),
    ("/seen-by-nobody-shared.js", "ServoTestUtils.panic()"),
    ("/seen-by-nobody-service.js", "ServoTestUtils.panic()"),
];

/// Writes what a panic hook can say of a panic, with the name that the system has for the
/// thread, and waits for the three panics.
fn panic_in_each_kind_of_worker() {
    let browser = Browser::with(PANICKING, 20, Some(8));
    let count = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = thread::current();
        #[cfg(target_os = "linux")]
        let system = std::fs::read_to_string("/proc/thread-self/comm").unwrap_or_default();
        #[cfg(not(target_os = "linux"))]
        let system = String::new();
        eprintln!(
            "thread '{}' (system: '{}') {info}",
            thread.name().unwrap_or("<unnamed>"),
            system.trim_end()
        );
        count(info);
    }));
    browser.run(
        &browser.webview,
        "new Worker('/seen-by-nobody-dedicated.js');\
         new SharedWorker('/seen-by-nobody-shared.js');\
         navigator.serviceWorker.register('/seen-by-nobody-service.js'); 'started'",
    );
    browser.spin_until("not every worker panicked", || {
        browser.panics.load(Ordering::SeqCst) == 3
    });
    browser.shut_down_after_panics(3);
}

/// Issue #2009: what is written about a panic of a worker says the kind of its thread and
/// where the panic was, and not the address of its page.
#[test]
fn test_a_panic_of_a_worker_does_not_name_an_address() {
    if std::env::var_os(PANIC_OUTPUT).is_some() {
        panic_in_each_kind_of_worker();
        return;
    }
    // The name by which the program knows this test: the path of its module without the crate.
    let (_, module) = module_path!().split_once("::").unwrap();
    let test = format!("{module}::test_a_panic_of_a_worker_does_not_name_an_address");
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &test, "--nocapture"])
        .env(PANIC_OUTPUT, "1")
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{error}");
    for kind in ["WW:dedicated", "SWW:shared", "SW:service"] {
        assert!(error.contains(&format!("thread '{kind}'")), "{error}");
        #[cfg(target_os = "linux")]
        assert!(error.contains(&format!("(system: '{kind}')")), "{error}");
    }
    assert!(error.contains("servotestutils.rs"), "{error}");
    let written = format!("{}{error}", String::from_utf8_lossy(&output.stdout));
    assert!(!written.contains("seen-by-nobody"), "{written}");
    assert!(!written.contains("localhost"), "{written}");
}
