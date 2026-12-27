// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A `history.state` that holds more than plain data comes back whole (issue #1454): after a
//! traversal, and in a page that history loads again because it was let go.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use http::StatusCode;
use http::header::{CONTENT_SECURITY_POLICY, CONTENT_TYPE, HOST, HeaderValue, LOCATION};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use preck_broker::trail;
use servo::{JSValue, LoadStatus, WebView, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{first_page_seen, page_limit, spin_for_at_most};

tests![
    test_whole_history_state_in_one_process,
    test_whole_history_state_in_several_processes,
    test_whole_history_state_of_a_page_let_go_in_one_process,
    test_whole_history_state_of_a_page_let_go_in_several_processes,
    test_no_history_state_after_a_redirect_to_another_origin_in_one_process,
    test_no_history_state_after_a_redirect_to_another_origin_in_several_processes,
    test_history_states_beside_a_replaced_entry_in_one_process,
    test_history_states_beside_a_replaced_entry_in_several_processes,
    test_history_state_after_a_stopped_back_in_one_process,
    test_history_state_after_a_stopped_back_in_several_processes,
    test_no_state_across_sandboxing_in_one_process,
    test_no_state_across_sandboxing_in_several_processes,
    test_history_states_after_a_reload_in_one_process,
    test_history_states_after_a_reload_in_several_processes,
    test_history_states_of_a_page_with_a_frame_let_go_in_one_process,
    test_history_states_of_a_page_with_a_frame_let_go_in_several_processes,
];

/// How long the server keeps back an answer that a test stops.
const HELD: Duration = Duration::from_secs(3);

/// The one answer of `/second` that the server is told to hold.
#[derive(Default)]
struct Holds {
    next: AtomicBool,
    held: AtomicBool,
}

const PAGE: &str = r#"<!DOCTYPE html><script>
window.atLoad = history.state === null ? 'null' : 'state';
onmessage = ({data}) => {
    const value = String(eval(data.script));
    parent.postMessage({id: data.id, value}, '*');
};

async function make() {
    const image = new ImageData(new Uint8ClampedArray([1, 2, 3, 255, 4, 5, 6, 255]), 2, 1);
    return {
        image,
        bitmap: await createImageBitmap(image),
        blob: new Blob(['blob text'], {type: 'text/plain'}),
        file: new File(['file text'], 'a.txt', {type: 'text/plain', lastModified: 5}),
        rect: new DOMRect(1, 2, 3, 4),
        point: new DOMPoint(5, 6, 7, 8),
        matrix: new DOMMatrix([1, 2, 3, 4, 5, 6]),
        quad: new DOMQuad({x: 9}, {y: 10}, {x: 11}, {y: 12}),
        exception: new DOMException('gone', 'NotFoundError'),
        quota: new QuotaExceededError('full', {quota: 5, requested: 9}),
        key: await crypto.subtle.importKey(
            'raw', new Uint8Array([1, 2, 3, 4]), {name: 'HMAC', hash: 'SHA-256'}, true, ['sign']),
    };
}

async function describe(s) {
    const canvas = document.createElement('canvas');
    canvas.width = 2;
    canvas.height = 1;
    const context = canvas.getContext('2d');
    context.drawImage(s.bitmap, 0, 0);
    return [
        s.image.width, s.image.height, s.image.data.join(),
        context.getImageData(0, 0, 2, 1).data.join(),
        s.blob.type, await s.blob.text(),
        s.file.name, s.file.lastModified, await s.file.text(),
        s.rect.x, s.rect.y, s.rect.width, s.rect.height,
        s.point.x, s.point.y, s.point.z, s.point.w,
        s.matrix.toString(),
        s.quad.p1.x, s.quad.p2.y, s.quad.p3.x, s.quad.p4.y,
        s.exception.name, s.exception.message,
        s.quota.message, s.quota.quota, s.quota.requested,
        new Uint8Array(await crypto.subtle.exportKey('raw', s.key)).join(),
    ].join('|');
}

// Says 'same' if `state` holds what `make` makes.
function compare(state) {
    window.said = '';
    (async () => {
        const got = await describe(state);
        const wanted = await describe(await make());
        window.said = got === wanted ? 'same' : got + ' instead of ' + wanted;
    })().catch(error => window.said = String(error));
}

function push(path) {
    window.said = '';
    make().then(state => {
        history.pushState(state, '', path);
        window.said = 'pushed';
    }).catch(error => window.said = String(error));
}
</script>"#;

/// Run `script` until it gives `wanted`, and fail if it does not.
fn wait_for(servo_test: &ServoTest, webview: &WebView, script: &str, wanted: &str) {
    let wanted = Ok(JSValue::String(wanted.to_owned()));
    let mut last = evaluate_javascript(servo_test, webview.clone(), script);
    for _ in 0..1000 {
        if last == wanted {
            return;
        }
        spin_for_at_most(servo_test, Duration::from_millis(10), || true);
        last = evaluate_javascript(servo_test, webview.clone(), script);
    }
    panic!("{script}: wanted {wanted:?}, got {last:?}");
}

/// A page on one host with a frame on another, which it cannot script: it asks by message.
const BRIDGE: &str = r#"<!DOCTYPE html><script>
let asked = 0, answer = {id: 0, value: ''}, waiting = {key: 0, from: 0};
onmessage = ({data}) => { if (data.id > answer.id) answer = data; };
function ask(script) {
    frames[0].postMessage({id: ++asked, script}, '*');
}
// The value of an answer to a question of this wait, so that no earlier one counts.
function poll(script, key) {
    if (waiting.key !== key) waiting = {key, from: asked};
    ask(script);
    return answer.id > waiting.from ? answer.value : '';
}
const frame = document.createElement('iframe');
if (location.hash === '#sandboxed') frame.setAttribute('sandbox', 'allow-scripts');
frame.src = 'http://localhost:' + location.port + '/frame';
onload = () => window.ready = 'yes';
document.addEventListener('DOMContentLoaded', () => document.body.append(frame));
</script><body></body>"#;

/// The window whose history is moved: the tab's, that of the frame in it, or that of a frame
/// which only a message reaches.
struct Case<'a> {
    servo_test: &'a ServoTest,
    webview: WebView,
    window: &'static str,
    waits: AtomicUsize,
    holds: Arc<Holds>,
}

const BRIDGED: &str = "bridged";

impl Case<'_> {
    fn run(&self, script: &str) {
        let script = if self.window == BRIDGED {
            format!(
                "ask({})",
                format_args!("{:?}", format!("{{ const w = window; {script}; }}"))
            )
        } else {
            format!("{{ const w = {}; {script}; }}", self.window)
        };
        evaluate_javascript(
            self.servo_test,
            self.webview.clone(),
            format!("{script}; null"),
        )
        .expect("the script runs");
    }

    fn wait(&self, script: &str, wanted: &str) {
        let script = if self.window == BRIDGED {
            let inner = format!("(() => {{ const w = window; return {script}; }})()");
            format!(
                "poll({}, {})",
                format_args!("{inner:?}"),
                self.waits.fetch_add(1, Ordering::Relaxed) + 1
            )
        } else {
            format!(
                "(() => {{ const w = {}; return {script}; }})()",
                self.window
            )
        };
        wait_for(self.servo_test, &self.webview, &script, wanted);
    }

    /// Where the window is, once a document there has run its script.
    fn wait_for_path(&self, path: &str) {
        self.wait(
            "typeof w.compare === 'function' ? w.location.pathname : 'loading'",
            path,
        );
    }

    /// Go to `/other` on another host, so that no page of this one is left, and with none of
    /// its pages the process that had them.
    fn leave(&self) {
        self.run("w.location.href = 'http://127.0.0.1:' + w.location.port + '/other'");
        self.wait("w.location.hostname", "127.0.0.1");
        self.wait_for_path("/other");
    }

    fn push(&self, path: &str) {
        self.run(&format!("w.push('{path}')"));
        self.wait("String(w.said)", "pushed");
    }

    /// `history.state` is whole.
    fn state_is_whole(&self) {
        self.run("w.compare(w.history.state)");
        self.wait("String(w.said)", "same");
    }
}

fn traversals(case: &Case) {
    case.push("/pushed");
    case.state_is_whole();
    // The second round reads the stored data again.
    for _ in 0..2 {
        case.run("w.history.back()");
        case.wait(
            "w.location.pathname + ' ' + w.history.state",
            case.path_and_no_state(),
        );
        case.run("w.history.forward()");
        case.wait_for_path("/pushed");
        case.state_is_whole();
    }

    // A state that was read earlier keeps its blob after a later reading is collected.
    case.run("w.history.back()");
    case.wait("String(w.history.state)", "null");
    case.run("w.history.forward()");
    case.wait_for_path("/pushed");
    case.run("w.kept = w.history.state; w.history.back()");
    case.wait("String(w.history.state)", "null");
    case.run("w.history.forward()");
    case.wait_for_path("/pushed");
    case.run("w.history.back()");
    case.wait("String(w.history.state)", "null");
    for _ in 0..3 {
        case.run("w.collected = 'no'; w.TestUtils.gc().then(() => w.collected = 'yes')");
        case.wait("w.collected", "yes");
    }
    case.run("w.compare(w.kept)");
    case.wait("String(w.said)", "same");
}

impl Case<'_> {
    fn path_and_no_state(&self) -> &'static str {
        if self.window == "window" {
            "/page null"
        } else {
            "/frame null"
        }
    }
}

fn let_go(case: &Case) {
    case.push("/pushed");
    case.run("w.history.pushState('second', '', '/second')");
    case.leave();

    // Back to the entry that the page was left on: it is loaded again, and has its state before
    // its first script runs.
    case.run("w.history.back()");
    case.wait_for_path("/second");
    case.wait("w.atLoad + ' ' + w.history.state", "state second");
    // An entry of the page that was let go, in the page that took its place.
    case.run("w.history.back()");
    case.wait_for_path("/pushed");
    case.state_is_whole();

    // A reload of the page that was loaded again loses none of those entries.
    case.run("w.history.forward()");
    case.wait_for_path("/second");
    case.run("w.notReloaded = true; w.location.reload()");
    case.wait("String(w.notReloaded)", "undefined");
    case.wait_for_path("/second");
    case.run("w.history.back()");
    case.wait_for_path("/pushed");
    case.state_is_whole();

    // And straight to such an entry from elsewhere.
    case.leave();
    case.run("w.history.back()");
    case.wait_for_path("/pushed");
    case.wait("w.atLoad", "state");
    case.state_is_whole();

    // The new document may replace a state that the one before stored, and push beside it.
    case.run("w.history.replaceState('again', '')");
    case.wait("String(w.history.state)", "again");
    case.run("w.history.pushState('more', '', '/more'); w.history.back()");
    case.wait(
        "w.location.pathname + ' ' + w.history.state",
        "/pushed again",
    );
    case.leave();
    case.run("w.history.back()");
    case.wait_for_path("/pushed");
    case.wait("w.atLoad + ' ' + w.history.state", "state again");
}

/// A reload, of a page that was never let go, keeps the states of the entries it made.
fn reloaded(case: &Case) {
    case.push("/pushed");
    case.run("w.history.pushState('second', '', '/second')");
    // The second round reloads a page that was itself loaded by a reload.
    for _ in 0..2 {
        case.run("w.notReloaded = true; w.location.reload()");
        case.wait("String(w.notReloaded)", "undefined");
        case.wait_for_path("/second");
        case.run("w.history.back()");
        case.wait_for_path("/pushed");
        case.state_is_whole();
        case.run("w.history.forward()");
        case.wait_for_path("/second");
        case.wait("String(w.history.state)", "second");
    }
}

/// As `let_go`, for a page that has a frame of its own when it is let go.
fn let_go_with_a_frame(case: &Case) {
    case.wait("String(!!w.document.body)", "true");
    case.run(
        "const frame = w.document.createElement('iframe'); \
         frame.onload = () => w.framed = 'yes'; frame.src = '/inner'; \
         w.document.body.append(frame)",
    );
    case.wait("String(w.framed)", "yes");
    let_go(case);
}

/// The person stops a Back before the page that it loads again arrives. The next Back finds
/// the state of that entry as before.
fn stopped(case: &Case) {
    case.push("/pushed");
    case.run("w.history.pushState('second', '', '/second')");
    case.leave();
    case.run("w.fetch('/hold-second-once').then(() => w.said = 'set')");
    case.wait("String(w.said)", "set");
    case.run("w.history.back()");
    let late = spin_for_at_most(case.servo_test, Duration::from_secs(15), || {
        !case.holds.held.load(Ordering::SeqCst)
    });
    assert!(!late, "Back did not ask for /second");
    case.webview.stop();
    // The server answers the load that was stopped.
    spin_for_at_most(case.servo_test, HELD + Duration::from_secs(1), || true);
    case.wait("w.location.pathname", "/other");

    case.run("w.history.back()");
    case.wait_for_path("/second");
    case.wait("w.atLoad + ' ' + w.history.state", "state second");
}

/// The server redirects the page that history loads again to another origin, which is given no
/// state of the page before it, neither at its load nor at a traversal.
fn redirected(case: &Case) {
    case.push("/pushed");
    case.run("w.history.pushState('second', '', '/second')");
    case.leave();
    case.run("w.fetch('/redirect-from-now-on').then(() => w.said = 'set')");
    case.wait("String(w.said)", "set");
    case.run("w.history.back()");
    case.wait("w.location.hostname", "127.0.0.1");
    case.wait_for_path("/elsewhere");
    case.wait("w.atLoad + ' ' + w.history.state", "null null");
    // The entry before is still of the page that was left: it is loaded again, with its state.
    case.run("w.history.back()");
    case.wait("w.location.hostname", "localhost");
    case.wait_for_path("/pushed");
    case.wait("w.atLoad", "state");
    case.state_is_whole();
}

/// `location.replace` leads to another origin. The entry behind the replaced one, and then the
/// one ahead of it, load the page before again, each with its state.
fn replaced(case: &Case) {
    let elsewhere = "w.location.replace('http://127.0.0.1:' + w.location.port + '/other')";
    case.push("/pushed");
    case.run("w.history.pushState('second', '', '/second')");
    case.run(elsewhere);
    case.wait("w.location.hostname", "127.0.0.1");
    case.wait_for_path("/other");
    case.run("w.history.back()");
    case.wait("w.location.hostname", "localhost");
    case.wait_for_path("/pushed");
    case.wait("w.atLoad", "state");
    case.state_is_whole();

    case.run("w.history.pushState('ahead', '', '/ahead'); w.history.back()");
    case.wait_for_path("/pushed");
    case.run(elsewhere);
    case.wait("w.location.hostname", "127.0.0.1");
    case.wait_for_path("/other");
    case.run("w.history.forward()");
    case.wait("w.location.hostname", "localhost");
    case.wait_for_path("/ahead");
    case.wait("w.atLoad + ' ' + w.history.state", "state ahead");
}

fn test_whole_history_state(
    multiprocess: bool,
    history_length: i64,
    leaves_the_host: bool,
    steps: fn(&Case),
) {
    // The first process refuses a page that names a state it did not set, and only this shows it.
    trail::keep();
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_testutils_enabled = true;
        preferences.dom_crypto_subtle_enabled = true;
        preferences.session_history_max_length = history_length;
        builder.opts(opts).preferences(preferences)
    });
    let redirects = Arc::new(AtomicBool::new(false));
    let server_redirects = redirects.clone();
    let holds = Arc::new(Holds::default());
    let server_holds = holds.clone();
    let (_server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let host = request.headers()[HOST].to_str().unwrap();
            let body = match request.uri().path() {
                "/with-frame" => "<!DOCTYPE html><iframe src='/frame'></iframe>",
                "/bridge" => BRIDGE,
                "/redirect-from-now-on" => {
                    server_redirects.store(true, Ordering::SeqCst);
                    ""
                },
                "/hold-second-once" => {
                    server_holds.next.store(true, Ordering::SeqCst);
                    ""
                },
                "/second" if server_holds.next.swap(false, Ordering::SeqCst) => {
                    server_holds.held.store(true, Ordering::SeqCst);
                    std::thread::sleep(HELD);
                    PAGE
                },
                "/second"
                    if host.starts_with("localhost") && server_redirects.load(Ordering::SeqCst) =>
                {
                    let target = format!(
                        "http://{}/elsewhere",
                        host.replace("localhost", "127.0.0.1")
                    );
                    *response.status_mut() = StatusCode::FOUND;
                    response
                        .headers_mut()
                        .insert(LOCATION, HeaderValue::from_str(&target).unwrap());
                    ""
                },
                _ => PAGE,
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    let url = url.url().into_url();

    // A frame that leaves its host must be in a page of another one, or the process of its
    // first host lives on in that page.
    let with_frame = if leaves_the_host {
        let mut bridge = url.join("bridge").unwrap();
        bridge.set_host(Some("127.0.0.1")).unwrap();
        (bridge, BRIDGED)
    } else {
        (
            url.join("with-frame").unwrap(),
            "document.querySelector('iframe').contentWindow",
        )
    };

    for (address, window) in [(url.join("page").unwrap(), "window"), with_frame] {
        redirects.store(false, Ordering::SeqCst);
        holds.held.store(false, Ordering::SeqCst);
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .url(address)
            .build();
        spin_for_at_most(&servo_test, page_limit(Duration::from_secs(15)), || {
            webview.load_status() != LoadStatus::Complete
        });
        first_page_seen();
        let case = Case {
            servo_test: &servo_test,
            webview,
            window,
            waits: Default::default(),
            holds: holds.clone(),
        };
        if window == BRIDGED {
            wait_for(&servo_test, &case.webview, "String(window.ready)", "yes");
        }
        case.wait_for_path(if window == "window" {
            "/page"
        } else {
            "/frame"
        });
        steps(&case);
    }
    assert_eq!(trail::refusals(), Vec::<String>::new());
}

fn test_whole_history_state_in_one_process() {
    test_whole_history_state(false, 20, false, traversals);
}

fn test_whole_history_state_in_several_processes() {
    test_whole_history_state(true, 20, false, traversals);
}

fn test_whole_history_state_of_a_page_let_go_in_one_process() {
    test_whole_history_state(false, 0, true, let_go);
}

fn test_whole_history_state_of_a_page_let_go_in_several_processes() {
    test_whole_history_state(true, 0, true, let_go);
}

fn test_no_history_state_after_a_redirect_to_another_origin_in_one_process() {
    test_whole_history_state(false, 0, true, redirected);
}

fn test_no_history_state_after_a_redirect_to_another_origin_in_several_processes() {
    test_whole_history_state(true, 0, true, redirected);
}

fn test_history_states_beside_a_replaced_entry_in_one_process() {
    test_whole_history_state(false, 0, true, replaced);
}

fn test_history_states_beside_a_replaced_entry_in_several_processes() {
    test_whole_history_state(true, 0, true, replaced);
}

fn test_history_states_after_a_reload_in_one_process() {
    test_whole_history_state(false, 20, false, reloaded);
}

fn test_history_states_after_a_reload_in_several_processes() {
    test_whole_history_state(true, 20, false, reloaded);
}

fn test_history_states_of_a_page_with_a_frame_let_go_in_one_process() {
    test_whole_history_state(false, 0, true, let_go_with_a_frame);
}

fn test_history_states_of_a_page_with_a_frame_let_go_in_several_processes() {
    test_whole_history_state(true, 0, true, let_go_with_a_frame);
}

fn test_history_state_after_a_stopped_back_in_one_process() {
    test_whole_history_state(false, 0, true, stopped);
}

fn test_history_state_after_a_stopped_back_in_several_processes() {
    test_whole_history_state(true, 0, true, stopped);
}

/// Which document stores the state, and what is loaded when history comes back to its entry.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Sandboxing {
    /// A page that its `Content-Security-Policy` sandboxes stores; the entry's is not.
    HeaderStores,
    /// The page stores; a header sandboxes the one that is loaded for the entry.
    HeaderLoads,
    /// A sandboxed frame stores; the attribute is gone when its page is loaded again.
    AttributeStores,
    /// A frame stores, and is sandboxed when its page is loaded again.
    AttributeLoads,
    /// The same way with a frame that is never sandboxed, which gets its state.
    Never,
}

/// A state goes only to a document of the origin that stored it. Sandboxing gives a document at
/// the same address another one.
fn test_no_state_across_sandboxing(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.session_history_max_length = 0;
        builder.opts(opts).preferences(preferences)
    });
    let sandbox_pushed = Arc::new(AtomicBool::new(false));
    let server_sandbox_pushed = sandbox_pushed.clone();
    let (_server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let path = request.uri().path();
            if path == "/sandbox-from-now-on" {
                server_sandbox_pushed.store(true, Ordering::SeqCst);
            }
            if path == "/sandboxed" ||
                (path == "/pushed" && server_sandbox_pushed.load(Ordering::SeqCst))
            {
                response.headers_mut().insert(
                    CONTENT_SECURITY_POLICY,
                    HeaderValue::from_static("sandbox allow-scripts"),
                );
            }
            let body = if path == "/bridge" { BRIDGE } else { PAGE };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    let url = url.url().into_url();

    for sandboxing in [
        Sandboxing::Never,
        Sandboxing::HeaderStores,
        Sandboxing::HeaderLoads,
        Sandboxing::AttributeStores,
        Sandboxing::AttributeLoads,
    ] {
        eprintln!("{sandboxing:?}");
        sandbox_pushed.store(false, Ordering::SeqCst);
        let (address, window, path) = match sandboxing {
            Sandboxing::HeaderStores => (url.join("sandboxed").unwrap(), "window", "/sandboxed"),
            Sandboxing::HeaderLoads => (url.join("page").unwrap(), "window", "/page"),
            _ => {
                let mut bridge = url.join("bridge").unwrap();
                bridge.set_host(Some("127.0.0.1")).unwrap();
                if sandboxing == Sandboxing::AttributeStores {
                    bridge.set_fragment(Some("sandboxed"));
                }
                (bridge, BRIDGED, "/frame")
            },
        };
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .url(address)
            .build();
        spin_for_at_most(&servo_test, page_limit(Duration::from_secs(15)), || {
            webview.load_status() != LoadStatus::Complete
        });
        first_page_seen();
        let case = Case {
            servo_test: &servo_test,
            webview,
            window,
            waits: Default::default(),
            holds: Default::default(),
        };
        if window == BRIDGED {
            wait_for(&servo_test, &case.webview, "String(window.ready)", "yes");
        }
        case.wait_for_path(path);
        case.run("w.history.pushState('first', '', '/first')");
        case.run("w.history.pushState('kept', '', '/pushed')");
        case.wait("String(w.history.state)", "kept");

        // Leave the document, so that it is let go.
        match sandboxing {
            Sandboxing::HeaderStores => case.leave(),
            Sandboxing::HeaderLoads => {
                case.leave();
                case.run("w.fetch('/sandbox-from-now-on').then(() => w.said = 'set')");
                case.wait("String(w.said)", "set");
            },
            _ => {
                let attribute = match sandboxing {
                    Sandboxing::AttributeStores => "frame.removeAttribute('sandbox');",
                    Sandboxing::AttributeLoads => "frame.setAttribute('sandbox', 'allow-scripts');",
                    _ => "",
                };
                evaluate_javascript(
                    &servo_test,
                    case.webview.clone(),
                    format!("{attribute} frame.src = '/other'; null"),
                )
                .expect("the script runs");
                case.wait_for_path("/other");
            },
        }

        evaluate_javascript(&servo_test, case.webview.clone(), "history.back(); null")
            .expect("the script runs");
        case.wait_for_path("/pushed");
        let wanted = if sandboxing == Sandboxing::Never {
            "state kept"
        } else {
            "null null"
        };
        case.wait("w.atLoad + ' ' + w.history.state", wanted);
        // Nor does the document that was loaded get it for another entry of the one before.
        evaluate_javascript(&servo_test, case.webview.clone(), "history.back(); null")
            .expect("the script runs");
        let wanted = if sandboxing == Sandboxing::Never {
            "/first first"
        } else {
            "/first null"
        };
        case.wait("w.location.pathname + ' ' + w.history.state", wanted);
    }
}

fn test_no_state_across_sandboxing_in_one_process() {
    test_no_state_across_sandboxing(false);
}

fn test_no_state_across_sandboxing_in_several_processes() {
    test_no_state_across_sandboxing(true);
}
