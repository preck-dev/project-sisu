// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Issue #2845, from a page: a body that the page streams waits while the server reads none of
//! it. The page is asked for no more than a bounded part of the body, and all of it arrives in the
//! end. What the page has given and the server has not read is all that the first process can hold.

use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

use net::test_util::{SlowUploadServer, Upload};
use servo::{JSValue, Preferences, WebView, WebViewBuilder};
use servo_config::opts;

use super::{ServoTest, WebViewDelegateImpl, evaluate_javascript};

const MIB: u64 = 1 << 20;
/// The body, in chunks of 1 MiB.
const CHUNKS: u64 = 200;
/// More than the sockets, hyper and one waiting piece hold together, and far less than the body.
const MOST_TAKEN: u64 = 48;
/// The time limit of a stalled body, which a server that reads nothing must not run into. Not
/// much shorter: on a loaded Windows runner a page that goes on ran into 4 seconds.
const STALL_LIMIT: Duration = Duration::from_secs(10);
/// The page is asked for nothing for this long before the server reads.
const QUIET: Duration = Duration::from_secs(12);
const WAIT: Duration = Duration::from_secs(120);

fn number(servo_test: &ServoTest, webview: &WebView, expression: &str) -> u64 {
    match evaluate_javascript(servo_test, webview.clone(), expression) {
        Ok(JSValue::Number(number)) => number as u64,
        other => panic!("{expression}: {other:?}"),
    }
}

fn browser(multiprocess: bool, stall_limit: Duration) -> ServoTest {
    ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        opts.hard_fail = false;
        // The certificate of the tests.
        opts.ignore_certificate_errors = true;
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.network_request_body_timeout = stall_limit.as_secs();
        builder.opts(opts).preferences(preferences)
    })
}

fn open(servo_test: &ServoTest, server: &SlowUploadServer) -> WebView {
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(server.url.clone().into_url())
        .build();
    servo_test.spin(move || !delegate.url_changed.get());
    webview
}

/// Starts the script of a page.
fn run(servo_test: &ServoTest, webview: &WebView, script: String) {
    assert_eq!(
        evaluate_javascript(servo_test, webview.clone(), script),
        Ok(JSValue::Boolean(true))
    );
}

pub fn upload_to_a_slow_server(multiprocess: bool, http2: bool) {
    let servo_test = browser(multiprocess, STALL_LIMIT);
    let server = SlowUploadServer::new(http2);
    let webview = open(&servo_test, &server);

    let script = format!(
        "window.pulled = 0; window.outcome = 'waiting'; \
         const body = new ReadableStream({{ \
             pull(stream) {{ \
                 if (pulled === {CHUNKS}) {{ stream.close(); return; }} \
                 stream.enqueue(new Uint8Array({MIB}).fill(pulled % 251)); \
                 pulled++; \
             }} \
         }}, {{ highWaterMark: 0 }}); \
         fetch('/upload', {{ method: 'POST', body, duplex: 'half' }}) \
             .then(answer => answer.text()) \
             .then(text => {{ outcome = text; }}, error => {{ outcome = error.name; }}); \
         true"
    );
    run(&servo_test, &webview, script);

    let start = Instant::now();
    let mut pulled = 0;
    let mut since = Instant::now();
    while pulled == 0 || since.elapsed() < QUIET {
        let now = number(&servo_test, &webview, "pulled");
        if now != pulled {
            (pulled, since) = (now, Instant::now());
        }
        assert!(
            pulled <= MOST_TAKEN,
            "{pulled} MiB were taken from the page, and the server has read nothing"
        );
        assert!(start.elapsed() < WAIT, "the page is asked for nothing");
        thread::sleep(Duration::from_millis(50));
    }

    server.release();
    let start = Instant::now();
    loop {
        let said = evaluate_javascript(&servo_test, webview.clone(), "outcome");
        if said != Ok(JSValue::String("waiting".into())) {
            assert_eq!(said, Ok(JSValue::String("taken".into())));
            break;
        }
        assert!(start.elapsed() < WAIT, "the upload does not end");
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        server.uploads.recv_timeout(WAIT),
        Ok(Upload {
            bytes: CHUNKS * MIB,
            in_order: true,
            http2,
        })
    );
}

/// Many uploads at once over HTTP/2, to a server that gives them large windows and reads
/// nothing. What the connection holds of them counts: the pieces of 256 KiB that are taken from
/// the page stay within the room of its tab.
pub fn uploads_to_a_server_that_reads_nothing() {
    const UPLOADS: u64 = 96;
    const PIECES: u64 = 8;
    /// The 128 pieces of a tab, and what the sockets hold. Without the count of what the
    /// connection holds, each upload has about 5 pieces taken: about 480 in all.
    const MOST: u64 = 220;

    // Longer than the test waits, so no body is ended for being slow (issue #2937). The page
    // answers the asks for its pieces one after the other, and an ask's time runs while it waits
    // behind the others: on a loaded Windows runner the last one of these waited more than
    // `STALL_LIMIT`. The browser's own limit is 300 seconds.
    let servo_test = browser(false, WAIT * 3);
    let server = SlowUploadServer::with_wide_windows();
    let webview = open(&servo_test, &server);
    server.stop_reading();
    let script = format!(
        "window.pulled = 0; window.taken = 0; window.failed = ''; \
         for (let upload = 0; upload < {UPLOADS}; upload++) {{ \
             let next = 0; \
             const body = new ReadableStream({{ \
                 pull(stream) {{ \
                     if (next === {PIECES}) {{ stream.close(); return; }} \
                     stream.enqueue(new Uint8Array({MIB} / 4).fill(next >> 2)); \
                     next++; pulled++; \
                 }} \
             }}, {{ highWaterMark: 0 }}); \
             fetch('/upload', {{ method: 'POST', body, duplex: 'half' }}) \
                 .then(answer => answer.text()) \
                 .then(text => {{ taken++; }}, error => {{ failed = error.name; }}); \
         }} \
         true"
    );
    run(&servo_test, &webview, script);

    let start = Instant::now();
    let mut pulled = 0;
    let mut since = Instant::now();
    // More than one piece for each upload: the connection has taken some.
    while pulled <= UPLOADS || since.elapsed() < QUIET {
        let now = number(&servo_test, &webview, "pulled");
        if now != pulled {
            (pulled, since) = (now, Instant::now());
        }
        assert!(pulled <= MOST, "{pulled} pieces were taken from the page");
        assert!(
            start.elapsed() < WAIT,
            "{pulled} pieces were taken from the page"
        );
        thread::sleep(Duration::from_millis(50));
    }

    server.release();
    let start = Instant::now();
    while number(&servo_test, &webview, "taken") < UPLOADS {
        assert_eq!(
            evaluate_javascript(&servo_test, webview.clone(), "failed"),
            Ok(JSValue::String(String::new()))
        );
        assert!(start.elapsed() < WAIT, "the uploads do not end");
        thread::sleep(Duration::from_millis(50));
    }
    for _ in 0..UPLOADS {
        assert_eq!(
            server.uploads.recv_timeout(WAIT),
            Ok(Upload {
                bytes: PIECES * MIB / 4,
                in_order: true,
                http2: true,
            })
        );
    }
}

/// Two tabs of one process. The first has more streamed uploads whose pieces do not come than its
/// share of the room: the second one's upload goes on all the same.
pub fn a_silent_tab_holds_up_no_other() {
    /// More than all the places of a process, so that without the share of a tab this one takes
    /// them all.
    const SILENT: u64 = 300;
    /// The tab's own place and its 128 of the shared ones.
    const ASKED: u64 = 129;

    // Longer than the test waits: the silent bodies do not end.
    let servo_test = browser(false, WAIT * 3);
    let first_server = SlowUploadServer::new(true);
    let first = open(&servo_test, &first_server);
    let script = format!(
        "window.pulled = 0; \
         for (let upload = 0; upload < {SILENT}; upload++) {{ \
             const body = new ReadableStream({{ \
                 pull() {{ pulled++; return new Promise(() => {{}}); }} \
             }}, {{ highWaterMark: 0 }}); \
             fetch('/upload', {{ method: 'POST', body, duplex: 'half' }}).catch(() => {{}}); \
         }} \
         true"
    );
    run(&servo_test, &first, script);
    let start = Instant::now();
    while number(&servo_test, &first, "pulled") < ASKED {
        assert!(start.elapsed() < WAIT, "the first tab is not asked");
        thread::sleep(Duration::from_millis(50));
    }

    let second_server = SlowUploadServer::new(false);
    second_server.release();
    let second = open(&servo_test, &second_server);
    // One upload that says nothing takes the second tab's own place: the next one needs a
    // shared one.
    let script = "window.outcome = 'waiting'; window.asked = false; \
         const silent = new ReadableStream({ \
             pull() { asked = true; return new Promise(() => {}); } \
         }, { highWaterMark: 0 }); \
         fetch('/upload', { method: 'POST', body: silent, duplex: 'half' }).catch(() => {}); \
         true";
    run(&servo_test, &second, script.to_owned());
    let start = Instant::now();
    while evaluate_javascript(&servo_test, second.clone(), "asked") != Ok(JSValue::Boolean(true)) {
        assert!(start.elapsed() < WAIT, "the second tab is not asked");
        thread::sleep(Duration::from_millis(50));
    }
    let script = "const body = new ReadableStream({ \
             start(stream) { stream.enqueue(new Uint8Array(1)); stream.close(); } \
         }); \
         fetch('/upload', { method: 'POST', body, duplex: 'half' }) \
             .then(answer => answer.text()) \
             .then(text => { outcome = text; }, error => { outcome = error.name; }); \
         true";
    run(&servo_test, &second, script.to_owned());
    // Well within the time after which the first tab's silent bodies would end.
    let start = Instant::now();
    loop {
        let said = evaluate_javascript(&servo_test, second.clone(), "outcome");
        if said != Ok(JSValue::String("waiting".into())) {
            assert_eq!(said, Ok(JSValue::String("taken".into())));
            break;
        }
        assert!(start.elapsed() < WAIT, "the second tab is held up");
        thread::sleep(Duration::from_millis(50));
    }
}
