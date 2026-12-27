// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A `srcdoc` and a blank frame hear what becomes of the service workers of their origin, as the
//! page that made them does (issue #2031).
//!
//! Such a frame cannot register a service worker itself: the address that it was made with is the
//! referrer, and is not of the worker's origin. It finds the one that its parent registered, and
//! a dedicated worker of the frame, which has an address of the origin, registers its own.

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::WebViewBuilder;
use servo_config::{opts, prefs};

use crate::common::ServoTest;
use crate::wait_for_title;

tests![
    test_frames_hear_of_service_workers_in_one_process,
    test_frames_hear_of_service_workers_with_content_processes,
];

/// Its title becomes the names of those that heard.
///
/// `block` holds the thread of the page and its frames up. Until it has run its tasks, the
/// service worker is not activated and `updatefound` is not passed on to a dedicated worker, so
/// what was asked for in the meantime is answered first.
const PAGE: &str = r#"<!doctype html><body><script>
    const heard = [];
    function hears(name) {
        heard.push(name);
        document.title = heard.sort().join(" ");
        if (document.title == "blank srcdoc") srcdoc.contentWindow.startWorker();
    }
    function block() {
        const end = Date.now() + 1000;
        while (Date.now() < end) {}
    }
    const watch = `
        async function watch(name) {
            const { serviceWorker } = navigator;
            const registration = await serviceWorker.getRegistration(parent.location.href);
            const worker = window.kept = registration.installing;
            worker.onstatechange = () => {
                if (worker.state == "activated") parent.hears(name);
            };
        }`;
    const startWorker = `
        function startWorker() {
            const worker = window.keptWorker = new Worker(parent.location.origin + "/dedicated.js");
            worker.onmessage = event => {
                if (event.data == "ready") {
                    worker.postMessage("register");
                    parent.block();
                } else {
                    parent.hears(event.data);
                }
            };
        }`;
    const blank = document.createElement("iframe");
    const srcdoc = document.createElement("iframe");
    srcdoc.srcdoc = "<script>" + watch + startWorker + "<" + "/script>";
    document.body.append(blank, srcdoc);
    onload = () => {
        blank.contentWindow.eval(watch);
        navigator.serviceWorker.register("/worker.js");
        blank.contentWindow.watch("blank");
        srcdoc.contentWindow.watch("srcdoc");
        block();
    };
    </script>"#;

const DEDICATED_WORKER: &str = r#"
    onmessage = async () => {
        const { serviceWorker } = navigator;
        self.kept = await serviceWorker.register("/worker.js", { scope: "/dedicated/" });
        self.kept.addEventListener("updatefound", () => postMessage("updatefound"));
    };
    postMessage("ready");
    "#;

fn test_frames_hear_of_service_workers_in_one_process() {
    frames_hear_of_service_workers(false);
}

fn test_frames_hear_of_service_workers_with_content_processes() {
    frames_hear_of_service_workers(true);
}

fn frames_hear_of_service_workers(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = prefs::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        // Without it there is no storage key, and `register` rejects before it asks.
        preferences.dom_indexeddb_enabled = true;
        preferences.dom_serviceworker_enabled = true;
        builder.opts(opts).preferences(preferences)
    });
    let (server, url) = make_server(
        |request: HyperRequest<Incoming>,
         response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let (content_type, body) = match request.uri().path() {
                "/page" => ("text/html", PAGE),
                "/dedicated.js" => ("text/javascript", DEDICATED_WORKER),
                "/worker.js" => ("text/javascript", ""),
                _ => ("text/html", ""),
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.as_url().join("/page").expect("an address"))
        .build();
    let title = "blank srcdoc updatefound";
    assert!(
        wait_for_title(&servo_test, &webview, title),
        "waited for {title:?}, got {:?}",
        webview.page_title()
    );
    drop(server);
}
