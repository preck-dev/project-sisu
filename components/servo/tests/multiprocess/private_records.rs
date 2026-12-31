// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The record of each process of a private window is told that it is private (issue #2390): of
//! a content process, of a shared worker's manager and of a service worker's manager.

use std::collections::HashMap;
use std::time::Duration;

use http::header::{self, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server, replace_host_table};
use preck_broker::trail;
use servo::WebViewBuilder;
use servo_config::opts;

use crate::common::ServoTest;
use crate::{page_limit, spin_for_at_most};

tests![test_every_process_of_a_private_window_has_a_private_record];

const PAGE: &str = "<!DOCTYPE html><body><script>
new SharedWorker('/shared.js');
navigator.serviceWorker.register('/service.js');
</script>";

/// The kinds of process whose records were told of which session, by the start of their labels.
const KINDS: [&str; 3] = [
    "ScriptEventLoopId",
    "SharedWorkerManager",
    "ServiceWorkerManager",
];

fn test_every_process_of_a_private_window_has_a_private_record() {
    trail::keep();
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_indexeddb_enabled = true;
        preferences.dom_serviceworker_enabled = true;
        preferences.dom_sharedworker_enabled = true;
        builder.opts(opts).preferences(preferences)
    });
    replace_host_table(HashMap::from(
        ["a.localhost", "b.localhost"].map(|host| (host.to_owned(), "127.0.0.1".parse().unwrap())),
    ));
    let (_server, url) = make_server(
        |request: HyperRequest<Incoming>,
         response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let (content_type, body) = match request.uri().path() {
                "/page" => ("text/html", PAGE),
                _ => ("text/javascript", ""),
            };
            response
                .headers_mut()
                .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    let open = |host, private| {
        let mut address = url.url().into_url();
        address.set_host(Some(host)).unwrap();
        address.set_path("/page");
        WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .url(address)
            .private(private)
            .build()
    };
    let has = |kind: &str, private: bool| {
        trail::admitted()
            .iter()
            .any(|(label, told)| label.starts_with(kind) && *told == private)
    };

    // One after the other, so that what is admitted is of the window that was opened last.
    for (host, private) in [("a.localhost", true), ("b.localhost", false)] {
        let before = trail::admitted().len();
        let _tab = open(host, private);
        let all = || KINDS.iter().all(|kind| has(kind, private));
        let limit = page_limit(Duration::from_secs(10));
        spin_for_at_most(&servo_test, limit, || !all());
        assert!(all(), "{:?}", trail::admitted());
        if private {
            let admitted = trail::admitted();
            assert!(
                admitted[before..].iter().all(|(_, told)| *told),
                "{admitted:?}"
            );
        }
    }
}
