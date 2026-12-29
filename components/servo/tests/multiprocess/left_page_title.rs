// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A page that was left and runs in another process than the page shown sets a title (issue
//! #2316). The embedder does not hear it, so the page shown is not asked for its own again.

use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{LoadStatus, SimpleDialog, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};
use crate::{first_page_seen, page_limit, spin_for_at_most};

tests![test_a_left_page_in_another_process_does_not_have_the_page_shown_asked];

const SHOWN: &str = "<!DOCTYPE html><title>Shown</title>\
    <link rel=icon href=\"data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAEklEQVQIW2P8z8AARAwMjDAGACwBA/+8RVWvAAAAAElFTkSuQmCC\">";

fn test_a_left_page_in_another_process_does_not_have_the_page_shown_asked() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    // The left page tells the server when its title is set.
    let said = Arc::new(AtomicBool::new(false));
    let told = said.clone();
    let (_server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let body = match request.uri().path() {
                "/left" => "<!DOCTYPE html><title>Left</title>",
                "/shown" => SHOWN,
                "/said" => {
                    told.store(true, Ordering::SeqCst);
                    ""
                },
                _ => "",
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    // Two sites by the two names of one server, so two processes.
    let mut shown = url.url().into_url().join("shown").unwrap();
    shown.set_host(Some("127.0.0.1")).unwrap();
    let mut left = url.url().into_url().join("left").unwrap();
    left.set_host(Some("localhost")).unwrap();

    let come = |keep_waiting: &dyn Fn() -> bool, what: &str| {
        let limit = page_limit(Duration::from_secs(8));
        spin_for_at_most(&servo_test, limit, keep_waiting);
        assert!(!keep_waiting(), "no {what}");
        first_page_seen();
    };
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(left)
        .build();
    come(
        &|| webview.page_title().as_deref() != Some("Left"),
        "page to leave",
    );
    let script = "setTimeout(() => {
        alert('busy');
        document.title = 'Late';
        navigator.sendBeacon('/said');
    }, 0)";
    evaluate_javascript(&servo_test, webview.clone(), script).expect("Should start the timer");
    come(&|| delegate.active_dialog.borrow().is_none(), "alert");

    webview.load(shown);
    come(
        &|| {
            webview.load_status() != LoadStatus::Complete ||
                webview.page_title().as_deref() != Some("Shown") ||
                webview.favicon().is_none()
        },
        "page to show",
    );
    spin_for_at_most(&servo_test, Duration::from_secs(1), || true);

    delegate.favicon_changes.set(0);
    let Some(SimpleDialog::Alert(dialog)) = delegate.active_dialog.borrow_mut().take() else {
        panic!("Expected the alert of the page that was left");
    };
    dialog.confirm();
    come(&|| !said.load(Ordering::SeqCst), "title of the left page");
    spin_for_at_most(&servo_test, Duration::from_secs(2), || true);

    assert_eq!(webview.page_title().as_deref(), Some("Shown"));
    // The page shown says its icon again each time that it is asked.
    assert_eq!(
        delegate.favicon_changes.get(),
        0,
        "the page shown was asked"
    );
}
