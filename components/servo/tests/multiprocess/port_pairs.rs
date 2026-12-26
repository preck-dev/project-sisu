// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a page says about a port that it has sent on: it may still have something to post to the
//! other end, and `close()` on what it has left ends nothing (check 65, #1600).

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

tests![
    test_a_port_sent_on_is_not_ended_by_its_old_object,
    test_a_frame_posts_and_sends_its_port_on_in_one_task,
];

/// The frame is of another site. The first port goes to it, and then the page closes what it has
/// left of it. The second goes to it, and the frame posts through it and gives it back in the
/// same task: what was posted goes out after the port has. The page then closes the object that
/// it sent off, which must not end the port that came back under the same number.
const PAGE: &str = r#"<!doctype html><title>starting</title>
    <iframe></iframe>
    <script>
    const got = [];
    function say(word) {
        got.push(word);
        if (got.length == 3) document.title = got.sort().join(" ");
    }
    const frame = document.querySelector("iframe");
    const other = location.origin.replace("localhost", "127.0.0.1");
    const closed = new MessageChannel();
    const returned = new MessageChannel();
    closed.port1.onmessage = event => say(event.data);
    returned.port1.onmessage = event => say(event.data);
    frame.onload = () => {
        frame.contentWindow.postMessage("closed", "*", [closed.port2]);
        closed.port2.close();
        closed.port1.postMessage("alive");
        frame.contentWindow.postMessage("returned", "*", [returned.port2]);
    };
    onmessage = event => {
        const back = event.ports[0];
        back.onmessage = message => say(message.data);
        returned.port2.close();
        returned.port1.postMessage("again");
    };
    frame.src = other + "/frame.html";
    </script>"#;

const FRAME: &str = r#"<!doctype html><script>
    onmessage = event => {
        const port = event.ports[0];
        if (event.data == "closed") {
            port.onmessage = message => port.postMessage(message.data);
            return;
        }
        port.postMessage("last");
        parent.postMessage(null, "*", [port]);
    };
    </script>"#;

fn run(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(move |builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        opts.hard_fail = false;
        builder.opts(opts)
    });
    let (server, url) = make_server(
        |request: HyperRequest<Incoming>,
         response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let body = match request.uri().path() {
                "/frame.html" => FRAME,
                _ => PAGE,
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.url().into_url())
        .delegate(delegate.clone())
        .build();

    assert!(
        wait_for_title(&servo_test, &webview, "again alive last"),
        "got {:?}",
        webview.page_title()
    );
    assert_eq!(delegate.crashes.get(), 0);
    drop(server);
}

fn test_a_port_sent_on_is_not_ended_by_its_old_object() {
    run(false);
}

fn test_a_frame_posts_and_sends_its_port_on_in_one_task() {
    run(true);
}
