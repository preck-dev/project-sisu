// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `replaceState` changes the entry of the history that is shown, whatever `pushState` made
//! before and after it (issue #1382).

use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{JSValue, LoadStatus, WebView, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{first_page_seen, page_limit, spin_for_at_most};

tests![
    test_replace_state_after_push_state_in_one_process,
    test_replace_state_after_push_state_in_several_processes,
];

/// Run `script` until it gives `wanted`, and fail if it does not.
fn wait_for(servo_test: &ServoTest, webview: &WebView, script: &str, wanted: &str) {
    let wanted = Ok(JSValue::String(wanted.to_owned()));
    let mut last = evaluate_javascript(servo_test, webview.clone(), script);
    for _ in 0..1000 {
        if last == wanted {
            return;
        }
        spin_for_at_most(servo_test, Duration::from_millis(10), || true);
        last = evaluate_javascript(servo_test, webview.clone(), script);
    }
    panic!("wanted {wanted:?}, got {last:?}");
}

/// Make `pushes` entries in the tab or in its frame, go `back` entries, replace the one that is
/// then shown, and look at every entry on the way to the first and on the way to the last.
fn check(servo_test: &ServoTest, url: &url::Url, in_frame: bool, pushes: usize, back: usize) {
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.clone())
        .build();
    spin_for_at_most(servo_test, page_limit(Duration::from_secs(15)), || {
        webview.load_status() != LoadStatus::Complete
    });
    first_page_seen();

    let window = if in_frame {
        "document.querySelector('iframe').contentWindow"
    } else {
        "window"
    };
    let shown = format!("{window}.location.pathname + ' ' + {window}.history.state");
    let run = |script: String| {
        evaluate_javascript(servo_test, webview.clone(), script).expect("the script runs");
    };

    let first = if in_frame { "/frame" } else { "/page" };
    let mut entries = vec![format!("{first} null")];
    wait_for(servo_test, &webview, &shown, &entries[0]);
    for number in 1..=pushes {
        run(format!(
            "{window}.history.pushState('{number}', '', '/{number}')"
        ));
        entries.push(format!("/{number} {number}"));
    }

    let mut current = pushes;
    let go = |current: usize, to: usize, entries: &[String]| {
        let delta = to as isize - current as isize;
        run(format!("{window}.history.go({delta})"));
        wait_for(servo_test, &webview, &shown, &entries[to]);
        // The tab's own address follows the history too.
        if !in_frame {
            let path = entries[to].split(' ').next().unwrap();
            spin_for_at_most(servo_test, Duration::from_secs(5), || {
                webview.url().is_none_or(|url| url.path() != path)
            });
            assert_eq!(webview.url().expect("an address").path(), path);
        }
    };
    if back > 0 {
        go(current, current - back, &entries);
        current -= back;
    }

    run(format!(
        "{window}.history.replaceState('new', '', '/replaced')"
    ));
    entries[current] = "/replaced new".to_owned();
    wait_for(servo_test, &webview, &shown, &entries[current]);

    for to in (0..current).rev() {
        go(current, to, &entries);
        current = to;
    }
    for to in 1..=pushes {
        go(current, to, &entries);
        current = to;
    }
}

fn test_replace_state_after_push_state(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    let (_server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let body = match request.uri().path() {
                "/with-frame" => "<!DOCTYPE html><iframe src='/frame'></iframe>",
                _ => "<!DOCTYPE html>",
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    let url = url.url().into_url();

    for (path, in_frame) in [("page", false), ("with-frame", true)] {
        let url = url.join(path).unwrap();
        // Two and three entries, then on a middle one, with entries before and after it.
        for (pushes, back) in [(2, 0), (3, 0), (3, 2)] {
            check(&servo_test, &url, in_frame, pushes, back);
        }
    }
}

fn test_replace_state_after_push_state_in_one_process() {
    test_replace_state_after_push_state(false);
}

fn test_replace_state_after_push_state_in_several_processes() {
    test_replace_state_after_push_state(true);
}
