// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the network keeps for a site below one page is not found below another
//! (`docs/design/kept-apart.md`, #2738). `a.localhost` and `b.localhost` are in the address field,
//! and both have something of `c.localhost`. The server counts what it is asked for.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use http::Method;
use http::header::{self, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server, replace_host_table};
use servo::WebViewBuilder;
use servo_config::opts;
use url::Url;

use crate::common::ServoTest;
use crate::{first_page_seen, page_limit, spin_for_at_most};

tests![
    test_the_cache_is_kept_apart_by_site_in_one_process,
    test_the_cache_is_kept_apart_by_site_in_several_processes,
];

/// The page of a tab: a preload, a picture and a script of c, and a frame of it.
const TOP: &str = "<!DOCTYPE html>
<link rel=preload as=image href='http://c.localhost:PORT/preload'>
<img src='http://c.localhost:PORT/picture'>
<script src='http://c.localhost:PORT/script'></script>
<iframe src='http://c.localhost:PORT/frame'></iframe>
<script>onload = () => fetch('/loaded', { cache: 'no-store' });</script>";

/// The frame: a picture of its own site, and a worker that asks another one with a preflight.
const FRAME: &str = "<!DOCTYPE html><img src='/own'><script>
new Worker('/worker').onmessage = () => fetch('/worked', { cache: 'no-store' });
</script>";

const WORKER: &str = "
fetch('http://d.localhost:PORT/put', { method: 'PUT', cache: 'no-store' }).then(
  () => postMessage(''));
";

fn test_the_cache_is_kept_apart_by_site(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    replace_host_table(HashMap::from(
        ["a", "b", "c", "d"]
            .map(|site| (format!("{site}.localhost"), "127.0.0.1".parse().unwrap())),
    ));

    let asked = Arc::new(Mutex::new(HashMap::<String, usize>::new()));
    let noted = asked.clone();
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let path = request.uri().path();
            let what = match *request.method() {
                Method::OPTIONS => "/preflight",
                _ => path,
            };
            *noted.lock().unwrap().entry(what.to_owned()).or_default() += 1;
            let (kind, body) = match path {
                "/top" => ("text/html", TOP),
                "/frame" => ("text/html", FRAME),
                "/worker" => ("text/javascript", WORKER),
                "/script" => ("text/javascript", "0;"),
                "/picture" | "/own" | "/preload" => (
                    "image/svg+xml",
                    "<svg xmlns='http://www.w3.org/2000/svg' width='1' height='1'/>",
                ),
                _ => ("text/plain", ""),
            };
            let host = request.headers()["host"].to_str().unwrap();
            let port = host.rsplit(':').next().unwrap();
            let headers = response.headers_mut();
            for (name, value) in [
                (header::CONTENT_TYPE, kind),
                (header::CACHE_CONTROL, "max-age=3600"),
                (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
                (header::ACCESS_CONTROL_ALLOW_METHODS, "PUT"),
                (header::ACCESS_CONTROL_MAX_AGE, "600"),
            ] {
                headers.insert(name, HeaderValue::from_static(value));
            }
            *response.body_mut() = make_body(body.replace("PORT", port).into_bytes());
        },
    );
    let base = url.url().into_url();
    let count = |what: &str| asked.lock().unwrap().get(what).copied().unwrap_or(0);

    // How often c has been asked for each thing after the visit. A second visit below the same
    // site finds what the first one left.
    for (visit, (site, times)) in [("a", 1), ("a", 1), ("b", 2), ("b", 2), ("a", 2)]
        .into_iter()
        .enumerate()
    {
        let mut address: Url = base.join("top").unwrap();
        address
            .set_host(Some(&format!("{site}.localhost")))
            .unwrap();
        // Another document each time, so that nothing is found in the page before.
        address.set_query(Some(&visit.to_string()));
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .url(address)
            .build();
        let limit = page_limit(Duration::from_secs(10));
        spin_for_at_most(&servo_test, limit, || {
            count("/loaded") <= visit || count("/worked") <= visit
        });
        assert_eq!(
            (count("/loaded"), count("/worked")),
            (visit + 1, visit + 1),
            "visit {visit}: {:?}",
            asked.lock().unwrap()
        );
        first_page_seen();
        for what in [
            "/preload",
            "/picture",
            "/script",
            "/frame",
            "/own",
            "/worker",
            "/preflight",
        ] {
            assert_eq!(count(what), times, "{what} after visit {visit}, of {site}");
        }
        assert_eq!(count("/put"), visit + 1);
        drop(webview);
    }
    let _ = server.close();
}

fn test_the_cache_is_kept_apart_by_site_in_one_process() {
    test_the_cache_is_kept_apart_by_site(false);
}

fn test_the_cache_is_kept_apart_by_site_in_several_processes() {
    test_the_cache_is_kept_apart_by_site(true);
}
