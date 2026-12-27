// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A `srcdoc` frame keeps its text over a reload, and over Back and Forward to the page that was
//! reloaded, sandboxed or not (issue #1347).

use std::rc::Rc;
use std::time::Instant;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use preck_broker::trail;
use servo::{Preferences, WebView, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};
use crate::{FIRST_PAGE_LIMIT, spin_for_at_most};

tests![
    test_a_srcdoc_frame_keeps_its_text_in_one_process,
    test_a_srcdoc_frame_keeps_its_text_in_several_processes,
    test_a_sandboxed_srcdoc_frame_keeps_its_text_in_one_process,
    test_a_sandboxed_srcdoc_frame_keeps_its_text_in_several_processes,
];

/// The document of the frame: it tells the page around it what its text is, a while after it
/// has loaded, so that what it is told to do next does not take its place in the history.
const FRAME: &str = r#"<!DOCTYPE html><p id="t">NAME</p><script>
addEventListener('load', () => setTimeout(() => {
  parent.postMessage(document.getElementById('t').textContent, '*');
}, 100));
addEventListener('message', event => ({
  reload: () => location.reload(),
  next: () => { location.href = '/next'; },
  fragment: () => { location.hash = 'a'; location.reload(); },
})[event.data]());
</script>"#;

/// The page around the frame. Its title is what the frame has told it, one page after the other.
/// The frame shows `/first`, and is then given the `srcdoc` attribute, and a sandbox only
/// then.
const PAGE: &str = r#"<!DOCTYPE html><title>waiting</title><body><script>
const said = [];
const frame = document.createElement('iframe');
addEventListener('message', event => {
  said.push(event.data);
  document.title = said.join(' ');
  if (said.length === 1) {
    SANDBOX
    frame.srcdoc = atob('SRCDOC');
  }
});
frame.src = '/first';
document.body.append(frame);
</script>"#;

fn a_srcdoc_frame_keeps_its_text(multiprocess: bool, sandboxed: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        // No page that was left is kept, so that Back and Forward make it again.
        let mut preferences = Preferences::default();
        preferences.session_history_max_length = 0;
        builder.opts(opts).preferences(preferences)
    });
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let frame = |name: &str| FRAME.replace("NAME", name);
            let page = match request.uri().path() {
                "/page" => {
                    let sandbox = if sandboxed {
                        "frame.sandbox = 'allow-scripts';"
                    } else {
                        ""
                    };
                    PAGE.replace("SANDBOX", sandbox)
                        .replace("SRCDOC", &base64(frame("text").as_bytes()))
                },
                path => frame(path.trim_start_matches('/')),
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

    // One limit for all the waits: `nextest` ends a test after 20 seconds, without its message.
    let start = Instant::now();
    let mut wanted = String::from("first text");
    let wait_for = |wanted: &str| {
        let left = FIRST_PAGE_LIMIT.saturating_sub(start.elapsed());
        spin_for_at_most(&servo_test, left, || {
            webview.page_title().as_deref() != Some(wanted)
        });
        assert_eq!(webview.page_title().as_deref(), Some(wanted));
    };
    wait_for(&wanted);

    let tell = |webview: &WebView, what: &str| {
        let script = format!("frame.contentWindow.postMessage('{what}', '*')");
        let _ = evaluate_javascript(&servo_test, webview.clone(), script);
    };
    let mut then = |step: &dyn Fn(&WebView), page: &str| {
        step(&webview);
        wanted = format!("{wanted} {page}");
        wait_for(&wanted);
    };

    then(&|webview| tell(webview, "reload"), "text");
    then(
        &|webview| {
            webview.go_back(1);
        },
        "first",
    );
    then(
        &|webview| {
            webview.go_forward(1);
        },
        "text",
    );
    then(&|webview| tell(webview, "next"), "next");
    then(
        &|webview| {
            webview.go_back(1);
        },
        "text",
    );
    // The reload of the frame that the page around it asks for, which a sandbox does not let it.
    if !sandboxed {
        then(
            &|webview| {
                let _ = evaluate_javascript(
                    &servo_test,
                    webview.clone(),
                    "frame.contentWindow.location.reload()",
                );
            },
            "text",
        );
    }
    // With a fragment added to its address the frame has its text all the same.
    then(&|webview| tell(webview, "fragment"), "text");

    let _ = server.close();
    assert_eq!(trail::refusals(), Vec::<String>::new());
}

/// Base64 for `atob`, so that the frame's document needs no escaping in the page's script.
fn base64(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn test_a_srcdoc_frame_keeps_its_text_in_one_process() {
    a_srcdoc_frame_keeps_its_text(false, false);
}

fn test_a_srcdoc_frame_keeps_its_text_in_several_processes() {
    a_srcdoc_frame_keeps_its_text(true, false);
}

fn test_a_sandboxed_srcdoc_frame_keeps_its_text_in_one_process() {
    a_srcdoc_frame_keeps_its_text(false, true);
}

fn test_a_sandboxed_srcdoc_frame_keeps_its_text_in_several_processes() {
    a_srcdoc_frame_keeps_its_text(true, true);
}
