// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A content process ends by itself when its last page is closed (issue #1210).

use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{WebView, WebViewBuilder};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl};
use crate::multiprocess::process_end::is_running;
use crate::{
    CONTENT_PROCESS_LIST_VARIABLE, content_processes, content_processes_since, spin_for_at_most,
    wait_for_title,
};

tests![
    test_a_process_ends_by_itself_after_frames_made_while_its_page_is_closed,
    test_a_shared_workers_process_ends_when_its_last_page_is_closed,
];

/// Less than the 10 seconds after which the first process ends a process that closed its lifeline
/// (`LifelineTimes::grace`), and than the 30 that one has that was told to end.
const BY_ITSELF: Duration = Duration::from_secs(5);

fn engine() -> ServoTest {
    ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        opts.hard_fail = false;
        builder.opts(opts)
    })
}

fn open(servo_test: &ServoTest, url: Url) -> WebView {
    WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url)
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .build()
}

fn process_list() -> PathBuf {
    PathBuf::from(
        std::env::var(CONTENT_PROCESS_LIST_VARIABLE)
            .expect("The test program should have been started with a list of processes"),
    )
}

/// Wait until none of `processes` is left, which each has to manage by itself.
fn assert_all_end(servo_test: &ServoTest, processes: &[u32]) {
    let start = Instant::now();
    let left = || {
        processes
            .iter()
            .copied()
            .filter(|&process| is_running(process))
            .collect::<Vec<_>>()
    };
    spin_for_at_most(servo_test, BY_ITSELF, || !left().is_empty());
    assert_eq!(left(), Vec::<u32>::new(), "they did not end by themselves");
    println!("{processes:?} were gone after {:?}", start.elapsed());
}

/// The frames that a page makes in `unload`, while its tab is closed, are not known to the
/// constellation, which exits no one of them by itself. The process has to exit all of them: one
/// that is left keeps the JavaScript engine, and the process then waits for ever.
fn test_a_process_ends_by_itself_after_frames_made_while_its_page_is_closed() {
    let list = process_list();
    let servo_test = engine();
    let url = Url::parse(
        "data:text/html,<title>frames</title><body><script>onunload = () => { \
         for (let i = 0; i < 3; i++) document.body.append(document.createElement('iframe')); \
         }</script>",
    )
    .expect("The URL of the page should be valid");
    let tab = open(&servo_test, url);
    assert!(wait_for_title(&servo_test, &tab, "frames"));
    let processes = content_processes(&list);
    assert_eq!(processes.len(), 1, "{processes:?}");
    drop(tab);
    assert_all_end(&servo_test, &processes);
}

/// The process of the manager of an origin's shared workers lasts as long as a page that
/// connected to one of them, and ends by itself after the last one.
fn test_a_shared_workers_process_ends_when_its_last_page_is_closed() {
    let list = process_list();
    let servo_test = engine();
    let (_server, url) = make_server(
        |request: HyperRequest<Incoming>,
         response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            // The worker answers each connection with its number.
            let (kind, body) = match request.uri().path() {
                "/worker.js" => (
                    "text/javascript",
                    "let count = 0; onconnect = e => e.ports[0].postMessage(++count);",
                ),
                _ => (
                    "text/html",
                    "<!DOCTYPE html><script>new SharedWorker('/worker.js').port.onmessage = \
                     e => document.title = 'connection ' + e.data;</script>",
                ),
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(kind));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    let url = url.url().into_url();
    let connect = |expected: &str| {
        let tab = open(&servo_test, url.clone());
        assert!(
            wait_for_title(&servo_test, &tab, expected),
            "expected {expected}, got {:?}",
            tab.page_title()
        );
        tab
    };

    let first = connect("connection 1");
    let second = connect("connection 2");
    // The worker goes on while one of its pages is left.
    drop(first);
    spin_for_at_most(&servo_test, Duration::from_secs(1), || true);
    let third = connect("connection 3");
    let processes = content_processes(&list);
    drop(second);
    drop(third);
    assert_all_end(&servo_test, &processes);

    // A new page gets a new manager, and a new worker.
    let again = connect("connection 1");
    let new = content_processes_since(&list, &processes);
    drop(again);
    assert_all_end(&servo_test, &new);
}
