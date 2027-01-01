// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Issue #2590: a page that starts 1,500 requests with a body at once. Only some are under way,
//! and one that waits for its turn must hold no descriptors for its body: a content process has
//! at most 4,096 on Linux.

use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue, LOCATION};
use http_body_util::BodyExt;
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse, StatusCode};
use net::test_util::{make_body, make_server};
use servo::{JSValue, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, evaluate_javascript};

tests![test_multiprocess_a_page_posts_1500_bodies_at_once];

/// Every request is answered with its own body. One kind in ten is redirected first, so that the
/// body is asked for again; the others cover the other places that a body comes from.
const PAGE: &str = r#"<!doctype html><title>loading</title><body><script>
    const answered = [], failed = [];
    function send(i) {
        const body = i + ":" + "y".repeat(200);
        const init = { method: "POST", body };
        switch (i % 10) {
            case 1: return [body, fetch("/moved?" + i, init)];
            case 2: init.body = new Blob([body]); break;
            case 3:
                init.body = new ReadableStream({
                    start(controller) {
                        controller.enqueue(new TextEncoder().encode(body));
                        controller.close();
                    }
                });
                init.duplex = "half";
                break;
            case 4: {
                const request = new Request("/echo?" + i, init);
                return [body + body, Promise.all([fetch(request.clone()), fetch(request)])];
            }
            case 5:
                // 15 of these: the bodies of `keepalive` requests may hold 64 KiB at once.
                if (i % 100 == 5) init.keepalive = true;
                break;
        }
        return [body, fetch("/echo?" + i, init)];
    }
    const all = [];
    for (let i = 0; i < 1500; i++) {
        const [expected, sent] = send(i);
        all.push(Promise.resolve(sent)
            .then(responses => Promise.all([responses].flat().map(r => r.text())))
            .then(texts => {
                if (texts.join("") !== expected) throw new Error("another body: " + texts);
                answered.push(i);
            })
            .catch(error => failed.push(i + " " + error)));
    }
    Promise.all(all).then(() => document.title = "done");
    </script>"#;

fn test_multiprocess_a_page_posts_1500_bodies_at_once() {
    // A quarter of what a content process may have on Linux (`preck-process`), so that a
    // waiting request that holds even one descriptor is too many.
    // SAFETY: each test runs in a program of its own, which has no other thread yet.
    #[expect(unsafe_code)]
    unsafe {
        std::env::set_var("PRECK_CHILD_DESCRIPTOR_LIMIT", "1024")
    };
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        builder.opts(opts)
    });
    servo_test.set_deadline(Duration::from_secs(90));

    let handler =
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            match request.uri().path() {
                "/echo" => *response.body_mut() = request.into_body().boxed(),
                "/moved" => {
                    *response.status_mut() = StatusCode::TEMPORARY_REDIRECT;
                    let there = format!("/echo?{}", request.uri().query().unwrap_or_default());
                    response.headers_mut().insert(
                        LOCATION,
                        HeaderValue::from_str(&there).expect("a header value"),
                    );
                },
                _ => {
                    response
                        .headers_mut()
                        .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
                    *response.body_mut() = make_body(PAGE.as_bytes().to_vec());
                },
            }
        };
    let (server, url) = make_server(handler);
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.as_url().clone())
        .build();

    let title = || evaluate_javascript(&servo_test, webview.clone(), "document.title");
    servo_test.spin_for(
        || "every request to be over".to_owned(),
        || title() != Ok(JSValue::String("done".into())),
    );
    assert_eq!(
        evaluate_javascript(
            &servo_test,
            webview.clone(),
            "`${answered.length} answered, ${failed.length} failed: ${failed.slice(0, 3)}`",
        ),
        Ok(JSValue::String("1500 answered, 0 failed: ".into()))
    );
    server.close();
}
