// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Workers that ask for animation frames, are ended and make way for others are refused nothing
//! (#1600).

use std::rc::Rc;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use preck_broker::trail;
use servo::WebViewBuilder;
use servo_config::opts;

use crate::common::{ServoTest, WebViewDelegateImpl};
use crate::wait_for_title;

tests![test_workers_with_animation_frames_are_refused_nothing];

/// Three workers, one after the other, each for some frames: one ends itself, the page ends one,
/// and one cancels its request before it asks again.
const PAGE: &str = r#"<!doctype html><title>starting</title><script>
    function run(how) {
        return new Promise(done => {
            const worker = new Worker("worker.js");
            worker.onmessage = () => {
                if (how == "end") worker.terminate();
                done();
            };
            worker.postMessage(how);
        });
    }
    (async () => {
        for (const how of ["close", "end", "cancel"]) await run(how);
        document.title = "done";
    })();
    </script>"#;

const WORKER: &str = r#"
    onmessage = ({ data }) => {
        if (data == "cancel") cancelAnimationFrame(requestAnimationFrame(() => {}));
        let frames = 0;
        requestAnimationFrame(function frame() {
            if (++frames < 3) return requestAnimationFrame(frame);
            postMessage(frames);
            if (data == "close") close();
        });
    };
    "#;

fn test_workers_with_animation_frames_are_refused_nothing() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        builder.opts(opts)
    });
    trail::keep();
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
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.url().into_url())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .build();

    assert!(
        wait_for_title(&servo_test, &webview, "done"),
        "got {:?}",
        webview.page_title()
    );
    assert_eq!(trail::refusals(), Vec::<String>::new());
    drop(server);
}
