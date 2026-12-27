// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `performance.timing` and the navigation's entry say when the redirects of a page began and
//! ended, and how many there were, if all were within its origin, and nothing otherwise (#2047).

use std::rc::Rc;

use http::StatusCode;
use http::header::{CONTENT_TYPE, HeaderValue, LOCATION};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{JSValue, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};
use crate::wait_for_title;

tests![test_performance_timing_has_the_times_of_redirects];

const PAGE: &str = r#"<!doctype html><script>onload = () => document.title = "ready";</script>"#;

/// The redirects and their times, as `performance` has them, for the number of redirects the
/// page is expected to tell of. Empty when all is well.
const CHECK: &str = r#"(() => {
    const expected = EXPECTED;
    const timing = performance.timing;
    const entry = performance.getEntriesByType("navigation")[0];
    const told = JSON.stringify({
        count: [performance.navigation.redirectCount, entry.redirectCount],
        timing: timing.toJSON(),
        entry: [entry.redirectStart, entry.redirectEnd, entry.fetchStart],
    });
    if (performance.navigation.redirectCount !== expected || entry.redirectCount !== expected) {
        return `not ${expected} redirects: ${told}`;
    }
    if (expected == 0) {
        const none = [timing.redirectStart, timing.redirectEnd, entry.redirectStart,
                      entry.redirectEnd].every(time => time === 0);
        return none ? "" : `times of redirects: ${told}`;
    }
    const inOrder = times => times.every((time, i) => time > 0 && (i == 0 || time >= times[i - 1]));
    const since = name => timing[name] - timing.navigationStart;
    const same = Math.abs(since("redirectStart") - entry.redirectStart) <= 2 &&
        Math.abs(since("redirectEnd") - entry.redirectEnd) <= 2;
    return same && inOrder([timing.navigationStart, timing.redirectStart, timing.redirectEnd,
                            timing.fetchStart]) &&
        inOrder([entry.redirectStart, entry.redirectEnd, entry.fetchStart]) &&
        entry.redirectEnd >= entry.redirectStart &&
        (expected != 2 || entry.redirectEnd - entry.redirectStart >= 45) ? "" : `wrong times: ${told}`;
})()"#;

fn redirect_to(response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>, location: &str) {
    *response.status_mut() = StatusCode::FOUND;
    response
        .headers_mut()
        .insert(LOCATION, HeaderValue::from_str(location).unwrap());
}

fn page(response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>) {
    response
        .headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
    *response.body_mut() = make_body(PAGE.as_bytes().to_vec());
}

fn test_performance_timing_has_the_times_of_redirects() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        opts.hard_fail = false;
        builder.opts(opts)
    });
    // Another port is another origin, of the same site.
    let (other_server, other_url) = make_server(
        |request: HyperRequest<Incoming>,
         response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            match (request.uri().path(), request.uri().query()) {
                ("/hop", _) => redirect_to(response, "/page"),
                // Back to where it came from.
                (_, Some(back)) => redirect_to(response, back),
                _ => page(response),
            }
        },
    );
    let other = other_url.url().as_str().to_owned();
    // `127.0.0.1` is another site than `localhost`: its page runs in another process.
    let other_site = format!("{}hop", other.replace("localhost", "127.0.0.1"));
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            match request.uri().path() {
                // Late enough to be told apart from the next fetch.
                "/first" => {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    redirect_to(response, "/second");
                },
                "/second" => redirect_to(response, "/page"),
                "/away" => redirect_to(response, &other),
                "/swap" => redirect_to(response, &other_site),
                "/round" => {
                    let back = request.uri().query().unwrap_or_default();
                    redirect_to(response, &format!("{other}?{back}"));
                },
                _ => page(response),
            }
        },
    );
    let base = url.url();
    let address = |path: &str| base.join(path).unwrap().into_url();
    let round = format!("/round?{}", address("/page"));

    let delegate = Rc::new(WebViewDelegateImpl::default());
    // Each address with the number of redirects its page is told of.
    for (path, expected) in [
        ("/page", 0),
        ("/first", 2),
        ("/second", 1),
        ("/away", 0),
        // The process of the other site is redirected within its own origin, after it took over.
        ("/swap", 0),
        // It ends where it began, by way of another origin.
        (round.as_str(), 0),
    ] {
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .url(address(path))
            .delegate(delegate.clone())
            .build();
        assert!(wait_for_title(&servo_test, &webview, "ready"));

        let check = CHECK.replace("EXPECTED", &expected.to_string());
        let problems = evaluate_javascript(&servo_test, webview.clone(), check);
        assert_eq!(problems, Ok(JSValue::String(String::new())), "{path}");
    }

    assert_eq!(delegate.crashes.get(), 0);
    drop(server);
    drop(other_server);
}
