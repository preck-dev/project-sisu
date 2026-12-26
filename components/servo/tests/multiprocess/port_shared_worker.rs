// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A shared worker keeps receiving when the process of the page that started it has ended.

use std::rc::Rc;
use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{WebView, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};
use crate::multiprocess::process_end::is_running;
use crate::{CONTENT_PROCESS_LIST_VARIABLE, content_processes, spin_for_at_most, wait_for_title};

tests![test_a_shared_workers_port_outlives_the_tab_that_started_it];

const PAGE: &str = r#"<!doctype html><title>starting</title><script>
    const port = new SharedWorker("worker.js").port;
    port.onmessage = event => document.title = event.data;
    port.postMessage("connected");
    </script>"#;

const WORKER: &str = r#"
    onconnect = event => {
        const port = event.ports[0];
        port.onmessage = message => port.postMessage(message.data);
    };
    "#;

fn test_a_shared_workers_port_outlives_the_tab_that_started_it() {
    let list = std::path::PathBuf::from(
        std::env::var(CONTENT_PROCESS_LIST_VARIABLE)
            .expect("The test program should have been started with a list of processes"),
    );
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        opts.hard_fail = false;
        builder.opts(opts)
    });
    let (server, url) = make_server(
        |request: HyperRequest<Incoming>,
         response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let (kind, body) = match request.uri().path() {
                "/worker.js" => ("text/javascript", WORKER),
                _ => ("text/html", PAGE),
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(kind));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    let url = url.url().into_url();
    let open = || -> WebView {
        let tab = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .url(url.clone())
            .delegate(Rc::new(WebViewDelegateImpl::default()))
            .build();
        assert!(
            wait_for_title(&servo_test, &tab, "connected"),
            "got {:?}",
            tab.page_title()
        );
        tab
    };

    let first = open();
    // The process of the first page, and the manager of the shared workers.
    let of_first = content_processes(&list);
    let second = open();
    drop(first);
    let one_ended = || of_first.iter().any(|&process| !is_running(process));
    spin_for_at_most(&servo_test, Duration::from_secs(5), || !one_ended());
    assert!(one_ended(), "the process of the first page did not end");
    // Let the constellation hear that it has ended.
    spin_for_at_most(&servo_test, Duration::from_secs(1), || true);

    evaluate_javascript(
        &servo_test,
        second.clone(),
        "port.postMessage('still there')",
    )
    .expect("The script should run");
    assert!(
        wait_for_title(&servo_test, &second, "still there"),
        "got {:?}",
        second.page_title()
    );
    drop(server);
}
