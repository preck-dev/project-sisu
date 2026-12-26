// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `performance.timing` has the times of the document's request, as the
//! `PerformanceNavigationTiming` entry has them, and the page around a frame of another origin
//! is told no more than before, and nothing of a load that the frame started itself (#2008).

use std::rc::Rc;

use http::header::{CACHE_CONTROL, CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{JSValue, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};
use crate::wait_for_title;

tests![test_performance_timing_has_the_times_of_the_request];

/// `FRAME` stands for the frame's address. The second frame is made when the first one has
/// loaded, so that its answer is the one in the HTTP cache.
const PAGE: &str = r#"<!doctype html><title>starting</title><script>
    window.early = performance.timing.toJSON();
    window.frameTimes = [];
    const addFrame = () => {
        const frame = document.createElement("iframe");
        frame.src = "FRAME";
        document.body.append(frame);
    };
    onmessage = event => {
        if (event.data == "again") {
            setTimeout(() => document.title = "ready", 100);
            return;
        }
        frameTimes.push(event.data);
        if (frameTimes.length == 1) {
            addFrame();
        } else {
            // The first frame follows a link to its own origin.
            frames[0].postMessage("follow", "*");
        }
    };
    onload = () => setTimeout(addFrame, 0);
    </script><body>PADDING"#;

const FRAME: &str = r#"<!doctype html><a href="?again">again</a><script>
    onload = () => setTimeout(() => parent.postMessage(
        location.search ? "again" : performance.timing.toJSON(), "*"), 0);
    onmessage = () => document.querySelector("a").click();
    </script>"#;

/// Problems with the times, one string for each; empty when all is well.
const CHECK: &str = r#"(() => {
    const problems = [];
    const order = [
        "navigationStart", "fetchStart", "domainLookupStart", "domainLookupEnd",
        "connectStart", "connectEnd", "requestStart", "responseStart", "responseEnd",
    ];
    const check = (name, timing) => {
        for (let i = 1; i < order.length; i++) {
            if (!(timing[order[i]] > 0 && timing[order[i]] >= timing[order[i - 1]])) {
                problems.push(`${name}: ${order[i]} ${JSON.stringify(timing)}`);
            }
        }
        if (timing.secureConnectionStart !== 0) {
            problems.push(`${name}: secureConnectionStart without TLS`);
        }
    };
    check("page", performance.timing);
    frameTimes.forEach((timing, i) => check(`frame ${i}`, timing));

    // The head of the answer was there when the first script ran.
    for (const name of order.slice(1, -1)) {
        if (early[name] !== performance.timing[name]) {
            problems.push(`while parsing: ${name} was ${early[name]}`);
        }
    }

    const entry = performance.getEntriesByType("navigation")[0];
    for (const name of order.slice(1)) {
        const since = performance.timing[name] - performance.timing.navigationStart;
        if (Math.abs(since - entry[name]) > 2) {
            problems.push(`the entry: ${name} is ${entry[name]}, not ${since}`);
        }
    }

    const frames = performance.getEntriesByType("resource")
        .filter(entry => entry.initiatorType == "iframe");
    // One for each frame the page made, none for the link that the first one followed.
    if (frames.length != 2) {
        problems.push(`entries for frames: ${frames.map(frame => frame.name)}`);
    }
    for (const frame of frames) {
        for (const name of [
            "domainLookupStart", "domainLookupEnd", "connectStart", "connectEnd",
            "requestStart", "responseStart",
        ]) {
            if (frame[name] !== 0) {
                problems.push(`the page around the frame was told ${name}`);
            }
        }
    }
    return problems.join("\n");
})()"#;

fn test_performance_timing_has_the_times_of_the_request() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        opts.hard_fail = false;
        builder.opts(opts)
    });
    // Another port is another origin, of the same site.
    let (frame_server, frame_url) = make_server(
        |_: HyperRequest<Incoming>, response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let headers = response.headers_mut();
            headers.insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            headers.insert(CACHE_CONTROL, HeaderValue::from_static("max-age=600"));
            *response.body_mut() = make_body(FRAME.as_bytes().to_vec());
        },
    );
    // The document is made, and its first script runs, before the answer has ended only when
    // there is more of it than is sniffed for the content type (1445 bytes).
    let page = PAGE
        .replace("FRAME", frame_url.url().as_str())
        .replace("PADDING", &"<br>".repeat(500));
    let (server, url) = make_server(
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(page.clone().into_bytes());
        },
    );

    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.url().into_url())
        .delegate(delegate.clone())
        .build();
    assert!(wait_for_title(&servo_test, &webview, "ready"));

    let problems = evaluate_javascript(&servo_test, webview.clone(), CHECK);
    assert_eq!(problems, Ok(JSValue::String(String::new())));

    assert_eq!(delegate.crashes.get(), 0);
    drop(server);
    drop(frame_server);
}
