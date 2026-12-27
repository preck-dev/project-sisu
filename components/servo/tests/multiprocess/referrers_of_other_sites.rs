// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The `Referer` of an honest page that names another site's, which the first process of several
//! lets through (issue #1601, check 67): a frame of another site and the navigation that it makes
//! of itself, and what the scripts of another site import.

use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use http::header::{ACCESS_CONTROL_ALLOW_ORIGIN, CONTENT_TYPE, HeaderValue, REFERER};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::WebViewBuilder;
use servo_config::opts;
use url::Url;

use crate::common::ServoTest;
use crate::spin_for_at_most;

tests![
    test_referrers_of_other_sites_in_one_process,
    test_referrers_of_other_sites_in_several_processes,
];

/// The path of a request and its `Referer`.
type Asked = (String, Option<String>);

/// `/page`, at `localhost`, has a frame and two scripts of `127.0.0.1`: a module that imports
/// `/b.js`, and a classic script that imports `/d.js`. The frame goes on to `/next` by itself.
fn answer(
    log: &Mutex<Vec<Asked>>,
    request: HyperRequest<Incoming>,
    response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>,
) {
    let header = |name: &str| {
        request
            .headers()
            .get(name)
            .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned())
    };
    let path = request.uri().path().to_owned();
    log.lock()
        .expect("not poisoned")
        .push((path.clone(), header(REFERER.as_str())));

    let other = header("host")
        .unwrap_or_default()
        .replace("localhost", "127.0.0.1");
    let (kind, body) = match path.as_str() {
        "/page" => (
            "text/html",
            format!(
                "<!DOCTYPE html><iframe src='http://{other}/frame'></iframe>\
                 <script type='module' src='http://{other}/a.js'></script>\
                 <script src='http://{other}/c.js'></script>"
            ),
        ),
        "/frame" => (
            "text/html",
            "<!DOCTYPE html><script>location = '/next'</script>".to_owned(),
        ),
        "/a.js" => ("text/javascript", "import './b.js';".to_owned()),
        "/c.js" => ("text/javascript", "import('./d.js');".to_owned()),
        _ => ("text/javascript", String::new()),
    };
    response
        .headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static(kind));
    response
        .headers_mut()
        .insert(ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    *response.body_mut() = make_body(body.into_bytes());
}

fn referrers_of_other_sites(multiprocess: bool) {
    let servo_test = Rc::new(ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        builder.opts(opts)
    }));
    servo_test.set_deadline(Duration::from_secs(60));

    let log = Arc::new(Mutex::new(Vec::<Asked>::new()));
    let server_log = log.clone();
    let (server, url) = make_server(move |request, response| {
        answer(&server_log, request, response);
    });
    let page: Url = url.as_url().join("/page").expect("an address");
    let _webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(page.clone())
        .build();

    let asked = |path: &str| -> Option<Option<String>> {
        let find = || {
            log.lock()
                .expect("not poisoned")
                .iter()
                .find(|asked| asked.0 == path)
                .map(|asked| asked.1.clone())
        };
        spin_for_at_most(&servo_test, Duration::from_secs(20), || find().is_none());
        find()
    };

    // To another site, the origin's address alone; to the same one, the whole address.
    let own = page.join("/").expect("an address").to_string();
    let other = own.replace("localhost", "127.0.0.1");
    let expected = [
        ("/frame", Some(own.clone())),
        ("/next", Some(format!("{other}frame"))),
        ("/a.js", Some(own.clone())),
        ("/b.js", Some(format!("{other}a.js"))),
        ("/c.js", Some(own.clone())),
        ("/d.js", Some(format!("{other}c.js"))),
    ]
    .map(|(path, referrer)| (path, Some(referrer)));
    let found = expected.clone().map(|(path, _)| (path, asked(path)));
    server.close();
    assert_eq!(found, expected);
}

fn test_referrers_of_other_sites_in_one_process() {
    referrers_of_other_sites(false);
}

fn test_referrers_of_other_sites_in_several_processes() {
    referrers_of_other_sites(true);
}
