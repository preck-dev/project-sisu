// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Stop and Reload while a frame of another site waits for the page around it to answer
//! (issue #1322).

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

use http::StatusCode;
use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{Server, make_body, make_server};
use servo::{JSValue, NavigationRequest, WebView, WebViewBuilder, WebViewDelegate};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{comes_true, first_page_seen, page_limit, spin_for_at_most};

tests![
    test_stop_ends_the_reload_of_a_frame_in_one_process,
    test_stop_ends_the_reload_of_a_frame_in_several_processes,
    test_stop_after_the_answer_leaves_the_iframe_to_load_again_in_one_process,
    test_stop_after_the_answer_leaves_the_iframe_to_load_again_in_several_processes,
    test_a_refused_javascript_src_keeps_the_reload_that_waits_in_one_process,
    test_a_refused_javascript_src_keeps_the_reload_that_waits_in_several_processes,
    test_a_new_src_outlasts_a_reload_that_waits_in_one_process,
    test_a_new_src_outlasts_a_reload_that_waits_in_several_processes,
    test_a_reload_leaves_the_new_src_that_is_on_its_way_in_one_process,
    test_a_reload_leaves_the_new_src_that_is_on_its_way_in_several_processes,
    test_a_reload_that_waits_takes_the_flags_of_the_iframe_in_one_process,
    test_a_reload_that_waits_takes_the_flags_of_the_iframe_in_several_processes,
    test_the_page_waits_for_the_load_its_frame_asked_for_in_one_process,
    test_the_page_waits_for_the_load_its_frame_asked_for_in_several_processes,
    test_the_old_page_that_ends_late_leaves_the_new_src_in_one_process,
    test_the_old_page_that_ends_late_leaves_the_new_src_in_several_processes,
    test_a_204_lets_the_page_load_in_one_process,
    test_a_204_lets_the_page_load_in_several_processes,
    test_a_204_leaves_the_next_load_the_frame_asked_for_in_one_process,
    test_a_204_leaves_the_next_load_the_frame_asked_for_in_several_processes,
    test_an_unheard_page_ends_the_hold_of_the_page_before_in_one_process,
    test_an_unheard_page_ends_the_hold_of_the_page_before_in_several_processes,
    test_a_204_after_the_page_has_loaded_gives_its_load_event_in_one_process,
    test_a_204_after_the_page_has_loaded_gives_its_load_event_in_several_processes,
    test_a_204_while_history_loads_the_frame_again_in_one_process,
    test_a_204_while_history_loads_the_frame_again_in_several_processes,
    test_a_page_shown_under_a_newer_question_gives_its_load_event_in_one_process,
    test_a_page_shown_under_a_newer_question_gives_its_load_event_in_several_processes,
    test_a_page_shown_under_a_newer_question_is_waited_for_in_one_process,
    test_a_page_shown_under_a_newer_question_is_waited_for_in_several_processes,
];

/// The page around the frame. It writes down the `load` events of its frame and its own, and
/// does `ON_GO` when the frame says that it is about to reload.
const PAGE: &str = r#"<!DOCTYPE html><title>page</title><body><script>
const log = [];
const busy = (ms) => { const end = Date.now() + ms; while (Date.now() < end); };
addEventListener('load', () => log.push('window'));
const frame = document.createElement('iframe');
frame.addEventListener('load', () => log.push(frame.src.endsWith('/new') ? 'new' : 'first'));
const there = `http://127.0.0.1:${location.port}`;
frame.src = `${there}/frame`;
addEventListener('message', () => { ON_GO }, {once: true});
document.body.append(frame);
</script>IMAGE"#;

/// The first page of the frame. It tells the page around it and then does `THEN`, after
/// `WAIT`.
const FRAME: &str = r#"<!DOCTYPE html><title>frame</title><script>
addEventListener('load', () => setTimeout(() => {
  parent.postMessage('go', '*');
  setTimeout(() => THEN, WAIT);
}, 100));
</script>"#;

/// A first page of the frame that reloads when the page around it says so. It listens before it
/// tells that page about itself, so that the word cannot come too early for it.
const RELOADS_WHEN_TOLD: &str = r#"<!DOCTYPE html><title>frame</title><script>
onmessage = () => location.reload();
addEventListener('load', () => setTimeout(() => parent.postMessage('go', '*'), 100));
</script>"#;

/// A first page of the frame that reloads in its `load` handler, and whose own `load` ends
/// only after the question was asked. It reloads when the page around it is busy already, so
/// that the question waits there.
const RELOADS_IN_ITS_LOAD: &str = r#"<!DOCTYPE html><title>frame</title><script>
const busy = (ms) => { const end = Date.now() + ms; while (Date.now() < end); };
addEventListener('load', () => {
  parent.postMessage('go', '*');
  busy(200);
  location.reload();
  busy(500);
});
</script>"#;

/// A first page of the frame that asks for one answered with 204 in its `load` handler, and
/// whose own `load` ends only after the question was asked, while that waits for its answer.
const LOADS_WHILE_ASKING: &str = r#"<!DOCTYPE html><title>frame</title><script>
addEventListener('load', () => {
  location.href = '/nothing';
  const end = Date.now() + 1000;
  while (Date.now() < end);
});
</script>"#;

/// A first page of the frame that asks for `/a-asks` when the page around it says so, and for
/// `/b` when it says so again.
const ASKS_EACH_TIME_TOLD: &str = r#"<!DOCTYPE html><title>frame</title><script>
let next = '/a-asks';
onmessage = () => { location.href = next; next = '/b'; };
</script>"#;

/// A second page of the frame that asks for one answered with 204 after its own `load`.
const ASKS_ONCE_LOADED: &str = r#"<!DOCTYPE html><title>asks</title><script>
addEventListener('load', () => setTimeout(() => location.href = '/nothing', 100));
</script>"#;

/// Answers a message of the page around it.
const SIBLING: &str = "<script>onmessage = () => parent.postMessage('pong', '*')</script>";

/// Not a script: the frame's first page is `ASKS_WHEN_TOLD`, and the page that it goes to has
/// an image.
const WHILE_LOADING_TO_SLOW: &str = "while-loading-to-slow";

/// A first page of the frame that asks for one page, and for `/b` when the page around it
/// says so, while its own image keeps it loading.
const ASKS_WHEN_TOLD: &str = r#"<!DOCTYPE html><title>frame</title><img src='/long-image'><script>
onmessage = () => location.href = '/b';
location.href = '/a-slow';
</script>"#;

/// Tells the frame to ask for its next page, and stays busy until the server answers
/// `/while-busy`.
const BUSY_UNTIL_LET_GO: &str = r#"
frame.contentWindow.postMessage('ask', '*');
const request = new XMLHttpRequest();
request.open('GET', '/while-busy', false);
request.send();
"#;

/// Paths that the server leaves unanswered until the test lets each one go.
#[derive(Clone, Default)]
struct Held(Arc<(Mutex<HashSet<&'static str>>, Condvar)>);

impl Held {
    fn new(paths: &[&'static str]) -> Held {
        Held(Arc::new((
            Mutex::new(paths.iter().copied().collect()),
            Condvar::new(),
        )))
    }

    fn let_go(&self, path: &str) {
        self.0.0.lock().unwrap().remove(path);
        self.0.1.notify_all();
    }

    /// For the server. The limit only keeps a test that failed from hanging. The server may
    /// share its threads with the browser, so this one gives its other work away first.
    fn wait(&self, path: &str) {
        if !self.0.0.lock().unwrap().contains(path) {
            return;
        }
        tokio::task::block_in_place(|| {
            let held = self.0.0.lock().unwrap();
            drop(
                self.0
                    .1
                    .wait_timeout_while(held, Duration::from_secs(60), |held| held.contains(path))
                    .unwrap(),
            );
        });
    }
}

/// The paths that were asked of the server.
type Asked = Arc<Mutex<Vec<String>>>;

const RELOAD: &str = "location.reload()";
/// Not a script: the frame's first page is `RELOADS_WHEN_TOLD`.
const WHEN_TOLD: &str = "when-told";
/// Not a script: the frame's first page is `RELOADS_IN_ITS_LOAD`.
const IN_ITS_LOAD: &str = "in-its-load";
/// Not a script: the frame's first page is `ASKS_WHEN_TOLD`, and the page that it goes to is
/// `/a`.
const WHILE_LOADING: &str = "while-loading";
/// Not a script: the frame's first page is `LOADS_WHILE_ASKING`.
const WHILE_ASKING: &str = "while-asking";
/// Not a script: the frame's first page is `ASKS_EACH_TIME_TOLD`.
const EACH_TIME_TOLD: &str = "each-time-told";

fn server(on_go: &'static str, then: &'static str, wait: u32, image: bool) -> (Server, Url, Asked) {
    server_that_holds(on_go, then, wait, image, Held::default())
}

fn server_that_holds(
    on_go: &'static str,
    then: &'static str,
    wait: u32,
    image: bool,
    held: Held,
) -> (Server, Url, Asked) {
    let asked = Asked::default();
    let asked_here = asked.clone();
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let path = request.uri().path().to_owned();
            let before = {
                let mut asked = asked_here.lock().unwrap();
                asked.push(path.clone());
                asked.iter().filter(|other| **other == path).count() - 1
            };
            held.wait(&path);
            let body = match path.as_str() {
                "/page" => PAGE
                    .replace("ON_GO", on_go)
                    .replace("IMAGE", if image { "<img src='/image'>" } else { "" }),
                "/frame" if before == 0 && then == WHEN_TOLD => RELOADS_WHEN_TOLD.to_owned(),
                "/frame" if before == 0 && then == IN_ITS_LOAD => RELOADS_IN_ITS_LOAD.to_owned(),
                "/frame" if before == 0 && then == WHILE_LOADING => {
                    ASKS_WHEN_TOLD.replace("'/a-slow'", "'/a'")
                },
                "/frame" if before == 0 && then == WHILE_ASKING => LOADS_WHILE_ASKING.to_owned(),
                "/frame" if before == 0 && then == WHILE_LOADING_TO_SLOW => {
                    ASKS_WHEN_TOLD.to_owned()
                },
                "/frame" if before == 0 && then == EACH_TIME_TOLD => ASKS_EACH_TIME_TOLD.to_owned(),
                "/a-asks" => ASKS_ONCE_LOADED.to_owned(),
                "/a-slow" => "<!DOCTYPE html><img src='/slow-image'>".to_owned(),
                // Says when it has loaded.
                "/a" => "<!DOCTYPE html><title>a</title><script>\
                         addEventListener('load', () => fetch('/a-loaded'))</script>"
                    .to_owned(),
                "/long-image" => {
                    thread::sleep(Duration::from_secs(10));
                    String::new()
                },
                // Answered with no document.
                "/nothing" => {
                    thread::sleep(Duration::from_millis(1500));
                    *response.status_mut() = StatusCode::NO_CONTENT;
                    String::new()
                },
                // Only the first answer goes on, or the frame would do so for ever.
                "/frame" if before == 0 => FRAME
                    .replace("THEN", then)
                    .replace("WAIT", &wait.to_string()),
                // A reload that takes a while, for the tests that act before it comes.
                "/frame" => {
                    thread::sleep(Duration::from_secs(2));
                    "<script>parent.postMessage(origin, '*')</script>".to_owned()
                },
                "/second" if before == 0 => FRAME
                    .replace("THEN", "location.reload()")
                    .replace("WAIT", "100"),
                "/second" => {
                    thread::sleep(Duration::from_secs(3));
                    "<!DOCTYPE html><title>second again</title>".to_owned()
                },
                // The image holds back the `load` of the page, and ends before the new page
                // of the frame comes.
                "/image" => {
                    thread::sleep(Duration::from_secs(2));
                    String::new()
                },
                "/new" => {
                    thread::sleep(Duration::from_secs(4));
                    "<!DOCTYPE html><title>new</title>".to_owned()
                },
                // Says its origin, is busy for a while, and says that it is done.
                "/busy" => {
                    thread::sleep(Duration::from_secs(2));
                    "<script>parent.postMessage(origin, '*'); \
                     const end = Date.now() + 4000; while (Date.now() < end); \
                     parent.postMessage('done', '*');</script>"
                        .to_owned()
                },
                "/sibling" => SIBLING.to_owned(),
                "/asks-once-loaded" => ASKS_ONCE_LOADED.to_owned(),
                // A page that is shown a while before its `load`.
                "/slow-page" => {
                    thread::sleep(Duration::from_secs(2));
                    "<!DOCTYPE html><img src='/slow'>".to_owned()
                },
                "/slow" => {
                    thread::sleep(Duration::from_secs(2));
                    String::new()
                },
                _ => "<!DOCTYPE html><title>other</title>".to_owned(),
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(body.into_bytes());
        },
    );
    let mut page = url.url().into_url().join("page").unwrap();
    page.set_host(Some("localhost")).unwrap();
    (server, page, asked)
}

/// Notes the addresses that are about to be loaded, and allows each.
#[derive(Default)]
struct Navigations(RefCell<Vec<String>>);

impl WebViewDelegate for Navigations {
    fn notify_new_frame_ready(&self, webview: WebView) {
        webview.paint();
    }

    fn request_navigation(&self, _webview: WebView, request: NavigationRequest) {
        self.0.borrow_mut().push(request.url.path().to_owned());
        request.allow();
    }
}

fn browser(multiprocess: bool) -> ServoTest {
    browser_with_history(multiprocess, 20)
}

fn browser_with_history(multiprocess: bool, history_length: i64) -> ServoTest {
    ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.session_history_max_length = history_length;
        builder.opts(opts).preferences(preferences)
    })
}

fn open(servo_test: &ServoTest, page: Url) -> (WebView, Rc<Navigations>) {
    let navigations = Rc::new(Navigations::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(navigations.clone())
        .url(page)
        .build();
    (webview, navigations)
}

fn times(asked: &Asked, path: &str) -> usize {
    asked
        .lock()
        .unwrap()
        .iter()
        .filter(|other| *other == path)
        .count()
}

fn log(servo_test: &ServoTest, webview: &WebView) -> String {
    match evaluate_javascript(servo_test, webview.clone(), "log.join(' ')") {
        Ok(JSValue::String(log)) => log,
        other => panic!("The log of the page gave {other:?}"),
    }
}

/// The log of a page that has not loaded: [`evaluate_javascript`] would wait for its `load`.
fn log_while_loading(servo_test: &ServoTest, webview: &WebView) -> String {
    let answer = Rc::new(RefCell::new(None));
    let saved = answer.clone();
    webview.evaluate_javascript("log.join(' ')", move |result| {
        *saved.borrow_mut() = Some(result);
    });
    servo_test.spin(|| answer.borrow().is_none());
    match answer.take() {
        Some(Ok(JSValue::String(log))) => log,
        other => panic!("The log of the page gave {other:?}"),
    }
}

/// For a frame that asks for its next page each time it is told to, in an order that no timer
/// decides (issue #2386): the page around the frame answers the question about `second` and
/// then stays busy while the frame asks for `/b`, until `second` is shown, which `shown`
/// tells: a request to the server, or a navigation that the embedder is asked about. Returns
/// when the busy page has got the question about `/b`.
fn ask_for_b_while_the_page_around_is_busy(
    servo_test: &ServoTest,
    webview: &WebView,
    navigations: &Navigations,
    asked: &Asked,
    held: &Held,
    second: &str,
    shown: &str,
) {
    let wait_until = |done: &dyn Fn() -> bool| {
        let late = spin_for_at_most(servo_test, page_limit(Duration::from_secs(10)), || !done());
        assert!(!late, "{:?}", asked.lock().unwrap());
    };

    // The server is asked for the second page, so the page around the frame has answered.
    wait_until(&|| times(asked, second) == 1);
    first_page_seen();
    webview.evaluate_javascript(BUSY_UNTIL_LET_GO, |_| {});
    wait_until(&|| navigations.0.borrow().iter().any(|path| path == "/b"));
    // The question about the third page is on its way to the busy page, which gets this after
    // it.
    let has_the_question = Rc::new(RefCell::new(false));
    let answered = has_the_question.clone();
    webview.evaluate_javascript("true", move |_| *answered.borrow_mut() = true);
    held.let_go(second);
    wait_until(&|| {
        times(asked, shown) == 1 || navigations.0.borrow().iter().any(|path| path == shown)
    });
    held.let_go("/while-busy");
    wait_until(&|| *has_the_question.borrow());
}

/// Issue #1322: the person stops while the frame's reload waits for the page around it, which
/// is busy. The frame is not loaded again, and takes a new `src` afterwards as before.
fn test_stop_ends_the_reload_of_a_frame(multiprocess: bool) {
    let servo_test = browser(multiprocess);
    // The frame reloads when the page is busy already, so that its question has to wait.
    let (_server, page, asked) = server("busy(2000);", RELOAD, 200, false);
    let (webview, navigations) = open(&servo_test, page);

    // The reload of the frame. Its first load, by the `src`, is not asked about here.
    let late = spin_for_at_most(&servo_test, page_limit(Duration::from_secs(8)), || {
        !navigations.0.borrow().iter().any(|path| path == "/frame")
    });
    assert!(!late, "{:?}", navigations.0.borrow());
    first_page_seen();
    webview.stop();

    // The page is no longer busy and has answered.
    spin_for_at_most(&servo_test, Duration::from_secs(3), || true);
    assert_eq!(times(&asked, "/frame"), 1);

    evaluate_javascript(
        &servo_test,
        webview.clone(),
        "frame.src = `${there}/new`; 'run'",
    )
    .unwrap();
    assert!(comes_true(
        &servo_test,
        &webview,
        "log.includes('new') && log.includes('window')"
    ));
    assert_eq!(log(&servo_test, &webview), "first window new");
}

/// Issue #1322: the person stops after the page around the frame has answered and before the
/// new page comes. The `<iframe>` no longer waits for it: it gets the `load` event of the page
/// that Back loads again.
fn test_stop_after_the_answer_leaves_the_iframe_to_load_again(multiprocess: bool) {
    // No page is kept in the history, so that Back has to load.
    let servo_test = browser_with_history(multiprocess, 0);
    let (_server, page, asked) = server("", "location.href = '/second'", 100, false);
    let (webview, _navigations) = open(&servo_test, page);

    let late = spin_for_at_most(&servo_test, page_limit(Duration::from_secs(8)), || {
        times(&asked, "/second") < 2
    });
    assert!(!late, "{:?}", asked.lock().unwrap());
    first_page_seen();
    webview.stop();
    spin_for_at_most(&servo_test, Duration::from_secs(4), || true);
    assert_eq!(log(&servo_test, &webview), "first window first");

    webview.go_back(1);
    assert!(comes_true(
        &servo_test,
        &webview,
        "log.join(' ') === 'first window first first'"
    ));
    assert_eq!(times(&asked, "/frame"), 2);
}

/// Issue #1322: while the frame's reload is on its way, the page around it sets a
/// `javascript:` `src` that loads nothing. The `<iframe>` gets the reloaded page's `load`.
fn test_a_refused_javascript_src_keeps_the_reload_that_waits(multiprocess: bool) {
    let servo_test = browser(multiprocess);
    let (_server, page, asked) = server("", RELOAD, 200, false);
    let (webview, _navigations) = open(&servo_test, page);

    // The server is asked after the page around the frame has answered.
    let late = spin_for_at_most(&servo_test, page_limit(Duration::from_secs(8)), || {
        times(&asked, "/frame") < 2
    });
    assert!(!late, "{:?}", asked.lock().unwrap());
    first_page_seen();
    evaluate_javascript(
        &servo_test,
        webview.clone(),
        "frame.src = 'javascript:void 0'; 'run'",
    )
    .unwrap();
    assert!(comes_true(
        &servo_test,
        &webview,
        "log.join(' ') === 'first window first'"
    ));
}

/// Issue #1322: the page around the frame gives it a new `src` before it answers the frame's
/// reload. The new page gets its `load` event, and the page around it its own only after.
fn test_a_new_src_outlasts_a_reload_that_waits(multiprocess: bool) {
    // The frame reloads when the page around it says that it is about to be busy, not after a
    // time of its own, which a busy machine lets run out first (issue #1795).
    let on_go = "frame.contentWindow.postMessage('busy', '*'); busy(1000); \
                 frame.src = `${there}/new`;";
    let navigations = assert_new_page_stays(multiprocess, on_go, WHEN_TOLD, 0);
    // The reload was asked for: without it the test shows nothing.
    let navigations = navigations.0.borrow();
    assert!(
        navigations.iter().any(|path| path == "/frame"),
        "{navigations:?}"
    );
}

/// Issue #1322: the frame reloads while the new `src` of the page around it is on its way.
fn test_a_reload_leaves_the_new_src_that_is_on_its_way(multiprocess: bool) {
    assert_new_page_stays(multiprocess, "frame.src = `${there}/new`;", RELOAD, 700);
}

fn assert_new_page_stays(
    multiprocess: bool,
    on_go: &'static str,
    then: &'static str,
    wait: u32,
) -> Rc<Navigations> {
    let servo_test = browser(multiprocess);
    // The image holds back the `load` of the page until the new page is asked for: one that ends
    // before the page has set the `src` gives the page its `load` too early.
    let held = Held::new(&["/image"]);
    let (_server, page, asked) = server_that_holds(on_go, then, wait, true, held.clone());
    let (webview, navigations) = open(&servo_test, page);

    let late = spin_for_at_most(&servo_test, page_limit(Duration::from_secs(7)), || {
        times(&asked, "/new") == 0
    });
    assert!(!late, "{:?}", asked.lock().unwrap());
    first_page_seen();
    held.let_go("/image");
    assert!(comes_true(
        &servo_test,
        &webview,
        "log.includes('new') && log.includes('window')"
    ));
    spin_for_at_most(&servo_test, Duration::from_millis(500), || true);
    assert_eq!(log(&servo_test, &webview), "first new window");
    assert_eq!(times(&asked, "/frame"), 1);
    navigations
}

/// Issue #925 and #1322: the frame's next load is answered after the `<iframe>` got a
/// `sandbox` attribute. The new page has the limits of the `<iframe>`, not those the frame
/// saw: it has no origin, and it shares no event loop with another page of its site.
fn test_a_reload_that_waits_takes_the_flags_of_the_iframe(multiprocess: bool) {
    let servo_test = browser(multiprocess);
    // A second frame of the same site, asked for an answer while the new page is busy.
    let on_go = "frame.sandbox = 'allow-scripts'; \
                 const sibling = document.createElement('iframe'); \
                 sibling.src = `${there}/sibling`; \
                 let loaded = false, answered = false; \
                 const ping = () => loaded && answered && \
                     sibling.contentWindow.postMessage('ping', '*'); \
                 sibling.onload = () => { loaded = true; ping(); }; \
                 document.body.append(sibling); \
                 addEventListener('message', (event) => { \
                     log.push(event.data); \
                     if (event.data === 'null') { answered = true; ping(); } \
                 });";
    let (_server, page, _asked) = server(on_go, "location.href = '/busy'", 500, false);
    let (webview, _navigations) = open(&servo_test, page);

    // Twice as long as usual: with several processes on Windows this can take over 10 s.
    let answered = "log.includes('done') && log.includes('pong')";
    assert!(
        comes_true(&servo_test, &webview, answered) || comes_true(&servo_test, &webview, answered),
        "{}",
        log(&servo_test, &webview)
    );
    let log = log(&servo_test, &webview);
    let answers: Vec<&str> = log
        .split(' ')
        .filter(|entry| ["null", "pong", "done"].contains(entry))
        .collect();
    assert_eq!(answers, ["null", "pong", "done"], "{log}");
}

/// Issue #1322: the frame asks for its next page while the page around it still loads. That
/// page gets its `load` event after the new page of the frame has its own.
fn test_the_page_waits_for_the_load_its_frame_asked_for(multiprocess: bool) {
    let servo_test = browser(multiprocess);
    // The image holds back the `load` of the page until the second page is asked for, so that a
    // busy machine cannot end it before the frame has asked at all (issue #1795).
    let held = Held::new(&["/image"]);
    let then = "location.href = '/slow-page'";
    let (_server, page, asked) = server_that_holds("", then, 100, true, held.clone());
    let (webview, _navigations) = open(&servo_test, page);

    let late = spin_for_at_most(&servo_test, page_limit(Duration::from_secs(10)), || {
        times(&asked, "/slow-page") == 0
    });
    assert!(!late, "{:?}", asked.lock().unwrap());
    first_page_seen();
    held.let_go("/image");
    assert!(comes_true(
        &servo_test,
        &webview,
        "log.length === 3 && log.includes('window')"
    ));
    assert_eq!(log(&servo_test, &webview), "first first window");
}

/// Issue #1322: the frame's old page ends after its reload was asked for, while a new `src`
/// of the page around it is on its way. Only the new page gets a `load` event.
fn test_the_old_page_that_ends_late_leaves_the_new_src(multiprocess: bool) {
    let servo_test = browser(multiprocess);
    let on_go = "busy(1000); frame.src = `${there}/new`;";
    let (_server, page, asked) = server(on_go, IN_ITS_LOAD, 0, false);
    let (webview, _navigations) = open(&servo_test, page);

    let late = spin_for_at_most(&servo_test, page_limit(Duration::from_secs(7)), || {
        times(&asked, "/new") == 0
    });
    assert!(!late, "{:?}", asked.lock().unwrap());
    first_page_seen();
    // The new page is not answered yet, and the old one has ended: nothing has loaded.
    spin_for_at_most(&servo_test, Duration::from_secs(1), || true);
    assert_eq!(log_while_loading(&servo_test, &webview), "");

    assert!(comes_true(
        &servo_test,
        &webview,
        "log.includes('new') && log.includes('window')"
    ));
    spin_for_at_most(&servo_test, Duration::from_millis(500), || true);
    assert_eq!(log(&servo_test, &webview), "new window");
    assert_eq!(times(&asked, "/frame"), 1);
}

/// Issue #1322: the page that the frame asked for is answered with 204 while the page around
/// it still loads. That page gets its `load` event.
fn test_a_204_lets_the_page_load(multiprocess: bool) {
    let servo_test = browser(multiprocess);
    let (_server, page, _asked) = server("", "location.href = '/nothing'", 100, true);
    let (webview, _navigations) = open(&servo_test, page);

    assert!(comes_true(&servo_test, &webview, "log.includes('window')"));
    assert_eq!(log(&servo_test, &webview), "first window");
}

/// Issue #1322: the frame's page loads while the page that it asked for is on its way, and
/// that one is answered with 204. The `<iframe>` gets the `load` event of the page that stays,
/// and then the page around it its own.
fn test_a_204_after_the_page_has_loaded_gives_its_load_event(multiprocess: bool) {
    let servo_test = browser(multiprocess);
    let (_server, page, asked) = server("", WHILE_ASKING, 0, false);
    let (webview, _navigations) = open(&servo_test, page);

    assert!(comes_true(&servo_test, &webview, "log.includes('window')"));
    spin_for_at_most(&servo_test, Duration::from_millis(500), || true);
    assert_eq!(log(&servo_test, &webview), "first window");
    assert_eq!(times(&asked, "/nothing"), 1);
}

fn test_a_204_after_the_page_has_loaded_gives_its_load_event_in_one_process() {
    test_a_204_after_the_page_has_loaded_gives_its_load_event(false);
}

fn test_a_204_after_the_page_has_loaded_gives_its_load_event_in_several_processes() {
    test_a_204_after_the_page_has_loaded_gives_its_load_event(true);
}

/// Issue #1322: Back loads the frame's first page again while the page that its second page
/// asked for is on its way, and that one is answered with 204. The `<iframe>` no longer waits
/// for it: it gets the `load` event of the page that Back loads.
fn test_a_204_while_history_loads_the_frame_again(multiprocess: bool) {
    // No page is kept in the history, so that Back has to load.
    let servo_test = browser_with_history(multiprocess, 0);
    let (_server, page, asked) = server("", "location.href = '/asks-once-loaded'", 100, false);
    let (webview, _navigations) = open(&servo_test, page);

    let late = spin_for_at_most(&servo_test, page_limit(Duration::from_secs(8)), || {
        times(&asked, "/nothing") == 0
    });
    assert!(!late, "{:?}", asked.lock().unwrap());
    first_page_seen();
    assert_eq!(log(&servo_test, &webview), "first window first");

    // The first page takes 2 s to come again, so the 204 comes while it is on its way.
    webview.go_back(1);
    assert!(comes_true(
        &servo_test,
        &webview,
        "log.join(' ') === 'first window first first'"
    ));
    assert_eq!(times(&asked, "/frame"), 2);
}

fn test_a_204_while_history_loads_the_frame_again_in_one_process() {
    test_a_204_while_history_loads_the_frame_again(false);
}

fn test_a_204_while_history_loads_the_frame_again_in_several_processes() {
    test_a_204_while_history_loads_the_frame_again(true);
}

/// Issue #1322: the frame asks for another page while one that will be answered with 204 is
/// on its way, and the 204 comes while that question waits for the page around the frame,
/// which is busy. The `<iframe>` still waits for the second page.
fn test_a_204_leaves_the_next_load_the_frame_asked_for(multiprocess: bool) {
    let servo_test = browser(multiprocess);
    let then = "{ location.href = '/nothing'; \
                setTimeout(() => location.href = '/slow-page', 500); }";
    // Busy from before the second question until after the 204.
    let on_go = "setTimeout(() => busy(2000), 300);";
    // The image holds back the `load` of the page until the second page is asked for, so that a
    // busy machine cannot end it before the frame has asked at all (issue #1795).
    let held = Held::new(&["/image"]);
    let (_server, page, asked) = server_that_holds(on_go, then, 100, true, held.clone());
    let (webview, _navigations) = open(&servo_test, page);

    let late = spin_for_at_most(&servo_test, page_limit(Duration::from_secs(10)), || {
        times(&asked, "/slow-page") == 0
    });
    assert!(!late, "{:?}", asked.lock().unwrap());
    first_page_seen();
    held.let_go("/image");
    assert!(comes_true(
        &servo_test,
        &webview,
        "log.length === 3 && log.includes('window')"
    ));
    assert_eq!(log(&servo_test, &webview), "first first window");
}

/// Issue #1322: the frame's first page, still loading, asks for a second and then a third
/// while the page around it is busy. The second is shown and the third is never loaded: the
/// `<iframe>` gets the second's `load`, and the page around it its own.
fn test_an_unheard_page_ends_the_hold_of_the_page_before(multiprocess: bool) {
    let servo_test = browser(multiprocess);
    let held = Held::new(&["/while-busy", "/a", "/long-image"]);
    let (_server, page, asked) = server_that_holds("", WHILE_LOADING, 0, false, held.clone());
    let (webview, navigations) = open(&servo_test, page);

    ask_for_b_while_the_page_around_is_busy(
        &servo_test,
        &webview,
        &navigations,
        &asked,
        &held,
        "/a",
        "/a-loaded",
    );

    held.let_go("/long-image");
    assert!(comes_true(&servo_test, &webview, "log.includes('window')"));
    // Nothing more comes.
    spin_for_at_most(&servo_test, Duration::from_millis(500), || true);
    assert_eq!(log(&servo_test, &webview), "first window");
    assert_eq!(times(&asked, "/a"), 1);
    assert_eq!(times(&asked, "/b"), 0);
}

fn test_an_unheard_page_ends_the_hold_of_the_page_before_in_one_process() {
    test_an_unheard_page_ends_the_hold_of_the_page_before(false);
}

fn test_an_unheard_page_ends_the_hold_of_the_page_before_in_several_processes() {
    test_an_unheard_page_ends_the_hold_of_the_page_before(true);
}

/// Issue #1564: the frame asks for a second page and then a third while the page around it is
/// busy. The second is shown and loads, and asks for one that is answered with 204. The
/// `<iframe>` gets the second's `load`, once.
///
/// No timer decides the order (issue #2645): the frame asks only when the page around it has
/// loaded, and that page stays busy until the third page has been asked about and the second
/// has asked for its own.
fn test_a_page_shown_under_a_newer_question_gives_its_load_event(multiprocess: bool) {
    let servo_test = browser(multiprocess);
    let held = Held::new(&["/while-busy", "/a-asks"]);
    let (_server, page, asked) = server_that_holds("", EACH_TIME_TOLD, 0, false, held.clone());
    let (webview, navigations) = open(&servo_test, page);

    assert!(comes_true(&servo_test, &webview, "log.includes('window')"));
    assert_eq!(log(&servo_test, &webview), "first window");
    evaluate_javascript(
        &servo_test,
        webview.clone(),
        "frame.contentWindow.postMessage('ask', '*'); 'run'",
    )
    .unwrap();
    ask_for_b_while_the_page_around_is_busy(
        &servo_test,
        &webview,
        &navigations,
        &asked,
        &held,
        "/a-asks",
        "/nothing",
    );

    let late = spin_for_at_most(&servo_test, page_limit(Duration::from_secs(8)), || {
        times(&asked, "/nothing") == 0
    });
    assert!(!late, "{:?}", asked.lock().unwrap());
    // The 204 has come.
    spin_for_at_most(&servo_test, Duration::from_secs(3), || true);
    assert_eq!(log(&servo_test, &webview), "first window first");
    assert_eq!(times(&asked, "/b"), 0);
}

/// Issue #1564: as above, but the page around the frame still loads, and the second page is
/// still loading when the third turns out not to be made. That page's `load` waits for the
/// second.
///
/// No timer decides the order (issue #2386): the page around the frame stays busy until the
/// third page has been asked about and the second is shown.
fn test_a_page_shown_under_a_newer_question_is_waited_for(multiprocess: bool) {
    let servo_test = browser(multiprocess);
    let held = Held::new(&["/while-busy", "/a-slow", "/slow-image", "/long-image"]);
    let (_server, page, asked) =
        server_that_holds("", WHILE_LOADING_TO_SLOW, 0, false, held.clone());
    let (webview, navigations) = open(&servo_test, page);

    // The second page asks for its image when it is shown.
    ask_for_b_while_the_page_around_is_busy(
        &servo_test,
        &webview,
        &navigations,
        &asked,
        &held,
        "/a-slow",
        "/slow-image",
    );

    // The first of these comes after the page has heard that the third is not made, and the
    // second after what that started. The second page's image has not come.
    assert_eq!(log_while_loading(&servo_test, &webview), "");
    assert_eq!(log_while_loading(&servo_test, &webview), "");

    held.let_go("/slow-image");
    held.let_go("/long-image");
    assert!(comes_true(&servo_test, &webview, "log.includes('window')"));
    assert_eq!(log(&servo_test, &webview), "first window");
    assert_eq!(times(&asked, "/b"), 0);
}

fn test_a_page_shown_under_a_newer_question_gives_its_load_event_in_one_process() {
    test_a_page_shown_under_a_newer_question_gives_its_load_event(false);
}

fn test_a_page_shown_under_a_newer_question_gives_its_load_event_in_several_processes() {
    test_a_page_shown_under_a_newer_question_gives_its_load_event(true);
}

fn test_a_page_shown_under_a_newer_question_is_waited_for_in_one_process() {
    test_a_page_shown_under_a_newer_question_is_waited_for(false);
}

fn test_a_page_shown_under_a_newer_question_is_waited_for_in_several_processes() {
    test_a_page_shown_under_a_newer_question_is_waited_for(true);
}

fn test_the_old_page_that_ends_late_leaves_the_new_src_in_one_process() {
    test_the_old_page_that_ends_late_leaves_the_new_src(false);
}

fn test_the_old_page_that_ends_late_leaves_the_new_src_in_several_processes() {
    test_the_old_page_that_ends_late_leaves_the_new_src(true);
}

fn test_a_204_lets_the_page_load_in_one_process() {
    test_a_204_lets_the_page_load(false);
}

fn test_a_204_lets_the_page_load_in_several_processes() {
    test_a_204_lets_the_page_load(true);
}

fn test_a_204_leaves_the_next_load_the_frame_asked_for_in_one_process() {
    test_a_204_leaves_the_next_load_the_frame_asked_for(false);
}

fn test_a_204_leaves_the_next_load_the_frame_asked_for_in_several_processes() {
    test_a_204_leaves_the_next_load_the_frame_asked_for(true);
}

fn test_the_page_waits_for_the_load_its_frame_asked_for_in_one_process() {
    test_the_page_waits_for_the_load_its_frame_asked_for(false);
}

fn test_the_page_waits_for_the_load_its_frame_asked_for_in_several_processes() {
    test_the_page_waits_for_the_load_its_frame_asked_for(true);
}

fn test_a_reload_that_waits_takes_the_flags_of_the_iframe_in_one_process() {
    test_a_reload_that_waits_takes_the_flags_of_the_iframe(false);
}

fn test_a_reload_that_waits_takes_the_flags_of_the_iframe_in_several_processes() {
    test_a_reload_that_waits_takes_the_flags_of_the_iframe(true);
}

fn test_stop_ends_the_reload_of_a_frame_in_one_process() {
    test_stop_ends_the_reload_of_a_frame(false);
}

fn test_stop_ends_the_reload_of_a_frame_in_several_processes() {
    test_stop_ends_the_reload_of_a_frame(true);
}

fn test_stop_after_the_answer_leaves_the_iframe_to_load_again_in_one_process() {
    test_stop_after_the_answer_leaves_the_iframe_to_load_again(false);
}

fn test_stop_after_the_answer_leaves_the_iframe_to_load_again_in_several_processes() {
    test_stop_after_the_answer_leaves_the_iframe_to_load_again(true);
}

fn test_a_refused_javascript_src_keeps_the_reload_that_waits_in_one_process() {
    test_a_refused_javascript_src_keeps_the_reload_that_waits(false);
}

fn test_a_refused_javascript_src_keeps_the_reload_that_waits_in_several_processes() {
    test_a_refused_javascript_src_keeps_the_reload_that_waits(true);
}

fn test_a_new_src_outlasts_a_reload_that_waits_in_one_process() {
    test_a_new_src_outlasts_a_reload_that_waits(false);
}

fn test_a_new_src_outlasts_a_reload_that_waits_in_several_processes() {
    test_a_new_src_outlasts_a_reload_that_waits(true);
}

fn test_a_reload_leaves_the_new_src_that_is_on_its_way_in_one_process() {
    test_a_reload_leaves_the_new_src_that_is_on_its_way(false);
}

fn test_a_reload_leaves_the_new_src_that_is_on_its_way_in_several_processes() {
    test_a_reload_leaves_the_new_src_that_is_on_its_way(true);
}
