// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A frame whose document the page around it cannot read gets a history entry for each page that
//! it is given, as any frame does: a sandboxed one by `srcdoc`, one of another site by `src`.
//! Only the initial `about:blank` is replaced (issue #1719).

use std::rc::Rc;
use std::time::Instant;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use preck_broker::trail;
use servo::{Preferences, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, WebViewDelegateImpl};
use crate::{FIRST_PAGE_LIMIT, spin_for_at_most};

tests![
    test_a_sandboxed_frame_keeps_its_srcdoc_entries_in_one_process,
    test_a_sandboxed_frame_keeps_its_srcdoc_entries_in_several_processes,
    test_a_frame_of_another_site_keeps_its_src_entries_in_one_process,
    test_a_frame_of_another_site_keeps_its_src_entries_in_several_processes,
];

/// The document of the frame: it tells the page around it what its text is, a while after it
/// has loaded, so that what the frame is given next does not take its place in the history.
const FRAME: &str = r#"<!DOCTYPE html><p id="t">NAME</p><script>
addEventListener('load', () => setTimeout(() => {
  parent.postMessage(document.getElementById('t').textContent, '*');
}, 100));
</script>"#;

/// The page around the frame. Its title is what the frame has told it, one page after the other.
/// The frame is given its first page only when its initial `about:blank` has long loaded, and
/// its second one when the first has said so.
const PAGE: &str = r#"<!DOCTYPE html><title>waiting</title><body><script>
const said = [];
const frame = document.createElement('iframe');
SANDBOX
const give = text => { GIVE };
addEventListener('message', event => {
  said.push(event.data);
  document.title = said.join(' ');
  if (said.length === 1) give('second');
});
document.body.append(frame);
setTimeout(() => give('first'), 500);
</script>"#;

#[derive(Clone, Copy)]
enum Given {
    /// By `srcdoc`, to a sandboxed frame.
    Srcdoc,
    /// By `src`, from another site.
    Src,
}

fn a_frame_keeps_its_entries(multiprocess: bool, given: Given) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        // No page that was left is kept, so that Back makes it again and it says its text.
        let mut preferences = Preferences::default();
        preferences.session_history_max_length = 0;
        builder.opts(opts).preferences(preferences)
    });
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let page = match request.uri().path() {
                "/page" => match given {
                    Given::Srcdoc => PAGE
                        .replace("SANDBOX", "frame.sandbox = 'allow-scripts';")
                        .replace(
                            "GIVE",
                            &format!(
                                "frame.srcdoc = atob('{}').replace('NAME', text);",
                                base64(FRAME.as_bytes())
                            ),
                        ),
                    Given::Src => PAGE.replace("SANDBOX", "").replace(
                        "GIVE",
                        "frame.src = `http://127.0.0.1:${location.port}/${text}`;",
                    ),
                },
                path => FRAME.replace("NAME", path.trim_start_matches('/')),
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
    let wait_for = |wanted: &str| {
        let left = FIRST_PAGE_LIMIT.saturating_sub(start.elapsed());
        spin_for_at_most(&servo_test, left, || {
            webview.page_title().as_deref() != Some(wanted)
        });
        assert_eq!(webview.page_title().as_deref(), Some(wanted));
    };

    wait_for("first second");
    webview.go_back(1);
    wait_for("first second first");
    // The first page took the place of the initial `about:blank`.
    assert!(!webview.can_go_back());
    webview.go_forward(1);
    wait_for("first second first second");

    let _ = server.close();
    assert_eq!(trail::refusals(), Vec::<String>::new());
}

/// Base64 for `atob`, so that the frame's document needs no escaping in the page's script.
fn base64(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn test_a_sandboxed_frame_keeps_its_srcdoc_entries_in_one_process() {
    a_frame_keeps_its_entries(false, Given::Srcdoc);
}

fn test_a_sandboxed_frame_keeps_its_srcdoc_entries_in_several_processes() {
    a_frame_keeps_its_entries(true, Given::Srcdoc);
}

fn test_a_frame_of_another_site_keeps_its_src_entries_in_one_process() {
    a_frame_keeps_its_entries(false, Given::Src);
}

fn test_a_frame_of_another_site_keeps_its_src_entries_in_several_processes() {
    a_frame_keeps_its_entries(true, Given::Src);
}
