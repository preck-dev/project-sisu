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
/// The time limit of a stalled body, which a server that reads nothing must not run into.
const STALL_LIMIT: Duration = Duration::from_secs(4);
/// The page is asked for nothing for this long before the server reads.
const QUIET: Duration = Duration::from_secs(6);
const WAIT: Duration = Duration::from_secs(120);

fn number(servo_test: &ServoTest, webview: &WebView, expression: &str) -> u64 {
    match evaluate_javascript(servo_test, webview.clone(), expression) {
        Ok(JSValue::Number(number)) => number as u64,
        other => panic!("{expression}: {other:?}"),
    }
}

pub fn upload_to_a_slow_server(multiprocess: bool, http2: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        opts.hard_fail = false;
        // The certificate of the tests.
        opts.ignore_certificate_errors = true;
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.network_request_body_timeout = STALL_LIMIT.as_secs();
        builder.opts(opts).preferences(preferences)
    });
    let server = SlowUploadServer::new(http2);
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(server.url.clone().into_url())
        .build();
    servo_test.spin(move || !delegate.url_changed.get());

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
    assert_eq!(
        evaluate_javascript(&servo_test, webview.clone(), script),
        Ok(JSValue::Boolean(true))
    );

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
