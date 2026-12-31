// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the frames of a page that is left or closed are told, and what they cannot do to the
//! next page (issue #991).

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{Server, make_body, make_server};
use servo::{JSValue, WebView, WebViewBuilder};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{comes_true, first_page_seen, page_limit, spin_for_at_most, wait_for_title};

tests![
    test_a_frame_cannot_take_the_next_page_in_one_process,
    test_a_frame_cannot_take_the_next_page_in_several_processes,
    test_a_frame_cannot_take_the_next_page_of_another_site_in_one_process,
    test_a_frame_cannot_take_the_next_page_of_another_site_in_several_processes,
    test_a_frame_cannot_take_the_next_page_of_its_frame_in_one_process,
    test_a_frame_cannot_take_the_next_page_of_its_frame_in_several_processes,
    test_frames_of_a_left_page_are_told_in_one_process,
    test_frames_of_a_left_page_are_told_in_several_processes,
    test_beforeunload_of_a_page_that_goes_on_in_one_process,
    test_beforeunload_of_a_page_that_goes_on_in_several_processes,
    test_frames_in_a_frame_that_goes_on_are_told_in_one_process,
    test_frames_in_a_frame_that_goes_on_are_told_in_several_processes,
    test_frames_of_a_tab_closed_by_the_embedder_are_told_in_one_process,
    test_frames_of_a_tab_closed_by_the_embedder_are_told_in_several_processes,
    test_frames_of_a_tab_closed_by_the_page_are_told_in_one_process,
    test_frames_of_a_tab_closed_by_the_page_are_told_in_several_processes,
    test_a_frame_that_does_not_answer_holds_nothing_up_in_one_process,
    test_a_frame_that_does_not_answer_holds_nothing_up_in_several_processes,
];

/// A document of [`frame_tree`]. Each one sends a beacon for what it is told, and also writes it
/// into the storage of its origin, which keeps the order among the documents of one thread.
const TOLD: &str = r#"<!DOCTYPE html><title>frames</title><body><script>
const who = new URLSearchParams(location.search).get('who');
const note = (what) => {
  navigator.sendBeacon(`/beacon/${who}-${what}`);
  localStorage.order = (localStorage.order || '') + `${who}-${what} `;
};
addEventListener('pagehide', (event) => note(`pagehide-${event.persisted}`));
document.addEventListener('visibilitychange', () => note(document.visibilityState));
addEventListener('pageshow', (event) => note(`pageshow-${event.persisted}`));
addEventListener('beforeunload', () => note('beforeunload'));
// A frame is not told this when the page around it is left or closed, so a beacon from here is
// one too many. `a` is left out: it is itself unloaded when it goes on to another page.
if (who !== 'top' && who !== 'a') {
  addEventListener('unload', () => note('unload'));
}
// Ignored while a page is being left. If it were not, it would take the listeners with it.
addEventListener('pagehide', () => document.open());
if (location.search.includes('hang') && who === 'c') {
  addEventListener('pagehide', () => { const end = Date.now() + 15000; while (Date.now() < end); });
}
const here = location.hostname;
const there = here === 'localhost' ? '127.0.0.1' : 'localhost';
const children = {top: [['a', here], ['c', there]], a: [['b', here]], c: [['d', there]],
  d: [['e', there]]}[who] || [];
const flags = ['hang', 'meddle', 'within'].filter((flag) => location.search.includes(flag))
  .map((flag) => `&${flag}`).join('');
// Tries to take the page around the frame for itself: with `meddle` the frames of the page try
// the tab, with `within` `b` tries the frame it is in. The page that comes next must not notice.
if (location.search.includes('meddle') ? who !== 'top' && who !== 'b'
    : location.search.includes('within') && who === 'b') {
  addEventListener('pagehide', () => {
    const page = who === 'b' ? parent : top;
    for (const attempt of [
      () => { page.location.href = '/frame?who=taken'; },
      () => {
        page.document.open();
        page.document.write('<title>taken</title>');
        page.document.close();
      },
      () => page.stop(),
    ]) {
      try { attempt(); } catch {}
    }
    note('meddled');
  });
}
addEventListener('DOMContentLoaded', () => {
  for (const [child, host] of children) {
    const frame = document.createElement('iframe');
    frame.src = `http://${host}:${location.port}/frame?who=${child}${flags}`;
    document.body.append(frame);
  }
});
</script>"#;

/// The documents of [`TOLD`]: `top` holds `a` and `c`, `a` holds `b`, `c` holds `d` and `d`
/// holds `e`. `a` and `b` are of the site of the page, `c` and `e` of another one, and `d` is of
/// the page's site again.
const DOCUMENTS: [&str; 6] = ["top", "a", "b", "c", "d", "e"];

type Beacons = Arc<Mutex<Vec<String>>>;

/// The server of [`TOLD`], the address of its page and of the empty one, and the beacons that
/// have reached it.
fn frame_tree() -> (Server, Url, Url, Beacons) {
    let beacons = Beacons::default();
    let received = beacons.clone();
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let path = request.uri().path();
            if let Some(beacon) = path.strip_prefix("/beacon/") {
                received.lock().unwrap().push(beacon.to_owned());
            }
            let body = if path == "/empty" {
                "<!DOCTYPE html><title>empty</title>"
            } else {
                TOLD
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    let mut base = url.url().into_url();
    base.set_host(Some("localhost")).unwrap();
    let page = base.join("page?who=top").unwrap();
    let empty = base.join("empty").unwrap();
    (server, page, empty, beacons)
}

/// Waits until each of `documents` has sent each of `told`, and gives what should not happen the
/// time to happen. Returns all beacons since the last call, sorted.
fn wait_for_beacons(
    servo_test: &ServoTest,
    beacons: &Beacons,
    documents: &[&str],
    told: &[&str],
) -> Vec<String> {
    let mut expected: Vec<String> = documents
        .iter()
        .flat_map(|who| told.iter().map(move |what| format!("{who}-{what}")))
        .collect();
    expected.sort();
    spin_for_at_most(servo_test, page_limit(Duration::from_secs(8)), || {
        let received = beacons.lock().unwrap();
        !expected.iter().all(|beacon| received.contains(beacon))
    });
    spin_for_at_most(servo_test, Duration::from_millis(500), || true);
    let mut received = std::mem::take(&mut *beacons.lock().unwrap());
    received.sort();
    assert_eq!(received, expected);
    first_page_seen();
    received
}

fn string(servo_test: &ServoTest, webview: &WebView, script: &str) -> String {
    match evaluate_javascript(servo_test, webview.clone(), script) {
        Ok(JSValue::String(value)) => value,
        other => panic!("{script} gave {other:?}"),
    }
}

/// What the documents named in `among` wrote into the storage of `host`, in the order in which
/// they wrote it, which is then emptied.
fn order(servo_test: &ServoTest, page: &Url, host: &str, among: &[&str]) -> String {
    let mut url = page.join("empty").unwrap();
    url.set_host(Some(host)).unwrap();
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url)
        .build();
    assert!(wait_for_title(servo_test, &webview, "empty"));
    let written = string(
        servo_test,
        &webview,
        "const order = localStorage.order || ''; localStorage.clear(); order",
    );
    written
        .split_whitespace()
        .filter(|line| among.contains(&line.split('-').next().unwrap()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// A browser and [`frame_tree`], for the tests of issue #991.
struct FrameTest {
    servo_test: ServoTest,
    _server: Server,
    page: Url,
    empty: Url,
    beacons: Beacons,
}

/// What a document is told when its page is left or closed.
const LEFT: [&str; 2] = ["pagehide-true", "hidden"];

/// What a document is told when the page itself leaves it or closes: that, and `beforeunload`.
/// A document that listens for `beforeunload` is not kept, so `persisted` is false.
const CLOSED: [&str; 3] = ["beforeunload", "pagehide-false", "hidden"];

/// The order of `beforeunload` in the documents of the page's own site.
const PAGE_SITE_OUTER_FIRST: &str = "top-beforeunload a-beforeunload b-beforeunload";

/// The order in which the documents of the page's own site are told when the page is left or
/// closed.
const PAGE_SITE_INNER_FIRST: &str =
    "b-pagehide-true b-hidden a-pagehide-true a-hidden top-pagehide-true top-hidden";

/// [`PAGE_SITE_INNER_FIRST`] after `beforeunload`.
const PAGE_SITE_INNER_FIRST_UNLOADED: &str =
    "b-pagehide-false b-hidden a-pagehide-false a-hidden top-pagehide-false top-hidden";

impl FrameTest {
    fn new(multiprocess: bool) -> Self {
        let servo_test = ServoTest::new_with_builder(|builder| {
            let mut opts = opts::Opts::default();
            opts.multiprocess = multiprocess;
            let mut preferences = servo::Preferences::default();
            preferences.network_proxy_mode = "none".into();
            // Frames of the other site write what they were told into their site's storage.
            preferences.network_cookies_third_party_blocked = false;
            builder.opts(opts).preferences(preferences)
        });
        let (_server, page, empty, beacons) = frame_tree();
        Self {
            servo_test,
            _server,
            page,
            empty,
            beacons,
        }
    }

    /// The page in a new tab, with all its frames shown and nothing written down yet.
    fn open(&self) -> WebView {
        let webview = WebViewBuilder::new(
            self.servo_test.servo(),
            self.servo_test.rendering_context.clone(),
        )
        .url(self.page.clone())
        .build();
        self.wait_for(&DOCUMENTS, &["pageshow-false"]);
        self.order("localhost", &[]);
        self.order("127.0.0.1", &[]);
        webview
    }

    fn wait_for(&self, documents: &[&str], told: &[&str]) {
        wait_for_beacons(&self.servo_test, &self.beacons, documents, told);
    }

    fn order(&self, host: &str, among: &[&str]) -> String {
        order(&self.servo_test, &self.page, host, among)
    }

    /// `beforeunload` in tree order, and after it the rest, the innermost first.
    fn assert_unloaded_in_order(&self) {
        assert_eq!(
            self.order("localhost", &["top", "a", "b"]),
            format!("{PAGE_SITE_OUTER_FIRST} {PAGE_SITE_INNER_FIRST_UNLOADED}")
        );
        assert_eq!(
            self.order("127.0.0.1", &["c", "e"]),
            "c-beforeunload e-beforeunload e-pagehide-false e-hidden c-pagehide-false c-hidden"
        );
    }

    /// The innermost first, also where a document of another site is between the two.
    fn assert_inner_first(&self) {
        assert_eq!(
            self.order("localhost", &["top", "a", "b"]),
            PAGE_SITE_INNER_FIRST
        );
        assert_eq!(
            self.order("127.0.0.1", &["c", "e"]),
            "e-pagehide-true e-hidden c-pagehide-true c-hidden"
        );
    }
}

/// Issue #991: the frames of a page that is left or taken back out of the history are told so, on
/// every level and of other sites too.
fn test_frames_of_a_left_page_are_told(multiprocess: bool) {
    let test = FrameTest::new(multiprocess);
    let webview = test.open();
    webview.load(test.empty.clone());
    test.wait_for(&DOCUMENTS, &LEFT);
    test.assert_inner_first();
    webview.go_back(1);
    test.wait_for(&DOCUMENTS, &["visible", "pageshow-true"]);
    let shown = test.order("localhost", &["top", "a", "b"]);
    for who in ["top", "a", "b"] {
        let at = |what: &str| shown.find(&format!("{who}-{what}")).unwrap();
        assert!(at("visible") < at("pageshow-true"), "{shown}");
    }
}

/// Issue #1140: a page that goes on to another gets `beforeunload` once, and so does each of its
/// frames, of every site and on every level.
fn test_beforeunload_of_a_page_that_goes_on(multiprocess: bool) {
    let test = FrameTest::new(multiprocess);
    let webview = test.open();
    let script = format!("location.href = '{}'; 'run'", test.empty);
    string(&test.servo_test, &webview, &script);
    test.wait_for(&DOCUMENTS, &CLOSED);
    test.assert_unloaded_in_order();
}

/// Issue #991: the frames in a frame that goes on to another page are told before it.
fn test_frames_in_a_frame_that_goes_on_are_told(multiprocess: bool) {
    let test = FrameTest::new(multiprocess);
    let webview = test.open();
    string(
        &test.servo_test,
        &webview,
        "document.querySelector('iframe').contentWindow.location = '/empty'; 'run'",
    );
    test.wait_for(&["a", "b"], &CLOSED);
    assert_eq!(
        test.order("localhost", &["top", "a", "b"]),
        "a-beforeunload b-beforeunload b-pagehide-false b-hidden a-pagehide-false a-hidden"
    );
}

/// Issue #991: the frames of a tab that the embedder closes are told so.
fn test_frames_of_a_tab_closed_by_the_embedder_are_told(multiprocess: bool) {
    let test = FrameTest::new(multiprocess);
    drop(test.open());
    test.wait_for(&DOCUMENTS, &CLOSED);
    test.assert_unloaded_in_order();
}

/// Issue #991: the frames of a page that closes itself are told so.
fn test_frames_of_a_tab_closed_by_the_page_are_told(multiprocess: bool) {
    let test = FrameTest::new(multiprocess);
    let webview = test.open();
    evaluate_javascript(&test.servo_test, webview.clone(), "window.close()").ok();
    test.wait_for(&DOCUMENTS, &CLOSED);
    assert_eq!(
        test.order("localhost", &["top", "a", "b"]),
        format!("{PAGE_SITE_OUTER_FIRST} {PAGE_SITE_INNER_FIRST_UNLOADED}")
    );
}

/// Issue #991: whatever a frame does to the page around it in its `pagehide`, the next page
/// loads. The next page is of the page's own site and then of the other frames' site, so that
/// each kind of frame shares its script thread once.
fn test_a_frame_cannot_take_the_next_page(multiprocess: bool, host: &str) {
    let mut test = FrameTest::new(multiprocess);
    test.page.set_query(Some("who=top&meddle"));
    let webview = test.open();
    let mut next = test.empty.clone();
    next.set_host(Some(host)).unwrap();
    webview.load(next);
    assert_next_page_stays(&test, &webview, "document", &["a", "c"]);
}

/// The same for a frame that goes on to another page, and a frame in it.
fn test_a_frame_cannot_take_the_next_page_of_its_frame(multiprocess: bool) {
    let mut test = FrameTest::new(multiprocess);
    test.page.set_query(Some("who=top&within"));
    let webview = test.open();
    string(
        &test.servo_test,
        &webview,
        "document.querySelector('iframe').contentWindow.location = '/empty'; 'run'",
    );
    let frame = "document.querySelector('iframe').contentDocument";
    assert_next_page_stays(&test, &webview, frame, &["b"]);
}

/// Waits until each of `meddlers` has had its try, and then expects `document` to be the empty
/// page, loaded to its end.
fn assert_next_page_stays(test: &FrameTest, webview: &WebView, document: &str, meddlers: &[&str]) {
    let script = format!(
        "{document}.title === 'empty' && {document}.location.pathname === '/empty' && \
         {document}.readyState === 'complete'"
    );
    spin_for_at_most(&test.servo_test, Duration::from_secs(8), || {
        let received = test.beacons.lock().unwrap();
        !meddlers
            .iter()
            .all(|who| received.contains(&format!("{who}-meddled")))
    });
    assert!(comes_true(&test.servo_test, webview, &script));
    spin_for_at_most(&test.servo_test, Duration::from_millis(500), || true);
    assert!(comes_true(&test.servo_test, webview, &script));
    let received = test.beacons.lock().unwrap();
    for who in meddlers {
        assert!(received.contains(&format!("{who}-meddled")), "{received:?}");
    }
}

fn test_a_frame_cannot_take_the_next_page_in_one_process() {
    test_a_frame_cannot_take_the_next_page(false, "localhost");
}

fn test_a_frame_cannot_take_the_next_page_in_several_processes() {
    test_a_frame_cannot_take_the_next_page(true, "localhost");
}

fn test_a_frame_cannot_take_the_next_page_of_another_site_in_one_process() {
    test_a_frame_cannot_take_the_next_page(false, "127.0.0.1");
}

fn test_a_frame_cannot_take_the_next_page_of_another_site_in_several_processes() {
    test_a_frame_cannot_take_the_next_page(true, "127.0.0.1");
}

fn test_a_frame_cannot_take_the_next_page_of_its_frame_in_one_process() {
    test_a_frame_cannot_take_the_next_page_of_its_frame(false);
}

fn test_a_frame_cannot_take_the_next_page_of_its_frame_in_several_processes() {
    test_a_frame_cannot_take_the_next_page_of_its_frame(true);
}

fn test_frames_of_a_left_page_are_told_in_one_process() {
    test_frames_of_a_left_page_are_told(false);
}

fn test_frames_of_a_left_page_are_told_in_several_processes() {
    test_frames_of_a_left_page_are_told(true);
}

fn test_beforeunload_of_a_page_that_goes_on_in_one_process() {
    test_beforeunload_of_a_page_that_goes_on(false);
}

fn test_beforeunload_of_a_page_that_goes_on_in_several_processes() {
    test_beforeunload_of_a_page_that_goes_on(true);
}

fn test_frames_in_a_frame_that_goes_on_are_told_in_one_process() {
    test_frames_in_a_frame_that_goes_on_are_told(false);
}

fn test_frames_in_a_frame_that_goes_on_are_told_in_several_processes() {
    test_frames_in_a_frame_that_goes_on_are_told(true);
}

fn test_frames_of_a_tab_closed_by_the_embedder_are_told_in_one_process() {
    test_frames_of_a_tab_closed_by_the_embedder_are_told(false);
}

fn test_frames_of_a_tab_closed_by_the_embedder_are_told_in_several_processes() {
    test_frames_of_a_tab_closed_by_the_embedder_are_told(true);
}

fn test_frames_of_a_tab_closed_by_the_page_are_told_in_one_process() {
    test_frames_of_a_tab_closed_by_the_page_are_told(false);
}

fn test_frames_of_a_tab_closed_by_the_page_are_told_in_several_processes() {
    test_frames_of_a_tab_closed_by_the_page_are_told(true);
}

/// Issue #991: a frame of another site that is still busy with its `pagehide` holds up neither
/// the page around it nor the next one.
fn test_a_frame_that_does_not_answer_holds_nothing_up(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    let (_server, mut page, empty, beacons) = frame_tree();
    page.set_query(Some("who=top&hang"));
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(page)
        .build();
    wait_for_beacons(&servo_test, &beacons, &DOCUMENTS, &["pageshow-false"]);

    let start = Instant::now();
    webview.load(empty);
    assert!(wait_for_title(&servo_test, &webview, "empty"));
    spin_for_at_most(&servo_test, Duration::from_secs(10), || {
        !beacons.lock().unwrap().contains(&"top-hidden".to_owned())
    });
    assert!(beacons.lock().unwrap().contains(&"top-hidden".to_owned()));
    assert!(start.elapsed() < Duration::from_secs(10));
}

fn test_a_frame_that_does_not_answer_holds_nothing_up_in_one_process() {
    test_a_frame_that_does_not_answer_holds_nothing_up(false);
}

fn test_a_frame_that_does_not_answer_holds_nothing_up_in_several_processes() {
    test_a_frame_that_does_not_answer_holds_nothing_up(true);
}
