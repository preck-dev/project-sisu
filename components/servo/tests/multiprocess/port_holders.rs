// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Ports that are passed between processes are held by the one that is given them, which may take
//! them and send into what they carry (check 65, #1600).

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

tests![test_ports_that_are_passed_on_are_the_receivers_to_take];

/// The frame is of another site, so of another process. Its port comes with a `postMessage`
/// between windows. The second port waits inside the first while that is on its way, and the
/// third is sent when the frame has it. One goes to a shared worker. The last goes to the frame,
/// which gives it back to the page that made it. Each port is sent into after its receiver has
/// spoken through it: only a receiver that was let take it hears that.
const PAGE: &str = r#"<!doctype html><title>starting</title>
    <iframe></iframe>
    <script>
    const got = [];
    function channel(name) {
        const made = new MessageChannel();
        made.port1.onmessage = event => {
            if (event.data == "here") return made.port1.postMessage(name);
            got.push(name + "-" + event.data);
            if (got.length == 4) document.title = got.sort().join(" ");
        };
        return made.port2;
    }
    const frame = document.querySelector("iframe");
    const other = location.origin.replace("localhost", "127.0.0.1");
    frame.onload = () => {
        const first = new MessageChannel();
        first.port1.onmessage = () => first.port1.postMessage("live", [channel("live")]);
        frame.contentWindow.postMessage(null, "*", [first.port2]);
        first.port1.postMessage("waited", [channel("waited")]);
        const shared = new SharedWorker("shared.js");
        shared.port.postMessage("shared", [channel("shared")]);
        frame.contentWindow.postMessage("back", "*", [channel("back")]);
    };
    onmessage = event => {
        const passed = event.ports[0];
        passed.onmessage = reply => passed.postMessage(reply.data);
        passed.postMessage("here");
    };
    frame.src = other + "/frame.html";
    </script>"#;

const FRAME: &str = r#"<!doctype html><script>
    onmessage = event => {
        const first = event.ports[0];
        if (event.data == "back") return parent.postMessage(null, "*", [first]);
        first.onmessage = message => {
            const passed = message.ports[0];
            passed.onmessage = reply => passed.postMessage(reply.data);
            passed.postMessage("here");
            if (message.data == "waited") first.postMessage("ready");
        };
    };
    </script>"#;

const SHARED: &str = r#"
    onconnect = event => {
        event.ports[0].onmessage = message => {
            const passed = message.ports[0];
            passed.onmessage = reply => passed.postMessage(reply.data);
            passed.postMessage("here");
        };
    };
    "#;

fn test_ports_that_are_passed_on_are_the_receivers_to_take() {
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
                "/shared.js" => ("text/javascript", SHARED),
                "/frame.html" => ("text/html", FRAME),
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
        wait_for_title(
            &servo_test,
            &webview,
            "back-back live-live shared-shared waited-waited"
        ),
        "got {:?}",
        webview.page_title()
    );
    assert_eq!(delegate.crashes.get(), 0);
    drop(server);
}
