// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A port that is sent on before what waited for it has arrived: the global gives the messages back,
//! the first process takes them from it, and none is lost (#1600).

use std::rc::Rc;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::WebViewBuilder;
use servo_config::opts;

use crate::common::{ServoTest, WebViewDelegateImpl};
use crate::wait_for_title;

tests![test_a_port_sent_on_at_once_keeps_its_messages];

/// Each round: the page sends itself one end of a channel, and as soon as it has it, after the
/// task in which the port arrived, sends it on to a worker. Both messages posted to the other end
/// must reach the worker, in order.
const PAGE: &str = r#"<!doctype html><title>starting</title><script>
    const rounds = 50;
    const worker = new Worker("worker.js");
    let done = 0;
    let wrong = 0;
    worker.onmessage = event => {
        if (event.data != "a b") wrong++;
        if (++done == rounds) document.title = "done " + wrong;
        else start();
    };
    onmessage = event => {
        const port = event.ports[0];
        setTimeout(() => worker.postMessage(null, [port]), 0);
    };
    function start() {
        const channel = new MessageChannel();
        channel.port1.postMessage("a");
        postMessage(null, "*", [channel.port2]);
        channel.port1.postMessage("b");
    }
    start();
    </script>"#;

const WORKER: &str = r#"
    onmessage = event => {
        const got = [];
        event.ports[0].onmessage = message => {
            got.push(message.data);
            if (got.length == 2) postMessage(got.join(" "));
        };
    };
    "#;

fn test_a_port_sent_on_at_once_keeps_its_messages() {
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
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.url().into_url())
        .delegate(delegate.clone())
        .build();

    assert!(
        wait_for_title(&servo_test, &webview, "done 0"),
        "got {:?}",
        webview.page_title()
    );
    assert_eq!(delegate.crashes.get(), 0);
    drop(server);
}
