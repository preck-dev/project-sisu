// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Memory reports name what the first process keeps of the pages that a tab has left: the session
//! history, and the requests that the broker remembers of each content process (issue #2610).

use std::rc::Rc;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::WebViewBuilder;
use servo_config::opts;

use crate::common::{ServoTest, WebViewDelegateImpl};
use crate::{FIRST_PAGE_LIMIT, reported_bytes, spin_for_at_most};

tests![test_a_memory_report_names_the_session_history_and_the_noted_requests];

/// The pages that the frame is given, and the bytes of the query in the address of each: what the
/// history keeps of them is much more than anything else in it.
const PAGES: usize = 20;
const QUERY: usize = 4000;

const PAGE: &str = r#"<!DOCTYPE html><title>waiting</title><body><iframe></iframe><script>
const frame = document.querySelector('iframe');
let given = 0;
frame.onload = () => {
  if (given === PAGES) { document.title = 'done'; return; }
  setTimeout(() => { frame.src = '/leaf?' + 'q'.repeat(QUERY) + given++; }, 50);
};
frame.onload();
</script>"#;

fn test_a_memory_report_names_the_session_history_and_the_noted_requests() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        builder.opts(opts)
    });
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let page = match request.uri().path() {
                "/page" => PAGE
                    .replace("PAGES", &PAGES.to_string())
                    .replace("QUERY", &QUERY.to_string()),
                _ => "<!DOCTYPE html><p>a page".to_owned(),
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(page.into_bytes());
        },
    );
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.url().into_url().join("/page").expect("a URL"))
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .build();

    spin_for_at_most(&servo_test, FIRST_PAGE_LIMIT, || {
        webview.page_title().as_deref() != Some("done")
    });
    assert_eq!(webview.page_title().as_deref(), Some("done"));

    // The first page took the place of the initial `about:blank`, and the last is shown.
    let history = reported_bytes(&servo_test, ["constellation", "session-history"]);
    assert!(
        history >= (PAGES - 2) * QUERY,
        "the history is reported with {history} bytes"
    );
    assert!(reported_bytes(&servo_test, ["preck-broker", "noted-requests"]) > 0);
    let _ = server.close();
}
