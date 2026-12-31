// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A page that is gone back to, in a tab with an event loop of its own, goes on to run its
//! timers, the answers to its requests and its messages (issue #2474).
//!
//! The page tells the server what it has run, and the test reads that from the server: a script
//! that the test ran in the page would wake the page's event loop, and hide one that sleeps.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use http::header::{CACHE_CONTROL, CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::WebViewBuilder;
use servo_config::opts;

use crate::common::ServoTest;
use crate::{FIRST_PAGE_LIMIT, spin_for_at_most};

tests![
    test_a_page_gone_back_to_runs_again_in_one_process,
    test_a_page_gone_back_to_runs_again_in_several_processes,
    test_a_page_gone_back_to_from_another_site_runs_again_in_one_process,
    test_a_page_gone_back_to_from_another_site_runs_again_in_several_processes,
];

/// The first page asks the server over and over, as the pages that run the web platform tests do,
/// and leaves for the second page between two requests: a page that is left with a request under
/// way is not kept, and is loaded again when it is gone back to.
const FIRST: &str = "<!DOCTYPE html><title>first</title><script>
let shown;
const gone_back_to = new Promise(resolve => shown = resolve);
const said = new Set();
function say(what) {
    if (!said.has(what)) {
        said.add(what);
        new Image().src = '/said/' + what;
    }
}
addEventListener('pageshow', event => {
    if (!event.persisted) {
        return;
    }
    shown();
    setTimeout(() => say('timer'), 10);
    fetch('/poll').then(answer => answer.text()).then(() => say('fetch'));
    addEventListener('message', () => say('message'), { once: true });
    postMessage('', '*');
});
async function round() {
    await (await fetch('/poll')).text();
    await new Promise(resolve => setTimeout(resolve, 10));
}
(async () => {
    for (let i = 0; i < 3; i++) {
        await round();
    }
    location.href = decodeURIComponent(location.search.slice(1));
    // The loop that was left in the middle goes on when the page is back.
    await gone_back_to;
    while (true) {
        await round();
        say('loop');
    }
})();
</script>";

const SECOND: &str = "<!DOCTYPE html><title>second</title><script>
addEventListener('load', () => setTimeout(() => history.back(), 100));
</script>";

fn a_page_gone_back_to_runs_again(multiprocess: bool, other_site: bool) {
    let servo_test = ServoTest::new_with_builder(move |builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    let limit = FIRST_PAGE_LIMIT;
    servo_test.set_deadline(limit + Duration::from_secs(4));
    let requests = Arc::new(Mutex::new(Vec::<String>::new()));
    let received = requests.clone();
    let (_server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let path = request.uri().path();
            received.lock().unwrap().push(path.to_owned());
            let body = match path {
                "/first" => FIRST,
                "/second" => SECOND,
                _ => "",
            };
            let headers = response.headers_mut();
            headers.insert(
                CONTENT_TYPE,
                HeaderValue::from_static("text/html; charset=utf-8"),
            );
            // Each round of the first page's loop is to go to the server.
            if path == "/poll" {
                headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
            }
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    let mut first = url.url().into_url();
    first.set_host(Some("localhost")).expect("a host");
    first.set_path("/first");
    let mut second = first.clone();
    second.set_path("/second");
    if other_site {
        second.set_host(Some("127.0.0.1")).expect("a host");
    }
    first.set_query(Some(second.as_str()));

    let tab = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(first)
        .build();
    tab.show();

    let has = |path: &str| requests.lock().unwrap().iter().any(|seen| seen == path);
    let ran = ["/said/timer", "/said/fetch", "/said/message", "/said/loop"];
    spin_for_at_most(&servo_test, limit, || !ran.iter().all(|path| has(path)));

    assert!(has("/second"), "the second page was never asked for");
    let loads = requests
        .lock()
        .unwrap()
        .iter()
        .filter(|path| *path == "/first")
        .count();
    assert_eq!(loads, 1, "the first page was loaded again instead of kept");
    let not_run: Vec<&str> = ran.into_iter().filter(|path| !has(path)).collect();
    assert!(
        not_run.is_empty(),
        "after going back the page did not run: {not_run:?}"
    );
}

fn test_a_page_gone_back_to_runs_again_in_one_process() {
    a_page_gone_back_to_runs_again(false, false);
}

fn test_a_page_gone_back_to_runs_again_in_several_processes() {
    a_page_gone_back_to_runs_again(true, false);
}

fn test_a_page_gone_back_to_from_another_site_runs_again_in_one_process() {
    a_page_gone_back_to_runs_again(false, true);
}

fn test_a_page_gone_back_to_from_another_site_runs_again_in_several_processes() {
    a_page_gone_back_to_runs_again(true, true);
}
