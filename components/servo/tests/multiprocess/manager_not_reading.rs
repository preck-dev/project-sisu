// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The constellation does not wait for the process of a worker manager to read its channel
//! (issue #2108). The manager is stopped, is sent more than its socket holds, and the page that
//! asked must still get what only the constellation can give it.

// Only the signal that stops a process is needed, and Windows has none.
#![cfg(target_os = "linux")]

use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{Preferences, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};
use crate::{CONTENT_PROCESS_LIST_VARIABLE, content_processes, kill, wait_for_title};

tests![
    test_a_shared_worker_manager_that_does_not_read_stops_nothing_else,
    test_a_service_worker_manager_that_does_not_read_stops_nothing_else,
];

/// A frame is loaded with the constellation's help, and what the page asked for before reaches
/// the constellation before it.
const PAGE: &str = r#"<!doctype html><title>ready</title><script>
    function loadAFrame() {
        const frame = document.createElement("iframe");
        frame.src = "frame.html";
        frame.onload = () => document.title = "the frame loaded";
        document.body.append(frame);
    }
    </script><body></body>"#;

const WORKER: &str = r#"
    onconnect = event => event.ports[0].postMessage("connected");
    "#;

fn test_a_shared_worker_manager_that_does_not_read_stops_nothing_else() {
    a_manager_that_does_not_read_stops_nothing_else(
        r#"new SharedWorker("worker.js").port.onmessage =
               event => document.title = event.data;"#,
        "connected",
        // Each is a connection for the manager, with descriptors in it.
        r#"for (let i = 0; i < 1000; i++) { new SharedWorker("worker.js"); }"#,
    );
}

fn test_a_service_worker_manager_that_does_not_read_stops_nothing_else() {
    a_manager_that_does_not_read_stops_nothing_else(
        r#"navigator.serviceWorker.getRegistration().then(
               () => document.title = "answered");"#,
        "answered",
        // Each is a question for the manager, with a sender for its answer.
        r#"for (let i = 0; i < 2000; i++) { navigator.serviceWorker.getRegistration(); }"#,
    );
}

/// A stopped process, which is ended when this is dropped.
struct Stopped(u32);

impl Stopped {
    fn new(process: u32) -> Stopped {
        let status = Command::new("kill")
            .args(["-STOP", &process.to_string()])
            .status();
        assert!(
            status.is_ok_and(|status| status.success()),
            "Could not stop process {process}"
        );
        Stopped(process)
    }
}

impl Drop for Stopped {
    fn drop(&mut self) {
        kill(self.0);
    }
}

/// `start` makes a manager, which answers with the title `started`; `flood` sends it more.
fn a_manager_that_does_not_read_stops_nothing_else(start: &str, started: &str, flood: &str) {
    let list = PathBuf::from(
        std::env::var(CONTENT_PROCESS_LIST_VARIABLE)
            .expect("The test program should have been started with a list of processes"),
    );
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        opts.hard_fail = false;
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        // Without it there is no storage key, and the page cannot ask for a service worker.
        preferences.dom_indexeddb_enabled = true;
        preferences.dom_serviceworker_enabled = true;
        builder.opts(opts).preferences(preferences)
    });
    let (server, url) = make_server(
        |request: HyperRequest<Incoming>,
         response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let (kind, body) = match request.uri().path() {
                "/worker.js" => ("text/javascript", WORKER),
                "/frame.html" => ("text/html", ""),
                _ => ("text/html", PAGE),
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(kind));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    let tab = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.url().into_url())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .build();
    assert!(wait_for_title(&servo_test, &tab, "ready"));
    let before = content_processes(&list);

    evaluate_javascript(&servo_test, tab.clone(), start).expect("The script should run");
    assert!(
        wait_for_title(&servo_test, &tab, started),
        "got {:?}",
        tab.page_title()
    );
    let manager: Vec<u32> = content_processes(&list)
        .into_iter()
        .filter(|process| !before.contains(process))
        .collect();
    assert_eq!(manager.len(), 1, "one new process, the manager's");
    let stopped = Stopped::new(manager[0]);

    evaluate_javascript(&servo_test, tab.clone(), flood).expect("The script should run");
    evaluate_javascript(&servo_test, tab.clone(), "loadAFrame()").expect("The script should run");
    assert!(
        wait_for_title(&servo_test, &tab, "the frame loaded"),
        "got {:?}",
        tab.page_title()
    );
    drop(stopped);
    drop(server);
}
