// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A frame of another site that goes to other pages by itself: by a link, a form, a redirect, a
//! `javascript:` URL and to `about:blank`. The process of the page around it is told that it does,
//! and nothing of where to or with what (issue #1287). `about:srcdoc`, which only the `srcdoc`
//! attribute may make, is an error page to every other navigation.

use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use http::header::{CONTENT_LENGTH, CONTENT_TYPE, HeaderValue, LOCATION};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse, StatusCode};
use net::test_util::{Server, make_body, make_server};
use preck_broker::trail;
use servo::{JSValue, Preferences, WebView, WebViewBuilder};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};
use crate::{FIRST_PAGE_LIMIT, spin_for_at_most};

tests![
    test_a_frame_of_another_site_goes_on_in_one_process,
    test_a_frame_of_another_site_goes_on_in_several_processes,
    test_about_srcdoc_is_an_error_page_in_one_process,
    test_about_srcdoc_is_an_error_page_in_several_processes,
];

/// The document of the frame. `step` says where it is; each one tells the page around it, and goes
/// on to the next. Everything with `hushed` in it is for the frame and the server only.
const FRAME: &str = r#"<!DOCTYPE html>
<a id="link" href="/frame?step=link&hushed-link">link</a>
<form id="post" method="post" action="/307?hushed-form">
<input name="hushed-body" value="1"></form>
<script>
const step = new URLSearchParams(location.search).get('step');
parent.postMessage(step, '*');
const next = {
  start: () => document.getElementById('link').click(),
  link: () => document.getElementById('post').submit(),
  posted: () => { location.href = '/302?hushed-location'; },
  redirected: () => {
    location.href = "javascript:'<script>addEventListener(\"message\", e => location.href = e.data);"
      + "parent.postMessage(\"hushed-script\", \"*\")<\/script>'";
  },
};
addEventListener('load', () => next[step]?.());
</script>"#;

/// The page around the frame. Its title is what the frame has told it, one step after the other.
/// The page that the `javascript:` URL gave goes where it is told: first to `about:srcdoc`, which
/// does nothing, then to `about:blank`. Then the frame is given another page by `src`.
const PAGE: &str = r#"<!DOCTYPE html><title>waiting</title><script>
const said = [];
function say(what) {
  said.push(what);
  document.title = said.join(' ');
}
const tell = address => frame.contentWindow.postMessage(address, '*');
addEventListener('message', event => {
  say(event.data.replace('hushed-', ''));
  if (event.data !== 'hushed-script') return;
  setTimeout(() => {
    tell('about:srcdoc');
    setTimeout(() => {
      frame.onload = () => {
        frame.onload = null;
        say('blank');
        setTimeout(() => { frame.src = `http://127.0.0.1:${location.port}/frame?step=away`; }, 200);
      };
      tell('about:blank');
    }, 500);
  }, 500);
});
const frame = document.createElement('iframe');
frame.src = `http://127.0.0.1:${location.port}/frame?step=start`;
addEventListener('DOMContentLoaded', () => document.body.append(frame));
</script>"#;

/// How the server was asked for the pages that a redirect leads to: the query, the method and the
/// length of the body.
type Asked = Arc<Mutex<Vec<(String, String, Option<String>)>>>;

fn server(asked: Asked) -> (Server, Url) {
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let path = request.uri().path().to_owned();
            let query = request.uri().query().unwrap_or_default().to_owned();
            let method = request.method().to_string();
            let length = request
                .headers()
                .get(CONTENT_LENGTH)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned);
            if let Some((status, to)) = match path.as_str() {
                "/307" => Some((
                    StatusCode::TEMPORARY_REDIRECT,
                    "/frame?step=posted&hushed-307",
                )),
                "/302" => Some((StatusCode::FOUND, "/frame?step=redirected&hushed-302")),
                _ => None,
            } {
                *response.status_mut() = status;
                response
                    .headers_mut()
                    .insert(LOCATION, HeaderValue::from_static(to));
                return;
            }
            let page = if path == "/page" {
                PAGE
            } else {
                if query.contains("step=posted") || query.contains("step=redirected") {
                    asked.lock().unwrap().push((query, method, length));
                }
                FRAME
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(page.as_bytes().to_vec());
        },
    );
    (server, url.url().into_url())
}

fn a_frame_of_another_site_goes_on(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        // No page that was left is kept, so that Back makes it again.
        let mut preferences = Preferences::default();
        preferences.session_history_max_length = 0;
        builder.opts(opts).preferences(preferences)
    });
    let asked = Asked::default();
    let (server, mut url) = server(asked.clone());
    url.set_host(Some("localhost")).expect("a host");
    trail::keep();

    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.join("/page").expect("a URL"))
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .build();
    let wanted = "start link posted redirected script blank away";
    // One limit for all the waits: `nextest` ends a test after 20 seconds, without its message.
    let start = Instant::now();
    let left = || FIRST_PAGE_LIMIT.saturating_sub(start.elapsed());
    spin_for_at_most(&servo_test, left(), || {
        webview.page_title().as_deref() != Some(wanted)
    });
    let title = webview.page_title();
    // The frame's `about:blank` page was left and is not kept: Back makes it again, when the
    // page that made it is gone.
    if multiprocess && title.as_deref() == Some(wanted) {
        webview.go_back(1);
        spin_for_at_most(&servo_test, left(), || blank_pages().len() < 2);
    }
    let _ = server.close();

    assert_eq!(title.as_deref(), Some(wanted));
    let asked = asked.lock().unwrap().clone();
    let asked: Vec<_> = asked
        .iter()
        .map(|(query, method, length)| (query.as_str(), method.as_str(), length.as_deref()))
        .collect();
    assert_eq!(
        asked,
        [
            // The form's body, `hushed-body=1`, is sent on to where the 307 leads.
            ("step=posted&hushed-307", "POST", Some("13")),
            ("step=redirected&hushed-302", "GET", None),
        ]
    );
    assert_eq!(trail::refusals(), Vec::<String>::new());

    if !multiprocess {
        return;
    }
    let loads = trail::loads();
    // The link, the form, the `location`, the `javascript:` URL and `about:blank`: each asked the
    // parent. `about:srcdoc` did not.
    let to_parent: Vec<_> = loads
        .iter()
        .filter(|sent| sent.message == "NavigateIframe")
        .collect();
    assert_eq!(to_parent.len(), 5, "{loads:#?}");
    let parent = &to_parent[0].process;
    for sent in &to_parent {
        assert_eq!(&sent.process, parent);
        for empty in ["data: None", "js_eval_result: None", "headers: {}"] {
            assert!(sent.load.contains(empty), "{empty} is not in {sent:?}");
        }
    }
    for sent in loads.iter().filter(|sent| sent.process == *parent) {
        assert!(!sent.load.contains("hushed"), "{sent:?}");
    }
    // The loads do say these things to the frame's own process, so the search above can find them.
    assert!(
        loads
            .iter()
            .any(|sent| sent.process != *parent && sent.load.contains("hushed-link")),
        "{loads:#?}"
    );
    assert!(
        loads.iter().all(|sent| !sent.load.contains("about:srcdoc")),
        "{loads:#?}"
    );
    // The `about:blank` page and the one that Back made of it: neither in the parent's process.
    let blank = blank_pages();
    assert_eq!(blank.len(), 2, "{loads:#?}");
    assert!(
        blank.iter().all(|sent| sent.process != *parent),
        "{blank:#?}"
    );
}

/// The `about:blank` pages that the frame asked for: what they say of its address tells them from
/// the others.
fn blank_pages() -> Vec<trail::Sent> {
    let mut loads = trail::loads();
    loads.retain(|sent| {
        sent.message == "SpawnPipeline" &&
            sent.load.contains("about:blank") &&
            sent.load.contains("hushed")
    });
    loads
}

fn test_a_frame_of_another_site_goes_on_in_one_process() {
    a_frame_of_another_site_goes_on(false);
}

fn test_a_frame_of_another_site_goes_on_in_several_processes() {
    a_frame_of_another_site_goes_on(true);
}

/// A page with a `srcdoc` frame and a frame of its own site, which it sends to `about:srcdoc`.
const SRCDOC: &str = r#"<!DOCTYPE html><title>waiting</title>
<iframe id="kept" srcdoc="kept"></iframe><iframe id="sent" src="/empty"></iframe>
<script>
addEventListener('load', () => {
  const sent = document.getElementById('sent');
  sent.onload = () => { document.title = 'sent'; };
  sent.contentWindow.location.href = 'about:srcdoc';
});
</script>"#;

/// Whether `script` comes to answer `true` in the page of `webview`, within
/// [`FIRST_PAGE_LIMIT`] of `start`.
fn comes_to(servo_test: &ServoTest, webview: &WebView, script: &str, start: Instant) -> bool {
    while start.elapsed() < FIRST_PAGE_LIMIT {
        if evaluate_javascript(servo_test, webview.clone(), script) == Ok(JSValue::Boolean(true)) {
            return true;
        }
        spin_for_at_most(servo_test, Duration::from_millis(100), || true);
    }
    false
}

fn about_srcdoc_is_an_error_page(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        builder.opts(opts)
    });
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let page = if request.uri().path() == "/page" {
                SRCDOC
            } else {
                ""
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(page.as_bytes().to_vec());
        },
    );
    let url = url.url().into_url();
    let open = |url: Url| {
        WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .url(url)
            .delegate(Rc::new(WebViewDelegateImpl::default()))
            .build()
    };
    let error = "document.body.textContent.includes('Unsupported scheme')";

    // One limit for all the waits: `nextest` ends a test after 20 seconds, without its message.
    let start = Instant::now();
    // A frame: the error page is of another origin than the page around it, so reading its
    // document throws. The `srcdoc` attribute makes its page as before.
    let webview = open(url.join("/page").expect("a URL"));
    let frames = comes_to(
        &servo_test,
        &webview,
        "document.title === 'sent' && \
         (() => { try { document.getElementById('sent').contentWindow.document; } \
         catch { return true; } return false; })() && \
         document.getElementById('kept').contentDocument.body.textContent === 'kept'",
        start,
    );
    assert!(frames, "the frames of the page");

    // A tab that its own page sends there.
    let _ = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "location.href = 'about:srcdoc'",
    );
    assert!(comes_to(&servo_test, &webview, error, start), "its page");

    // A tab that is opened there.
    let opened = open(Url::parse("about:srcdoc").expect("a URL"));
    assert!(comes_to(&servo_test, &opened, error, start), "opened");

    let _ = server.close();
    assert_eq!(trail::refusals(), Vec::<String>::new());
}

fn test_about_srcdoc_is_an_error_page_in_one_process() {
    about_srcdoc_is_an_error_page(false);
}

fn test_about_srcdoc_is_an_error_page_in_several_processes() {
    about_srcdoc_is_an_error_page(true);
}
