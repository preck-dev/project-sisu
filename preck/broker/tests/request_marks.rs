// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a request may not say of itself (issue #877, check 43 of
//! `docs/design/process-broker.md`): `nothing_that_the_first_process_says` in `src/resource.rs`.
//!
//! The first process marks its own requests, and the network writes some of what a request holds.
//! A content process writes the whole request, so it can write these too. The tests say which
//! values are refused, for every way to send a request, and that what an honest page sends goes on.

use std::sync::{Arc, mpsc};
use std::time::Duration;

use http::{HeaderMap, HeaderName, HeaderValue, Method};
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{
    RedirectMode, Referrer, RequestBuilder, RequestMode, RequestPurpose, ResponseTainting,
};
use net_traits::response::ResponseInit;
use net_traits::{CoreResourceMsg, FetchChannels, FetchResponseMsg};
use preck_broker::{ProcessRecord, resource};
use servo_base::generic_channel::{GenericCallback, lazy_callback};
use servo_base::id::{TEST_PIPELINE_ID, TEST_WEBVIEW_ID};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;

const OWN: &str = "http://www.own.example/page.html";
const NEXT: &str = "http://www.own.example/next.html";

fn url(text: &str) -> ServoUrl {
    ServoUrl::parse(text).expect("an address")
}

/// A process with one page, which it may navigate to `OWN` once, and whose navigation may follow
/// the redirect from there to `NEXT` once.
fn process() -> Arc<ProcessRecord> {
    let record = ProcessRecord::quiet("test");
    record.hold_url(&url(OWN));
    record.hold_pipeline(TEST_PIPELINE_ID, TEST_WEBVIEW_ID, &url(OWN));
    record.name_page(TEST_PIPELINE_ID, &url(OWN));
    record.hold_answer(TEST_PIPELINE_ID, &url(OWN), Some(&url(NEXT)));
    record
}

fn request(mode: RequestMode) -> RequestBuilder {
    RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::for_url(url(OWN)).expect("not a blob address"),
        Referrer::NoReferrer,
    )
    .origin(url(OWN).origin())
    .mode(mode)
    .pipeline_id(Some(TEST_PIPELINE_ID))
    .redirect_mode(RedirectMode::Manual)
}

fn callback() -> (
    GenericCallback<FetchResponseMsg>,
    mpsc::Receiver<FetchResponseMsg>,
) {
    let (sender, received) = mpsc::channel();
    let callback = GenericCallback::new(move |message| {
        if let Ok(message) = message {
            let _ = sender.send(message);
        }
    })
    .expect("a callback");
    (callback, received)
}

fn fetch(builder: RequestBuilder) -> CoreResourceMsg {
    CoreResourceMsg::Fetch(builder, FetchChannels::ResponseMsg(callback().0))
}

type Change<'a> = &'a dyn Fn(RequestBuilder) -> RequestBuilder;

/// Every way to send a request that is no navigation, each changed by `change`.
fn subresources(change: Change) -> Vec<(&'static str, CoreResourceMsg)> {
    let websocket = RequestMode::WebSocket {
        protocols: Vec::new(),
        original_url: url("ws://www.own.example/socket"),
    };
    let (_actions, action_receiver) = lazy_callback();
    vec![
        ("no-cors", fetch(change(request(RequestMode::NoCors)))),
        ("cors", fetch(change(request(RequestMode::CorsMode)))),
        (
            "same-origin",
            fetch(change(request(RequestMode::SameOrigin))),
        ),
        (
            "a prefetch",
            CoreResourceMsg::Fetch(
                change(request(RequestMode::NoCors)),
                FetchChannels::Prefetch,
            ),
        ),
        (
            "a WebSocket",
            CoreResourceMsg::Fetch(
                change(request(websocket)),
                FetchChannels::WebSocket {
                    event_sender: profile_traits::generic_callback::GenericCallback::new(|_| {})
                        .expect("a callback"),
                    action_receiver,
                },
            ),
        ),
    ]
}

/// The two ways to send a navigation, each changed by `change`.
fn navigations(change: Change) -> Vec<(&'static str, CoreResourceMsg)> {
    vec![
        (
            "a navigation",
            fetch(change(request(RequestMode::Navigate))),
        ),
        (
            "a redirect that is followed",
            CoreResourceMsg::FetchRedirect(
                change(request(RequestMode::Navigate)),
                ResponseInit {
                    url: url(OWN),
                    headers: HeaderMap::from_iter([(
                        http::header::LOCATION,
                        http::HeaderValue::from_str(url(NEXT).as_str()).expect("a header"),
                    )]),
                    status_code: 302,
                    referrer: None,
                    location_url: Some(Ok(url(NEXT))),
                },
                callback().0,
            ),
        ),
    ]
}

fn every_way(change: Change) -> Vec<(&'static str, CoreResourceMsg)> {
    let mut ways = subresources(change);
    ways.extend(navigations(change));
    ways
}

/// The ways that may carry any method and header of a script (check 47): `cors` with the flag
/// that `Request` and `XMLHttpRequest` set, `same-origin` and a WebSocket.
fn ways_with_a_preflight(change: Change) -> Vec<(&'static str, CoreResourceMsg)> {
    let flagged = |builder: RequestBuilder| change(builder).unsafe_request(true);
    let mut ways = subresources(&flagged);
    ways.retain(|(name, _)| matches!(*name, "cors" | "same-origin" | "a WebSocket"));
    ways
}

/// The request as it goes on to the network, or why it is refused.
fn passed(record: &Arc<ProcessRecord>, message: CoreResourceMsg) -> Result<RequestBuilder, String> {
    match resource::rule(record, message) {
        Some(CoreResourceMsg::Fetch(builder, _) | CoreResourceMsg::FetchRedirect(builder, ..)) => {
            Ok(builder)
        },
        Some(other) => panic!("not a request: {other:?}"),
        None => Err(record.refusals().last().expect("a refusal").reason.clone()),
    }
}

fn with_header(name: &str) -> impl Fn(RequestBuilder) -> RequestBuilder {
    with_values(name, &["https://www.other.example"])
}

/// A header with one or more values, each in a line of its own.
fn with_values(name: &str, values: &[&str]) -> impl Fn(RequestBuilder) -> RequestBuilder {
    let mut headers = HeaderMap::new();
    for value in values {
        headers.append(
            HeaderName::from_bytes(name.as_bytes()).expect("a name"),
            HeaderValue::from_str(value).expect("a value"),
        );
    }
    move |builder| builder.headers(headers.clone())
}

fn with_method(name: &str) -> impl Fn(RequestBuilder) -> RequestBuilder {
    let method = Method::from_bytes(name.as_bytes()).expect("a method");
    move |builder| builder.method(method.clone())
}

/// The content blocker is not asked about the window's own download, and does not count what it
/// stops of a request that reads ahead or that refreshes a kept copy. So a content process may
/// say none of the three, whatever way it sends the request.
#[test]
fn check_43_a_request_with_a_mark_of_the_first_process_is_refused() {
    for purpose in [
        RequestPurpose::OwnDownload,
        RequestPurpose::ReadingAhead,
        RequestPurpose::BackgroundRefresh,
    ] {
        let record = process();
        for (name, message) in every_way(&|builder| builder.purpose(purpose)) {
            let reason = passed(&record, message).expect_err(name);
            assert!(
                reason.contains(&format!("marked as {purpose:?}")),
                "{name}, {purpose:?}: {reason}"
            );
        }
        // The refusals used nothing up: the same requests without the mark go on.
        for (name, message) in every_way(&|builder| builder) {
            let builder = passed(&record, message).expect(name);
            // A prefetch goes on with a sender of the first process (#532), which therefore
            // marks it, as the network would have.
            let marked = if name == "a prefetch" {
                RequestPurpose::ReadingAhead
            } else {
                RequestPurpose::Normal
            };
            assert_eq!(builder.purpose, marked, "{name}");
        }
    }

    // The page that asked is told.
    let (callback, received) = callback();
    let message = CoreResourceMsg::Fetch(
        request(RequestMode::NoCors).purpose(RequestPurpose::OwnDownload),
        FetchChannels::ResponseMsg(callback),
    );
    assert!(resource::rule(&process(), message).is_none());
    let answer = received.recv_timeout(Duration::from_secs(10));
    assert!(
        matches!(answer, Ok(FetchResponseMsg::ProcessResponse(_, Err(_)))),
        "{answer:?}"
    );
}

/// The network works out how an answer is filtered (the tainting). Every request begins as
/// "basic", and no script changes it.
#[test]
fn check_43_a_request_that_says_how_its_answer_is_filtered_is_refused() {
    for tainting in [ResponseTainting::CorsTainting, ResponseTainting::Opaque] {
        let record = process();
        for (name, message) in every_way(&|builder| builder.response_tainting(tainting)) {
            let reason = passed(&record, message).expect_err(name);
            assert!(
                reason.contains("how its answer is to be filtered"),
                "{name}: {reason}"
            );
        }
    }
}

/// The network writes these headers itself, but not on every request: a `GET` has no `Origin`, and
/// a request without cookies has no `Cookie`. What the process wrote would then go out, and say
/// another origin than the one that check 7 looked at.
#[test]
fn check_43_a_header_that_only_the_network_writes_is_refused() {
    for header in [
        "Accept-Charset",
        "Accept-Encoding",
        "Access-Control-Request-Headers",
        "Access-Control-Request-Method",
        "Access-Control-Request-Private-Network",
        "Connection",
        "Content-Length",
        "Cookie",
        "Cookie2",
        "Date",
        "DNT",
        "Expect",
        "Host",
        "Keep-Alive",
        "Origin",
        "Referer",
        "Set-Cookie",
        "TE",
        "Trailer",
        "Transfer-Encoding",
        "Upgrade",
        "Via",
        "Sec-Fetch-Site",
        "Sec-Purpose",
        "Proxy-Authorization",
    ] {
        let record = process();
        for (name, message) in subresources(&with_header(header)) {
            let reason = passed(&record, message).expect_err(name);
            assert!(
                reason.contains(&format!("the header {}", header.to_lowercase())),
                "{name}, {header}: {reason}"
            );
        }
    }
}

/// What the engine writes for a page, and what a page's script may write, goes on as it is.
#[test]
fn check_43_a_header_that_a_page_may_write_goes_on() {
    for header in [
        "Accept",
        "Accept-Language",
        "Authorization",
        "Cache-Control",
        "Content-Type",
        "If-None-Match",
        "Last-Event-ID",
        "Range",
        "User-Agent",
        "Security",
        "Proxy",
        "X-Origin",
    ] {
        let record = process();
        for (name, message) in ways_with_a_preflight(&with_header(header)) {
            let builder = passed(&record, message).expect(name);
            assert!(builder.headers.contains_key(header), "{name}, {header}");
        }
        assert_eq!(record.refused(), 0);
    }
}

/// The window may give a load any header (`UrlRequest::headers`), and the page's process sends it
/// with the navigation. The constellation says which ones the load has (check 52).
#[test]
fn check_43_a_navigation_keeps_the_headers_that_the_window_gave_it() {
    for header in ["Accept-Encoding", "Referer", "Sec-Fetch-Site"] {
        let record = process();
        let load = with_header(header)(request(RequestMode::Navigate)).headers;
        record.note_load(TEST_PIPELINE_ID, &load, false);
        for (name, message) in navigations(&with_header(header)) {
            let builder = passed(&record, message).expect(name);
            assert!(builder.headers.contains_key(header), "{name}, {header}");
        }
        assert_eq!(record.refused(), 0);
    }
}

/// `Request` and `XMLHttpRequest` throw for these methods, in any case, and `Headers` drops the
/// headers that ask a server for one of them. Forms and navigations use `GET` and `POST`. The
/// network does not look at the method, so the gate does.
#[test]
fn check_43_a_method_that_no_script_may_write_is_refused() {
    for method in ["CONNECT", "TRACE", "TRACK", "Trace"] {
        let record = process();
        for (name, message) in every_way(&with_method(method)) {
            let reason = passed(&record, message).expect_err(name);
            assert!(
                reason.contains(&format!(
                    "with the method {method}, which no script may use"
                )),
                "{name}, {method}: {reason}"
            );
        }
    }
    for (header, values) in [
        ("X-HTTP-Method-Override", &["TRACE"][..]),
        ("X-Method-Override", &["track"][..]),
        ("X-HTTP-Method", &["Connect"][..]),
        // One of several, in one line and in two.
        ("X-HTTP-Method-Override", &["PUT, TRACE"][..]),
        ("X-HTTP-Method-Override", &["PUT", "TRACE"][..]),
    ] {
        let record = process();
        for (name, message) in every_way(&with_values(header, values)) {
            let reason = passed(&record, message).expect_err(name);
            assert!(
                reason.contains(&format!(
                    "the header {} and a method",
                    header.to_lowercase()
                )),
                "{name}, {header}: {values:?}: {reason}"
            );
        }
    }
}

/// A script may use every other method, and may ask for one with these headers.
#[test]
fn check_43_a_method_that_a_script_may_write_goes_on() {
    for method in ["GET", "HEAD", "POST", "PUT", "DELETE", "PATCH", "TRACES"] {
        let record = process();
        for (name, message) in ways_with_a_preflight(&with_method(method)) {
            let builder = passed(&record, message).expect(name);
            assert_eq!(builder.method.as_str(), method, "{name}");
        }
        assert_eq!(record.refused(), 0);
    }
    for (header, value) in [
        ("X-HTTP-Method-Override", "PUT"),
        ("X-HTTP-Method", "PATCH"),
        ("X-Method-Override", "DELETE"),
        // The value counts only in the three headers.
        ("X-Method", "TRACE"),
    ] {
        let record = process();
        for (name, message) in ways_with_a_preflight(&with_values(header, &[value])) {
            let builder = passed(&record, message).expect(name);
            assert_eq!(builder.headers[header], value, "{name}, {header}");
        }
        assert_eq!(record.refused(), 0);
    }
}
