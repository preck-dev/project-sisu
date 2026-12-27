// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A navigation follows 20 redirects and no more, and `redirectCount` counts them (#2065). Also
//! when a redirect to another site hands the page to another process.

use std::rc::Rc;

use http::StatusCode;
use http::header::{CONTENT_TYPE, HOST, HeaderValue, LOCATION};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{JSValue, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};
use crate::wait_for_title;

tests![
    test_a_navigation_follows_20_redirects_and_counts_them,
    test_a_navigation_redirected_to_other_sites_follows_20_redirects,
];

/// Open a chain of redirects and see where it ends. Each letter of `hops` is one redirect: `s`
/// stays on the host, `x` goes to the other one (`localhost` and `127.0.0.1` are two sites).
/// `count` is what `redirectCount` then has to say; `None` for a load that has to fail.
fn follow(cases: &[(String, Option<usize>)]) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        opts.hard_fail = false;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    let (server, url) = make_server(
        |request: HyperRequest<Incoming>,
         response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let hops = request.uri().path().trim_start_matches('/');
            let Some(hop) = hops.chars().next() else {
                response
                    .headers_mut()
                    .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
                *response.body_mut() = make_body(b"<!doctype html><title>landed</title>".to_vec());
                return;
            };
            let host = request.headers()[HOST].to_str().unwrap_or_default();
            let host = match hop {
                'x' if host.starts_with("localhost") => host.replace("localhost", "127.0.0.1"),
                'x' => host.replace("127.0.0.1", "localhost"),
                _ => host.to_owned(),
            };
            let location = format!("http://{host}/{}", &hops[1..]);
            *response.status_mut() = StatusCode::FOUND;
            response
                .headers_mut()
                .insert(LOCATION, HeaderValue::from_str(&location).unwrap());
        },
    );

    let delegate = Rc::new(WebViewDelegateImpl::default());
    for (hops, count) in cases {
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .url(url.url().join(hops).unwrap().into_url())
            .delegate(delegate.clone())
            .build();
        let title = match count {
            Some(_) => "landed",
            None => "Error loading page",
        };
        assert!(wait_for_title(&servo_test, &webview, title), "{hops}");

        let (script, expected) = match count {
            Some(count) => (
                "performance.navigation.redirectCount + ' ' + \
                 performance.getEntriesByType('navigation')[0].redirectCount",
                format!("{count} {count}"),
            ),
            None => (
                "String(document.body.textContent.includes('Too many redirects'))",
                "true".to_owned(),
            ),
        };
        let result = evaluate_javascript(&servo_test, webview.clone(), script);
        assert_eq!(result, Ok(JSValue::String(expected)), "{hops}");
    }

    assert_eq!(delegate.crashes.get(), 0);
    drop(server);
}

fn test_a_navigation_follows_20_redirects_and_counts_them() {
    follow(&[
        ("s".to_owned(), Some(1)),
        ("ss".to_owned(), Some(2)),
        ("s".repeat(20), Some(20)),
        ("s".repeat(21), None),
    ]);
}

fn test_a_navigation_redirected_to_other_sites_follows_20_redirects() {
    // The redirects across origins are not told to the page: its count is 0.
    let once =
        |before: usize, after: usize| format!("{}x{}", "s".repeat(before), "s".repeat(after));
    let twice = |after: usize| format!("x{}x{}", "s".repeat(5), "s".repeat(after));
    follow(&[
        (once(10, 9), Some(0)),
        (once(10, 10), None),
        (twice(13), Some(0)),
        (twice(14), None),
    ]);
}
