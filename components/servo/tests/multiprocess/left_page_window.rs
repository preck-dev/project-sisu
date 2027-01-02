// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A page that is being left reaches its own window as `window`, not that of the next page
//! (issue #2755).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{Server, make_body, make_server};
use servo::{JSValue, WebViewBuilder};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{comes_true, first_page_seen, page_limit, spin_for_at_most, wait_for_title};

tests![
    test_a_left_page_has_its_window_before_one_of_its_origin_in_one_process,
    test_a_left_page_has_its_window_before_one_of_its_origin_in_several_processes,
    test_a_left_page_has_its_window_before_one_of_its_site_in_one_process,
    test_a_left_page_has_its_window_before_one_of_its_site_in_several_processes,
    test_a_left_page_has_its_window_before_one_of_another_site_in_one_process,
    test_a_left_page_has_its_window_before_one_of_another_site_in_several_processes,
];

/// The page that is left. In each handler it reads `window.x`, writes that down and sends it,
/// and then tries to change the page that `window` is.
const LEFT: &str = r#"<!DOCTYPE html><title>left</title><body><script>
window.x = 'mine';
const tell = (event) => {
  let read;
  try { read = String(window.x); } catch (error) { read = error.name; }
  localStorage.setItem(event, read);
  navigator.sendBeacon(`/beacon/${event}-${read}`);
  const leak = () => { try { window.leaked = event; } catch {} };
  leak();
  Promise.resolve().then(leak);
  setTimeout(leak);
  for (const attempt of [
    () => { window.location.href = '/taken'; },
    () => {
      window.document.open();
      window.document.write('<title>taken</title>');
      window.document.close();
    },
    () => window.stop(),
  ]) {
    try { attempt(); } catch {}
  }
};
addEventListener('pagehide', () => tell('pagehide'));
document.addEventListener('visibilitychange', () => tell('visibilitychange'));
addEventListener('unload', () => tell('unload'));
</script>"#;

const NEXT: &str = "<!DOCTYPE html><title>next</title>";

type Beacons = Arc<Mutex<Vec<String>>>;

/// A server of [`LEFT`] at `/left` and of [`NEXT`] everywhere else, its address as `localhost`,
/// and the beacons that have reached it.
fn server() -> (Server, Url, Beacons) {
    let beacons = Beacons::default();
    let received = beacons.clone();
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let path = request.uri().path();
            if let Some(beacon) = path.strip_prefix("/beacon/") {
                received.lock().unwrap().push(beacon.to_owned());
            }
            let body = if path == "/left" { LEFT } else { NEXT };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    let mut url = url.url().into_url();
    url.set_host(Some("localhost")).unwrap();
    (server, url, beacons)
}

/// Where the page that comes next is from, seen from the page that is left.
#[derive(PartialEq)]
enum Next {
    SameOrigin,
    /// Another port: one script thread has both pages, and they may not reach each other.
    SameSite,
    AnotherSite,
}

fn test_a_left_page_has_its_window(multiprocess: bool, next: Next) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    let (_server, base, beacons) = server();
    let (_other_server, other_base, _) = server();
    let mut next_page = if next == Next::SameSite {
        other_base.join("next").unwrap()
    } else {
        base.join("next").unwrap()
    };
    if next == Next::AnotherSite {
        next_page.set_host(Some("127.0.0.1")).unwrap();
    }

    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(base.join("left").unwrap())
        .build();
    assert!(wait_for_title(&servo_test, &webview, "left"));
    assert!(comes_true(
        &servo_test,
        &webview,
        "document.readyState === 'complete'"
    ));
    first_page_seen();
    webview.load(next_page);

    spin_for_at_most(&servo_test, page_limit(Duration::from_secs(8)), || {
        beacons.lock().unwrap().len() < 3
    });
    let stays = "document.title === 'next' && location.pathname === '/next' && \
                 document.readyState === 'complete' && window.leaked === undefined";
    assert!(comes_true(&servo_test, &webview, stays));
    spin_for_at_most(&servo_test, Duration::from_millis(500), || true);
    assert!(comes_true(&servo_test, &webview, stays));

    let mut received = beacons.lock().unwrap().clone();
    received.sort();
    assert_eq!(
        received,
        ["pagehide-mine", "unload-mine", "visibilitychange-mine"]
    );

    let reader = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(base.join("empty").unwrap())
        .build();
    assert!(wait_for_title(&servo_test, &reader, "next"));
    let written = evaluate_javascript(
        &servo_test,
        reader,
        "['pagehide', 'visibilitychange', 'unload'].map((e) => localStorage.getItem(e)).join()",
    );
    assert_eq!(written, Ok(JSValue::String("mine,mine,mine".into())));
}

fn test_a_left_page_has_its_window_before_one_of_its_origin_in_one_process() {
    test_a_left_page_has_its_window(false, Next::SameOrigin);
}

fn test_a_left_page_has_its_window_before_one_of_its_origin_in_several_processes() {
    test_a_left_page_has_its_window(true, Next::SameOrigin);
}

fn test_a_left_page_has_its_window_before_one_of_its_site_in_one_process() {
    test_a_left_page_has_its_window(false, Next::SameSite);
}

fn test_a_left_page_has_its_window_before_one_of_its_site_in_several_processes() {
    test_a_left_page_has_its_window(true, Next::SameSite);
}

fn test_a_left_page_has_its_window_before_one_of_another_site_in_one_process() {
    test_a_left_page_has_its_window(false, Next::AnotherSite);
}

fn test_a_left_page_has_its_window_before_one_of_another_site_in_several_processes() {
    test_a_left_page_has_its_window(true, Next::AnotherSite);
}
