// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A page in the history cannot have `beforeunload` fired in its frames (issue #1140).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{JSValue, WebView, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{spin_for_at_most, wait_for_title};

tests![
    test_a_page_in_history_cannot_fire_beforeunload_in_one_process,
    test_a_page_in_history_cannot_fire_beforeunload_in_several_processes,
];

/// The page that is left. Its frame is of another site, and so of another script thread.
const OLD: &str = r#"<!DOCTYPE html><body><script>
addEventListener('pageshow', () => navigator.sendBeacon('/shown'));
const frame = document.createElement('iframe');
frame.src = `http://127.0.0.1:${location.port}/told`;
document.body.append(frame);
</script>"#;

const TOLD: &str = r#"<!DOCTYPE html><script>
addEventListener('beforeunload', () => navigator.sendBeacon('/told-so'));
</script>"#;

/// Holds [`OLD`] in a frame, and keeps what that page could ask with after it is left.
const HOLD: &str = r#"
const frame = document.createElement('iframe');
frame.onload = () => {
  window.ask = frame.contentWindow.ServoTestUtils.fireBeforeUnloadInFrames;
  document.title = 'loaded';
};
frame.src = '/old';
document.body.append(frame);
'run'
"#;

fn run(servo_test: &ServoTest, webview: &WebView, script: &str) {
    assert_eq!(
        evaluate_javascript(servo_test, webview.clone(), script),
        Ok(JSValue::String("run".into())),
        "{script}"
    );
}

/// What `count` comes to, after one has had the time to arrive and another to follow it.
fn taken(servo_test: &ServoTest, count: &AtomicUsize) -> usize {
    spin_for_at_most(servo_test, Duration::from_secs(3), || {
        count.load(Ordering::SeqCst) == 0
    });
    spin_for_at_most(servo_test, Duration::from_millis(500), || true);
    count.swap(0, Ordering::SeqCst)
}

fn test_a_page_in_history_cannot_fire_beforeunload(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_servo_helpers_enabled = true;
        builder.opts(opts).preferences(preferences)
    });
    let told = Arc::new(AtomicUsize::new(0));
    let shown = Arc::new(AtomicUsize::new(0));
    let (told_so, shown_again) = (told.clone(), shown.clone());
    let (_server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let body = match request.uri().path() {
                "/old" => OLD,
                "/told" => TOLD,
                "/told-so" => {
                    told_so.fetch_add(1, Ordering::SeqCst);
                    ""
                },
                "/shown" => {
                    shown_again.fetch_add(1, Ordering::SeqCst);
                    ""
                },
                "/empty" => "<!DOCTYPE html>",
                _ => "<!DOCTYPE html><title>holder</title><body>",
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    let mut page = url.url().into_url();
    page.set_host(Some("localhost")).unwrap();
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(page)
        .build();
    assert!(wait_for_title(&servo_test, &webview, "holder"));
    run(&servo_test, &webview, HOLD);
    assert!(wait_for_title(&servo_test, &webview, "loaded"));

    assert_eq!(taken(&servo_test, &shown), 1);

    // While the page is shown it may ask.
    run(&servo_test, &webview, "ask(); 'run'");
    assert_eq!(taken(&servo_test, &told), 1);

    run(
        &servo_test,
        &webview,
        "const held = document.querySelector('iframe'); \
         held.onload = () => { document.title = 'left'; }; \
         held.contentWindow.location = '/empty'; 'run'",
    );
    assert!(wait_for_title(&servo_test, &webview, "left"));
    // The page going on fires it once.
    assert_eq!(taken(&servo_test, &told), 1);

    run(&servo_test, &webview, "ask(); 'run'");
    assert_eq!(taken(&servo_test, &told), 0);

    // Back in a frame loads the document of the older entry again (issue #832).
    run(
        &servo_test,
        &webview,
        "held.contentWindow.history.back(); 'run'",
    );
    assert_eq!(taken(&servo_test, &shown), 1);
}

fn test_a_page_in_history_cannot_fire_beforeunload_in_one_process() {
    test_a_page_in_history_cannot_fire_beforeunload(false);
}

fn test_a_page_in_history_cannot_fire_beforeunload_in_several_processes() {
    test_a_page_in_history_cannot_fire_beforeunload(true);
}
