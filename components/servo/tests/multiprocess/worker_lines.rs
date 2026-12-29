// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the first process writes about a page's workers names no address (issue #2018).

use std::io::Read;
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
use crate::{spin_for_at_most, wait_for_title};

tests![test_the_lines_about_workers_name_no_address];

/// Set in the program that the test starts.
const CHILD_VARIABLE: &str = "SERVO_TEST_WORKER_LINES";

const TEST: &str = "test_the_lines_about_workers_name_no_address";

/// The lines are written to standard error, so the workers run in a program of its own.
fn test_the_lines_about_workers_name_no_address() {
    if std::env::var_os(CHILD_VARIABLE).is_some() {
        return start_the_workers();
    }

    let mut errors = tempfile::NamedTempFile::new().expect("A file for the standard error");
    let program = std::env::current_exe().expect("The test program should know its path");
    let status = Command::new(program)
        .arg(TEST)
        .env(CHILD_VARIABLE, "1")
        .env_remove("PRECK_BROKER_ADDRESSES")
        .stderr(errors.reopen().expect("The file should open again"))
        .status()
        .expect("The test program should be able to start itself");
    let mut written = Vec::new();
    errors
        .read_to_end(&mut written)
        .expect("The standard error should be readable");
    let written = String::from_utf8_lossy(&written);
    eprintln!("{written}");
    assert!(status.success(), "The test failed: {status}");

    let lines: Vec<&str> = written
        .lines()
        .filter(|line| line.starts_with("preck-broker: "))
        .collect();
    for manager in ["SharedWorkerManager", "ServiceWorkerManager"] {
        let start = format!("preck-broker: content process {manager}: first message passed on ");
        assert!(
            lines.iter().any(|line| line.starts_with(&start)),
            "No line of the {manager}: {lines:?}"
        );
    }
    for host in ["localhost", "127.0.0.1"] {
        assert!(!lines.iter().any(|line| line.contains(host)), "{lines:?}");
    }
}

/// A page starts a shared worker and a service worker. The service worker asks for a system font,
/// which is a message on a channel of its manager.
fn start_the_workers() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        let mut preferences = prefs::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_serviceworker_enabled = true;
        preferences.dom_fontface_enabled = true;
        // Without it there is no storage key, and `register` rejects before it asks.
        preferences.dom_indexeddb_enabled = true;
        builder.opts(opts).preferences(preferences)
    });
    let asked_for_the_script = Arc::new(AtomicBool::new(false));
    let asked = asked_for_the_script.clone();
    // After Servo: a server that is made first starts the async runtime, which Servo then cannot.
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let (content_type, body) = match request.uri().path() {
                "/page" => (
                    "text/html",
                    "<script>navigator.serviceWorker.register('/service.js');\
                     new SharedWorker('/shared.js').port.onmessage = \
                     () => { document.title = 'answered'; };</script>",
                ),
                "/shared.js" => (
                    "text/javascript",
                    "onconnect = event => event.ports[0].postMessage('here');",
                ),
                "/service.js" => {
                    asked.store(true, Ordering::SeqCst);
                    (
                        "text/javascript",
                        "new FontFace('test', 'local(DejaVu Sans)').load().catch(() => {});",
                    )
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
        .url(url.as_url().join("/page").expect("an address"))
        .build();
    assert!(wait_for_title(&servo_test, &webview, "answered"));
    spin_for_at_most(&servo_test, Duration::from_secs(30), || {
        !asked_for_the_script.load(Ordering::SeqCst)
    });
    assert!(asked_for_the_script.load(Ordering::SeqCst));
    // Nothing tells the page that the service worker has run.
    spin_for_at_most(&servo_test, Duration::from_secs(15), || true);

    let _ = server.close();
}
