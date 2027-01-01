// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The HTTP cache keeps text in the bytes that it came in, and unpacks it at each use
//! (issue #2576).

use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use bytes::Bytes;
use crossbeam_channel::unbounded;
use devtools_traits::{ChromeToDevtoolsControlMsg, DevtoolsControlMsg, NetworkEvent};
use flate2::Compression;
use flate2::write::{GzEncoder, ZlibEncoder};
use http::header::{CACHE_CONTROL, CONTENT_ENCODING, CONTENT_TYPE, ETAG, IF_NONE_MATCH, RANGE};
use http::{HeaderValue, StatusCode};
use http_body_util::combinators::BoxBody;
use hyper::body::Incoming;
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::async_runtime::{self, spawn_blocking_task};
use net::fetch::methods::FetchContext;
use net::http_cache::{HttpCache, HttpCacheAssignment};
use net::test_util::{make_body, make_server};
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{Referrer, Request, RequestBuilder};
use net_traits::response::{ContentCoding, PackedBody, Response, ResponseBody};
use net_traits::{ResourceFetchTiming, ResourceTimingType};
use servo_base::id::{TEST_PIPELINE_ID, TEST_WEBVIEW_ID};
use servo_config::prefs::Preferences;
use servo_url::ServoUrl;

use crate::{fetch_with_context, new_fetch_context, new_fetch_context_with_cache};

const LINE: &[u8] = b"function answer() { return 'the same words again and again'; }\n";

fn text() -> Vec<u8> {
    LINE.repeat(20)
}

/// [`text`] as `brotli -q 11` writes it.
const BROTLI: &[u8] = b"\x1b\xeb\x04\x10\x8c\xc4\x38\x16\xf2\xa6\x2b\x82\x8f\x3a\x65\x67\
    \xaf\x4f\x83\x9c\x28\xa0\x04\x87\x1c\x38\xbc\x2d\x08\x22\x8a\x58\x73\x8c\xf3\x81\xe6\x9b\
    \x87\x69\xe2\xcd\x15\xd9\x91\xbe\xb6\x16\x23\xce\x21\xf8\x19\xe9\x69";

/// [`text`] as `zstd -19` writes it.
const ZSTD: &[u8] = b"\x28\xb5\x2f\xfd\x60\xec\x03\xed\x01\x00\x92\x43\x0c\x11\xb0\xeb\x2c\
    \xdb\xb6\x5f\x33\x49\x28\x9b\x93\x50\xa7\x55\xf9\x2a\x31\x20\x9e\x04\xb3\xf9\x55\x89\xf2\
    \x6d\x98\xbd\xeb\xca\xbe\xa6\x16\xbe\xec\x9a\xf2\xe1\x87\x60\x7d\xbd\xf9\x65\xaa\x95\x75\
    \x27\x02\x00\xaa\x08\xe1\x6b\x2a\x56\xa0";

/// The SHA-384 of [`text`].
const INTEGRITY: &str = "sha384-CRWYih+xGR2BOHpYGZ+Y+TxdFbVgYhTxeb06DyhAKTcaBOT6Fs2ihzvZmaBnt1PQ";

fn gzip(plain: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(plain).unwrap();
    encoder.finish().unwrap()
}

fn deflate(plain: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(plain).unwrap();
    encoder.finish().unwrap()
}

/// A server of one answer, and the number of requests that it was asked.
fn server(
    coding: &'static str,
    content_type: &'static str,
    cache_control: &'static str,
    body: Vec<u8>,
) -> (net::test_util::Server, UrlWithBlobClaim, Arc<AtomicUsize>) {
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    let handler =
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            count.fetch_add(1, Ordering::SeqCst);
            let headers = response.headers_mut();
            headers.insert(CACHE_CONTROL, HeaderValue::from_static(cache_control));
            headers.insert(ETAG, HeaderValue::from_static("\"one\""));
            if request.headers().contains_key(IF_NONE_MATCH) {
                *response.status_mut() = StatusCode::NOT_MODIFIED;
                return;
            }
            headers.insert(CONTENT_ENCODING, HeaderValue::from_static(coding));
            headers.insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
            *response.body_mut() = make_body(body.clone());
        };
    let (server, url) = make_server(handler);
    (server, url, asked)
}

fn script_server(
    coding: &'static str,
    body: Vec<u8>,
) -> (net::test_util::Server, UrlWithBlobClaim, Arc<AtomicUsize>) {
    server(coding, "text/javascript", "max-age=36000", body)
}

fn request(url: &UrlWithBlobClaim) -> Request {
    RequestBuilder::new(None, url.clone(), Referrer::NoReferrer)
        .origin(url.origin())
        .pipeline_id(Some(TEST_PIPELINE_ID))
        .policy_container(Default::default())
        .build()
}

fn body_of(response: &Response) -> Vec<u8> {
    match &*response.actual_response().body.lock() {
        ResponseBody::Done(bytes) => bytes.clone(),
        body => panic!("not a whole body: {body:?}"),
    }
}

/// The bytes that the memory cache holds for the address.
fn held(context: &FetchContext, url: &UrlWithBlobClaim) -> u64 {
    let state = context.state.clone();
    let request = request(url);
    spawn_blocking_task(async move { state.http_cache.body_bytes(&request).await })
}

#[test]
fn text_is_kept_as_received_and_unpacked_at_each_use() {
    let _runtime = async_runtime::init_async_runtime();
    for (coding, packed) in [
        ("gzip", gzip(&text())),
        ("deflate", deflate(&text())),
        ("br", BROTLI.to_vec()),
        ("zstd", ZSTD.to_vec()),
    ] {
        let (server, url, asked) = script_server(coding, packed.clone());
        let mut context = new_fetch_context(None, None, None);

        let first = fetch_with_context(request(&url), &mut context);
        assert_eq!(body_of(&first), text(), "{coding}");
        assert_eq!(held(&context, &url), packed.len() as u64, "{coding}");
        for _ in 0..2 {
            let again = fetch_with_context(request(&url), &mut context);
            assert_eq!(body_of(&again), text(), "{coding}");
        }
        assert_eq!(held(&context, &url), packed.len() as u64, "{coding}");
        assert_eq!(asked.load(Ordering::SeqCst), 1, "{coding}");
        server.close();
    }
}

#[test]
fn what_is_not_text_or_does_not_get_smaller_is_kept_unpacked() {
    let _runtime = async_runtime::init_async_runtime();
    for (content_type, plain) in [("image/png", text()), ("text/plain", b"x".to_vec())] {
        let (server, url, _) = server("gzip", content_type, "max-age=36000", gzip(&plain));
        let mut context = new_fetch_context(None, None, None);
        let response = fetch_with_context(request(&url), &mut context);
        assert_eq!(body_of(&response), plain, "{content_type}");
        assert_eq!(held(&context, &url), plain.len() as u64, "{content_type}");
        server.close();
    }
}

#[test]
fn a_range_of_a_packed_answer_is_cut_from_the_unpacked_bytes() {
    let _runtime = async_runtime::init_async_runtime();
    let (server, url, asked) = script_server("gzip", gzip(&text()));
    let mut context = new_fetch_context(None, None, None);
    fetch_with_context(request(&url), &mut context);

    let mut ranged = request(&url);
    ranged
        .headers
        .insert(RANGE, HeaderValue::from_static("bytes=9-14"));
    let part = fetch_with_context(ranged, &mut context);
    assert_eq!(
        part.actual_response().status.try_code(),
        Some(StatusCode::PARTIAL_CONTENT)
    );
    assert_eq!(body_of(&part), text()[9..=14]);
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    server.close();
}

#[test]
fn integrity_is_checked_on_the_unpacked_bytes_of_a_packed_answer() {
    let _runtime = async_runtime::init_async_runtime();
    let (server, url, asked) = script_server("gzip", gzip(&text()));
    let mut context = new_fetch_context(None, None, None);
    fetch_with_context(request(&url), &mut context);

    let mut right = request(&url);
    right.integrity_metadata = INTEGRITY.to_owned();
    let response = fetch_with_context(right, &mut context);
    assert!(!response.is_network_error());
    assert_eq!(body_of(&response), text());

    let mut wrong = request(&url);
    wrong.integrity_metadata = INTEGRITY.replace('C', "D");
    assert!(fetch_with_context(wrong, &mut context).is_network_error());
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    server.close();
}

#[test]
fn the_developer_tools_get_the_unpacked_bytes_of_a_packed_answer() {
    let _runtime = async_runtime::init_async_runtime();
    let (server, url, asked) = script_server("gzip", gzip(&text()));
    let mut context = new_fetch_context(None, None, None);
    fetch_with_context(request(&url), &mut context);

    let (sender, receiver) = unbounded();
    context.devtools_chan = Some(sender);
    // The tools are told only of the requests of a tab.
    let mut of_a_tab = request(&url);
    of_a_tab.target_webview_id = Some(TEST_WEBVIEW_ID);
    fetch_with_context(of_a_tab, &mut context);
    let shown = receiver
        .try_iter()
        .find_map(|message| match message {
            DevtoolsControlMsg::FromChrome(ChromeToDevtoolsControlMsg::NetworkEvent(
                _,
                NetworkEvent::HttpResponse(response),
            )) => response.body,
            _ => None,
        })
        .expect("a response with a body");
    assert_eq!(shown.data.to_vec(), text());
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    server.close();
}

#[test]
fn a_packed_answer_that_the_server_renews_is_unpacked_and_stays_packed() {
    let _runtime = async_runtime::init_async_runtime();
    let packed = gzip(&text());
    let (server, url, asked) = server("gzip", "text/javascript", "max-age=0", packed.clone());
    let mut context = new_fetch_context(None, None, None);
    for _ in 0..3 {
        let response = fetch_with_context(request(&url), &mut context);
        assert_eq!(body_of(&response), text());
    }
    assert_eq!(asked.load(Ordering::SeqCst), 3);
    assert_eq!(held(&context, &url), packed.len() as u64);
    server.close();
}

#[test]
fn a_packed_answer_goes_to_the_disk_cache_and_comes_back() {
    let _runtime = async_runtime::init_async_runtime();
    let folder = tempfile::tempdir().unwrap();
    servo_config::prefs::set(Preferences {
        network_http_disk_cache_enabled: true,
        ..Default::default()
    });
    let (server, url, asked) = script_server("gzip", gzip(&text()));
    let path = folder.path().to_owned();
    let mut earlier = new_fetch_context_with_cache(None, None, None, Some(path.clone()));
    fetch_with_context(request(&url), &mut earlier);
    let state = earlier.state.clone();
    spawn_blocking_task(async move { state.http_cache.drain_to_disk().await });

    let mut later = new_fetch_context_with_cache(None, None, None, Some(path));
    let response = fetch_with_context(request(&url), &mut later);
    assert_eq!(body_of(&response), text());
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    server.close();
}

/// The answer is stored while its body still arrives, or after it has ended.
#[tokio::test]
async fn the_bytes_are_taken_before_and_after_the_answer_is_stored() {
    let url = ServoUrl::parse("https://servo.org/script").unwrap();
    let request = RequestBuilder::new(
        None,
        UrlWithBlobClaim::new(url.clone(), None),
        Referrer::NoReferrer,
    )
    .pipeline_id(Some(TEST_PIPELINE_ID))
    .origin(url.origin())
    .build();
    for stored_first in [true, false] {
        let packed = gzip(&text());
        let length = packed.len();
        let timing = ResourceFetchTiming::new(ResourceTimingType::Navigation);
        let mut response = Response::new(url.clone(), timing);
        response
            .headers
            .insert(CACHE_CONTROL, HeaderValue::from_static("max-age=36000"));
        *response.body.lock() = ResponseBody::Done(text());
        let cache = HttpCache::new(HttpCacheAssignment::Private);
        let arrive = |response: &Response| {
            response.as_received.arrived(PackedBody {
                coding: ContentCoding::Gzip,
                bytes: packed.clone().into_boxed_slice(),
                length: text().len(),
            })
        };
        if stored_first {
            cache.store(&request, &response).await;
            arrive(&response);
        } else {
            arrive(&response);
            cache.store(&request, &response).await;
        }

        assert_eq!(cache.body_bytes(&request).await, length as u64);
        // The cache has let go of the unpacked bytes.
        assert!(response.body.is_unique(), "stored first: {stored_first}");
        let stored = cache
            .construct_response(&request, &mut None)
            .await
            .expect("a stored answer");
        assert_eq!(*stored.body.lock(), ResponseBody::Done(text()));
    }
}

/// Nine answers of the same length in a cache whose limit is eight times their packed length:
/// unpacked, each one alone would be over its share.
#[tokio::test]
async fn the_limit_of_bytes_counts_what_is_kept() {
    let packed = gzip(&text());
    let cache = HttpCache::new(HttpCacheAssignment::Private);
    cache.set_max_bytes(8 * packed.len() as u64);
    let request = |number: usize| {
        let url = ServoUrl::parse(&format!("https://servo.org/{number}")).unwrap();
        RequestBuilder::new(
            None,
            UrlWithBlobClaim::new(url.clone(), None),
            Referrer::NoReferrer,
        )
        .pipeline_id(Some(TEST_PIPELINE_ID))
        .origin(url.origin())
        .build()
    };
    for number in 0..9 {
        let timing = ResourceFetchTiming::new(ResourceTimingType::Navigation);
        let mut response = Response::new(request(number).current_url(), timing);
        response
            .headers
            .insert(CACHE_CONTROL, HeaderValue::from_static("max-age=36000"));
        *response.body.lock() = ResponseBody::Done(text());
        cache.store(&request(number), &response).await;
        response.as_received.arrived(PackedBody {
            coding: ContentCoding::Gzip,
            bytes: packed.clone().into_boxed_slice(),
            length: text().len(),
        });
        let body = response.body.clone();
        drop(response);
        cache.trim(&body, false);
        if number == 7 {
            for earlier in 0..8 {
                assert!(cache.holds(&request(earlier)).await, "{earlier}");
            }
        }
    }
    assert!(!cache.holds(&request(0)).await);
    assert!(cache.holds(&request(8)).await);
}
