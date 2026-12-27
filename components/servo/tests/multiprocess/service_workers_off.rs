// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The first process starts no service worker while they are switched off (check 62).

use std::io::Read;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::WebViewBuilder;
use servo_config::{opts, prefs};

use crate::common::ServoTest;
use crate::{CONTENT_PROCESS_LIST_VARIABLE, content_processes, spin_for_at_most, wait_for_title};

tests![test_no_service_worker_is_started_while_they_are_off];

/// Set in the programs that the test starts: whether service workers are on in the first process.
const SERVICE_WORKERS_VARIABLE: &str = "SERVO_TEST_SERVICE_WORKERS";

const TEST: &str = "test_no_service_worker_is_started_while_they_are_off";

/// The refusals are written to standard error, so each of the two runs is a program of its own.
/// The run with service workers on shows that the page does start one when it may.
fn test_no_service_worker_is_started_while_they_are_off() {
    if let Ok(service_workers) = std::env::var(SERVICE_WORKERS_VARIABLE) {
        return register_a_service_worker(service_workers == "on");
    }

    for service_workers in ["on", "off"] {
        let mut errors = tempfile::NamedTempFile::new().expect("A file for the standard error");
        let program = std::env::current_exe().expect("The test program should know its path");
        let status = Command::new(program)
            .arg(TEST)
            .env(SERVICE_WORKERS_VARIABLE, service_workers)
            .stderr(errors.reopen().expect("The file should open again"))
            .status()
            .expect("The test program should be able to start itself");
        let mut written = Vec::new();
        errors
            .read_to_end(&mut written)
            .expect("The standard error should be readable");
        let written = String::from_utf8_lossy(&written);
        eprintln!("{written}");
        assert!(
            status.success(),
            "The test failed ({service_workers}): {status}"
        );
        assert_eq!(
            written.contains("refused script-to-constellation::ServiceWorkerAlgorithm"),
            service_workers == "off",
            "Refused and counted with service workers off, and only then ({service_workers})"
        );
    }
}

/// A page registers a service worker. Its process has them on, whatever the first process has.
fn register_a_service_worker(on: bool) {
    let list = PathBuf::from(
        std::env::var(CONTENT_PROCESS_LIST_VARIABLE)
            .expect("The test program should have been started with a list of content processes"),
    );
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        let mut preferences = prefs::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_servo_helpers_enabled = true;
        // Without it there is no storage key, and `register` rejects before it asks.
        preferences.dom_indexeddb_enabled = true;
        preferences.dom_serviceworker_enabled = on;
        builder.opts(opts).preferences(preferences)
    });
    let asked_for_the_script = Arc::new(AtomicBool::new(false));
    let asked = asked_for_the_script.clone();
    // After Servo: a server that is made first starts the async runtime, which Servo then cannot.
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let (content_type, body) = match request.uri().path() {
                // The frame is made after the call, so that it has `navigator.serviceWorker`.
                "/top" => (
                    "text/html",
                    "<body><script>ServoTestUtils.turnOnServiceWorkersHere();\
                     const frame = document.createElement('iframe');\
                     frame.src = '/frame';\
                     document.body.append(frame);</script>",
                ),
                "/frame" => (
                    "text/html",
                    "<script>navigator.serviceWorker.register('/worker.js');\
                     parent.document.title = 'asked';</script>",
                ),
                "/worker.js" => {
                    asked.store(true, Ordering::SeqCst);
                    ("text/javascript", "")
                },
                _ => ("text/html", ""),
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );

    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.as_url().join("/top").expect("an address"))
        .build();
    assert!(wait_for_title(&servo_test, &webview, "asked"));

    // With them off there is nothing to wait for: give a worker the time to start.
    let limit = Duration::from_secs(if on { 30 } else { 5 });
    spin_for_at_most(&servo_test, limit, || {
        !asked_for_the_script.load(Ordering::SeqCst)
    });
    assert_eq!(asked_for_the_script.load(Ordering::SeqCst), on);
    // The page's process, and with them on the process of the origin's service workers.
    assert_eq!(content_processes(&list).len(), if on { 2 } else { 1 });

    let _ = server.close();
}
