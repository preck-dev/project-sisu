// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the handlers of a page are told when the browser quits (issue #1140), how long the last
//! handlers of a closed tab may run (issue #1391), and that a beacon that still waits for a turn
//! then is not lost (issue #1509).

use std::cell::RefCell;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{Server, make_body, make_server};
use servo::{EmbedderControl, JSValue, WebView, WebViewBuilder, WebViewDelegate};
use servo_config::opts;
use url::Url;

use crate::common::ServoTest;
use crate::{first_page_seen, page_limit, spin_for_at_most, wait_for_title};

tests![
    test_the_last_handlers_run_on_quitting_in_one_process,
    test_the_last_handlers_run_on_quitting_in_several_processes,
    test_endless_last_handlers_do_not_hold_the_browser_open_in_one_process,
    test_endless_last_handlers_do_not_hold_the_browser_open_in_several_processes,
    test_a_page_that_cannot_be_ended_does_not_hold_the_browser_open_in_several_processes,
    test_closing_a_tab_ends_its_stuck_last_handler_in_one_process,
    test_closing_a_tab_ends_its_stuck_last_handler_in_several_processes,
    test_closing_a_tab_ends_its_stuck_last_handler_beside_another_tab_in_one_process,
    test_closing_a_tab_ends_its_stuck_last_handler_beside_another_tab_in_several_processes,
    test_closing_a_tab_ends_a_request_it_is_stuck_in_in_one_process,
    test_closing_a_tab_ends_a_request_it_is_stuck_in_in_several_processes,
    test_an_endless_loop_of_a_closed_tab_ends_in_one_process,
    test_an_endless_loop_of_a_closed_tab_ends_in_several_processes,
    test_endless_requests_of_a_closed_tab_end_in_one_process,
    test_endless_promise_jobs_of_a_closed_tab_end_in_one_process,
    test_endless_microtasks_of_a_closed_tab_end_in_one_process,
    test_waiting_promise_jobs_of_a_closed_tab_are_dropped_in_one_process,
    test_waiting_microtasks_of_a_closed_tab_are_dropped_in_one_process,
    test_an_endless_observer_of_a_closed_tab_ends_in_one_process,
    test_endless_mutations_of_a_closed_tab_end_in_one_process,
    test_an_endless_native_observer_of_a_closed_tab_ends_in_one_process,
    test_endless_elements_of_a_closed_tab_end_in_one_process,
    test_a_closed_tab_sends_its_last_data_in_one_process,
    test_a_closed_tab_sends_its_last_data_in_several_processes,
    test_a_beacon_that_waits_for_a_turn_is_sent_after_its_page_is_closed,
];

/// A document that says what it is told by a synchronous request, which the server has had when
/// the handler goes on. With `answered` it says so a second time, which it only reaches if the
/// first request was answered. With `loop` its last two handlers never end, with `open` it first
/// opens a tab that runs on its thread, with `stuck` its `pagehide` asks a server that never
/// answers, and with `busy` it asks that server while it is still shown. With `alert` it opens a
/// dialog. With `endless` its `pagehide` never ends, in the way that is named, and listeners
/// after that one say that they ran. With `send` its `pagehide` sends data in the ways that a
/// page has for its end.
const GOODBYE: &str = r#"<!DOCTYPE html><title>goodbye</title><body><script>
const say = (what) => {
  for (let i = 0; i < 10000000; i++);
  const request = new XMLHttpRequest();
  request.open('GET', `/said/${what}`, false);
  request.send();
};
const asked = new URLSearchParams(location.search);
for (const what of ['beforeunload', 'pagehide', 'unload']) {
  addEventListener(what, () => {
    say(what);
    if (asked.has('answered')) {
      say(`${what}-answered`);
    }
    if (asked.has('loop') && what !== 'beforeunload') {
      for (;;) {}
    }
  });
}
if (asked.has('stuck')) {
  addEventListener('pagehide', () => {
    const request = new XMLHttpRequest();
    request.open('GET', asked.get('stuck'), false);
    request.send();
  });
}
if (asked.has('busy')) {
  setTimeout(() => {
    const request = new XMLHttpRequest();
    request.open('GET', asked.get('busy'), false);
    request.send();
  }, 2000);
}
if (asked.has('alert')) {
  setTimeout(() => alert('stay'), 2000);
}
if (asked.has('endless')) {
  addEventListener('pagehide', () => {
    const how = asked.get('endless');
    if (how === 'observer') {
      // Its callback runs after this handler, also after one that was interrupted.
      new MutationObserver(() => {
        for (;;) {}
      }).observe(document.body, { childList: true });
      document.body.append('gone');
    }
    if (how === 'mutations') {
      // Each call changes the page, so the next one is due at once.
      new MutationObserver(() => document.body.replaceChildren('again'))
        .observe(document.body, { childList: true });
      document.body.append('gone');
    }
    if (how === 'native') {
      // The same without script that could be interrupted. All arguments are bound: a native
      // function that reads the records it is called with can be interrupted while it does.
      const again = document.body.setAttribute.bind(document.body, 'data-again', '');
      new MutationObserver(again).observe(document.body, { attributes: true });
      again();
    }
    if (how === 'elements') {
      // Script that starts after an interrupt: the second element, then the loop below.
      customElements.define('x-stuck', class extends HTMLElement {
        connectedCallback() {
          for (;;) {}
        }
      });
      document.body.append(document.createElement('x-stuck'), document.createElement('x-stuck'));
    }
    if (how === 'loop' || how === 'observer' || how === 'elements') {
      for (;;) {}
    }
    if (how === 'requests') {
      for (;;) say('again');
    }
    if (how === 'jobs') {
      const job = () => Promise.resolve().then(job);
      job();
    }
    if (how === 'microtasks') {
      const task = () => queueMicrotask(task);
      task();
    }
    // What already waits behind a job that uses up the time: the interrupt ends only that one.
    const stuck = () => {
      for (;;) {}
    };
    const late = () => navigator.sendBeacon('/said/later');
    if (how === 'waiting-jobs') {
      Promise.resolve().then(stuck);
      Promise.resolve().then(late);
    }
    if (how === 'waiting-microtasks') {
      queueMicrotask(stuck);
      queueMicrotask(late);
    }
  });
  for (const what of ['pagehide', 'unload']) {
    addEventListener(what, () => navigator.sendBeacon('/said/later'));
  }
}
if (asked.has('send')) {
  addEventListener('pagehide', () => {
    navigator.sendBeacon('/said/beacon');
    fetch('/said/keepalive', { method: 'POST', keepalive: true });
  });
}
if (asked.has('open')) {
  window.open('/empty');
}
</script>"#;

/// Takes the tabs that pages open, and keeps their dialogs unanswered.
struct Opened {
    rendering_context: Rc<dyn servo::RenderingContext>,
    tabs: RefCell<Vec<WebView>>,
    dialogs: RefCell<Vec<EmbedderControl>>,
}

impl WebViewDelegate for Opened {
    fn request_create_new(&self, parent: WebView, request: servo::CreateNewWebViewRequest) {
        let tab = request
            .builder(self.rendering_context.clone())
            .delegate(parent.delegate())
            .build();
        self.tabs.borrow_mut().push(tab);
    }

    fn show_embedder_control(&self, _: WebView, control: EmbedderControl) {
        self.dialogs.borrow_mut().push(control);
    }
}

/// A browser whose tab shows [`GOODBYE`].
struct Goodbye {
    servo_test: ServoTest,
    _server: Server,
    webview: WebView,
    opened: Rc<Opened>,
    said: Arc<Mutex<Vec<String>>>,
}

/// Loads [`GOODBYE`] with `query`.
fn load_goodbye(multiprocess: bool, query: &str) -> Goodbye {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    let said = Arc::new(Mutex::new(Vec::new()));
    let received = said.clone();
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let path = request.uri().path();
            if let Some(what) = path.strip_prefix("/said/") {
                received.lock().unwrap().push(what.to_owned());
            }
            let body = if path == "/empty" {
                "<!DOCTYPE html><title>empty</title>"
            } else {
                GOODBYE
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    let mut page = url.url().into_url();
    page.set_query(Some(query));
    let opened = Rc::new(Opened {
        rendering_context: servo_test.rendering_context.clone(),
        tabs: Default::default(),
        dialogs: Default::default(),
    });
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(opened.clone())
        .url(page)
        .build();
    assert!(wait_for_title(&servo_test, &webview, "goodbye"));
    if query.contains("open") {
        spin_for_at_most(&servo_test, Duration::from_secs(8), || {
            opened.tabs.borrow().is_empty()
        });
        assert!(wait_for_title(
            &servo_test,
            &opened.tabs.borrow()[0],
            "empty"
        ));
    }

    Goodbye {
        servo_test,
        _server: server,
        webview,
        opened,
        said,
    }
}

/// Loads [`GOODBYE`] with `query`, quits, and gives how long that took and what the server was
/// told until then.
fn quit_with_a_page(multiprocess: bool, query: &str) -> (Duration, Vec<String>) {
    let Goodbye {
        servo_test,
        _server,
        webview,
        opened,
        said,
    } = load_goodbye(multiprocess, query);
    let start = Instant::now();
    let tabs = opened.tabs.take();
    drop(webview);
    drop(tabs);
    drop(servo_test);
    let took = start.elapsed();
    let said = said.lock().unwrap().clone();
    (took, said)
}

/// Loads [`GOODBYE`] with a request to a server that never answers, named by `how`, closes that
/// tab alone, and waits for the request to be given up. With `beside` a second tab shares the
/// script thread, and it has to go on.
fn close_a_stuck_tab(multiprocess: bool, how: &str, beside: bool) {
    // Connections are taken by the system, and nothing ever answers.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = silent.local_addr().expect("an address").port();
    let asked = Arc::new(AtomicBool::new(false));
    let given_up = Arc::new(AtomicBool::new(false));
    let (was_asked, was_given_up) = (asked.clone(), given_up.clone());
    std::thread::spawn(move || {
        let (mut connection, _) = silent.accept().expect("a connection");
        was_asked.store(true, Ordering::SeqCst);
        let mut buffer = [0; 1024];
        while matches!(connection.read(&mut buffer), Ok(read) if read > 0) {}
        was_given_up.store(true, Ordering::SeqCst);
    });

    let more = if beside { "&open" } else { "" };
    let Goodbye {
        servo_test,
        _server,
        webview,
        opened,
        ..
    } = load_goodbye(
        multiprocess,
        &format!("{how}=http://127.0.0.1:{port}/{more}"),
    );
    if how == "busy" {
        spin_for_at_most(&servo_test, Duration::from_secs(8), || {
            !asked.load(Ordering::SeqCst)
        });
        assert!(asked.load(Ordering::SeqCst), "the page did not ask");
    }

    drop(webview);
    spin_for_at_most(&servo_test, Duration::from_secs(6), || {
        !given_up.load(Ordering::SeqCst)
    });
    assert!(asked.load(Ordering::SeqCst), "the page did not ask");
    assert!(given_up.load(Ordering::SeqCst), "the request goes on");
    if beside {
        assert!(wait_for_title(
            &servo_test,
            &opened.tabs.borrow()[0],
            "empty"
        ));
    }

    let start = Instant::now();
    drop(opened.tabs.take());
    drop(servo_test);
    let took = start.elapsed();
    assert!(took < Duration::from_secs(8), "{took:?}");
}

/// Issue #1140: the last handlers of a page run when the browser quits.
fn test_the_last_handlers_run_on_quitting(multiprocess: bool) {
    let (took, said) = quit_with_a_page(multiprocess, "answered");
    assert_eq!(
        said,
        [
            "beforeunload",
            "beforeunload-answered",
            "pagehide",
            "pagehide-answered",
            "unload",
            "unload-answered",
        ]
    );
    assert!(took < Duration::from_secs(8), "{took:?}");
}

/// Issue #1140: handlers that never end are ended, also where two tabs share a script thread,
/// which closing each of the tabs alone does not end. `pagehide` takes all the time that the
/// last handlers have together, so `unload` is not run (issue #1391).
fn test_endless_last_handlers_do_not_hold_the_browser_open(multiprocess: bool) {
    let (took, said) = quit_with_a_page(multiprocess, "loop&open");
    assert_eq!(said, ["beforeunload", "pagehide"]);
    assert!(took < Duration::from_secs(9), "{took:?}");
}

/// Issue #1140: a page that waits for an answer to its dialog, which nothing ends, is left
/// behind. Only in several processes: in one, dropping the browser also waits for the script
/// engine, which the page's thread still holds.
fn test_a_page_that_cannot_be_ended_does_not_hold_the_browser_open_in_several_processes() {
    let Goodbye {
        servo_test,
        _server,
        webview,
        opened,
        ..
    } = load_goodbye(true, "alert");
    spin_for_at_most(&servo_test, Duration::from_secs(8), || {
        opened.dialogs.borrow().is_empty()
    });
    assert!(!opened.dialogs.borrow().is_empty(), "no dialog");

    let start = Instant::now();
    drop(webview);
    drop(servo_test);
    let took = start.elapsed();
    // The dialog is never answered, also not as the test ends.
    std::mem::forget(opened);
    assert!(took >= Duration::from_secs(9), "not stuck: {took:?}");
    assert!(took < Duration::from_secs(20), "{took:?}");
}

/// Issue #1391: closes a tab whose `pagehide` never ends, in the way `how`, while a second tab
/// shares its script thread. The second tab has to run script again, and nothing of the closed
/// page may run any more.
fn close_a_tab_with_an_endless_handler(multiprocess: bool, how: &str) {
    let Goodbye {
        servo_test,
        _server,
        webview,
        opened,
        said,
    } = load_goodbye(multiprocess, &format!("endless={how}&open"));
    let other = opened.tabs.borrow()[0].clone();

    drop(webview);
    let answer = Rc::new(RefCell::new(None));
    let answered = answer.clone();
    other.evaluate_javascript("6 * 7", move |result| {
        *answered.borrow_mut() = Some(result);
    });
    spin_for_at_most(&servo_test, Duration::from_secs(8), || {
        answer.borrow().is_none()
    });
    assert_eq!(
        *answer.borrow(),
        Some(Ok(JSValue::Number(42.))),
        "the other tab does not go on"
    );

    // What the page still sent would arrive now.
    let heard = said.lock().unwrap().len();
    spin_for_at_most(&servo_test, Duration::from_secs(1), || true);
    let said = said.lock().unwrap().clone();
    assert_eq!(said.len(), heard, "the closed page goes on");
    assert_eq!(said[..2], ["beforeunload", "pagehide"]);
    assert!(said[2..].iter().all(|what| what == "again"), "{said:?}");

    drop(other);
    drop(opened.tabs.take());
}

/// Issue #1391: the data that a closed tab sends in time arrives.
fn close_a_tab_that_sends_its_last_data(multiprocess: bool) {
    let Goodbye {
        servo_test,
        _server,
        webview,
        opened,
        said,
    } = load_goodbye(multiprocess, "send&open");

    drop(webview);
    spin_for_at_most(&servo_test, Duration::from_secs(8), || {
        said.lock().unwrap().len() < 5
    });
    let mut said = said.lock().unwrap().clone();
    said.sort();
    assert_eq!(
        said,
        ["beacon", "beforeunload", "keepalive", "pagehide", "unload"]
    );

    drop(opened.tabs.take());
}

/// More `keepalive` requests than a content process has under way, none of which is ever
/// answered, and a beacon when the page is left. Closing the page does not cancel them, so no
/// turn gets free for the beacon. It goes to another site, `localhost`, for the connections of
/// this one are all taken. The requests are made after the load: a page that has not finished
/// loading has no `pagehide`.
const BUSY_PAGE: &str = r#"<!DOCTYPE html><body><script>
addEventListener('pagehide', () => {
  navigator.sendBeacon(`http://localhost:${location.port}/beacon`, 'told');
});
addEventListener('load', () => setTimeout(() => {
  for (let i = 0; i < 150; i++) {
    fetch(`/never?${i}`, { keepalive: true }).catch(() => {});
  }
}));
</script>"#;

#[derive(Default)]
struct Received {
    /// The connections that are never answered, kept open.
    never: Vec<TcpStream>,
    beacons: Vec<String>,
}

fn answer_or_hold(mut stream: TcpStream, received: &Mutex<Received>) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    reader.read_line(&mut request_line)?;
    let mut length = 0;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line)?;
        if line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') &&
            name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    let path = request_line.split(' ').nth(1).unwrap_or_default();
    if path.starts_with("/never") {
        received.lock().unwrap().never.push(stream);
        return Ok(());
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    if path == "/beacon" {
        let body = String::from_utf8_lossy(&body).into_owned();
        received.lock().unwrap().beacons.push(body);
    }
    let page = if path == "/page" { BUSY_PAGE } else { "" };
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{page}",
        page.len()
    )
}

/// The address of [`BUSY_PAGE`] on a server that goes on as long as the test program.
fn holding_server() -> (Url, Arc<Mutex<Received>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = listener.local_addr().expect("its address");
    let received = Arc::new(Mutex::new(Received::default()));
    let for_the_server = received.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let received = for_the_server.clone();
            // A connection that breaks off is one that the browser gave up.
            std::thread::spawn(move || answer_or_hold(stream, &received));
        }
    });
    let url = Url::parse(&format!("http://{address}/page")).expect("a URL");
    (url, received)
}

/// Issue #1509: a beacon that waits for a turn is sent although its page's process ends.
fn test_a_beacon_that_waits_for_a_turn_is_sent_after_its_page_is_closed() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        opts.hard_fail = false;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    let (url, received) = holding_server();
    let tab = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url)
        .build();
    let under_way = || received.lock().unwrap().never.len();
    // The network has at most 64 connections to one site, so no more reach the server. The page
    // makes all its requests in one task, so by the time it is left the 100 turns are taken
    // and the beacon has to wait.
    spin_for_at_most(&servo_test, page_limit(Duration::from_secs(10)), || {
        under_way() < 64
    });
    assert!(under_way() >= 64, "{}", under_way());
    first_page_seen();

    drop(tab);
    spin_for_at_most(&servo_test, Duration::from_secs(10), || {
        received.lock().unwrap().beacons.is_empty()
    });
    assert_eq!(received.lock().unwrap().beacons, ["told"]);
}

fn test_an_endless_loop_of_a_closed_tab_ends_in_one_process() {
    close_a_tab_with_an_endless_handler(false, "loop");
}

fn test_an_endless_loop_of_a_closed_tab_ends_in_several_processes() {
    close_a_tab_with_an_endless_handler(true, "loop");
}

fn test_endless_requests_of_a_closed_tab_end_in_one_process() {
    close_a_tab_with_an_endless_handler(false, "requests");
}

fn test_endless_promise_jobs_of_a_closed_tab_end_in_one_process() {
    close_a_tab_with_an_endless_handler(false, "jobs");
}

fn test_endless_microtasks_of_a_closed_tab_end_in_one_process() {
    close_a_tab_with_an_endless_handler(false, "microtasks");
}

fn test_waiting_promise_jobs_of_a_closed_tab_are_dropped_in_one_process() {
    close_a_tab_with_an_endless_handler(false, "waiting-jobs");
}

fn test_waiting_microtasks_of_a_closed_tab_are_dropped_in_one_process() {
    close_a_tab_with_an_endless_handler(false, "waiting-microtasks");
}

fn test_an_endless_observer_of_a_closed_tab_ends_in_one_process() {
    close_a_tab_with_an_endless_handler(false, "observer");
}

fn test_endless_mutations_of_a_closed_tab_end_in_one_process() {
    close_a_tab_with_an_endless_handler(false, "mutations");
}

fn test_an_endless_native_observer_of_a_closed_tab_ends_in_one_process() {
    close_a_tab_with_an_endless_handler(false, "native");
}

fn test_endless_elements_of_a_closed_tab_end_in_one_process() {
    close_a_tab_with_an_endless_handler(false, "elements");
}

fn test_a_closed_tab_sends_its_last_data_in_one_process() {
    close_a_tab_that_sends_its_last_data(false);
}

fn test_a_closed_tab_sends_its_last_data_in_several_processes() {
    close_a_tab_that_sends_its_last_data(true);
}

fn test_the_last_handlers_run_on_quitting_in_one_process() {
    test_the_last_handlers_run_on_quitting(false);
}

fn test_the_last_handlers_run_on_quitting_in_several_processes() {
    test_the_last_handlers_run_on_quitting(true);
}

fn test_endless_last_handlers_do_not_hold_the_browser_open_in_one_process() {
    test_endless_last_handlers_do_not_hold_the_browser_open(false);
}

fn test_endless_last_handlers_do_not_hold_the_browser_open_in_several_processes() {
    test_endless_last_handlers_do_not_hold_the_browser_open(true);
}

/// Issue #1140: a synchronous request does not outlive its closed tab.
fn test_closing_a_tab_ends_its_stuck_last_handler_in_one_process() {
    close_a_stuck_tab(false, "stuck", false);
}

fn test_closing_a_tab_ends_its_stuck_last_handler_in_several_processes() {
    close_a_stuck_tab(true, "stuck", false);
}

/// Issue #1140: a synchronous request does not outlive its closed tab.
fn test_closing_a_tab_ends_its_stuck_last_handler_beside_another_tab_in_one_process() {
    close_a_stuck_tab(false, "stuck", true);
}

fn test_closing_a_tab_ends_its_stuck_last_handler_beside_another_tab_in_several_processes() {
    close_a_stuck_tab(true, "stuck", true);
}

/// Issue #1140: a synchronous request does not outlive its closed tab.
fn test_closing_a_tab_ends_a_request_it_is_stuck_in_in_one_process() {
    close_a_stuck_tab(false, "busy", false);
}

fn test_closing_a_tab_ends_a_request_it_is_stuck_in_in_several_processes() {
    close_a_stuck_tab(true, "busy", false);
}
