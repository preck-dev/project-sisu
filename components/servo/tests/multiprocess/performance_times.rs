// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `performance.timing` and `performance.timeOrigin` give times since 1970, of a page and of
//! a worker, and nothing says how long the machine has been on (#2006).

use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{JSValue, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};
use crate::wait_for_title;

tests![test_the_times_of_a_page_are_times_since_1970];

const PAGE: &str = r#"<!doctype html><title>starting</title><script>
    onload = () => {
        const worker = new Worker("worker.js");
        worker.onmessage = event => {
            window.workerTimes = event.data;
            document.title = "ready";
        };
    };
    </script>"#;

const WORKER: &str = r#"
    postMessage([performance.timeOrigin, performance.now(), Date.now()]);
    "#;

/// Every member of `performance.timing`, then `timeOrigin`, `now()` and `Date.now()`, of the
/// page and of its worker.
const TIMES: &str = r#"({
    ...performance.timing.toJSON(),
    timeOrigin: performance.timeOrigin,
    now: performance.now(),
    dateNow: Date.now(),
    workerTimeOrigin: workerTimes[0],
    workerNow: workerTimes[1],
    workerDateNow: workerTimes[2],
})"#;

/// How far apart two readings of the clocks may be, in milliseconds.
const SLACK: f64 = 100.;

fn unix_millis() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as f64
}

fn test_the_times_of_a_page_are_times_since_1970() {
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
    let before = unix_millis();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.url().into_url())
        .delegate(delegate.clone())
        .build();
    assert!(wait_for_title(&servo_test, &webview, "ready"));

    let Ok(JSValue::Object(times)) = evaluate_javascript(&servo_test, webview.clone(), TIMES)
    else {
        panic!("the page gave no times");
    };
    let after = unix_millis();
    let json = format!("{:?}", times.iter().collect::<BTreeMap<_, _>>());
    println!("the times, between {before} and {after}: {json}");
    let time = |name: &str| match times[name] {
        JSValue::Number(value) => value,
        ref other => panic!("{name} is {other:?}"),
    };

    let start = time("navigationStart");
    assert!(start >= before - SLACK && start <= after, "{json}");
    // The same instant; `navigationStart` is in whole milliseconds.
    assert!((start - time("timeOrigin")).abs() <= 2., "{json}");
    let members: Vec<&String> = times
        .keys()
        .filter(|name| {
            !["timeOrigin", "now", "dateNow"].contains(&name.as_str()) &&
                !name.starts_with("worker")
        })
        .collect();
    assert_eq!(members.len(), 21, "{json}");
    for name in members {
        let value = time(name);
        assert!(
            value == 0. || (value >= start && value <= time("dateNow")),
            "{name} in {json}"
        );
    }
    // These have happened.
    for name in [
        "domLoading",
        "domInteractive",
        "domContentLoadedEventStart",
        "domContentLoadedEventEnd",
        "domComplete",
        "loadEventStart",
        "loadEventEnd",
    ] {
        assert!(time(name) >= start, "{name} in {json}");
    }

    for (origin, now, date_now) in [
        ("timeOrigin", "now", "dateNow"),
        ("workerTimeOrigin", "workerNow", "workerDateNow"),
    ] {
        assert!(
            time(origin) >= before - SLACK && time(origin) <= after,
            "{origin} in {json}"
        );
        assert!(
            (time(origin) + time(now) - time(date_now)).abs() <= SLACK,
            "{now} in {json}"
        );
        assert!(
            time(now) >= 0. && time(now) <= after - before + SLACK,
            "{now} in {json}"
        );
    }

    assert_eq!(delegate.crashes.get(), 0);
    drop(server);
}
