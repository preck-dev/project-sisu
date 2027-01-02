// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `document.hasStorageAccess()` and `requestStorageAccess()` (issue #2789). A document has
//! access where it has the cookies of its site (`docs/design/third-party.md`).

use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::header::{CONTENT_TYPE, HeaderValue};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server, replace_host_table};
use servo::{JSValue, WebViewBuilder};
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};

/// Every page says what the two methods give it to the page of the tab.
const SAY: &str = r#"<!DOCTYPE html><body><script>
const ask = async (name, of) => {
    const has = await of.hasStorageAccess().catch((error) => error.name);
    const request = await of.requestStorageAccess().then(() => 'resolved', (error) => error.name);
    top.postMessage(`${name} ${has} ${request}`, '*');
};
"#;

/// The page of the tab: a frame of its own site, one of another, and a sandboxed one.
const TOP: &str = r#"
window.said = [];
addEventListener('message', (event) => said.push(event.data));
const other = `http://127.0.0.1:${location.port}`;
const frame = (src, sandbox) => {
    const iframe = document.createElement('iframe');
    if (sandbox) iframe.sandbox = sandbox;
    iframe.src = src;
    document.body.append(iframe);
};
ask('top', document);
ask('made', document.implementation.createHTMLDocument());
frame('/frame?same');
frame(`${other}/frame?cross`);
frame('/frame?sandboxed', 'allow-scripts');
</script>"#;

/// A frame. That of the other site frames the site of the tab again.
const FRAME: &str = r#"
const name = location.search.slice(1);
ask(name, document);
if (name === 'cross') {
    const iframe = document.createElement('iframe');
    iframe.src = `http://localhost:${location.port}/frame?back`;
    document.body.append(iframe);
}
</script>"#;

const INSECURE: &str = "ask('insecure', document);</script>";

/// What the pages said, sorted.
fn answers(servo_test: &ServoTest, private: bool, url: Url, count: usize) -> Vec<String> {
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .private(private)
        .url(url)
        .build();
    let start = Instant::now();
    loop {
        let said = evaluate_javascript(servo_test, webview.clone(), "said.sort().join(';')");
        if let Ok(JSValue::String(said)) = &said {
            if said.split(';').count() >= count {
                return said.split(';').map(str::to_owned).collect();
            }
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "waited for {count} answers: {said:?}"
        );
        servo_test.servo().spin_event_loop();
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn check(third_party_blocked: bool, excepted: &[&str], private: bool, expected: &[&str]) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.network_cookies_third_party_blocked = third_party_blocked;
        preferences.network_cookies_third_party_allowed_sites =
            excepted.iter().map(|site| (*site).to_owned()).collect();
        builder.preferences(preferences)
    });
    replace_host_table(HashMap::from([
        ("localhost".to_owned(), "127.0.0.1".parse().unwrap()),
        ("insecure.test".to_owned(), "127.0.0.1".parse().unwrap()),
    ]));
    let (_server, url) = make_server(
        |request: HyperRequest<Incoming>,
         response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let page = match request.uri().path() {
                "/frame" => FRAME,
                "/insecure" => INSECURE,
                _ => TOP,
            };
            let before = if page == INSECURE {
                "<script>window.said = []; addEventListener('message', \
                 (event) => said.push(event.data));</script>"
            } else {
                ""
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(format!("{before}{SAY}{page}").into_bytes());
        },
    );
    let mut url = url.url().into_url();
    url.set_host(Some("localhost")).unwrap();

    assert_eq!(
        answers(&servo_test, private, url.clone(), expected.len()),
        expected
    );

    url.set_host(Some("insecure.test")).unwrap();
    url.set_path("/insecure");
    assert_eq!(
        answers(&servo_test, private, url, 1),
        ["insecure false NotAllowedError"]
    );
}

#[test]
fn test_storage_access_is_what_the_cookies_are() {
    check(
        true,
        &[],
        false,
        &[
            "back false NotAllowedError",
            "cross false NotAllowedError",
            "made InvalidStateError InvalidStateError",
            "same true resolved",
            "sandboxed false NotAllowedError",
            "top true resolved",
        ],
    );
}

#[test]
fn test_storage_access_where_third_party_cookies_are_allowed() {
    check(
        false,
        &[],
        false,
        &[
            "back true resolved",
            "cross true resolved",
            "made InvalidStateError InvalidStateError",
            "same true resolved",
            "sandboxed false NotAllowedError",
            "top true resolved",
        ],
    );
}

#[test]
fn test_storage_access_follows_the_exceptions_of_the_person() {
    check(
        true,
        &["localhost"],
        false,
        &[
            "back true resolved",
            "cross true resolved",
            "made InvalidStateError InvalidStateError",
            "same true resolved",
            "sandboxed false NotAllowedError",
            "top true resolved",
        ],
    );
}

/// A private window: neither the setting nor an exception lets an embedded frame through.
#[test]
fn test_storage_access_of_embedded_frames_in_a_private_window() {
    check(
        false,
        &["localhost"],
        true,
        &[
            "back false NotAllowedError",
            "cross false NotAllowedError",
            "made InvalidStateError InvalidStateError",
            "same true resolved",
            "sandboxed false NotAllowedError",
            "top true resolved",
        ],
    );
}
