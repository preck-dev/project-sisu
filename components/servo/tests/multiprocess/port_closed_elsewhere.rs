// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A port that a frame of another process closes no longer counts against the page that made it
//! (#1600): the constellation, which drops the port, tells the maker's record.

use std::rc::Rc;
use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use preck_broker::trail;
use servo::WebViewBuilder;
use servo_config::opts;

use crate::common::{ServoTest, WebViewDelegateImpl};
use crate::{spin_for_at_most, wait_for_title};

tests![test_a_port_closed_by_another_process_is_free_at_its_maker];

/// A frame of another site closes the port that it is sent. The page hears that at the other
/// end, which it keeps.
const PAGE: &str = r#"<!doctype html><title>starting</title>
    <iframe></iframe>
    <script>
    const frame = document.querySelector("iframe");
    const channel = new MessageChannel();
    channel.port2.onclose = () => { document.title = "done"; };
    channel.port2.start();
    frame.onload = () => frame.contentWindow.postMessage("close", "*", [channel.port1]);
    frame.src = location.origin.replace("localhost", "127.0.0.1") + "/frame.html";
    </script>"#;

const FRAME: &str = r#"<!doctype html><script>
    onmessage = event => {
        if (event.data == "close") event.ports[0].close();
    };
    </script>"#;

fn test_a_port_closed_by_another_process_is_free_at_its_maker() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        builder.opts(opts)
    });
    trail::keep();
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
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.url().into_url())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .build();

    assert!(
        wait_for_title(&servo_test, &webview, "done"),
        "got {:?}",
        webview.page_title()
    );
    spin_for_at_most(&servo_test, Duration::from_millis(500), || true);
    assert_eq!(trail::refusals(), Vec::<String>::new());
    // Of the two numbers that the page made, that of the port that the frame closed, while the
    // other was still counted. The other the page disentangles itself.
    let freed = trail::freed_ports();
    assert_eq!(
        freed.iter().map(|(_, left)| *left).collect::<Vec<_>>(),
        [1],
        "{freed:?}"
    );
    drop(server);
}
