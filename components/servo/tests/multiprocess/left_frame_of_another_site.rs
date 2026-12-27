// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A frame of another site whose script thread still names an earlier page as the one around it
//! is left (issue #1321).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::WebViewBuilder;
use servo_config::opts;

use crate::common::ServoTest;
use crate::{first_page_seen, page_limit, spin_for_at_most};

tests![
    test_a_frame_of_another_site_is_left_in_one_process,
    test_a_frame_of_another_site_is_left_in_several_processes,
];

/// The frame, of another site than the pages. It tells what happens to it.
const FRAME: &str = "<!DOCTYPE html><script>
const tell = (what) => navigator.sendBeacon(`/beacon/${location.search.slice(1)}-${what}`);
addEventListener('pagehide', () => tell('pagehide'));
addEventListener('load', () => tell('load'));
</script>";

/// `/one` holds the frame itself. `/two` holds it in a frame of its own site, so that the script
/// thread of the frame is told nothing new about the page around all of it: it still has the
/// `WindowProxy` of the tab from `/one`, with the pipeline of that page.
fn test_a_frame_of_another_site_is_left(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    let beacons = Arc::new(Mutex::new(Vec::<String>::new()));
    let received = beacons.clone();
    let (_server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let path = request.uri().path();
            if let Some(beacon) = path.strip_prefix("/beacon/") {
                received.lock().unwrap().push(beacon.to_owned());
            }
            let port = request.headers()["host"].to_str().unwrap();
            let port = port.rsplit(':').next().unwrap();
            let frame = |host: &str, path: &str| {
                format!("<!DOCTYPE html><iframe src='http://{host}:{port}{path}'></iframe>")
            };
            let body = match path {
                "/one" => frame("127.0.0.1", "/frame?one"),
                "/two" => frame("localhost", "/middle"),
                "/middle" => frame("127.0.0.1", "/frame?two"),
                "/frame" => FRAME.to_owned(),
                _ => String::new(),
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(body.into_bytes());
        },
    );
    let mut base = url.url().into_url();
    base.set_host(Some("localhost")).unwrap();

    let told = |beacon: &str| {
        let has_it = || beacons.lock().unwrap().iter().any(|told| told == beacon);
        let limit = page_limit(Duration::from_secs(8));
        spin_for_at_most(&servo_test, limit, || !has_it());
        assert!(has_it(), "no {beacon}: {:?}", beacons.lock().unwrap());
        first_page_seen();
    };
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(base.join("one").unwrap())
        .build();
    told("one-load");
    webview.load(base.join("two").unwrap());
    told("one-pagehide");
    told("two-load");
    // The script thread of the frame ended here, before the frame was told.
    webview.load(base.join("empty").unwrap());
    told("two-pagehide");
}

fn test_a_frame_of_another_site_is_left_in_one_process() {
    test_a_frame_of_another_site_is_left(false);
}

fn test_a_frame_of_another_site_is_left_in_several_processes() {
    test_a_frame_of_another_site_is_left(true);
}
