// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `history.state` and `popstate` around the entries that fragment navigations make
//! (issue #1387): such an entry has no state until `replaceState` gives it one, and the
//! entries around it keep theirs.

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
    test_history_state_around_fragments_in_one_process,
    test_history_state_around_fragments_in_several_processes,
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

/// Each step is a script for the window `w`, and what `w` shows then: the path and fragment,
/// `history.state`, and the states of the `popstate` events that the step fired.
const STEPS: &[(&str, &str)] = &[
    // From and to an entry without a state.
    ("w.location.hash = 'a'", "#a null [null]"),
    ("w.history.back()", " null [null]"),
    ("w.history.forward()", "#a null [null]"),
    // A fragment after an entry with a state.
    (
        "w.history.pushState('pushed', '', '/pushed')",
        "/pushed pushed []",
    ),
    ("w.location.hash = 'b'", "/pushed#b null [null]"),
    ("w.history.back()", "/pushed pushed [pushed]"),
    ("w.history.forward()", "/pushed#b null [null]"),
    // `replaceState` on the entry of a fragment does not touch the one before it.
    ("w.history.replaceState('new', '')", "/pushed#b new []"),
    ("w.history.back()", "/pushed pushed [pushed]"),
    ("w.history.forward()", "/pushed#b new [new]"),
    // The state of the fragment's entry is there again after the next fragment.
    ("w.location.hash = 'c'", "/pushed#c null [null]"),
    ("w.history.back()", "/pushed#b new [new]"),
    ("w.history.go(-2)", "#a null [null]"),
    ("w.history.go(3)", "/pushed#c null [null]"),
    // A navigation to a fragment that replaces the entry leaves it without a state.
    ("w.history.back()", "/pushed#b new [new]"),
    // `replace` resolves against the document of the caller, so the path is named.
    (
        "w.location.replace(w.location.pathname + '#d')",
        "/pushed#d null [null]",
    ),
    ("w.history.back()", "/pushed pushed [pushed]"),
    ("w.history.forward()", "/pushed#d null [null]"),
    // An entry pushed after a fragment's leaves that one without a state.
    (
        "w.history.pushState('after', '', '/after')",
        "/after after []",
    ),
    ("w.history.back()", "/pushed#d null [null]"),
    ("w.history.forward()", "/after after [after]"),
    // A push right after a fragment navigation records that the fragment's entry has no state.
    ("w.location.hash = 'e'", "/after#e null [null]"),
    ("w.history.pushState('last', '', '/last')", "/last last []"),
    ("w.history.back()", "/after#e null [null]"),
];

fn check(servo_test: &ServoTest, url: &url::Url, in_frame: bool) {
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
    let path = if in_frame { "/frame" } else { "/page" };
    let run = |script: &str| {
        evaluate_javascript(
            servo_test,
            webview.clone(),
            format!("{{ const w = {window}; {script}; }} null"),
        )
        .expect("the script runs");
    };
    // The path of the first document is left out, so that the steps fit the tab and the frame.
    let shown = format!(
        "(() => {{ const w = {window}; \
         return (w.location.pathname + w.location.hash).replace('{path}', '') + ' ' + \
         w.history.state + ' [' + w.popped + ']'; }})()"
    );

    wait_for(
        servo_test,
        &webview,
        &format!("String({window}.location.pathname)"),
        path,
    );
    run("w.popped = []; w.onpopstate = event => w.popped.push(String(event.state))");
    for (step, wanted) in STEPS {
        run("w.popped = []");
        run(step);
        wait_for(servo_test, &webview, &shown, wanted);
    }
}

fn test_history_state_around_fragments(multiprocess: bool) {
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
        check(&servo_test, &url.join(path).unwrap(), in_frame);
    }
}

fn test_history_state_around_fragments_in_one_process() {
    test_history_state_around_fragments(false);
}

fn test_history_state_around_fragments_in_several_processes() {
    test_history_state_around_fragments(true);
}
