// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A reload of the page shown for a crash (issue #1030): the page that crashed comes back with
//! its scripts and with the limits that it had, whether the embedder or the button asks.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use http::header::{CONTENT_LENGTH, CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{Server, make_body, make_server};
use servo::{
    CreateNewWebViewRequest, JSValue, Opts, Preferences, RenderingContext, WebView, WebViewBuilder,
    WebViewDelegate,
};
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};

/// A request as the server saw it: its method and path, then its `Content-Type` and
/// `Content-Length`.
type Seen = Arc<Mutex<Vec<(String, Option<String>, Option<String>)>>>;

fn body_of(path: &str) -> &'static str {
    match path {
        // What the sandboxed frames and the page itself say is gathered in the title.
        "/frames" => {
            "<!DOCTYPE html><title>no script</title>
             <script>
                const said = ['page ' + (self.origin !== 'null')];
                const show = () => document.title = said.slice().sort().join(', ');
                onmessage = event => { said.push(event.data); show(); };
                show();
             </script>
             <iframe sandbox='allow-scripts' src='/scripted-frame'></iframe>
             <iframe sandbox='' src='/silent-frame'></iframe>
             <iframe sandbox='allow-same-origin' src='/silent-frame'></iframe>"
        },
        "/scripted-frame" => "<script>parent.postMessage('frame ' + self.origin, '*')</script>",
        "/silent-frame" => {
            "<script>parent.postMessage('a frame without scripts ran', '*')</script>"
        },
        "/opener" => "<iframe sandbox='allow-scripts allow-popups' src='/popper'></iframe>",
        "/popper" => "<script>window.open('/popup')</script>",
        "/blank-opener" => {
            "<iframe sandbox='allow-scripts allow-popups' src='/blank-popper'></iframe>"
        },
        "/blank-popper" => "<script>window.open()</script>",
        "/popup" => {
            "<!DOCTYPE html><title>no script</title>
             <script>document.title = 'popup ' + self.origin</script>"
        },
        "/form" => {
            "<!DOCTYPE html><form method='post' action='/posted'><input name='a' value='b'></form>
             <script>document.forms[0].submit()</script>"
        },
        _ => "<!DOCTYPE html><title>no script</title><script>document.title = 'ran'</script>",
    }
}

fn server() -> (Server, Url, Seen) {
    let seen = Seen::default();
    let record = seen.clone();
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let header = |name| {
                request
                    .headers()
                    .get(name)
                    .map(|value| value.to_str().unwrap().to_owned())
            };
            // The icon is asked for at a time of its own, also after the list was cleared.
            if request.uri().path() != "/favicon.ico" {
                record.lock().unwrap().push((
                    format!("{} {}", request.method(), request.uri().path()),
                    header(CONTENT_TYPE),
                    header(CONTENT_LENGTH),
                ));
            }
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(body_of(request.uri().path()).as_bytes().to_vec());
        },
    );
    (server, url.url().into_url(), seen)
}

/// A browser in which a page can crash itself with `ServoTestUtils.panic()`.
fn crashing_servo_test() -> ServoTest {
    crashing_servo_test_with(|_| {})
}

fn crashing_servo_test_with(set: fn(&mut Preferences)) -> ServoTest {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_servo_helpers_enabled = true;
        set(&mut preferences);
        let opts = Opts {
            hard_fail: false,
            ..Default::default()
        };
        builder.preferences(preferences).opts(opts)
    });
    servo_test.servo().setup_logging();
    // The panic reaches the constellation through the log.
    std::panic::set_hook(Box::new(|info| log::error!("{info}")));
    servo_test
}

fn until(servo_test: &ServoTest, what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "gave up waiting for {what}"
        );
        servo_test.servo().spin_event_loop();
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Waits until `script` gives `expected` in the page of `webview`.
fn until_says(servo_test: &ServoTest, webview: &WebView, script: &str, expected: &str) {
    let start = Instant::now();
    loop {
        let result = evaluate_javascript(servo_test, webview.clone(), script);
        if result == Ok(JSValue::String(expected.into())) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "waited for {expected:?} from {script}, got {result:?}"
        );
        servo_test.servo().spin_event_loop();
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Crashes the page of `webview` and waits for the page that is shown in its place.
fn crash(servo_test: &ServoTest, webview: &WebView, delegate: &WebViewDelegateImpl) {
    let crashes = delegate.crashes.get();
    webview.evaluate_javascript("ServoTestUtils.panic()", |_| {});
    until(servo_test, "the crash", || delegate.crashes.get() > crashes);
    until_says(
        servo_test,
        webview,
        "String(document.body?.textContent.includes('Servo crashed!'))",
        "true",
    );
}

fn press_button(servo_test: &ServoTest, webview: &WebView) {
    let _ = evaluate_javascript(
        servo_test,
        webview.clone(),
        "document.querySelector('button').click(); null",
    );
}

fn open(servo_test: &ServoTest, url: Url) -> (WebView, Rc<WebViewDelegateImpl>) {
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url)
        .build();
    (webview, delegate)
}

/// The page runs its script again, its sandboxed frames are sandboxed as before, and it is not
/// sandboxed itself.
#[test]
fn test_reload_of_a_crashed_page() {
    let servo_test = crashing_servo_test();
    let (_server, url, _seen) = server();
    let (webview, delegate) = open(&servo_test, url.join("frames").unwrap());
    let said = "frame null, page true";
    until_says(&servo_test, &webview, "document.title", said);

    crash(&servo_test, &webview, &delegate);
    webview.reload();
    until_says(&servo_test, &webview, "document.title", said);

    crash(&servo_test, &webview, &delegate);
    press_button(&servo_test, &webview);
    until_says(&servo_test, &webview, "document.title", said);
}

#[derive(Default)]
struct OpenerDelegate {
    opened: RefCell<Vec<(WebView, Rc<WebViewDelegateImpl>)>>,
    rendering_context: RefCell<Option<Rc<dyn RenderingContext>>>,
}

impl WebViewDelegate for OpenerDelegate {
    fn request_create_new(&self, _parent: WebView, request: CreateNewWebViewRequest) {
        let delegate = Rc::new(WebViewDelegateImpl::default());
        let webview = request
            .builder(self.rendering_context.borrow().clone().unwrap())
            .delegate(delegate.clone())
            .build();
        self.opened.borrow_mut().push((webview, delegate));
    }
}

/// A window that a sandboxed frame opened is as sandboxed after the reload as before.
#[test]
fn test_reload_of_a_crashed_window_of_a_sandboxed_frame() {
    let servo_test = crashing_servo_test();
    let (_server, url, _seen) = server();
    let delegate = Rc::new(OpenerDelegate::default());
    *delegate.rendering_context.borrow_mut() = Some(servo_test.rendering_context.clone());
    let _opener = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url.join("opener").unwrap())
        .build();
    until(&servo_test, "the window", || {
        !delegate.opened.borrow().is_empty()
    });
    let (popup, popup_delegate) = delegate.opened.borrow()[0].clone();
    until_says(&servo_test, &popup, "document.title", "popup null");

    crash(&servo_test, &popup, &popup_delegate);
    popup.reload();
    until_says(&servo_test, &popup, "document.title", "popup null");

    crash(&servo_test, &popup, &popup_delegate);
    press_button(&servo_test, &popup);
    until_says(&servo_test, &popup, "document.title", "popup null");
}

/// A page that came from a form is asked for with GET, without what the form sent. Only a reload
/// of the crash page brings the page back: another load from it goes where it says.
#[test]
fn test_loads_from_a_crash_page() {
    let servo_test = crashing_servo_test();
    let (_server, url, seen) = server();
    let (webview, delegate) = open(&servo_test, url.join("form").unwrap());
    let posted = url.join("posted").unwrap();
    until_says(&servo_test, &webview, "location.href", posted.as_str());
    until_says(&servo_test, &webview, "document.title", "ran");

    crash(&servo_test, &webview, &delegate);
    seen.lock().unwrap().clear();
    webview.reload();
    until_says(&servo_test, &webview, "document.title", "ran");
    assert_eq!(
        seen.lock().unwrap().first(),
        Some(&("GET /posted".to_owned(), None, None))
    );

    crash(&servo_test, &webview, &delegate);
    let _ = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "location.href = '/other'; null",
    );
    let other = url.join("other").unwrap();
    until_says(&servo_test, &webview, "location.href", other.as_str());
    until_says(&servo_test, &webview, "document.title", "ran");
}

/// A page that a `javascript:` address made gets the crash page too, not its own markup again,
/// and a reload then asks the server for the address.
#[test]
fn test_reload_of_a_crashed_page_from_a_javascript_url() {
    let servo_test = crashing_servo_test();
    let (_server, url, seen) = server();
    let (webview, delegate) = open(&servo_test, url.join("plain").unwrap());
    until_says(&servo_test, &webview, "document.title", "ran");
    let _ = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "location.href = `javascript:'<title>from js</title>\
         <script>document.title = \"js ran\"</script>'`; null",
    );
    until_says(&servo_test, &webview, "document.title", "js ran");

    crash(&servo_test, &webview, &delegate);
    assert_ne!(
        evaluate_javascript(&servo_test, webview.clone(), "document.title"),
        Ok(JSValue::String("js ran".into()))
    );
    seen.lock().unwrap().clear();
    webview.reload();
    until_says(&servo_test, &webview, "document.title", "ran");
    assert_eq!(
        seen.lock()
            .unwrap()
            .first()
            .map(|request| request.0.clone()),
        Some("GET /plain".to_owned())
    );
}

/// A window that is still on its first `about:blank` gets the crash page too.
#[test]
fn test_reload_of_a_crashed_blank_window() {
    let servo_test = crashing_servo_test();
    let (_server, url, _seen) = server();
    let delegate = Rc::new(OpenerDelegate::default());
    *delegate.rendering_context.borrow_mut() = Some(servo_test.rendering_context.clone());
    // The window shares the event loop of the sandboxed frame that opened it, so the first crash
    // ends both: the case where the opener is gone too.
    let _opener = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url.join("blank-opener").unwrap())
        .build();
    until(&servo_test, "the window", || {
        !delegate.opened.borrow().is_empty()
    });
    let (popup, popup_delegate) = delegate.opened.borrow()[0].clone();
    until_says(&servo_test, &popup, "location.href", "about:blank");

    let empty = "location.href + ' [' + document.body?.textContent + ']'";
    crash(&servo_test, &popup, &popup_delegate);
    popup.reload();
    until_says(&servo_test, &popup, empty, "about:blank []");

    crash(&servo_test, &popup, &popup_delegate);
    press_button(&servo_test, &popup);
    until_says(&servo_test, &popup, empty, "about:blank []");
}

/// The crash page of a tab at `about:srcdoc` is the fetched one too. A reload shows the error
/// page again, as the first load did.
#[test]
fn test_reload_of_a_crashed_srcdoc_page() {
    let servo_test = crashing_servo_test();
    let (_server, url, _seen) = server();
    let (webview, delegate) = open(&servo_test, url.join("plain").unwrap());
    until_says(&servo_test, &webview, "document.title", "ran");
    let _ = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "location.href = 'about:srcdoc'; null",
    );
    let error_page = "location.href + ' ' + \
                      document.body?.textContent.includes('Could not load the requested page')";
    until_says(&servo_test, &webview, error_page, "about:srcdoc true");

    crash(&servo_test, &webview, &delegate);
    webview.reload();
    until_says(&servo_test, &webview, error_page, "about:srcdoc true");
}

/// A crash page that was discarded and made again from the history still brings the page back.
#[test]
fn test_reload_of_a_crash_page_from_the_history() {
    let servo_test =
        crashing_servo_test_with(|preferences| preferences.session_history_max_length = 1);
    let (_server, url, _seen) = server();
    let (webview, delegate) = open(&servo_test, url.join("frames").unwrap());
    let said = "frame null, page true";
    until_says(&servo_test, &webview, "document.title", said);
    crash(&servo_test, &webview, &delegate);
    for path in ["second", "third"] {
        let next = url.join(path).unwrap();
        webview.load(next.clone());
        until_says(&servo_test, &webview, "location.href", next.as_str());
        until_says(&servo_test, &webview, "document.title", "ran");
    }
    webview.go_back(2);
    until_says(
        &servo_test,
        &webview,
        "String(document.body?.textContent.includes('Servo crashed!'))",
        "true",
    );
    press_button(&servo_test, &webview);
    until_says(&servo_test, &webview, "document.title", said);
}
