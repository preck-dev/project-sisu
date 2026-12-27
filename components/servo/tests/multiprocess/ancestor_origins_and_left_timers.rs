// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Two things that must not end a page (issue #2088): asking a document that has no body yet, or
//! never gets one, for its ancestors' origins, and a timer of a document that is unloaded for good.

use std::cell::RefCell;
use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderName, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_never_ending_body, make_server};
use servo::{JSValue, WebView, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{spin_for_at_most, wait_for_title};

tests![
    test_ancestor_origins_of_documents_without_a_body_in_one_process,
    test_ancestor_origins_of_documents_without_a_body_in_several_processes,
    test_timer_of_an_unloaded_document_in_one_process,
    test_timer_of_an_unloaded_document_in_several_processes,
];

/// A page that is not kept when it is left, and asks for a timer as it goes.
const LEAVING: &str = r#"<!DOCTYPE html><script>
addEventListener('unload', () => setTimeout(() => {}, 0));
</script>"#;

/// A tab whose server answers `/held` with no body, `/refused` with a page that no frame may
/// show, and `/font` with a font.
fn tab(multiprocess: bool) -> (ServoTest, net::test_util::Server, WebView) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    let (server, url) = make_server(
        |request: HyperRequest<Incoming>,
         response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let path = request.uri().path();
            let content_type = if path == "/font" {
                "font/woff2"
            } else {
                "text/html"
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
            if path == "/refused" {
                response.headers_mut().insert(
                    HeaderName::from_static("x-frame-options"),
                    HeaderValue::from_static("DENY"),
                );
            }
            *response.body_mut() = match path {
                "/held" => make_never_ending_body(),
                "/leaving" => make_body(LEAVING.as_bytes().to_vec()),
                _ => make_body(b"<!DOCTYPE html><title>page</title><body>".to_vec()),
            };
        },
    );
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.url().into_url())
        .build();
    assert!(wait_for_title(&servo_test, &webview, "page"));
    (servo_test, server, webview)
}

fn text(servo_test: &ServoTest, webview: &WebView, script: &str) -> String {
    match evaluate_javascript(servo_test, webview.clone(), script) {
        Ok(JSValue::String(text)) => text,
        other => panic!("{script}: {other:?}"),
    }
}

/// Waits until `script` no longer answers with an empty string.
fn answer(servo_test: &ServoTest, webview: &WebView, script: &str) -> String {
    let last = RefCell::new(String::new());
    spin_for_at_most(servo_test, Duration::from_secs(10), || {
        let now = text(servo_test, webview, script);
        let waiting = now.is_empty();
        last.replace(now);
        waiting
    });
    last.into_inner()
}

fn test_ancestor_origins_of_documents_without_a_body(multiprocess: bool) {
    let (servo_test, _server, webview) = tab(multiprocess);
    for path in ["/held", "/refused", "/font"] {
        let script = format!(
            "if (!window.frame || window.path != '{path}') {{ \
                 window.path = '{path}'; \
                 window.frame = document.createElement('iframe'); \
                 frame.src = '{path}'; \
                 document.body.append(frame); \
             }} \
             const there = frame.contentWindow.location; \
             there.pathname == '{path}' \
                 ? String(Array.from(there.ancestorOrigins) == location.origin) : ''"
        );
        assert_eq!(answer(&servo_test, &webview, &script), "true", "{path}");
    }
}

fn test_timer_of_an_unloaded_document(multiprocess: bool) {
    let (servo_test, _server, webview) = tab(multiprocess);
    text(
        &servo_test,
        &webview,
        "window.loads = 0; \
         window.frame = document.createElement('iframe'); \
         frame.onload = () => loads++; \
         frame.src = '/leaving'; \
         document.body.append(frame); \
         'run'",
    );
    for loads in 1..4 {
        let loaded = format!("loads == {loads} ? 'yes' : ''");
        assert_eq!(answer(&servo_test, &webview, &loaded), "yes");
        // Leaves the document, and comes to another one like it.
        text(
            &servo_test,
            &webview,
            &format!("frame.src = '/leaving?{loads}'; 'run'"),
        );
    }
    assert_eq!(
        answer(&servo_test, &webview, "loads == 4 ? 'yes' : ''"),
        "yes"
    );
}

fn test_ancestor_origins_of_documents_without_a_body_in_one_process() {
    test_ancestor_origins_of_documents_without_a_body(false);
}

fn test_ancestor_origins_of_documents_without_a_body_in_several_processes() {
    test_ancestor_origins_of_documents_without_a_body(true);
}

fn test_timer_of_an_unloaded_document_in_one_process() {
    test_timer_of_an_unloaded_document(false);
}

fn test_timer_of_an_unloaded_document_in_several_processes() {
    test_timer_of_an_unloaded_document(true);
}
