// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A page whose `WebView` is hidden is told so, with all its frames, and is given no position
//! until it is shown again.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::header::{CONTENT_TYPE, HeaderValue};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{Server, make_body, make_server};
use servo::{
    GeolocationDelegate, GeolocationPositionData, JSValue, PermissionRequest, PositionRequest,
    PositionWatch, WebView, WebViewBuilder, WebViewDelegate,
};
use url::Url;

use crate::common::{ServoTest, evaluate_javascript};

/// The page: it writes down each change of its visibility and of that of its two frames, one of
/// its own site and one of another, and sends a beacon for each way it can be left.
const PAGE: &str = r#"<!DOCTYPE html><script>
window.atStart = document.visibilityState;
window.log = [];
const note = (who, state, hidden) => log.push(`${who} ${state} ${hidden}`);
document.addEventListener('visibilitychange', () => {
  note('top', document.visibilityState, document.hidden);
  navigator.sendBeacon(`/beacon/visibility-${document.visibilityState}`);
});
addEventListener('pagehide', () => navigator.sendBeacon('/beacon/pagehide'));
window.frameStates = {};
addEventListener('message', (event) => {
  const [who, kind, state, hidden] = event.data.split(' ');
  frameStates[who] = state;
  if (kind === 'change') note(who, state, hidden);
});
const other = `http://127.0.0.1:${location.port}`;
for (const [who, origin] of [['same', ''], ['other', other]]) {
  const frame = document.createElement('iframe');
  frame.src = `${origin}/frame?${who}`;
  addEventListener('DOMContentLoaded', () => document.body.append(frame));
}
</script><body></body>"#;

const FRAME: &str = r#"<!DOCTYPE html><script>
const tell = (kind) => parent.postMessage(
  `${location.search.slice(1)} ${kind} ${document.visibilityState} ${document.hidden}`, '*');
document.addEventListener('visibilitychange', () => tell('change'));
// What a frame says while its page is left does not reach that page.
addEventListener('pageshow', (event) => event.persisted && tell('back'));
tell('start');
</script>"#;

/// What a page was told about its position, one entry for each answer.
const WATCH: &str = "window.told = []; window.stamps = {}; \
    navigator.geolocation.watchPosition(p => { told.push('watch ' + p.coords.latitude); \
        stamps[p.coords.latitude] = p.timestamp; }); 'run'";
const ASK: &str = "navigator.geolocation.getCurrentPosition(\
    p => { told.push('once ' + p.coords.latitude); \
        if (window.stamps) stamps[p.coords.latitude] = p.timestamp; }, \
    e => told.push('error ' + e.code), {timeout: 3000}); 'run'";

#[derive(Default)]
struct Delegate {
    /// Requests for the permission, kept until the test answers them.
    permissions: RefCell<Vec<PermissionRequest>>,
    positions: RefCell<Vec<PositionRequest>>,
    watches: RefCell<Vec<PositionWatch>>,
}

impl WebViewDelegate for Delegate {
    fn request_permission(&self, _: WebView, request: PermissionRequest) {
        self.permissions.borrow_mut().push(request);
    }
}

impl GeolocationDelegate for Delegate {
    fn request_position(&self, _: WebView, request: PositionRequest) {
        self.positions.borrow_mut().push(request);
    }

    fn start_watch(&self, _: WebView, watch: PositionWatch) {
        self.watches.borrow_mut().push(watch);
    }
}

fn position(latitude: f64) -> GeolocationPositionData {
    GeolocationPositionData {
        latitude,
        longitude: 1.0,
        accuracy: 1.0,
        altitude: None,
        altitude_accuracy: None,
        heading: None,
        speed: None,
    }
}

fn servo_test() -> ServoTest {
    ServoTest::new_with_builder(|builder| {
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_geolocation_enabled = true;
        builder.preferences(preferences)
    })
}

/// The server, the address of the page on it, and the beacons that have reached it.
fn server() -> (Server, Url, Arc<Mutex<Vec<String>>>) {
    let beacons = Arc::new(Mutex::new(Vec::new()));
    let received = beacons.clone();
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let path = request.uri().path();
            if let Some(beacon) = path.strip_prefix("/beacon/") {
                received.lock().unwrap().push(beacon.to_owned());
            }
            let body = match path {
                "/page" => PAGE,
                "/frame" => FRAME,
                _ => "<!DOCTYPE html><script>window.atStart = document.visibilityState</script>",
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    (server, url.url().into_url().join("page").unwrap(), beacons)
}

fn spin_until(servo_test: &ServoTest, what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "waited for {what}"
        );
        servo_test.servo().spin_event_loop();
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Gives what should not happen the time to happen.
fn settle(servo_test: &ServoTest) {
    let start = Instant::now();
    spin_until(servo_test, "half a second", || {
        start.elapsed() > Duration::from_millis(500)
    });
}

struct Tab<'a> {
    servo_test: &'a ServoTest,
    webview: WebView,
    delegate: Rc<Delegate>,
}

impl<'a> Tab<'a> {
    fn open(servo_test: &'a ServoTest, url: &Url) -> Self {
        let delegate = Rc::new(Delegate::default());
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .geolocation_delegate(delegate.clone())
            .url(url.clone())
            .build();
        Self {
            servo_test,
            webview,
            delegate,
        }
    }

    fn string(&self, script: &str) -> String {
        match evaluate_javascript(self.servo_test, self.webview.clone(), script) {
            Ok(JSValue::String(value)) => value,
            other => panic!("{script} gave {other:?}"),
        }
    }

    fn wait(&self, expression: &str, expected: &str) {
        let start = Instant::now();
        loop {
            let value = self.string(&format!("String({expression})"));
            if value == expected {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "{expression} is {value:?}, not {expected:?}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Waits for the page of [`PAGE`] and both its frames.
    fn wait_for_frames(&self) {
        self.wait("Object.keys(window.frameStates || {}).sort()", "other,same");
    }

    fn state(&self) -> String {
        self.string("`${document.visibilityState} ${document.hidden}`")
    }

    /// The changes written down by [`PAGE`], in a fixed order.
    fn changes(&self) -> String {
        self.string("[...log].sort().join(', ')")
    }
}

#[test]
fn a_tab_and_its_frames_are_told_when_it_is_hidden_and_shown() {
    let servo_test = servo_test();
    let (_server, url, _) = server();
    let first = Tab::open(&servo_test, &url);
    let second = Tab::open(&servo_test, &url);
    first.wait_for_frames();
    second.wait_for_frames();
    assert_eq!(first.changes(), "");

    first.webview.hide();
    first.wait("log.length", "3");
    first.webview.hide();
    settle(&servo_test);
    assert_eq!(first.state(), "hidden true");
    assert_eq!(
        first.changes(),
        "other hidden true, same hidden true, top hidden true"
    );
    assert_eq!(second.state(), "visible false");
    assert_eq!(second.changes(), "");

    first.string("log.length = 0; 'run'");
    first.webview.show();
    first.wait("log.length", "3");
    settle(&servo_test);
    assert_eq!(first.state(), "visible false");
    assert_eq!(
        first.changes(),
        "other visible false, same visible false, top visible false"
    );
}

#[test]
fn a_page_loaded_in_a_hidden_tab_is_hidden_from_the_start() {
    let servo_test = servo_test();
    let (_server, url, _) = server();
    let tab = Tab::open(&servo_test, &url);
    tab.webview.hide();
    tab.wait_for_frames();
    tab.wait("atStart", "hidden");
    tab.wait("frameStates.same + frameStates.other", "hiddenhidden");
    assert_eq!(tab.changes(), "");

    // A frame made now, before and after the constellation hears of it.
    assert_eq!(
        tab.string(
            "const frame = document.createElement('iframe'); \
             document.body.append(frame); \
             frame.contentDocument.visibilityState"
        ),
        "hidden"
    );

    // A frame whose page is made at once, without a fetch.
    tab.string(
        "const given = document.createElement('iframe'); \
         given.srcdoc = '<script>parent.givenStart = document.visibilityState</' + 'script>'; \
         document.body.append(given); 'run'",
    );
    tab.wait("window.givenStart", "hidden");

    // The next page of the tab.
    tab.string("window.kept = 'yes'; log.length = 0; 'run'");
    tab.webview.load(url.join("next").unwrap());
    tab.wait("location.pathname + ' ' + window.atStart", "/next hidden");

    // The page in the history hears nothing of its tab.
    tab.webview.show();
    tab.wait("document.visibilityState", "visible");
    tab.webview.hide();
    tab.wait("document.visibilityState", "hidden");

    // A page taken back out of the history is as hidden as the tab is now.
    tab.webview.go_back(1);
    tab.wait("location.pathname + ' ' + window.kept", "/page yes");
    settle(&servo_test);
    assert_eq!(tab.state(), "hidden true");
    assert_eq!(tab.changes(), "");

    // It is told when its tab is shown.
    tab.webview.show();
    tab.wait("document.visibilityState", "visible");
}

/// The changes that the two frames of [`PAGE`] have told of, in a fixed order.
const FRAME_CHANGES: &str = "log.filter(line => !line.startsWith('top ')).sort().join(', ')";

#[test]
fn frames_taken_out_of_the_history_into_a_hidden_tab_are_hidden() {
    let servo_test = servo_test();
    let (_server, url, _) = server();
    let tab = Tab::open(&servo_test, &url);
    tab.wait_for_frames();

    // The page is left while it is shown.
    tab.webview.load(url.join("next").unwrap());
    tab.wait("location.pathname", "/next");
    tab.webview.hide();
    tab.wait("document.visibilityState", "hidden");

    tab.webview.go_back(1);
    tab.wait("location.pathname", "/page");
    tab.wait("frameStates.same + frameStates.other", "hiddenhidden");
    settle(&servo_test);
    assert_eq!(tab.state(), "hidden true");
    assert_eq!(
        tab.string("frameStates.same + frameStates.other"),
        "hiddenhidden"
    );
    // The frames were hidden when the page was left and have not been shown since.
    assert_eq!(
        tab.string("String(log.some(line => line.includes('visible')))"),
        "false"
    );
}

#[test]
fn frames_taken_out_of_the_history_into_a_shown_tab_are_visible() {
    let servo_test = servo_test();
    let (_server, url, _) = server();
    let tab = Tab::open(&servo_test, &url);
    tab.webview.hide();
    tab.wait_for_frames();
    tab.wait("frameStates.same + frameStates.other", "hiddenhidden");

    // The page is left while it is hidden.
    tab.webview.load(url.join("next").unwrap());
    tab.wait("location.pathname", "/next");
    tab.webview.show();
    tab.wait("document.visibilityState", "visible");

    tab.webview.go_back(1);
    tab.wait("location.pathname", "/page");
    tab.wait("frameStates.same + frameStates.other", "visiblevisible");
    settle(&servo_test);
    assert_eq!(tab.state(), "visible false");
    assert_eq!(
        tab.string(FRAME_CHANGES),
        "other visible false, same visible false"
    );
}

#[test]
fn a_page_that_had_not_finished_loading_is_told_when_taken_out_of_the_history() {
    let servo_test = servo_test();
    let (_server, url, _) = server();
    let tab = Tab::open(&servo_test, &url.join("next").unwrap());
    tab.wait(
        "location.pathname + ' ' + document.readyState",
        "/next complete",
    );

    // A document that is opened and never closed stays "loading".
    tab.string("document.open(); window.kept = 'yes'; 'run'");
    tab.webview.load(url.join("last").unwrap());
    tab.wait("location.pathname", "/last");

    tab.webview.go_back(1);
    tab.wait("location.pathname + ' ' + window.kept", "/next yes");
    tab.wait("document.visibilityState", "visible");
    assert_eq!(tab.string("document.readyState"), "loading");
}

#[test]
fn leaving_and_closing_a_page_tell_it_once() {
    let servo_test = servo_test();
    let (_server, url, beacons) = server();
    let sent = || {
        let mut sent = beacons.lock().unwrap().clone();
        sent.sort();
        sent
    };

    // A shown page that is left.
    let tab = Tab::open(&servo_test, &url);
    tab.wait_for_frames();
    tab.webview.load(url.join("next").unwrap());
    tab.wait("location.pathname", "/next");
    spin_until(&servo_test, "two beacons", || sent().len() >= 2);
    settle(&servo_test);
    assert_eq!(sent(), ["pagehide", "visibility-hidden"]);

    // A shown page whose tab is closed.
    beacons.lock().unwrap().clear();
    let tab = Tab::open(&servo_test, &url);
    tab.wait_for_frames();
    drop(tab);
    spin_until(&servo_test, "two beacons", || sent().len() >= 2);
    settle(&servo_test);
    assert_eq!(sent(), ["pagehide", "visibility-hidden"]);

    // A hidden page whose tab is closed is not told a second time that it is hidden.
    beacons.lock().unwrap().clear();
    let tab = Tab::open(&servo_test, &url);
    tab.wait_for_frames();
    tab.webview.hide();
    spin_until(&servo_test, "the beacon", || !sent().is_empty());
    drop(tab);
    spin_until(&servo_test, "two beacons", || sent().len() >= 2);
    settle(&servo_test);
    assert_eq!(sent(), ["pagehide", "visibility-hidden"]);
}

#[test]
fn a_hidden_page_is_given_no_position_until_it_is_shown() {
    let servo_test = servo_test();
    let (_server, url, _) = server();
    let tab = Tab::open(&servo_test, &url);
    let other = Tab::open(&servo_test, &url);
    tab.wait_for_frames();
    other.wait_for_frames();

    tab.string(WATCH);
    spin_until(&servo_test, "the permission question", || {
        !tab.delegate.permissions.borrow().is_empty()
    });
    tab.delegate.permissions.borrow_mut().remove(0).allow();
    spin_until(&servo_test, "the watch", || {
        !tab.delegate.watches.borrow().is_empty()
    });
    let watch = tab.delegate.watches.borrow()[0].clone();
    watch.update(position(10.0));
    tab.wait("told", "watch 10");

    // One request is on its way when the tab is hidden, and one is made after.
    tab.string(ASK);
    spin_until(&servo_test, "the request", || {
        !tab.delegate.positions.borrow().is_empty()
    });
    tab.webview.hide();
    tab.wait("document.hidden", "true");
    tab.delegate
        .positions
        .borrow_mut()
        .remove(0)
        .success(position(20.0));
    watch.update(position(30.0));
    watch.update(position(31.0));
    tab.string(ASK);
    // Longer than the time limit of the request: an answer that is held is in time.
    let start = Instant::now();
    spin_until(&servo_test, "the time limit", || {
        start.elapsed() > Duration::from_millis(3500)
    });
    assert_eq!(tab.string("String(told)"), "watch 10");
    assert!(tab.delegate.positions.borrow().is_empty());

    let shown_at = tab.string("String(Date.now())");
    tab.webview.show();
    spin_until(&servo_test, "the request made while hidden", || {
        !tab.delegate.positions.borrow().is_empty()
    });
    tab.delegate
        .positions
        .borrow_mut()
        .remove(0)
        .success(position(40.0));
    // The held answers, the newest of the watch only, and then the request made while hidden.
    tab.wait("[...told].sort()", "once 20,once 40,watch 10,watch 31");
    // A held answer is as old as it is: it came long before the page was shown.
    assert_eq!(
        tab.string(&format!(
            "String([20, 31].map(latitude => {shown_at} - stamps[latitude] > 2000))"
        )),
        "true,true"
    );
    assert_eq!(
        tab.string(&format!("String(stamps[40] >= {shown_at})")),
        "true"
    );
}

#[test]
fn a_permission_answered_while_hidden_asks_for_no_position() {
    let servo_test = servo_test();
    let (_server, url, _) = server();
    let tab = Tab::open(&servo_test, &url);
    tab.wait_for_frames();
    tab.string("window.told = []; 'run'");
    tab.string(ASK);
    spin_until(&servo_test, "the permission question", || {
        !tab.delegate.permissions.borrow().is_empty()
    });
    tab.webview.hide();
    tab.wait("document.hidden", "true");
    tab.delegate.permissions.borrow_mut().remove(0).allow();
    settle(&servo_test);
    assert!(tab.delegate.positions.borrow().is_empty());

    tab.webview.show();
    spin_until(&servo_test, "the request", || {
        !tab.delegate.positions.borrow().is_empty()
    });
}
