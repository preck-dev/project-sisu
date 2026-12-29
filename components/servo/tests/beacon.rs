/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! `navigator.sendBeacon` and the CORS protocol (issue #977). Two servers on the loopback
//! address are two origins: the page comes from one, and the other says what reached it.

use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::header::{self, HeaderValue};
use hyper::{Method, Request as HyperRequest, Response as HyperResponse, StatusCode};
use net::test_util::make_server;
use servo::{JSValue, WebViewBuilder};

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};

#[test]
fn test_beacon_to_another_origin_follows_the_cors_protocol() {
    let servo_test = ServoTest::new();

    let reached = Arc::new(Mutex::new(Vec::new()));
    let log = reached.clone();
    let handler =
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let path = request.uri().path().to_owned();
            if !path.starts_with("/beacon/") {
                return;
            }
            log.lock()
                .unwrap()
                .push(format!("{} {path}", request.method()));
            // Only paths that end in `allowed` say yes to a preflight.
            if request.method() != Method::OPTIONS || !path.ends_with("allowed") {
                return;
            }
            let Some(origin) = request.headers().get(header::ORIGIN) else {
                return;
            };
            let headers = response.headers_mut();
            headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin.clone());
            headers.insert(
                header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
                HeaderValue::from_static("true"),
            );
            headers.insert(
                header::ACCESS_CONTROL_ALLOW_HEADERS,
                HeaderValue::from_static("content-type"),
            );
        };
    let (other_server, other_url) = make_server(handler.clone());
    // The page's own server also sends some beacons on to the other one.
    let other = other_url.url().as_str().to_owned();
    let (page_server, page_url) = make_server(move |request, response| {
        if let Some(end) = request.uri().path().strip_prefix("/beacon/redirect-") {
            let location = format!("{other}beacon/redirected-{end}");
            *response.status_mut() = StatusCode::TEMPORARY_REDIRECT;
            response
                .headers_mut()
                .insert(header::LOCATION, location.parse().unwrap());
        }
        handler(request, response);
    });

    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(page_url.url().into_url())
        .build();
    let delegate_clone = delegate.clone();
    servo_test.spin(move || !delegate_clone.url_changed.get());

    let script = r#"
        const other = "OTHER";
        const blob = type => new Blob(["x"], { type });
        const form = new FormData();
        form.append("a", "b");
        [
            [other + "beacon/json-refused", blob("application/json")],
            [other + "beacon/octets-allowed", blob("application/octet-stream")],
            // Too long to be safelisted, although the type itself is.
            [other + "beacon/long-refused", blob("text/plain;a=" + "b".repeat(128))],
            [other + "beacon/text", "x"],
            [other + "beacon/urlencoded", new URLSearchParams("a=b")],
            [other + "beacon/multipart", form],
            [other + "beacon/untyped", new ArrayBuffer(1)],
            [other + "beacon/empty", null],
            ["/beacon/same-origin", blob("application/json")],
            ["/beacon/redirect-refused", blob("application/json")],
            ["/beacon/redirect-allowed", blob("application/json")],
        ].every(([url, body]) => navigator.sendBeacon(url, body))
    "#
    .replace("OTHER", other_url.url().as_str());
    let sent = evaluate_javascript(&servo_test, webview, script);
    assert_eq!(sent, Ok(JSValue::Boolean(true)));

    let expected = [
        "OPTIONS /beacon/json-refused",
        "OPTIONS /beacon/long-refused",
        "OPTIONS /beacon/octets-allowed",
        "OPTIONS /beacon/redirected-allowed",
        "OPTIONS /beacon/redirected-refused",
        "POST /beacon/empty",
        "POST /beacon/multipart",
        "POST /beacon/octets-allowed",
        "POST /beacon/redirect-allowed",
        "POST /beacon/redirect-refused",
        "POST /beacon/redirected-allowed",
        "POST /beacon/same-origin",
        "POST /beacon/text",
        "POST /beacon/untyped",
        "POST /beacon/urlencoded",
    ];

    let start = Instant::now();
    servo_test.spin(|| {
        reached.lock().unwrap().len() < expected.len() && start.elapsed() < Duration::from_secs(10)
    });
    // Time for a request that must not be made.
    let settled = Instant::now();
    servo_test.spin(|| settled.elapsed() < Duration::from_secs(2));

    let _ = page_server.close();
    let _ = other_server.close();

    let mut reached = reached.lock().unwrap().clone();
    reached.sort();
    assert_eq!(reached, expected);
}
