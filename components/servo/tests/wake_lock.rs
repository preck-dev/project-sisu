// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A page's screen wake lock ends when the page or its tab is hidden, left or closed, and the
//! system may sleep again.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::header::{CONTENT_TYPE, HeaderValue};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{Server, make_body, make_server};
use servo::{
    JSValue, PermissionRequest, WakeLockDelegate, WakeLockType, WebView, WebViewBuilder,
    WebViewDelegate,
};
use url::Url;

use crate::common::{ServoTest, evaluate_javascript};

/// The page: `lock(window, name)` asks for a lock in a page or frame and writes down in `log`
/// what became of it.
const PAGE: &str = r#"<!DOCTYPE html><script>
window.log = [];
window.locks = {};
window.lock = (who, name) => {
  who.navigator.wakeLock.request('screen').then((lock) => {
    locks[name] = lock;
    lock.onrelease = () => log.push(`${name} released ${lock.released}`);
    log.push(`${name} held ${lock.released}`);
  }, (error) => log.push(`${name} ${error.name}`));
};
document.addEventListener('visibilitychange', () => log.push(document.visibilityState));
</script><body><iframe src="/frame"></iframe></body>"#;

/// What the engine asked of the system, in order.
#[derive(Clone, Default)]
struct System(Arc<Mutex<Vec<&'static str>>>);

impl System {
    fn asked(&self) -> String {
        self.0.lock().unwrap().join(" ")
    }
}

impl WakeLockDelegate for System {
    fn acquire(&self, _: WakeLockType) -> Result<(), Box<dyn std::error::Error>> {
        self.0.lock().unwrap().push("acquire");
        Ok(())
    }

    fn release(&self, _: WakeLockType) -> Result<(), Box<dyn std::error::Error>> {
        self.0.lock().unwrap().push("release");
        Ok(())
    }
}

#[derive(Default)]
struct Delegate {
    /// Whether requests for the permission are kept until the test answers them.
    ask: std::cell::Cell<bool>,
    permissions: std::cell::RefCell<Vec<PermissionRequest>>,
}

impl WebViewDelegate for Delegate {
    fn request_permission(&self, _: WebView, request: PermissionRequest) {
        if self.ask.get() {
            self.permissions.borrow_mut().push(request);
        } else {
            request.allow();
        }
    }
}

fn servo_test() -> (ServoTest, System) {
    let system = System::default();
    let delegate = system.clone();
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_wakelock_enabled = true;
        builder
            .preferences(preferences)
            .wake_lock_delegate(Box::new(delegate))
    });
    (servo_test, system)
}

fn server() -> (Server, Url) {
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let body = match request.uri().path() {
                "/page" => PAGE,
                _ => "<!DOCTYPE html>",
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    (server, url.url().into_url().join("page").unwrap())
}

/// Waits, at most `limit`, until the system has been asked `expected`.
fn wait_for_system(servo_test: &ServoTest, system: &System, expected: &str, limit: Duration) {
    let start = Instant::now();
    while system.asked() != expected {
        assert!(
            start.elapsed() < limit,
            "the system was asked {:?}, not {expected:?}",
            system.asked()
        );
        servo_test.servo().spin_event_loop();
        std::thread::sleep(Duration::from_millis(1));
    }
}

const LONG: Duration = Duration::from_secs(30);

/// Gives what should not happen the time to happen.
fn settle(servo_test: &ServoTest) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(500) {
        servo_test.servo().spin_event_loop();
        std::thread::sleep(Duration::from_millis(1));
    }
}

struct Tab<'a> {
    servo_test: &'a ServoTest,
    webview: WebView,
    delegate: std::rc::Rc<Delegate>,
}

impl<'a> Tab<'a> {
    fn open(servo_test: &'a ServoTest, url: &Url) -> Self {
        let delegate = std::rc::Rc::new(Delegate::default());
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(url.clone())
            .build();
        let tab = Self {
            servo_test,
            webview,
            delegate,
        };
        tab.wait(
            "location.pathname + ' ' + document.readyState",
            "/page complete",
        );
        tab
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
                start.elapsed() < LONG,
                "{expression} is {value:?}, not {expected:?}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Takes a lock in the page, or in its frame.
    fn lock(&self, who: &str, name: &str) {
        self.string(&format!("lock({who}, '{name}'); 'run'"));
        self.wait(&format!("'{name}' in locks"), "true");
    }
}

#[test]
fn a_hidden_tab_releases_its_locks() {
    let (servo_test, system) = servo_test();
    let (_server, url) = server();
    let tab = Tab::open(&servo_test, &url);
    tab.lock("window", "one");
    tab.lock("window", "two");
    tab.lock("frames[0]", "frame");
    wait_for_system(&servo_test, &system, "acquire", LONG);

    tab.string("log.length = 0; 'run'");
    tab.webview.hide();
    wait_for_system(&servo_test, &system, "acquire release", LONG);
    tab.wait("log.length", "4");
    // The page's own locks first, then `visibilitychange`. The frame is told in its own turn.
    assert_eq!(
        tab.string("log.filter(line => !line.startsWith('frame')).join(', ')"),
        "one released true, two released true, hidden"
    );
    tab.wait("log.includes('frame released true')", "true");

    // No new lock while hidden.
    tab.string("lock(window, 'late'); 'run'");
    tab.wait("log.includes('late NotAllowedError')", "true");

    tab.webview.show();
    tab.wait("document.visibilityState", "visible");
    tab.lock("window", "again");
    wait_for_system(&servo_test, &system, "acquire release acquire", LONG);
}

#[test]
fn the_system_stays_awake_while_another_tab_holds_a_lock() {
    let (servo_test, system) = servo_test();
    let (_server, url) = server();
    let first = Tab::open(&servo_test, &url);
    let second = Tab::open(&servo_test, &url);
    first.lock("window", "one");
    second.lock("window", "one");

    first.webview.hide();
    first.wait("locks.one.released", "true");
    settle(&servo_test);
    assert_eq!(system.asked(), "acquire");

    drop(second);
    wait_for_system(&servo_test, &system, "acquire release", LONG);
}

#[test]
fn a_page_that_is_left_releases_its_locks_and_those_of_its_frames() {
    let (servo_test, system) = servo_test();
    let (_server, url) = server();
    let tab = Tab::open(&servo_test, &url);
    tab.lock("window", "top");
    tab.lock("frames[0]", "frame");

    tab.webview.load(url.join("next").unwrap());
    tab.wait("location.pathname", "/next");
    wait_for_system(&servo_test, &system, "acquire release", LONG);

    // Back from the history, the page has been told.
    tab.webview.go_back(1);
    tab.wait("location.pathname", "/page");
    tab.wait(
        "log.filter(line => line.endsWith('released true')).sort()",
        "frame released true,top released true",
    );
}

#[test]
fn a_removed_frame_releases_its_lock() {
    let (servo_test, system) = servo_test();
    let (_server, url) = server();
    let tab = Tab::open(&servo_test, &url);
    tab.lock("frames[0]", "frame");
    wait_for_system(&servo_test, &system, "acquire", LONG);

    // The event is not fired while the frame is taken out of the tree.
    assert_eq!(
        tab.string(
            "document.querySelector('iframe').remove(); \
             `${locks.frame.released} ${log.includes('frame released true')}`"
        ),
        "true false"
    );
    wait_for_system(&servo_test, &system, "acquire release", LONG);
    tab.wait("log.includes('frame released true')", "true");
}

#[test]
fn a_permission_answered_while_hidden_gives_no_lock() {
    let (servo_test, system) = servo_test();
    let (_server, url) = server();
    let tab = Tab::open(&servo_test, &url);
    tab.delegate.ask.set(true);
    tab.string("lock(window, 'one'); 'run'");
    let start = Instant::now();
    while tab.delegate.permissions.borrow().is_empty() {
        assert!(start.elapsed() < LONG, "no permission question");
        servo_test.servo().spin_event_loop();
    }
    tab.webview.hide();
    tab.wait("document.visibilityState", "hidden");
    tab.delegate.permissions.borrow_mut().remove(0).allow();
    tab.wait("log.includes('one NotAllowedError')", "true");
    settle(&servo_test);
    assert_eq!(system.asked(), "");
}

#[test]
fn a_page_releases_its_lock_itself() {
    let (servo_test, system) = servo_test();
    let (_server, url) = server();
    let tab = Tab::open(&servo_test, &url);
    tab.lock("window", "one");
    tab.lock("window", "two");
    wait_for_system(&servo_test, &system, "acquire", LONG);

    // The event comes before the promise is resolved, and the other lock stays.
    tab.string("log.length = 0; locks.one.release().then(() => log.push('resolved')); 'run'");
    tab.wait("log.join(', ')", "one released true, resolved");
    tab.wait("locks.two.released", "false");
    settle(&servo_test);
    assert_eq!(system.asked(), "acquire");

    // A second call for a released lock resolves and fires nothing.
    tab.string(
        "log.length = 0; locks.two.release(); \
         locks.two.release().then(() => log.push('again')); 'run'",
    );
    tab.wait("log.join(', ')", "two released true, again");
    wait_for_system(&servo_test, &system, "acquire release", LONG);
}

#[test]
fn without_a_delegate_a_request_is_refused() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_wakelock_enabled = true;
        builder.preferences(preferences)
    });
    let (_server, url) = server();
    // This client would allow the request, but is not asked.
    let tab = Tab::open(&servo_test, &url);
    tab.delegate.ask.set(true);
    tab.string("lock(window, 'one'); 'run'");
    tab.wait("log.includes('one NotAllowedError')", "true");
    assert!(tab.delegate.permissions.borrow().is_empty());
}

/// A page whose script runs on cannot release its lock itself for now. The system must not
/// wait for it.
/// `end` gives back the tab if it is to stay open.
fn busy_page_does_not_keep_the_system_awake(end: fn(Tab<'_>) -> Option<Tab<'_>>) {
    let (servo_test, system) = servo_test();
    let (_server, url) = server();
    let tab = Tab::open(&servo_test, &url);
    // A page to go back to.
    tab.webview.load(url.join("page?second").unwrap());
    tab.wait(
        "location.search + ' ' + document.readyState",
        "?second complete",
    );
    tab.lock("window", "one");
    wait_for_system(&servo_test, &system, "acquire", LONG);
    tab.string(
        "setTimeout(() => { const end = Date.now() + 20000; while (Date.now() < end) {} }, 0); \
         'run'",
    );
    settle(&servo_test);
    let _kept = end(tab);
    wait_for_system(
        &servo_test,
        &system,
        "acquire release",
        Duration::from_secs(10),
    );
}

#[test]
fn a_busy_page_in_a_hidden_tab_does_not_keep_the_system_awake() {
    busy_page_does_not_keep_the_system_awake(|tab| {
        tab.webview.hide();
        Some(tab)
    });
}

#[test]
fn a_busy_page_that_is_left_does_not_keep_the_system_awake() {
    busy_page_does_not_keep_the_system_awake(|tab| {
        tab.webview.go_back(1);
        Some(tab)
    });
}

#[test]
fn a_busy_page_in_a_closed_tab_does_not_keep_the_system_awake() {
    busy_page_does_not_keep_the_system_awake(|_| None);
}
