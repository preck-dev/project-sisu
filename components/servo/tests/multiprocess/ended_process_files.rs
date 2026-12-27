// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a content process that ends kept in the file manager is given back (issue #1716): its
//! blobs, blob URLs and file tokens. What another process still uses stays.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::filemanager_thread::has_entry_for_testing;
use net::test_util::{make_body, make_server};
use servo::{JSValue, WebView, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};
use crate::{
    CONTENT_PROCESS_LIST_VARIABLE, content_processes, kill, spin_for_at_most, wait_for_title,
};

tests![test_what_an_ended_process_kept_in_the_file_manager_is_given_back];

/// The number of the file of a blob URL.
fn file_of(address: &str) -> String {
    let (_, id) = address.rsplit_once('/').expect("a blob address");
    id.to_owned()
}

fn test_what_an_ended_process_kept_in_the_file_manager_is_given_back() {
    let list = PathBuf::from(
        std::env::var(CONTENT_PROCESS_LIST_VARIABLE)
            .expect("The test program should have been started with a list of content processes"),
    );
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        opts.hard_fail = false;
        builder.opts(opts)
    });
    let (server, url) = make_server(
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(b"<title>page</title>".to_vec());
        },
    );
    let url = url.url().into_url();
    // A tab of the server's page, and its content process.
    let tab = || -> (WebView, u32) {
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .url(url.clone())
            .delegate(Rc::new(WebViewDelegateImpl::default()))
            .build();
        assert!(wait_for_title(&servo_test, &webview, "page"));
        let process = *content_processes(&list)
            .last()
            .expect("the tab has a content process");
        (webview, process)
    };
    let (tab_a, process_a) = tab();
    let (tab_b, process_b) = tab();
    assert_ne!(process_a, process_b);
    let text = |webview: &WebView, script: &str| match evaluate_javascript(
        &servo_test,
        webview.clone(),
        script,
    ) {
        Ok(JSValue::String(text)) => text,
        other => panic!("{script}: {other:?}"),
    };

    // A blob that only A has, with its URL and a token for it (a request holds one), and one
    // that B asks for too.
    let lone = text(
        &tab_a,
        "window.lone = URL.createObjectURL(new Blob(['lone'])); \
         window.held = new Request(window.lone); window.lone",
    );
    let shared = text(&tab_a, "URL.createObjectURL(new Blob(['shared']))");
    // B opens two requests for it, and each takes a token: one to read with later, and one
    // that B holds until it ends. (`XMLHttpRequest.open` keeps its claim on the blob;
    // `fetch` of a `Request` resolves the address again, which is revoked by then.)
    text(
        &tab_b,
        &format!(
            "window.later = new XMLHttpRequest(); window.later.open('GET', '{shared}', false); \
             window.held = new Request('{shared}'); window.held.url"
        ),
    );
    let (lone, shared) = (file_of(&lone), file_of(&shared));
    assert!(
        !spin_for_at_most(&servo_test, Duration::from_secs(10), || {
            !has_entry_for_testing(&lone) || !has_entry_for_testing(&shared)
        }),
        "the file manager has an entry for each"
    );

    kill(process_a);
    assert!(
        !spin_for_at_most(&servo_test, Duration::from_secs(60), || {
            has_entry_for_testing(&lone)
        }),
        "the blob of the ended process is still there"
    );
    assert!(has_entry_for_testing(&shared));
    assert_eq!(
        text(&tab_b, "window.later.send(); window.later.responseText"),
        "shared"
    );

    // And what B held goes with B.
    kill(process_b);
    assert!(
        !spin_for_at_most(&servo_test, Duration::from_secs(60), || {
            has_entry_for_testing(&shared)
        }),
        "the blob is still there although nobody uses it"
    );
    let _ = server.close();
}
