// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the script engine keeps of the scripts that it has read is shared only by documents of the same site under
//! a top-level page of the same site, and "clear the cache" empties it (issue #2381). SpiderMonkey keeps nothing
//! of the kind, so the tests of scripts run on Boa only. The texts of `<style>` elements go by the same sites.

use std::cell::RefCell;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use http::header::{CONTENT_SECURITY_POLICY, CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{Server, make_body, make_server, make_ssl_server};
use servo::{JSValue, PageKind, WebView, WebViewBuilder};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{first_page_seen, page_limit, spin_for_at_most};

tests![
    test_scripts_are_shared_by_pairs_of_sites_in_one_process,
    test_scripts_are_shared_by_pairs_of_sites_in_several_processes,
    test_style_sheets_are_shared_by_pairs_of_sites_in_one_process,
    test_style_sheets_are_shared_by_pairs_of_sites_in_several_processes,
    test_a_late_frame_keeps_the_pair_of_its_own_page_in_one_process,
    test_a_late_frame_keeps_the_pair_of_its_own_page_in_several_processes,
    test_read_scripts_are_forgotten_in_one_process,
    test_read_scripts_are_forgotten_in_several_processes,
    test_the_code_of_a_page_that_leaves_is_kept_in_one_process,
    test_the_code_of_a_page_that_leaves_is_kept_in_several_processes,
    test_the_code_of_a_page_without_a_next_one_is_not_kept_in_one_process,
    test_the_code_of_a_page_without_a_next_one_is_not_kept_in_several_processes,
];

/// A document that tells the server the number it shares by, under the name in its address.
const TELLS: &str = "<!DOCTYPE html><script>
const tell = (name) => navigator.sendBeacon(`/told/${name}/${TestUtils.readerGroup()}`);
tell(new URLSearchParams(location.search).get('name'));
</script>";

/// A document with a style sheet that tells the server how many its script thread keeps. Its
/// address holds its name, and a sheet goes by the base address too.
const STYLED: &str = "<!DOCTYPE html><base href='/'><style>p { color: red }</style><script>
const name = new URLSearchParams(location.search).get('name');
navigator.sendBeacon(`/told/${name}/${TestUtils.keptStyleTexts()}`);
</script>";

struct Tab {
    servo_test: ServoTest,
    _servers: [Server; 2],
    /// Of the server that has the same documents under `https:`.
    secure_port: u16,
    webview: WebView,
    base: Url,
    told: Arc<Mutex<Vec<(String, u64)>>>,
    /// Lets `/late` answer.
    release: Arc<Mutex<bool>>,
}

impl Tab {
    fn new(multiprocess: bool) -> Self {
        Self::with_kept_pages(
            multiprocess,
            servo::Preferences::default().session_history_max_kept_pages,
        )
    }

    /// So many pages that were left stay in the history.
    fn with_kept_pages(multiprocess: bool, kept_pages: i64) -> Self {
        let servo_test = ServoTest::new_with_builder(|builder| {
            let mut opts = opts::Opts::default();
            opts.multiprocess = multiprocess;
            opts.ignore_certificate_errors = true;
            let mut preferences = servo::Preferences::default();
            preferences.network_proxy_mode = "none".into();
            preferences.dom_testutils_enabled = true;
            preferences.session_history_max_kept_pages = kept_pages;
            builder.opts(opts).preferences(preferences)
        });
        let told = Arc::new(Mutex::new(Vec::new()));
        let release = Arc::new(Mutex::new(false));
        let (received, released) = (told.clone(), release.clone());
        let handler =
            move |request: HyperRequest<Incoming>,
                  response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
                let path = request.uri().path();
                let query = request.uri().query().unwrap_or_default();
                let host = request.headers()["host"].to_str().unwrap();
                let port = host.rsplit(':').next().unwrap();
                let mut kind = "text/html";
                let body = match path {
                    "/tells" | "/sandboxed" => TELLS.to_owned(),
                    "/styled" => STYLED.to_owned(),
                    "/around-styled" => {
                        format!(
                            "<!DOCTYPE html><iframe src='http://127.0.0.2:{port}/styled?name={query}'></iframe>"
                        )
                    },
                    // Held in this thread of the server until the test says so.
                    "/late" => {
                        let mut left = 400;
                        while !*released.lock().unwrap() && left > 0 {
                            std::thread::sleep(Duration::from_millis(25));
                            left -= 1;
                        }
                        TELLS.to_owned()
                    },
                    // A page with a frame of a third site.
                    "/around" => {
                        format!(
                            "<!DOCTYPE html><iframe src='http://127.0.0.2:{port}/tells?name={query}'></iframe>"
                        )
                    },
                    "/clear" => CLEAR.to_owned(),
                    "/once" => "<!DOCTYPE html><script src='/long.js'></script>".to_owned(),
                    "/worker.js" => {
                        kind = "text/javascript";
                        WORKER.to_owned()
                    },
                    "/long.js" => {
                        kind = "text/javascript";
                        format!(
                            "long(); function long() {{ return '{}'; }}",
                            "-".repeat(LONG)
                        )
                    },
                    _ => {
                        if let Some((name, number)) = path
                            .strip_prefix("/told/")
                            .and_then(|told| told.split_once('/'))
                        {
                            let number = number.parse().unwrap();
                            received.lock().unwrap().push((name.to_owned(), number));
                        }
                        String::new()
                    },
                };
                if path == "/sandboxed" {
                    response.headers_mut().insert(
                        CONTENT_SECURITY_POLICY,
                        HeaderValue::from_static("sandbox allow-scripts"),
                    );
                }
                response
                    .headers_mut()
                    .insert(CONTENT_TYPE, HeaderValue::from_static(kind));
                *response.body_mut() = make_body(body.into_bytes());
            };
        let (secure_server, secure_url) = make_ssl_server(handler.clone());
        let (server, url) = make_server(handler);
        let webview =
            WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone()).build();
        Tab {
            servo_test,
            _servers: [server, secure_server],
            secure_port: secure_url.url().port().unwrap(),
            webview,
            base: url.url().into_url(),
            told,
            release,
        }
    }

    fn load(&self, host: &str, path: &str) {
        let mut url = self.base.join(path).unwrap();
        url.set_host(Some(host)).unwrap();
        self.webview.load(url);
    }

    /// The number that the document `name` told.
    fn number(&self, name: &str) -> u64 {
        let find = || {
            let told = self.told.lock().unwrap();
            told.iter().find(|told| told.0 == name).map(|told| told.1)
        };
        let limit = page_limit(Duration::from_secs(15));
        spin_for_at_most(&self.servo_test, limit, || find().is_none());
        let number = find().unwrap_or_else(|| panic!("no {name}: {:?}", self.told.lock().unwrap()));
        first_page_seen();
        assert_ne!(number, 0, "{name} has a number");
        number
    }

    /// Loads a page and gives the number of the document `name` in it.
    fn number_in(&self, host: &str, path: &str, name: &str) -> u64 {
        self.load(host, path);
        self.number(name)
    }

    fn evaluate(&self, script: &str) -> JSValue {
        evaluate_javascript(&self.servo_test, self.webview.clone(), script)
            .unwrap_or_else(|error| panic!("{script}: {error:?}"))
    }

    /// Runs the script in the page again and again until its number is `right`.
    fn wait_for_number(&self, script: &str, right: &dyn Fn(f64) -> bool) {
        let last = RefCell::new(f64::NAN);
        let limit = page_limit(Duration::from_secs(15));
        spin_for_at_most(&self.servo_test, limit, || {
            match self.evaluate(script) {
                JSValue::Number(number) => last.replace(number),
                other => panic!("{script}: {other:?}"),
            };
            !right(*last.borrow())
        });
        let last = last.into_inner();
        assert!(right(last), "{script}: {last}");
    }
}

fn test_scripts_are_shared_by_pairs_of_sites(multiprocess: bool) {
    let tab = Tab::new(multiprocess);
    // The same frame of a third site, in pages of two sites. The first page is still in the history, so the frames
    // have one script thread: the last one shows it, since no number is given twice.
    let under_one = tab.number_in("localhost", "/around?one", "one");
    let under_two = tab.number_in("127.0.0.1", "/around?two", "two");
    let again = tab.number_in("localhost", "/around?again", "again");
    assert_ne!(under_one, under_two, "under another site");
    assert_eq!(under_one, again, "under the same site");
    // The site of the frame as a page of its own. Each process counts for itself, so that two numbers differ says
    // something only if they are of one process.
    let alone = tab.number_in("127.0.0.2", "/tells?name=alone", "alone");
    if !multiprocess {
        assert_ne!(alone, under_one);
        assert_ne!(alone, under_two);
    }

    // Documents without an address of their own are of the site that made them, sandboxed ones of none.
    let page = tab.number_in("localhost", "/tells?name=page", "page");
    tab.evaluate(
        "{
            const frame = (set) => {
                const frame = document.createElement('iframe');
                set(frame);
                document.body.append(frame);
                return frame;
            };
            const named = (name) => `<script>
                parent.postMessage(['${name}', TestUtils.readerGroup()], '*');
            </` + `script>`;
            addEventListener('message', ({ data: [name, number] }) => {
                navigator.sendBeacon(`/told/${name}/${number}`);
            });
            const blank = frame(() => {});
            navigator.sendBeacon(`/told/blank/${blank.contentWindow.TestUtils.readerGroup()}`);
            frame((frame) => { frame.srcdoc = named('srcdoc'); });
            frame((frame) => {
                frame.src = URL.createObjectURL(new Blob([named('blob')], { type: 'text/html' }));
            });
            frame((frame) => { frame.src = 'data:text/html,' + encodeURIComponent(named('data')); });
            frame((frame) => { frame.sandbox = 'allow-scripts'; frame.srcdoc = named('sandbox'); });
            frame((frame) => {
                frame.sandbox = 'allow-scripts allow-same-origin';
                frame.srcdoc = named('same-origin');
            });
            frame((frame) => { frame.src = '/sandboxed?name=header'; });
            frame((frame) => { frame.src = '/sandboxed?name=header-again'; });
            frame((frame) => { frame.src = '/tells?name=frame'; });
        }
        ''",
    );
    for name in ["blank", "srcdoc", "blob", "same-origin", "frame"] {
        assert_eq!(tab.number(name), page, "{name}");
    }
    // The same host with another scheme is another site. It has the same script thread.
    tab.evaluate(&format!(
        "{{
            const frame = document.createElement('iframe');
            frame.src = 'https://localhost:{}/tells?name=secure';
            document.body.append(frame);
        }}
        ''",
        tab.secure_port
    ));
    assert_ne!(tab.number("secure"), page);

    let mut numbers = vec![page];
    for name in ["data", "sandbox", "header", "header-again"] {
        let number = tab.number(name);
        assert!(
            multiprocess || !numbers.contains(&number),
            "{name}: {number} of {numbers:?}"
        );
        numbers.push(number);
    }
}

fn test_scripts_are_shared_by_pairs_of_sites_in_one_process() {
    if !cfg!(feature = "spidermonkey") {
        test_scripts_are_shared_by_pairs_of_sites(false);
    }
}

fn test_scripts_are_shared_by_pairs_of_sites_in_several_processes() {
    if !cfg!(feature = "spidermonkey") {
        test_scripts_are_shared_by_pairs_of_sites(true);
    }
}

/// The texts of `<style>` elements go by the same pair, on both engines (#2738). All three frames
/// have one script thread, as in the test above, and the pages before stay in the history with
/// their frames, so what those use is still kept.
fn test_style_sheets_are_shared_by_pairs_of_sites(multiprocess: bool) {
    let tab = Tab::new(multiprocess);
    let under_one = tab.number_in("localhost", "/around-styled?one", "one");
    let under_two = tab.number_in("127.0.0.1", "/around-styled?two", "two");
    let again = tab.number_in("localhost", "/around-styled?again", "again");
    assert_eq!(under_two, under_one + 1, "under another site");
    assert_eq!(again, under_two, "under the same site");
}

fn test_style_sheets_are_shared_by_pairs_of_sites_in_one_process() {
    test_style_sheets_are_shared_by_pairs_of_sites(false);
}

fn test_style_sheets_are_shared_by_pairs_of_sites_in_several_processes() {
    test_style_sheets_are_shared_by_pairs_of_sites(true);
}

/// The answer for a frame comes when the tab shows another page already, one of the frame's own site, which has the
/// same script thread. The frame is still one of the page that asked for it.
fn test_a_late_frame_keeps_the_pair_of_its_own_page(multiprocess: bool) {
    let tab = Tab::new(multiprocess);
    let under_one = tab.number_in("localhost", "/around?one", "one");
    // The frame comes after the page has loaded, or the page could not be left before the answer.
    tab.number_in("localhost", "/tells?name=page", "page");
    tab.evaluate(
        "{
            const frame = document.createElement('iframe');
            frame.src = `http://127.0.0.2:${location.port}/late?name=late`;
            document.body.append(frame);
        }
        ''",
    );
    // The page goes there itself: an address that the window loads can get another script thread.
    tab.evaluate("location.href = `http://127.0.0.2:${location.port}/tells?name=alone`; ''");
    let alone = tab.number("alone");
    assert_ne!(under_one, alone);
    *tab.release.lock().unwrap() = true;
    // Time for the document to be made. Its script runs when its page is shown again.
    let started = Instant::now();
    tab.servo_test
        .spin(|| started.elapsed() < Duration::from_secs(1));
    tab.webview.go_back(1);
    assert_eq!(tab.number("late"), under_one);
}

fn test_a_late_frame_keeps_the_pair_of_its_own_page_in_one_process() {
    if !cfg!(feature = "spidermonkey") {
        test_a_late_frame_keeps_the_pair_of_its_own_page(false);
    }
}

fn test_a_late_frame_keeps_the_pair_of_its_own_page_in_several_processes() {
    if !cfg!(feature = "spidermonkey") {
        test_a_late_frame_keeps_the_pair_of_its_own_page(true);
    }
}

/// How many characters the text has that the function of the long script returns. The finished code of the function
/// holds it, with a byte for each. The script itself counts only when no page holds it any more. A note of a script
/// that was read once takes far less.
const LONG: usize = 60_000;

/// A page and a worker that both read the long script twice: the first reading only leaves a note, the second one
/// keeps the script.
const CLEAR: &str =
    "<!DOCTYPE html><script src='/long.js'></script><script src='/long.js'></script><script>
var answers = 0;
const worker = new Worker('/worker.js');
worker.onmessage = () => { answers++; };
worker.postMessage('');
</script>";

const WORKER: &str =
    "importScripts('/long.js', '/long.js'); onmessage = () => { postMessage(''); };";

fn test_read_scripts_are_forgotten(multiprocess: bool) {
    let tab = Tab::new(multiprocess);
    tab.load("localhost", "/clear");
    let wait = |script: &str, right: &dyn Fn(f64) -> bool| tab.wait_for_number(script, right);
    wait("globalThis.answers ?? 0", &|answers| answers > 0.);
    first_page_seen();
    let bytes = "TestUtils.keptScriptBytes()";
    // More than one takes: the page and the worker share nothing, so each keeps its own.
    wait(bytes, &|bytes| bytes > 1.5 * LONG as f64);

    tab.servo_test
        .servo()
        .network_manager()
        .clear_cache(PageKind::Both);
    // The worker lets go of it when it next runs, and nothing of either is read again.
    wait(
        "worker.postMessage(''); TestUtils.keptScriptBytes()",
        &|bytes| bytes == 0.,
    );
}

fn test_read_scripts_are_forgotten_in_one_process() {
    if !cfg!(feature = "spidermonkey") {
        test_read_scripts_are_forgotten(false);
    }
}

fn test_read_scripts_are_forgotten_in_several_processes() {
    if !cfg!(feature = "spidermonkey") {
        test_read_scripts_are_forgotten(true);
    }
}

/// A page that reads the long script once leaves only a note. When it leaves for good, its code is kept for the next
/// page of the site.
fn test_the_code_of_a_page_that_leaves_is_kept(multiprocess: bool) {
    let tab = Tab::with_kept_pages(multiprocess, 0);
    tab.load("localhost", "/once");
    // The function is there and has run, or there would be nothing to keep.
    tab.wait_for_number("typeof long === 'function' ? 1 : 0", &|there| there == 1.);
    first_page_seen();
    let bytes = "TestUtils.keptScriptBytes()";
    tab.wait_for_number(bytes, &|bytes| bytes > 0. && bytes < 0.1 * LONG as f64);
    // The page goes there itself: an address that the window loads can get another script thread.
    tab.evaluate("location.href = '/tells?name=next'; ''");
    tab.number("next");
    tab.wait_for_number(bytes, &|bytes| bytes > LONG as f64);
}

fn test_the_code_of_a_page_that_leaves_is_kept_in_one_process() {
    if !cfg!(feature = "spidermonkey") {
        test_the_code_of_a_page_that_leaves_is_kept(false);
    }
}

fn test_the_code_of_a_page_that_leaves_is_kept_in_several_processes() {
    if !cfg!(feature = "spidermonkey") {
        test_the_code_of_a_page_that_leaves_is_kept(true);
    }
}

/// A page that was open during "Clear browsing data" has a number that no later page gets. So nothing that it reads
/// after that is kept when it leaves.
fn test_the_code_of_a_page_without_a_next_one_is_not_kept(multiprocess: bool) {
    let tab = Tab::with_kept_pages(multiprocess, 0);
    tab.load("localhost", "/once");
    let bytes = "TestUtils.keptScriptBytes()";
    let there = "typeof long === 'function' ? 1 : 0";
    tab.wait_for_number(there, &|there| there == 1.);
    first_page_seen();
    tab.servo_test
        .servo()
        .network_manager()
        .clear_cache(PageKind::Both);
    tab.wait_for_number(bytes, &|bytes| bytes == 0.);
    // It reads the script again, which leaves a note as at the first time.
    tab.evaluate(
        "{
            const script = document.createElement('script');
            script.src = '/long.js?again';
            document.body.append(script);
        }
        ''",
    );
    tab.wait_for_number(bytes, &|bytes| bytes > 0. && bytes < 0.1 * LONG as f64);
    tab.evaluate("location.href = '/tells?name=next'; ''");
    tab.number("next");
    // Time for the first page to leave.
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(2) {
        let JSValue::Number(now) = tab.evaluate(bytes) else {
            panic!("{bytes} is no number");
        };
        assert!(now < 0.1 * LONG as f64, "{now} bytes are kept");
    }
}

fn test_the_code_of_a_page_without_a_next_one_is_not_kept_in_one_process() {
    if !cfg!(feature = "spidermonkey") {
        test_the_code_of_a_page_without_a_next_one_is_not_kept(false);
    }
}

fn test_the_code_of_a_page_without_a_next_one_is_not_kept_in_several_processes() {
    if !cfg!(feature = "spidermonkey") {
        test_the_code_of_a_page_without_a_next_one_is_not_kept(true);
    }
}
