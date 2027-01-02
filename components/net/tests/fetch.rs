/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::collections::HashMap;
use std::io::{Read, Write};
use std::iter::FromIterator;
use std::net::TcpListener;
use std::path::Path;
use std::str::FromStr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};
use std::{fs, thread};

use base64::Engine as _;
use content_security_policy as csp;
use crossbeam_channel::{Sender, unbounded};
use devtools_traits::{
    HttpRequest as DevtoolsHttpRequest, HttpResponse as DevtoolsHttpResponse,
    HttpResponseBody as DevtoolsHttpResponseBody,
};
use headers::{
    AccessControlAllowCredentials, AccessControlAllowHeaders, AccessControlAllowMethods,
    AccessControlAllowOrigin, AccessControlMaxAge, CacheControl, ContentLength, ContentType, ETag,
    Expires, HeaderMapExt, IfNoneMatch, LastModified, Pragma, StrictTransportSecurity, UserAgent,
};
use http::header::{self, HeaderMap, HeaderName, HeaderValue};
use http::{Method, StatusCode};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use ipc_channel::ipc;
use ipc_channel::router::ROUTER;
use mime::{self, Mime};
use net::async_runtime::spawn_blocking_task;
use net::connector::CACertificates;
use net::fetch::cors_cache::CorsCache;
use net::fetch::methods::{self, FetchContext};
use net::filemanager_thread::FileManager;
use net::hsts::{HstsEntry, HstsPreloadList};
use net::protocols::ProtocolRegistry;
use net::request_interceptor::RequestInterceptor;
use net_traits::blob_url_store::{BlobTokenCommunicator, UrlWithBlobClaim};
use net_traits::filemanager_thread::FileTokenCheck;
use net_traits::http_status::HttpStatus;
use net_traits::request::{
    BodyChunkRequest, BodyChunkResponse, BodySource, Destination, InsecureRequestsPolicy, Origin,
    RedirectMode, Referrer, Request, RequestBody, RequestBuilder, RequestClient, RequestMode,
};
use net_traits::response::{CacheState, Response, ResponseBody, ResponseType};
use net_traits::third_party::{self, Above, NetworkPartition};
use net_traits::{
    FetchTaskTarget, IncludeSubdomains, NetworkError, ReferrerPolicy, get_current_locale,
};
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer};
use servo_base::generic_channel::GenericSharedMemory;
use servo_base::id::{TEST_PIPELINE_ID, TEST_WEBVIEW_ID};
use servo_url::{ImmutableOrigin, ServoUrl};
use tokio::sync::Mutex as TokioMutex;
use uuid::Uuid;

use crate::http_loader::{devtools_response_with_body, expect_devtools_http_request};
use crate::{
    DEFAULT_USER_AGENT, create_generic_embedder_proxy, create_generic_embedder_proxy_and_receiver,
    create_http_state, fetch, fetch_with_context, fetch_with_cors_cache, make_body, make_server,
    make_ssl_server, mock_origin, new_fetch_context, replace_host_table,
};

// TODO write a struct that impls Handler for storing test values

#[test]
fn test_fetch_response_is_not_network_error() {
    static MESSAGE: &'static [u8] = b"";
    let handler =
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            *response.body_mut() = make_body(MESSAGE.to_vec());
        };
    let (server, url) = make_server(handler);

    let request = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url.clone(), Referrer::NoReferrer)
        .origin(url.origin())
        .policy_container(Default::default())
        .build();
    let fetch_response = fetch(request, None);
    let _ = server.close();

    if fetch_response.is_network_error() {
        panic!("fetch response shouldn't be a network error");
    }
}

#[test]
fn test_fetch_on_bad_port_is_network_error() {
    let url = ServoUrl::parse("http://www.example.org:6667").unwrap();
    let request = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::new(url.clone(), None),
        Referrer::NoReferrer,
    )
    .origin(url.origin())
    .policy_container(Default::default())
    .build();
    let fetch_response = fetch(request, None);
    assert!(fetch_response.is_network_error());
    let fetch_error = fetch_response.get_network_error().unwrap();
    assert_eq!(fetch_error, &NetworkError::InvalidPort)
}

#[test]
fn test_fetch_response_body_matches_const_message() {
    static MESSAGE: &'static [u8] = b"Hello World!";
    let handler =
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            *response.body_mut() = make_body(MESSAGE.to_vec());
        };
    let (server, url) = make_server(handler);

    let request = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url.clone(), Referrer::NoReferrer)
        .origin(url.origin())
        .policy_container(Default::default())
        .build();
    let fetch_response = fetch(request, None);
    let _ = server.close();

    assert!(!fetch_response.is_network_error());
    assert_eq!(fetch_response.response_type, ResponseType::Basic);

    match *fetch_response.body.lock() {
        ResponseBody::Done(ref body) => {
            assert_eq!(&**body, MESSAGE);
        },
        _ => panic!(),
    };
}

#[test]
fn test_fetch_aboutblank() {
    let url = ServoUrl::parse("about:blank").unwrap();
    let request = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::new(url.clone(), None),
        Referrer::NoReferrer,
    )
    .origin(url.origin())
    .policy_container(Default::default())
    .build();

    let fetch_response = fetch(request, None);
    // We should see an opaque-filtered response.
    assert_eq!(fetch_response.response_type, ResponseType::Opaque);
    assert!(!fetch_response.is_network_error());
    assert_eq!(fetch_response.headers.len(), 0);
    let resp_body = fetch_response.body.lock();
    assert_eq!(*resp_body, ResponseBody::Empty);

    // The underlying response behind the filter should
    // have a 0-byte body.
    let actual_response = fetch_response.actual_response();
    assert!(!actual_response.is_network_error());
    let resp_body = actual_response.body.lock();
    assert_eq!(*resp_body, ResponseBody::Done(vec![]));
}

#[test]
fn test_fetch_blob() {
    use net_traits::blob_url_store::BlobBuf;

    struct FetchResponseCollector {
        sender: Sender<Response>,
        buffer: Vec<u8>,
        expected: Vec<u8>,
    }

    impl FetchTaskTarget for FetchResponseCollector {
        fn process_request_body(&mut self, _: &Request) {}
        fn process_response(&mut self, _: &Request, _: &Response) {}
        fn process_response_chunk(&mut self, _: &Request, chunk: bytes::Bytes) {
            self.buffer.extend_from_slice(&chunk);
        }
        /// Fired when the response is fully fetched
        fn process_response_eof(&mut self, _: &Request, response: &Response) {
            assert_eq!(self.buffer, self.expected);
            let _ = self.sender.send(response.clone());
        }
        fn process_csp_violations(&mut self, _: &Request, _: Vec<csp::Violation>) {}

        fn process_response_length_hint(&mut self, _: &Request, _: usize) {}
    }

    let context = new_fetch_context(None, None, None);

    let bytes = b"content";
    let blob_buf = BlobBuf {
        filename: Some("test .txt".into()),
        type_string: "text/plain".into(),
        size: bytes.len() as u64,
        bytes: Bytes::from_owner(bytes),
    };

    let origin = ServoUrl::parse("http://www.example.org/").unwrap();

    let id = Uuid::new_v4();
    context
        .filemanager
        .promote_memory(id.clone(), blob_buf, true, origin.origin(), None);
    let url = ServoUrl::parse(&format!("blob:{}{}", origin.as_str(), id.simple())).unwrap();

    let request = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::from_url_without_having_claimed_blob(url.clone()),
        Referrer::NoReferrer,
    )
    .origin(origin.origin())
    .policy_container(Default::default())
    .build();

    let (sender, receiver) = unbounded();

    let mut target = FetchResponseCollector {
        sender,
        buffer: vec![],
        expected: bytes.to_vec(),
    };

    spawn_blocking_task(methods::fetch(request, &mut target, &context));

    let fetch_response = receiver.recv().unwrap();
    assert!(!fetch_response.is_network_error());

    assert_eq!(fetch_response.headers.len(), 2);

    let content_type: Mime = fetch_response
        .headers
        .typed_get::<ContentType>()
        .unwrap()
        .into();
    assert_eq!(content_type, mime::TEXT_PLAIN);

    let content_length: ContentLength = fetch_response.headers.typed_get().unwrap();
    assert_eq!(content_length.0, bytes.len() as u64);

    assert_eq!(*fetch_response.body.lock(), ResponseBody::Receiving(vec![]));
}

#[test]
fn test_file() {
    let path = Path::new("../../components/net/tests/test.css")
        .canonicalize()
        .unwrap();
    let url = ServoUrl::from_file_path(path.clone()).unwrap();

    let request = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::new(url.clone(), None),
        Referrer::NoReferrer,
    )
    .origin(url.origin())
    .policy_container(Default::default())
    .build();

    let mut context = new_fetch_context(None, None, None);
    let fetch_response = fetch_with_context(request, &mut context);

    // We should see an opaque-filtered response.
    assert_eq!(fetch_response.response_type, ResponseType::Opaque);

    assert!(!fetch_response.is_network_error());
    assert_eq!(fetch_response.headers.len(), 0);
    let resp_body = fetch_response.body.lock();
    assert_eq!(*resp_body, ResponseBody::Empty);

    // The underlying response behind the filter should
    // have the file's MIME type and contents.
    let actual_response = fetch_response.actual_response();
    assert!(!actual_response.is_network_error());
    assert_eq!(actual_response.headers.len(), 2);
    let content_type: Mime = actual_response
        .headers
        .typed_get::<ContentType>()
        .unwrap()
        .into();
    assert_eq!(content_type, mime::TEXT_CSS);

    let file = fs::read(path).unwrap();

    let content_size: u64 = actual_response
        .headers
        .typed_get::<ContentLength>()
        .unwrap()
        .0;
    assert_eq!(content_size, file.len() as u64);

    let resp_body = actual_response.body.lock();

    match *resp_body {
        ResponseBody::Done(ref val) => {
            assert_eq!(val, &file);
        },
        _ => panic!(),
    }
}

#[test]
fn test_fetch_ftp() {
    let url = ServoUrl::parse("ftp://not-supported").unwrap();
    let request = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::new(url.clone(), None),
        Referrer::NoReferrer,
    )
    .origin(url.origin())
    .policy_container(Default::default())
    .build();
    let fetch_response = fetch(request, None);
    assert!(fetch_response.is_network_error());
}

#[test]
fn test_fetch_bogus_scheme() {
    let url = ServoUrl::parse("bogus://whatever").unwrap();
    let request = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::new(url.clone(), None),
        Referrer::NoReferrer,
    )
    .origin(url.origin())
    .policy_container(Default::default())
    .build();
    let fetch_response = fetch(request, None);
    assert!(fetch_response.is_network_error());
}

#[test]
fn test_cors_preflight_fetch() {
    static ACK: &'static [u8] = b"ACK";
    let state = Arc::new(AtomicUsize::new(0));
    let handler =
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            if request.method() == Method::OPTIONS &&
                state.clone().fetch_add(1, Ordering::SeqCst) == 0
            {
                assert!(
                    request
                        .headers()
                        .contains_key(header::ACCESS_CONTROL_REQUEST_METHOD)
                );
                assert!(
                    !request
                        .headers()
                        .contains_key(header::ACCESS_CONTROL_REQUEST_HEADERS)
                );
                assert!(
                    !request
                        .headers()
                        .get(header::REFERER)
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .contains("a.html")
                );
                response
                    .headers_mut()
                    .typed_insert(AccessControlAllowOrigin::ANY);
                response
                    .headers_mut()
                    .typed_insert(AccessControlAllowCredentials);
                response
                    .headers_mut()
                    .typed_insert(AccessControlAllowMethods::from_iter(vec![Method::GET]));
            } else {
                response
                    .headers_mut()
                    .typed_insert(AccessControlAllowOrigin::ANY);
                *response.body_mut() = make_body(ACK.to_vec());
            }
        };
    let (server, url) = make_server(handler);

    let origin = url.origin();
    let target_url = url.clone().join("a.html").unwrap();
    let mut request = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        url,
        Referrer::ReferrerUrl(target_url),
    )
    .origin(origin)
    .policy_container(Default::default())
    .build();
    request.referrer_policy = ReferrerPolicy::Origin;
    request.use_cors_preflight = true;
    request.mode = RequestMode::CorsMode;
    let fetch_response = fetch(request, None);
    let _ = server.close();

    assert!(!fetch_response.is_network_error());
    match *fetch_response.body.lock() {
        ResponseBody::Done(ref body) => assert_eq!(&**body, ACK),
        _ => panic!(),
    };
}

/// The safelisted headers may hold 1,024 bytes together. With one byte more the other site is
/// asked first, about each of their names.
#[test]
fn test_cors_preflight_when_safelisted_headers_are_too_long_together() {
    // In the last case the page sets no `Accept`: fetch adds one, which does not count either.
    for (first, more, expected) in [
        (header::ACCEPT, 0, None),
        (
            header::ACCEPT,
            1,
            Some("accept,accept-language,content-language"),
        ),
        (header::CONTENT_LANGUAGE, 0, None),
    ] {
        let asked = Arc::new(Mutex::new(None));
        let asked_by_server = asked.clone();
        let handler =
            move |request: HyperRequest<Incoming>,
                  response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
                response
                    .headers_mut()
                    .typed_insert(AccessControlAllowOrigin::ANY);
                if request.method() == Method::OPTIONS {
                    *asked_by_server.lock().unwrap() = request
                        .headers()
                        .get(header::ACCESS_CONTROL_REQUEST_HEADERS)
                        .map(|names| names.to_str().unwrap().to_owned());
                    response.headers_mut().insert(
                        header::ACCESS_CONTROL_ALLOW_HEADERS,
                        HeaderValue::from_static("accept,accept-language,content-language"),
                    );
                }
            };
        let (server, url) = make_server(handler);

        let long = HeaderValue::from_str(&"a".repeat(128)).unwrap();
        let mut headers = HeaderMap::new();
        for _ in 0..4 {
            headers.append(first.clone(), long.clone());
            headers.append(header::CONTENT_LANGUAGE, long.clone());
        }
        // Without this one, fetch adds an `Accept-Language` of its own, which does not count.
        if more > 0 {
            headers.append(header::ACCEPT_LANGUAGE, HeaderValue::from_static("a"));
        }
        let request = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url, Referrer::NoReferrer)
            .policy_container(Default::default())
            .origin(mock_origin())
            .mode(RequestMode::CorsMode)
            .unsafe_request(true)
            .headers(headers)
            .build();
        let response = fetch(request, None);
        let _ = server.close();

        assert!(!response.is_network_error(), "{more}");
        assert_eq!(asked.lock().unwrap().as_deref(), expected, "{more}");
    }
}

#[test]
fn test_cors_preflight_cache_fetch() {
    static ACK: &'static [u8] = b"ACK";
    let state = Arc::new(AtomicUsize::new(0));
    let counter = state.clone();
    let mut cache = CorsCache::default();
    let handler =
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            if request.method() == Method::OPTIONS &&
                state.clone().fetch_add(1, Ordering::SeqCst) == 0
            {
                assert!(
                    request
                        .headers()
                        .contains_key(header::ACCESS_CONTROL_REQUEST_METHOD)
                );
                assert!(
                    !request
                        .headers()
                        .contains_key(header::ACCESS_CONTROL_REQUEST_HEADERS)
                );
                response
                    .headers_mut()
                    .typed_insert(AccessControlAllowOrigin::ANY);
                response
                    .headers_mut()
                    .typed_insert(AccessControlAllowCredentials);
                response
                    .headers_mut()
                    .typed_insert(AccessControlAllowMethods::from_iter(vec![Method::GET]));
                response
                    .headers_mut()
                    .typed_insert(AccessControlMaxAge::from(Duration::new(6000, 0)));
            } else {
                response
                    .headers_mut()
                    .typed_insert(AccessControlAllowOrigin::ANY);
                *response.body_mut() = make_body(ACK.to_vec());
            }
        };
    let (server, url) = make_server(handler);

    let mut request = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url, Referrer::NoReferrer)
        .policy_container(Default::default())
        .origin(mock_origin())
        .build();
    request.use_cors_preflight = true;
    request.mode = RequestMode::CorsMode;
    let wrapped_request0 = request.clone();
    let wrapped_request1 = request.clone();
    let wrapped_request2 = request.clone();
    let wrapped_request3 = request;

    let fetch_response0 = fetch_with_cors_cache(wrapped_request0, &mut cache);
    let fetch_response1 = fetch_with_cors_cache(wrapped_request1, &mut cache);
    let _ = server.close();

    assert!(!fetch_response0.is_network_error() && !fetch_response1.is_network_error());

    // The response from the CORS-preflight cache was used
    assert_eq!(1, counter.load(Ordering::SeqCst));

    // The entry exists in the CORS-preflight cache, in the part of requests that name no page
    let partition = NetworkPartition::of_the_browser();
    assert_eq!(
        true,
        cache.match_method(&wrapped_request2, &partition, &Method::GET)
    );
    assert_eq!(
        true,
        cache.match_method(&wrapped_request3, &partition, &Method::GET)
    );

    match *fetch_response0.body.lock() {
        ResponseBody::Done(ref body) => assert_eq!(&**body, ACK),
        _ => panic!(),
    };
    match *fetch_response1.body.lock() {
        ResponseBody::Done(ref body) => assert_eq!(&**body, ACK),
        _ => panic!(),
    };
}

#[test]
fn test_cors_preflight_max_age() {
    // What the server sends, what is kept, and how many preflights two requests need.
    let two_hours = 2 * 60 * 60;
    for (sent, kept, preflights) in [
        (0, 0, 2),
        (600, 600, 1),
        (two_hours + 1, two_hours, 1),
        (u64::MAX, two_hours, 1),
    ] {
        let counter = Arc::new(AtomicUsize::new(0));
        let asked = counter.clone();
        let handler =
            move |request: HyperRequest<Incoming>,
                  response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
                if request.method() == Method::OPTIONS {
                    asked.fetch_add(1, Ordering::SeqCst);
                    response
                        .headers_mut()
                        .typed_insert(AccessControlAllowMethods::from_iter(vec![Method::PUT]));
                    response
                        .headers_mut()
                        .typed_insert(AccessControlMaxAge::from(Duration::from_secs(sent)));
                }
                response
                    .headers_mut()
                    .typed_insert(AccessControlAllowOrigin::ANY);
            };
        let (server, url) = make_server(handler);

        let mut request = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url, Referrer::NoReferrer)
            .method(Method::PUT)
            .policy_container(Default::default())
            .origin(mock_origin())
            .build();
        request.use_cors_preflight = true;
        request.mode = RequestMode::CorsMode;

        let mut cache = CorsCache::default();
        let first = fetch_with_cors_cache(request.clone(), &mut cache);
        assert!(!first.is_network_error(), "{sent}");
        assert_eq!(cache.max_ages(), [Duration::from_secs(kept)], "{sent}");
        let second = fetch_with_cors_cache(request, &mut cache);
        assert!(!second.is_network_error(), "{sent}");
        assert_eq!(counter.load(Ordering::SeqCst), preflights, "{sent}");
        let _ = server.close();
    }
}

#[test]
fn test_cors_preflight_cache_with_the_largest_max_age() {
    let url = ServoUrl::parse("http://example.org/").unwrap();
    let url = UrlWithBlobClaim::from_url_without_having_claimed_blob(url);
    let request = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url, Referrer::NoReferrer)
        .policy_container(Default::default())
        .origin(mock_origin())
        .build();
    let mut cache = CorsCache::default();
    let partition = NetworkPartition::of_the_browser();
    cache.match_method_and_update(&request, &partition, &Method::PUT, Duration::MAX);
    assert!(!cache.match_method(&request, &partition, &Method::PUT));
}

#[test]
fn test_cors_preflight_fetch_network_error() {
    static ACK: &'static [u8] = b"ACK";
    let state = Arc::new(AtomicUsize::new(0));
    let handler =
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            if request.method() == Method::OPTIONS &&
                state.clone().fetch_add(1, Ordering::SeqCst) == 0
            {
                assert!(
                    request
                        .headers()
                        .contains_key(header::ACCESS_CONTROL_REQUEST_METHOD)
                );
                assert!(
                    !request
                        .headers()
                        .contains_key(header::ACCESS_CONTROL_REQUEST_HEADERS)
                );
                response
                    .headers_mut()
                    .typed_insert(AccessControlAllowOrigin::ANY);
                response
                    .headers_mut()
                    .typed_insert(AccessControlAllowCredentials);
                response
                    .headers_mut()
                    .typed_insert(AccessControlAllowMethods::from_iter(vec![Method::GET]));
            } else {
                response
                    .headers_mut()
                    .typed_insert(AccessControlAllowOrigin::ANY);
                *response.body_mut() = make_body(ACK.to_vec());
            }
        };
    let (server, url) = make_server(handler);

    let mut request = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url, Referrer::NoReferrer)
        .policy_container(Default::default())
        .origin(mock_origin())
        .build();
    request.method = Method::from_bytes(b"CHICKEN").unwrap();
    request.use_cors_preflight = true;
    request.mode = RequestMode::CorsMode;
    let fetch_response = fetch(request, None);
    let _ = server.close();

    assert!(fetch_response.is_network_error());
}

#[test]
fn test_fetch_response_is_basic_filtered() {
    static MESSAGE: &'static [u8] = b"";
    let handler =
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            response
                .headers_mut()
                .insert(header::SET_COOKIE, HeaderValue::from_static(""));
            // this header is obsoleted, so hyper doesn't implement it, but it's still covered by the spec
            response.headers_mut().insert(
                HeaderName::from_static("set-cookie2"),
                HeaderValue::from_bytes(&vec![]).unwrap(),
            );

            *response.body_mut() = make_body(MESSAGE.to_vec());
        };
    let (server, url) = make_server(handler);

    let request = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url.clone(), Referrer::NoReferrer)
        .origin(url.origin())
        .policy_container(Default::default())
        .build();
    let fetch_response = fetch(request, None);
    let _ = server.close();

    assert!(!fetch_response.is_network_error());
    assert_eq!(fetch_response.response_type, ResponseType::Basic);

    let headers = fetch_response.headers;
    assert!(!headers.contains_key(header::SET_COOKIE));
    assert!(
        headers
            .get(HeaderName::from_static("set-cookie2"))
            .is_none()
    );
}

#[test]
fn test_fetch_response_is_cors_filtered() {
    static MESSAGE: &'static [u8] = b"";
    let handler =
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            // this is mandatory for the Cors Check to pass
            // TODO test using different url encodings with this value ie. punycode
            response
                .headers_mut()
                .typed_insert(AccessControlAllowOrigin::ANY);

            // these are the headers that should be kept after filtering
            response.headers_mut().typed_insert(CacheControl::new());
            response.headers_mut().insert(
                header::CONTENT_LANGUAGE,
                HeaderValue::from_bytes(&vec![]).unwrap(),
            );
            response
                .headers_mut()
                .typed_insert(ContentType::from(mime::TEXT_HTML));
            response
                .headers_mut()
                .typed_insert(Expires::from(SystemTime::now() + Duration::new(86400, 0)));
            response
                .headers_mut()
                .typed_insert(LastModified::from(SystemTime::now()));
            response.headers_mut().typed_insert(Pragma::no_cache());

            // these headers should not be kept after filtering, even though they are given a pass
            response
                .headers_mut()
                .insert(header::SET_COOKIE, HeaderValue::from_static(""));
            response.headers_mut().insert(
                HeaderName::from_static("set-cookie2"),
                HeaderValue::from_bytes(&vec![]).unwrap(),
            );
            response
                .headers_mut()
                .typed_insert(AccessControlAllowHeaders::from_iter(vec![
                    HeaderName::from_static("set-cookie"),
                    HeaderName::from_static("set-cookie2"),
                ]));

            *response.body_mut() = make_body(MESSAGE.to_vec());
        };
    let (server, url) = make_server(handler);

    // an origin mis-match will stop it from defaulting to a basic filtered response
    let mut request = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url, Referrer::NoReferrer)
        .policy_container(Default::default())
        .origin(mock_origin())
        .build();
    request.mode = RequestMode::CorsMode;
    let fetch_response = fetch(request, None);
    let _ = server.close();

    assert!(!fetch_response.is_network_error());
    assert_eq!(fetch_response.response_type, ResponseType::Cors);

    let headers = fetch_response.headers;
    assert!(headers.contains_key(header::CACHE_CONTROL));
    assert!(headers.contains_key(header::CONTENT_LANGUAGE));
    assert!(headers.contains_key(header::CONTENT_TYPE));
    assert!(headers.contains_key(header::EXPIRES));
    assert!(headers.contains_key(header::LAST_MODIFIED));
    assert!(headers.contains_key(header::PRAGMA));

    assert!(!headers.contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
    assert!(!headers.contains_key(header::SET_COOKIE));
    assert!(
        headers
            .get(HeaderName::from_static("set-cookie2"))
            .is_none()
    );
}

#[test]
fn test_fetch_response_is_opaque_filtered() {
    static MESSAGE: &'static [u8] = b"";
    let handler =
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            *response.body_mut() = make_body(MESSAGE.to_vec());
        };
    let (server, url) = make_server(handler);

    // an origin mis-match will fall through to an Opaque filtered response
    let request = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url, Referrer::NoReferrer)
        .policy_container(Default::default())
        .origin(ImmutableOrigin::new_opaque())
        .build();
    let fetch_response = fetch(request, None);
    let _ = server.close();

    assert!(!fetch_response.is_network_error());
    assert_eq!(fetch_response.response_type, ResponseType::Opaque);

    assert!(fetch_response.url().is_none());
    assert!(fetch_response.url_list.is_empty());
    // this also asserts that status message is "the empty byte sequence"
    assert!(fetch_response.status.is_error());
    assert_eq!(fetch_response.headers, HeaderMap::new());
    match *fetch_response.body.lock() {
        ResponseBody::Empty => {},
        _ => panic!(),
    }
    match fetch_response.cache_state {
        CacheState::None => {},
        _ => panic!(),
    }
}

#[test]
fn test_fetch_response_is_opaque_redirect_filtered() {
    static MESSAGE: &'static [u8] = b"";
    let handler =
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let redirects = request
                .uri()
                .path()
                .split("/")
                .collect::<String>()
                .parse::<u32>()
                .unwrap_or(0);

            if redirects == 1 {
                *response.body_mut() = make_body(MESSAGE.to_vec());
            } else {
                *response.status_mut() = StatusCode::FOUND;
                response
                    .headers_mut()
                    .insert(header::LOCATION, HeaderValue::from_static("1"));
            }
        };

    let (server, url) = make_server(handler);

    let mut request = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url.clone(), Referrer::NoReferrer)
        .origin(url.origin())
        .policy_container(Default::default())
        .build();
    request.redirect_mode = RedirectMode::Manual;
    let fetch_response = fetch(request, None);
    let _ = server.close();

    assert!(!fetch_response.is_network_error());
    assert_eq!(fetch_response.response_type, ResponseType::OpaqueRedirect);

    // this also asserts that status message is "the empty byte sequence"
    assert!(fetch_response.status.is_error());
    assert_eq!(fetch_response.headers, HeaderMap::new());
    match *fetch_response.body.lock() {
        ResponseBody::Empty => {},
        _ => panic!(),
    }
    match fetch_response.cache_state {
        CacheState::None => {},
        _ => panic!(),
    }
}

#[test]
fn test_fetch_with_local_urls_only() {
    // If flag `local_urls_only` is set, fetching a non-local URL must result in network error.

    static MESSAGE: &'static [u8] = b"";
    let handler =
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            *response.body_mut() = make_body(MESSAGE.to_vec());
        };
    let (server, server_url) = make_server(handler);

    let do_fetch = |url: UrlWithBlobClaim| {
        let mut request =
            RequestBuilder::new(Some(TEST_WEBVIEW_ID), url.clone(), Referrer::NoReferrer)
                .origin(url.origin())
                .policy_container(Default::default())
                .build();

        // Set the flag.
        request.local_urls_only = true;

        fetch(request, None)
    };

    let local_url = UrlWithBlobClaim::new(ServoUrl::parse("about:blank").unwrap(), None);
    let local_response = do_fetch(local_url);
    let server_response = do_fetch(server_url);

    let _ = server.close();

    assert!(!local_response.is_network_error());
    assert!(server_response.is_network_error());
}
// NOTE(emilio): If this test starts failing:
//
// openssl req -x509 -nodes -days 3650 -newkey rsa:2048 \
//   -keyout components/net/tests/privatekey_for_testing.key         \
//   -out components/net/tests/self_signed_certificate_for_testing.crt
//
// And make sure to specify `localhost` as the server name.
#[test]
fn test_fetch_with_hsts() {
    static MESSAGE: &'static [u8] = b"";
    let handler =
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            *response.body_mut() = make_body(MESSAGE.to_vec());
        };

    let (server, url) = make_ssl_server(handler);

    let embedder_proxy = create_generic_embedder_proxy();

    let mut context = FetchContext {
        state: Arc::new(create_http_state(None, None)),
        began: Default::default(),
        user_agent: DEFAULT_USER_AGENT.into(),
        devtools_chan: None,
        filemanager: FileManager::new(
            embedder_proxy.clone(),
            BlobTokenCommunicator::stub_for_testing(),
        ),
        file_token: FileTokenCheck::NotRequired,
        request_interceptor: Arc::new(TokioMutex::new(RequestInterceptor::new(embedder_proxy))),
        cancellation_listener: Arc::new(Default::default()),
        backpressure_listener: Default::default(),
        protocols: Arc::new(ProtocolRegistry::default()),
        websocket_chan: None,
        ca_certificates: CACertificates::Default,
        ignore_certificate_errors: false,
        preloaded_resources: Default::default(),
        in_flight_keep_alive_records: Default::default(),
    };

    // The server certificate is self-signed, so we need to add an override
    // so that the connection works properly.
    for certificate in server.certificates.as_ref().unwrap().iter() {
        context.state.override_manager.add_override(certificate);
    }

    {
        let mut list = context.state.hsts_list.write();
        list.push(
            HstsEntry::new("localhost".to_owned(), IncludeSubdomains::NotIncluded, None).unwrap(),
        );
    }
    let mut request = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url.clone(), Referrer::NoReferrer)
        .origin(url.origin())
        .policy_container(Default::default())
        .build();
    // Set the flag.
    request.local_urls_only = false;
    let response = fetch_with_context(request, &mut context);
    server.close();
    assert_eq!(
        response.internal_response.unwrap().url().unwrap().scheme(),
        "https"
    );
}

#[test]
fn test_load_adds_host_to_hsts_list_when_url_is_https() {
    let handler =
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            response
                .headers_mut()
                .typed_insert(StrictTransportSecurity::excluding_subdomains(
                    Duration::from_secs(31536000),
                ));
            *response.body_mut() = make_body(b"Yay!".to_vec());
        };

    let (server, mut url) = make_ssl_server(handler);
    url.as_mut_url().set_scheme("https").unwrap();

    let embedder_proxy = create_generic_embedder_proxy();

    let mut context = FetchContext {
        state: Arc::new(create_http_state(None, None)),
        began: Default::default(),
        user_agent: DEFAULT_USER_AGENT.into(),
        devtools_chan: None,
        filemanager: FileManager::new(
            embedder_proxy.clone(),
            BlobTokenCommunicator::stub_for_testing(),
        ),
        file_token: FileTokenCheck::NotRequired,
        request_interceptor: Arc::new(TokioMutex::new(RequestInterceptor::new(embedder_proxy))),
        cancellation_listener: Arc::new(Default::default()),
        backpressure_listener: Default::default(),
        protocols: Arc::new(ProtocolRegistry::default()),
        websocket_chan: None,
        ca_certificates: CACertificates::Default,
        ignore_certificate_errors: false,
        preloaded_resources: Default::default(),
        in_flight_keep_alive_records: Default::default(),
    };

    // The server certificate is self-signed, so we need to add an override
    // so that the connection works properly.
    for certificate in server.certificates.as_ref().unwrap().iter() {
        context.state.override_manager.add_override(certificate);
    }

    // What a host asks for itself is only taken from the page of a tab that is known.
    third_party::note_page(TEST_PIPELINE_ID, Above::Nothing, false);
    let request = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url.clone(), Referrer::NoReferrer)
        .method(Method::GET)
        .body(None)
        .destination(Destination::Document)
        .origin(url.clone().origin())
        .pipeline_id(Some(TEST_PIPELINE_ID))
        .policy_container(Default::default())
        .build();

    let response = fetch_with_context(request, &mut context);

    let _ = server.close();

    assert!(
        response
            .internal_response
            .unwrap()
            .status
            .code()
            .is_success()
    );
    assert!(
        context
            .state
            .hsts_list
            .read()
            .is_host_secure(url.host_str().unwrap())
    );
}

#[test]
fn test_fetch_self_signed() {
    let handler =
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            *response.body_mut() = make_body(b"Yay!".to_vec());
        };

    let (server, mut url) = make_ssl_server(handler);
    url.as_mut_url().set_scheme("https").unwrap();

    let embedder_proxy = create_generic_embedder_proxy();

    let mut context = FetchContext {
        state: Arc::new(create_http_state(None, None)),
        began: Default::default(),
        user_agent: DEFAULT_USER_AGENT.into(),
        devtools_chan: None,
        filemanager: FileManager::new(
            embedder_proxy.clone(),
            BlobTokenCommunicator::stub_for_testing(),
        ),
        file_token: FileTokenCheck::NotRequired,
        request_interceptor: Arc::new(TokioMutex::new(RequestInterceptor::new(embedder_proxy))),
        cancellation_listener: Arc::new(Default::default()),
        backpressure_listener: Default::default(),
        protocols: Arc::new(ProtocolRegistry::default()),
        websocket_chan: None,
        ca_certificates: CACertificates::Default,
        ignore_certificate_errors: false,
        preloaded_resources: Default::default(),
        in_flight_keep_alive_records: Default::default(),
    };

    let request = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url.clone(), Referrer::NoReferrer)
        .method(Method::GET)
        .body(None)
        .destination(Destination::Document)
        .origin(url.clone().origin())
        .pipeline_id(Some(TEST_PIPELINE_ID))
        .policy_container(Default::default())
        .build();

    let response = fetch_with_context(request, &mut context);

    assert!(matches!(
        response.get_network_error(),
        Some(NetworkError::SslValidation(..))
    ));

    // The server certificate is self-signed, so we need to add an override
    // so that the connection works properly.
    for certificate in server.certificates.as_ref().unwrap().iter() {
        context.state.override_manager.add_override(certificate);
    }

    let request = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url.clone(), Referrer::NoReferrer)
        .method(Method::GET)
        .body(None)
        .destination(Destination::Document)
        .origin(url.clone().origin())
        .pipeline_id(Some(TEST_PIPELINE_ID))
        .policy_container(Default::default())
        .build();

    let response = fetch_with_context(request, &mut context);

    assert!(response.status.code().is_success());

    let _ = server.close();
}

/// What a server does with one connection that it has accepted.
#[derive(Clone, Copy)]
enum Server {
    /// Closes it with the client's hello unread, which resets it.
    Reset,
    /// Reads the hello, then closes in an orderly way, with no answer.
    Close,
    /// Answers the hello with bytes that are not TLS.
    Garbage,
    /// Does the handshake with the self-signed certificate.
    Handshake,
    /// Does the handshake, reads the request, then closes with no answer.
    DropRequest,
}

/// Fetches `method` from a server that treats connection `n` as `behaviour[n]`, and every later one
/// as the last. Returns the network error and the number of connections that the server got.
fn fetch_from_broken_server(
    method: Method,
    behaviour: &'static [Server],
    trust_certificate: bool,
) -> (Option<NetworkError>, usize) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let connections = Arc::new(AtomicUsize::new(0));
    let certificates: Vec<CertificateDer<'static>> = CertificateDer::pem_file_iter(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/self_signed_certificate_for_testing.crt"
    ))
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap();
    let key = PrivateKeyDer::from_pem_file(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/privatekey_for_testing.key"
    ))
    .unwrap();

    let mut context = new_fetch_context(None, None, None);
    if trust_certificate {
        context
            .state
            .override_manager
            .add_override(&certificates[0]);
    }
    let config = Arc::new(
        rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(certificates, key)
            .unwrap(),
    );

    let counter = connections.clone();
    std::thread::spawn(move || {
        for mut tcp in listener.incoming().flatten() {
            let n = counter.fetch_add(1, Ordering::SeqCst);
            let mut byte = [0];
            match behaviour[n.min(behaviour.len() - 1)] {
                Server::Reset => {
                    let _ = tcp.peek(&mut byte);
                },
                Server::Close => {
                    let mut hello = [0; 16384];
                    let _ = tcp.read(&mut hello);
                    let _ = tcp.shutdown(std::net::Shutdown::Write);
                    while matches!(tcp.read(&mut hello), Ok(read) if read > 0) {}
                },
                Server::Garbage => {
                    let mut hello = [0; 16384];
                    let _ = tcp.read(&mut hello);
                    let _ = tcp.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n");
                    while matches!(tcp.read(&mut hello), Ok(read) if read > 0) {}
                },
                then @ (Server::Handshake | Server::DropRequest) => {
                    let mut tls = rustls::ServerConnection::new(config.clone()).unwrap();
                    let mut stream = rustls::Stream::new(&mut tls, &mut tcp);
                    let mut request = [0; 4096];
                    // Reading finishes the handshake, then waits for the request.
                    let read = stream.read(&mut request).unwrap_or(0);
                    if read > 0 && matches!(then, Server::Handshake) {
                        let _ = stream.write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                        let _ = stream.flush();
                    }
                },
            }
        }
    });

    let url = ServoUrl::parse(&format!("https://localhost:{port}/")).unwrap();
    let request = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::new(url.clone(), None),
        Referrer::NoReferrer,
    )
    .method(method)
    .destination(Destination::Document)
    .origin(url.origin())
    .pipeline_id(Some(TEST_PIPELINE_ID))
    .policy_container(Default::default())
    .build();
    let response = fetch_with_context(request, &mut context);
    (
        response.get_network_error().cloned(),
        connections.load(Ordering::SeqCst),
    )
}

#[test]
fn test_fetch_tries_once_more_when_reset_during_the_handshake() {
    for first in [
        &[Server::Reset, Server::Handshake],
        &[Server::Close, Server::Handshake],
    ] {
        let (error, connections) = fetch_from_broken_server(Method::GET, first, true);
        assert_eq!(error, None);
        assert_eq!(connections, 2);
    }
}

#[test]
fn test_fetch_shows_the_certificate_error_of_the_second_try() {
    let (error, connections) =
        fetch_from_broken_server(Method::GET, &[Server::Reset, Server::Handshake], false);
    assert!(
        matches!(error, Some(NetworkError::SslValidation(..))),
        "{error:?}"
    );
    assert_eq!(connections, 2);
}

#[test]
fn test_fetch_reset_twice_during_the_handshake_has_a_kind_of_its_own() {
    for method in [Method::GET, Method::POST] {
        let (error, connections) = fetch_from_broken_server(method, &[Server::Reset], true);
        assert_eq!(error, Some(NetworkError::HandshakeCutOff));
        assert_eq!(connections, 2);
    }
}

#[test]
fn test_fetch_does_not_try_again_after_a_certificate_error() {
    let (error, connections) = fetch_from_broken_server(Method::GET, &[Server::Handshake], false);
    assert!(
        matches!(error, Some(NetworkError::SslValidation(..))),
        "{error:?}"
    );
    assert_eq!(connections, 1);
}

#[test]
fn test_fetch_does_not_try_again_after_an_answer_that_is_not_tls() {
    let (error, connections) = fetch_from_broken_server(Method::GET, &[Server::Garbage], true);
    assert!(
        matches!(error, Some(NetworkError::HttpError(..))),
        "{error:?}"
    );
    assert_eq!(connections, 1);
}

#[test]
fn test_fetch_does_not_try_again_after_the_request_was_sent() {
    for method in [Method::GET, Method::POST] {
        let (error, connections) = fetch_from_broken_server(method, &[Server::DropRequest], true);
        assert!(
            matches!(error, Some(NetworkError::HttpError(..))),
            "{error:?}"
        );
        assert_eq!(connections, 1);
    }
}

#[test]
fn test_fetch_with_sri_network_error() {
    static MESSAGE: &'static [u8] = b"alert('Hello, Network Error');";
    let handler =
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            *response.body_mut() = make_body(MESSAGE.to_vec());
        };
    let (server, url) = make_server(handler);

    let mut request = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url.clone(), Referrer::NoReferrer)
        .origin(url.origin())
        .policy_container(Default::default())
        .build();
    // To calulate hash use :
    // echo -n "alert('Hello, Network Error');" | openssl dgst -sha384 -binary | openssl base64 -A
    request.integrity_metadata =
        "sha384-H8BRh8j48O9oYatfu5AZzq6A9RINhZO5H16dQZngK7T62em8MUt1FLm52t+eX6xO".to_owned();
    // Set the flag.
    request.local_urls_only = false;

    let response = fetch(request, None);

    let _ = server.close();
    assert!(response.is_network_error());
}

#[test]
fn test_fetch_with_sri_sucess() {
    static MESSAGE: &'static [u8] = b"alert('Hello, world.');";
    let handler =
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            *response.body_mut() = make_body(MESSAGE.to_vec());
        };
    let (server, url) = make_server(handler);

    let mut request = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url.clone(), Referrer::NoReferrer)
        .origin(url.origin())
        .policy_container(Default::default())
        .build();
    // To calulate hash use :
    // echo -n "alert('Hello, Network Error');" | openssl dgst -sha384 -binary | openssl base64 -A
    request.integrity_metadata =
        "sha384-H8BRh8j48O9oYatfu5AZzq6A9RINhZO5H16dQZngK7T62em8MUt1FLm52t+eX6xO".to_owned();
    // Set the flag.
    request.local_urls_only = false;

    let response = fetch(request, None);

    let _ = server.close();
    assert_eq!(response_is_done(&response), true);
}

/// `fetch` should return a network error if there is a header `X-Content-Type-Options: nosniff`
#[test]
fn test_fetch_blocked_nosniff() {
    #[inline]
    fn test_nosniff_request(destination: Destination, mime: Mime, should_error: bool) {
        const MESSAGE: &'static [u8] = b"";
        const HEADER: &'static str = "x-content-type-options";
        const VALUE: &'static [u8] = b"nosniff";

        let handler =
            move |_: HyperRequest<Incoming>,
                  response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
                let mime_header = ContentType::from(mime.clone());
                response.headers_mut().typed_insert(mime_header);
                assert!(response.headers().contains_key(header::CONTENT_TYPE));
                // Add the nosniff header
                response.headers_mut().insert(
                    HeaderName::from_static(HEADER),
                    HeaderValue::from_bytes(VALUE).unwrap(),
                );

                *response.body_mut() = make_body(MESSAGE.to_vec());
            };

        let (server, url) = make_server(handler);

        let request = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url.clone(), Referrer::NoReferrer)
            .origin(url.origin())
            .destination(destination)
            .policy_container(Default::default())
            .build();
        let fetch_response = fetch(request, None);
        let _ = server.close();

        assert_eq!(fetch_response.is_network_error(), should_error);
    }

    let tests = vec![
        (Destination::Script, mime::TEXT_JAVASCRIPT, false),
        (Destination::Script, mime::TEXT_CSS, true),
        (Destination::Style, mime::TEXT_CSS, false),
        (Destination::Style, mime::TEXT_HTML, true),
        (Destination::Style, mime::TEXT_PLAIN, true),
    ];

    for test in tests {
        let (destination, mime, should_error) = test;
        test_nosniff_request(destination, mime, should_error);
    }
}

fn setup_server_and_fetch(message: &'static [u8], redirect_cap: u32) -> Response {
    let handler =
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let redirects = request
                .uri()
                .path()
                .split("/")
                .collect::<String>()
                .parse::<u32>()
                .unwrap_or(0);

            if redirects >= redirect_cap {
                *response.body_mut() = make_body(message.to_vec());
            } else {
                *response.status_mut() = StatusCode::FOUND;
                let url = format!("{redirects}", redirects = redirects + 1);
                response
                    .headers_mut()
                    .insert(header::LOCATION, HeaderValue::from_str(&url).unwrap());
            }
        };

    let (server, url) = make_server(handler);

    let request = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url.clone(), Referrer::NoReferrer)
        .origin(url.origin())
        .policy_container(Default::default())
        .build();
    let fetch_response = fetch(request, None);
    let _ = server.close();
    fetch_response
}

#[test]
fn test_fetch_redirect_count_ceiling() {
    static MESSAGE: &'static [u8] = b"no more redirects";
    // how many redirects to cause
    let redirect_cap = 20;

    let fetch_response = setup_server_and_fetch(MESSAGE, redirect_cap);

    assert!(!fetch_response.is_network_error());
    assert_eq!(fetch_response.response_type, ResponseType::Basic);

    match *fetch_response.body.lock() {
        ResponseBody::Done(ref body) => {
            assert_eq!(&**body, MESSAGE);
        },
        _ => panic!(),
    };
}

#[test]
fn test_fetch_redirect_count_failure() {
    static MESSAGE: &'static [u8] = b"this message shouldn't be reachable";
    // how many redirects to cause
    let redirect_cap = 21;

    let fetch_response = setup_server_and_fetch(MESSAGE, redirect_cap);

    assert!(fetch_response.is_network_error());

    match *fetch_response.body.lock() {
        ResponseBody::Done(_) | ResponseBody::Receiving(_) => panic!(),
        _ => {},
    };
}

fn test_fetch_redirect_updates_method_runner(
    tx: Sender<bool>,
    status_code: StatusCode,
    method: Method,
) {
    let handler_method = method.clone();
    let handler_tx = Arc::new(tx);

    let handler =
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let redirects = request
                .uri()
                .path()
                .split("/")
                .collect::<String>()
                .parse::<u32>()
                .unwrap_or(0);

            let mut test_pass = true;

            if redirects == 0 {
                *response.status_mut() = StatusCode::TEMPORARY_REDIRECT;
                response
                    .headers_mut()
                    .insert(header::LOCATION, HeaderValue::from_static("1"));
            } else if redirects == 1 {
                // this makes sure that the request method does't change from the wrong status code
                if handler_method != Method::GET && request.method() == Method::GET {
                    test_pass = false;
                }
                *response.status_mut() = status_code;
                response
                    .headers_mut()
                    .insert(header::LOCATION, HeaderValue::from_static("2"));
            } else if request.method() != Method::GET {
                test_pass = false;
            }

            // the first time this handler is reached, nothing is being tested, so don't send anything
            if redirects > 0 {
                handler_tx.send(test_pass).unwrap();
            }
        };

    let (server, url) = crate::make_server(handler);

    let request = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url.clone(), Referrer::NoReferrer)
        .origin(url.origin())
        .method(method)
        .policy_container(Default::default())
        .build();

    let _ = fetch(request, None);
    let _ = server.close();
}

#[test]
fn test_fetch_redirect_updates_method() {
    let (tx, rx) = unbounded();

    test_fetch_redirect_updates_method_runner(
        tx.clone(),
        StatusCode::MOVED_PERMANENTLY,
        Method::POST,
    );
    assert_eq!(rx.recv().unwrap(), true);
    assert_eq!(rx.recv().unwrap(), true);
    // make sure the test doesn't send more data than expected
    assert_eq!(rx.try_recv().is_err(), true);

    test_fetch_redirect_updates_method_runner(tx.clone(), StatusCode::FOUND, Method::POST);
    assert_eq!(rx.recv().unwrap(), true);
    assert_eq!(rx.recv().unwrap(), true);
    assert_eq!(rx.try_recv().is_err(), true);

    test_fetch_redirect_updates_method_runner(tx.clone(), StatusCode::SEE_OTHER, Method::GET);
    assert_eq!(rx.recv().unwrap(), true);
    assert_eq!(rx.recv().unwrap(), true);
    assert_eq!(rx.try_recv().is_err(), true);

    let extension = Method::from_bytes(b"FOO").unwrap();

    test_fetch_redirect_updates_method_runner(
        tx.clone(),
        StatusCode::MOVED_PERMANENTLY,
        extension.clone(),
    );
    assert_eq!(rx.recv().unwrap(), true);
    // for MovedPermanently and Found, Method should only be changed if it was Post
    assert_eq!(rx.recv().unwrap(), false);
    assert_eq!(rx.try_recv().is_err(), true);

    test_fetch_redirect_updates_method_runner(tx.clone(), StatusCode::FOUND, extension.clone());
    assert_eq!(rx.recv().unwrap(), true);
    assert_eq!(rx.recv().unwrap(), false);
    assert_eq!(rx.try_recv().is_err(), true);

    test_fetch_redirect_updates_method_runner(tx.clone(), StatusCode::SEE_OTHER, extension.clone());
    assert_eq!(rx.recv().unwrap(), true);
    // for SeeOther, Method should always be changed, so this should be true
    assert_eq!(rx.recv().unwrap(), true);
    assert_eq!(rx.try_recv().is_err(), true);
}

fn response_is_done(response: &Response) -> bool {
    let response_complete = match response.response_type {
        ResponseType::Default | ResponseType::Basic | ResponseType::Cors => {
            (*response.body.lock()).is_done()
        },
        // if the internal response cannot have a body, it shouldn't block the "done" state
        ResponseType::Opaque | ResponseType::OpaqueRedirect | ResponseType::Error(..) => true,
    };

    let internal_complete = if let Some(ref res) = response.internal_response {
        res.body.lock().is_done()
    } else {
        true
    };

    response_complete && internal_complete
}

#[test]
fn test_fetch_async_returns_complete_response() {
    static MESSAGE: &'static [u8] = b"this message should be retrieved in full";
    let handler =
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            *response.body_mut() = make_body(MESSAGE.to_vec());
        };
    let (server, url) = make_server(handler);

    let request = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url.clone(), Referrer::NoReferrer)
        .origin(url.origin())
        .policy_container(Default::default())
        .build();
    let fetch_response = fetch(request, None);

    let _ = server.close();
    assert_eq!(response_is_done(&fetch_response), true);
}

#[test]
fn test_response_cache_status_is_local() {
    static MESSAGE: &'static [u8] = b"cacheable content";
    let handler =
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            // Mark this response as cacheable.
            response
                .headers_mut()
                .typed_insert(CacheControl::new().with_max_age(Duration::from_secs(604800)));
            *response.body_mut() = make_body(MESSAGE.to_vec());
        };
    let (server, url) = make_server(handler);

    let request = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url.clone(), Referrer::NoReferrer)
        .origin(url.origin())
        .policy_container(Default::default())
        .build();

    // Use the same HttpCache for both fetches.
    let mut context = new_fetch_context(None, None, None);

    // Cold request - response should come from the server.
    let initial_response = fetch_with_context(request.clone(), &mut context);
    assert!(matches!(initial_response.cache_state, CacheState::None));

    // Warm request - response should come from the cache.
    let cached_response = fetch_with_context(request.clone(), &mut context);
    assert!(matches!(cached_response.cache_state, CacheState::Local));

    let _ = server.close();
}

#[test]
fn test_response_cache_status_is_validated() {
    static MESSAGE: &'static [u8] = b"cacheable content";
    let handler =
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            // Check for the revalidation request.
            if let Some(_) = request.headers().typed_get::<IfNoneMatch>() {
                *response.status_mut() = StatusCode::NOT_MODIFIED;
                return;
            }
            // Mark this cacheable reponse as requiring revalidation upon refetch.
            response
                .headers_mut()
                .typed_insert(CacheControl::new().with_no_cache());
            response
                .headers_mut()
                .typed_insert(ETag::from_str("\"1234abcd\"").unwrap());
            *response.body_mut() = make_body(MESSAGE.to_vec());
        };
    let (server, url) = make_server(handler);

    let request = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url.clone(), Referrer::NoReferrer)
        .origin(url.origin())
        .policy_container(Default::default())
        .build();

    // Use the same HttpCache for both fetches.
    let mut context = new_fetch_context(None, None, None);

    // Cold request - response should come from the server.
    let initial_response = fetch_with_context(request.clone(), &mut context);
    assert!(matches!(initial_response.cache_state, CacheState::None));

    // Warm request - response should come from the cache after revalidation with server.
    let revalidated_response = fetch_with_context(request, &mut context);
    assert!(matches!(
        revalidated_response.cache_state,
        CacheState::Validated
    ));

    let _ = server.close();
}

#[test]
fn test_opaque_filtered_fetch_async_returns_complete_response() {
    static MESSAGE: &'static [u8] = b"";
    let handler =
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            *response.body_mut() = make_body(MESSAGE.to_vec());
        };
    let (server, url) = make_server(handler);

    // an origin mis-match will fall through to an Opaque filtered response
    let request = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url, Referrer::NoReferrer)
        .policy_container(Default::default())
        .origin(ImmutableOrigin::new_opaque())
        .build();
    let fetch_response = fetch(request, None);

    let _ = server.close();

    assert_eq!(fetch_response.response_type, ResponseType::Opaque);
    assert_eq!(response_is_done(&fetch_response), true);
}

#[test]
fn test_opaque_redirect_filtered_fetch_async_returns_complete_response() {
    static MESSAGE: &'static [u8] = b"";
    let handler =
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let redirects = request
                .uri()
                .path()
                .split("/")
                .collect::<String>()
                .parse::<u32>()
                .unwrap_or(0);

            if redirects == 1 {
                *response.body_mut() = make_body(MESSAGE.to_vec());
            } else {
                *response.status_mut() = StatusCode::FOUND;
                response
                    .headers_mut()
                    .insert(header::LOCATION, HeaderValue::from_static("1"));
            }
        };

    let (server, url) = make_server(handler);
    let request = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url.clone(), Referrer::NoReferrer)
        .origin(url.origin())
        .redirect_mode(RedirectMode::Manual)
        .policy_container(Default::default())
        .build();

    let fetch_response = fetch(request, None);

    let _ = server.close();

    assert_eq!(fetch_response.response_type, ResponseType::OpaqueRedirect);
    assert_eq!(response_is_done(&fetch_response), true);
}

#[test]
fn test_fetch_with_devtools() {
    static MESSAGE: &'static [u8] = b"Yay!";
    let handler =
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            *response.body_mut() = make_body(MESSAGE.to_vec());
        };

    let (server, url) = make_server(handler);

    let request = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url.clone(), Referrer::NoReferrer)
        .origin(url.origin())
        .redirect_mode(RedirectMode::Manual)
        .pipeline_id(Some(TEST_PIPELINE_ID))
        .policy_container(Default::default())
        .build();

    let (devtools_chan, devtools_port) = unbounded();

    let _ = fetch(request, Some(devtools_chan));
    let _ = server.close();

    // notification received from devtools
    let devhttprequests = expect_devtools_http_request(&devtools_port);
    let mut devhttpresponse = devtools_response_with_body(&devtools_port);

    // Creating default headers for request
    let mut headers = HeaderMap::new();

    headers.insert(header::ACCEPT, HeaderValue::from_static("*/*"));

    headers.insert(header::ACCEPT_LANGUAGE, get_current_locale().1.clone());

    headers.typed_insert::<UserAgent>(DEFAULT_USER_AGENT.parse().unwrap());

    headers.insert(
        header::ACCEPT_ENCODING,
        HeaderValue::from_static("gzip, deflate, br, zstd"),
    );

    // Append fetch metadata headers
    headers.insert(
        HeaderName::from_static("sec-fetch-dest"),
        HeaderValue::from_static("empty"),
    );
    headers.insert(
        HeaderName::from_static("sec-fetch-mode"),
        HeaderValue::from_static("no-cors"),
    );
    headers.insert(
        HeaderName::from_static("sec-fetch-site"),
        HeaderValue::from_static("same-origin"),
    );

    let httprequest = DevtoolsHttpRequest {
        url: url.url(),
        method: Method::GET,
        headers: headers,
        body: Some(vec![].into()),
        pipeline_id: TEST_PIPELINE_ID,
        started_date_time: devhttprequests.1.started_date_time,
        time_stamp: devhttprequests.1.time_stamp,
        connect_time: devhttprequests.1.connect_time,
        send_time: devhttprequests.1.send_time,
        destination: Destination::None,
        is_xhr: true,
        browsing_context_id: TEST_WEBVIEW_ID.into(),
    };

    let content = "Yay!";
    let mut response_headers = HeaderMap::new();
    response_headers.typed_insert(ContentLength(content.len() as u64));
    devhttpresponse
        .headers
        .as_mut()
        .unwrap()
        .remove(header::DATE);

    let httpresponse = DevtoolsHttpResponse {
        headers: Some(response_headers),
        status: HttpStatus::default(),
        body: Some(DevtoolsHttpResponseBody {
            data: content.as_bytes().to_vec().into(),
            truncated: false,
            content_size: content.len(),
        }),
        from_cache: false,
        pipeline_id: TEST_PIPELINE_ID,
        browsing_context_id: TEST_WEBVIEW_ID.into(),
    };

    assert_eq!(devhttprequests.1, httprequest);
    assert_eq!(devhttpresponse, httpresponse);
}

#[test]
fn test_fetch_request_intercepted() {
    static BODY_PART1: &[u8] = b"Request is";
    static BODY_PART2: &[u8] = b" intercepted";
    static EXPECTED_BODY: &[u8] = b"Request is intercepted";
    static HEADERNAME: &str = "custom-header";
    static HEADERVALUE: &str = "custom-value";
    static STATUS_MESSAGE: &[u8] = b"custom status message";

    let (embedder_proxy, embedder_receiver) = create_generic_embedder_proxy_and_receiver();

    std::thread::spawn(move || {
        let embedder_msg = embedder_receiver.recv().unwrap();
        match embedder_msg {
            net::embedder::NetToEmbedderMsg::WebResourceRequested(
                _,
                web_resource_request,
                response_sender,
            ) => {
                let mut headers = HeaderMap::new();
                headers.insert(
                    HeaderName::from_static(HEADERNAME),
                    HeaderValue::from_static(HEADERVALUE),
                );
                let response =
                    embedder_traits::WebResourceResponse::new(web_resource_request.url.into_url())
                        .headers(headers)
                        .status_code(StatusCode::FOUND)
                        .status_message(STATUS_MESSAGE.to_vec());
                let msg = embedder_traits::WebResourceResponseMsg::Start(response);
                let _ = response_sender.send(msg);
                let msg2 =
                    embedder_traits::WebResourceResponseMsg::SendBodyData(BODY_PART1.to_vec());
                let _ = response_sender.send(msg2);
                let msg3 =
                    embedder_traits::WebResourceResponseMsg::SendBodyData(BODY_PART2.to_vec());
                let _ = response_sender.send(msg3);
                let _ = response_sender.send(embedder_traits::WebResourceResponseMsg::FinishLoad);
            },
            _ => unreachable!(),
        }
    });

    let mut context = FetchContext {
        state: Arc::new(create_http_state(None, None)),
        began: Default::default(),
        user_agent: DEFAULT_USER_AGENT.into(),
        devtools_chan: None,
        filemanager: FileManager::new(
            embedder_proxy.clone(),
            BlobTokenCommunicator::stub_for_testing(),
        ),
        file_token: FileTokenCheck::NotRequired,
        request_interceptor: Arc::new(TokioMutex::new(RequestInterceptor::new(embedder_proxy))),
        cancellation_listener: Arc::new(Default::default()),
        backpressure_listener: Default::default(),
        protocols: Arc::new(ProtocolRegistry::default()),
        websocket_chan: None,
        ca_certificates: CACertificates::Default,
        ignore_certificate_errors: false,
        preloaded_resources: Default::default(),
        in_flight_keep_alive_records: Default::default(),
    };

    let url = ServoUrl::parse("http://www.example.org").unwrap();
    let request = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::new(url.clone(), None),
        Referrer::NoReferrer,
    )
    .origin(url.origin())
    .policy_container(Default::default())
    .build();
    let response = fetch_with_context(request, &mut context);

    assert!(
        response
            .headers
            .get(HEADERNAME)
            .is_some_and(|value| value == HEADERVALUE),
        "The custom header does not exist or has an incorrect value!"
    );

    let body = response.body.lock();
    match &*body {
        ResponseBody::Done(data) => {
            assert_eq!(data, &EXPECTED_BODY, "Body content does not match");
        },
        _ => panic!("Expected ResponseBody::Done, but got {:?}", *body),
    }

    assert_eq!(
        response.status.code(),
        StatusCode::FOUND,
        "Status code does not match!"
    );

    assert_eq!(
        response.status.message(),
        STATUS_MESSAGE,
        "The status_message was not set correctly!"
    );
}

/// A `POST` to `chrome:allowcert` of the kind that reaches its handler, with a body whose
/// messages the caller reads.
fn allowcert_request() -> (Request, ipc::IpcReceiver<BodyChunkRequest>) {
    let (body_sender, body_receiver) = ipc::channel().unwrap();
    let url = ServoUrl::parse("chrome:allowcert").unwrap();
    let origin = ServoUrl::parse("https://www.example.org/").unwrap();
    let request = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::new(url, None),
        Referrer::NoReferrer,
    )
    .origin(origin.origin())
    .method(Method::POST)
    .mode(RequestMode::NoCors)
    .body(Some(RequestBody::new(
        body_sender,
        BodySource::Object,
        None,
    )))
    .policy_container(Default::default())
    .build();
    (request, body_receiver)
}

/// A timed wait on Windows can end a few milliseconds before its time.
const ALLOWCERT_TIMER_SLACK: Duration = Duration::from_millis(100);

/// Only one body is waited for at a time in the whole process, so the tests that need theirs to
/// be asked for take turns.
static ALLOWCERT_TESTS: Mutex<()> = Mutex::new(());

fn allowcert_turn() -> MutexGuard<'static, ()> {
    ALLOWCERT_TESTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

#[test]
fn test_allowcert_waits_for_one_body_at_a_time() {
    let _turn = allowcert_turn();
    let (first, first_receiver) = allowcert_request();
    let (asked, was_asked) = unbounded();
    // The other side takes the sender for the first body, keeps it, and writes nothing.
    let holder = thread::spawn(move || {
        let connect = first_receiver.recv();
        asked.send(()).unwrap();
        (connect, first_receiver)
    });
    let waiter = thread::spawn(move || {
        let started = Instant::now();
        fetch(first, None);
        started.elapsed()
    });
    was_asked.recv().unwrap();

    let (second, second_receiver) = allowcert_request();
    let started = Instant::now();
    let response = fetch(second, None);
    let waited = started.elapsed();
    assert!(!response.is_network_error());
    assert!(waited < Duration::from_secs(1), "{waited:?}");
    let message = second_receiver.try_recv();
    assert!(
        message.is_err(),
        "the second body was asked for: {message:?}"
    );

    let waited = waiter.join().unwrap();
    assert!(
        waited >= methods::ALLOWCERT_BODY_WAIT - ALLOWCERT_TIMER_SLACK,
        "{waited:?}"
    );
    drop(holder.join().unwrap());
}

#[test]
fn test_allowcert_does_not_wait_for_ever_for_a_body_that_is_never_written() {
    let _turn = allowcert_turn();
    let (request, body_receiver) = allowcert_request();
    // The other side takes the sender for the body, keeps it, and writes nothing.
    let holder = thread::spawn(move || match body_receiver.recv() {
        Ok(BodyChunkRequest::Connect(sender)) => (sender, body_receiver),
        other => panic!("expected the sender for the body, got {other:?}"),
    });

    let started = Instant::now();
    let response = fetch(request, None);
    let waited = started.elapsed();
    assert!(!response.is_network_error());
    assert!(
        waited >= methods::ALLOWCERT_BODY_WAIT - ALLOWCERT_TIMER_SLACK &&
            waited < methods::ALLOWCERT_BODY_WAIT + Duration::from_secs(5),
        "{waited:?}"
    );

    // Nothing waits for the body any more: the receiving end is gone.
    let (sender, _body_receiver) = holder.join().unwrap();
    assert!(sender.send(BodyChunkResponse::Done).is_err());
}

#[test]
fn test_allowcert_ends_at_once_when_the_body_stream_is_closed() {
    let _turn = allowcert_turn();
    let (request, body_receiver) = allowcert_request();
    let closer = thread::spawn(move || {
        let connect = body_receiver.recv();
        let chunk = body_receiver.recv();
        drop((connect, chunk));
    });

    let started = Instant::now();
    fetch(request, None);
    let waited = started.elapsed();
    assert!(waited < methods::ALLOWCERT_BODY_WAIT, "{waited:?}");
    closer.join().unwrap();
}

/// Issue #2444: with no file descriptor left there is no channel for the body, and the request for
/// the exception fails before the body is asked for. The limit is the whole program's, so the test
/// runs in a program of its own: this one again.
#[cfg(target_os = "linux")]
#[test]
fn test_allowcert_fails_when_no_channel_can_be_made() {
    const ALONE: &str = "SERVO_TEST_ALLOWCERT_ALONE";
    if std::env::var_os(ALONE).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "fetch::test_allowcert_fails_when_no_channel_can_be_made",
                "--nocapture",
            ])
            .env(ALONE, "1")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && said.contains("1 passed"),
            "{said}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    let mut context = new_fetch_context(None, None, None);
    let (request, body_receiver) = allowcert_request();
    let mut before = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes a `rlimit` into the pointer, which is valid for the call.
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut before) },
        0
    );
    let none = libc::rlimit {
        rlim_cur: 0,
        ..before
    };
    // SAFETY: `setrlimit` reads a `rlimit` from the pointer, which is valid for the call.
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &none) }, 0);
    fetch_with_context(request, &mut context);
    // SAFETY: as above.
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &before) }, 0);
    let message = body_receiver.try_recv();
    assert!(message.is_err(), "the body was asked for: {message:?}");

    // With room again the next body is asked for: the refused one is not waited for.
    let (request, body_receiver) = allowcert_request();
    let asked =
        thread::spawn(move || matches!(body_receiver.recv(), Ok(BodyChunkRequest::Connect(_))));
    fetch_with_context(request, &mut context);
    assert!(asked.join().unwrap(), "the next body was not asked for");
}

#[test]
fn test_allowcert_adds_the_certificate_of_a_body_that_is_written() {
    let _turn = allowcert_turn();
    let handler =
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            *response.body_mut() = make_body(b"Yay!".to_vec());
        };
    let (server, mut url) = make_ssl_server(handler);
    url.as_mut_url().set_scheme("https").unwrap();
    let mut context = new_fetch_context(None, None, None);
    let certificate = server.certificates.as_ref().unwrap()[0].clone();

    let (request, body_receiver) = allowcert_request();
    let body = format!(
        "{}&{}",
        *net_traits::PRIVILEGED_SECRET,
        base64::engine::general_purpose::STANDARD_NO_PAD.encode(&certificate)
    );
    let writer = thread::spawn(move || {
        let Ok(BodyChunkRequest::Connect(sender)) = body_receiver.recv() else {
            panic!("expected the sender for the body");
        };
        sender
            .send(BodyChunkResponse::Chunk(GenericSharedMemory::from_vec(
                body.into_bytes(),
            )))
            .unwrap();
        // Open until the handler has read the chunk.
        let _ = body_receiver.recv();
        let _ = body_receiver.recv();
    });
    fetch_with_context(request, &mut context);

    let page = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url.clone(), Referrer::NoReferrer)
        .origin(url.origin())
        .policy_container(Default::default())
        .build();
    let response = fetch_with_context(page, &mut context);
    server.close();
    assert!(
        !response.is_network_error(),
        "{:?}",
        response.get_network_error()
    );
    drop(context);
    writer.join().unwrap();
}

/// #532: the page's process writes the chunks of a request's body. What cannot be read as a
/// chunk ends that request, and the router, which every route of this process shares, goes on.
#[test]
fn test_a_body_chunk_that_cannot_be_read_ends_the_request_and_not_the_router() {
    let handler =
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            *response.body_mut() = make_body(b"Yay!".to_vec());
        };
    let (server, url) = make_server(handler);
    let (body_sender, body_receiver) = ipc::channel::<BodyChunkRequest>().unwrap();
    let writer = thread::spawn(move || {
        let Ok(BodyChunkRequest::Connect(sender)) = body_receiver.recv() else {
            panic!("expected the sender for the body");
        };
        sender.to_opaque().to::<u32>().send(u32::MAX).unwrap();
        // Open until the network lets go of it.
        while body_receiver.recv().is_ok() {}
    });
    let request = RequestBuilder::new(None, url.clone(), Referrer::NoReferrer)
        .method(Method::POST)
        .body(Some(RequestBody::new(
            body_sender,
            BodySource::Object,
            None,
        )))
        .destination(Destination::Document)
        .origin(mock_origin())
        .pipeline_id(Some(TEST_PIPELINE_ID))
        .policy_container(Default::default())
        .build();
    let response = fetch(request, None);
    assert!(response.is_network_error(), "{response:?}");

    let (sender, receiver) = ipc::channel::<u32>().unwrap();
    let (passed_on, arrived) = unbounded();
    ROUTER.add_typed_route(
        receiver,
        Box::new(move |message| {
            let _ = passed_on.send(message.unwrap());
        }),
    );
    sender.send(7).unwrap();
    assert_eq!(arrived.recv_timeout(Duration::from_secs(5)), Ok(7));
    drop(writer);
    let _ = server.close();
}

/// #532: a fetch that is cancelled lets go of a server that has not answered, so that the
/// requests of a process that was given up do not keep their connections.
#[test]
fn test_a_cancelled_fetch_does_not_wait_for_the_answer() {
    let handler =
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            thread::sleep(Duration::from_secs(5));
            *response.body_mut() = make_body(b"Yay!".to_vec());
        };
    let (server, url) = make_server(handler);
    let request = RequestBuilder::new(None, url.clone(), Referrer::NoReferrer)
        .destination(Destination::Document)
        .origin(mock_origin())
        .pipeline_id(Some(TEST_PIPELINE_ID))
        .policy_container(Default::default())
        .build();
    let mut context = new_fetch_context(None, None, None);
    let listener = context.cancellation_listener.clone();
    let canceller = thread::spawn(move || {
        thread::sleep(Duration::from_millis(500));
        listener.cancel();
    });
    let started = Instant::now();
    let response = fetch_with_context(request, &mut context);
    assert!(response.is_network_error(), "{response:?}");
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "{:?}",
        started.elapsed()
    );
    canceller.join().unwrap();
    let _ = server.close();
}

/// Keeps the body of a fetch, which a blob hands over only in pieces.
#[derive(Default)]
pub(crate) struct BodyCollector {
    pub(crate) body: Vec<u8>,
    pub(crate) done: Option<Sender<(Response, Vec<u8>)>>,
}

impl FetchTaskTarget for BodyCollector {
    fn process_request_body(&mut self, _: &Request) {}
    fn process_response(&mut self, _: &Request, _: &Response) {}
    fn process_response_chunk(&mut self, _: &Request, chunk: bytes::Bytes) {
        self.body.extend_from_slice(&chunk);
    }
    fn process_response_eof(&mut self, _: &Request, response: &Response) {
        let response = response.actual_response().clone();
        let body = std::mem::take(&mut self.body);
        let _ = self.done.take().unwrap().send((response, body));
    }
    fn process_csp_violations(&mut self, _: &Request, _: Vec<csp::Violation>) {}
    fn process_response_length_hint(&mut self, _: &Request, _: usize) {}
}

/// Fetch `url`, which holds the seven bytes `content`, with each of `ranges` as a `Range`
/// header, and check what files and blobs answer.
/// <https://fetch.spec.whatwg.org/#concept-scheme-fetch>
fn assert_local_ranges(context: &FetchContext, url: ServoUrl, origin: ImmutableOrigin) {
    let fetch_ranges = |ranges: &[&str]| {
        let mut headers = HeaderMap::new();
        for range in ranges {
            headers.append(header::RANGE, HeaderValue::from_str(range).unwrap());
        }
        let request = RequestBuilder::new(
            Some(TEST_WEBVIEW_ID),
            UrlWithBlobClaim::from_url_without_having_claimed_blob(url.clone()),
            Referrer::NoReferrer,
        )
        .origin(origin.clone())
        .headers(headers)
        .policy_container(Default::default())
        .build();
        let (sender, receiver) = unbounded();
        let mut target = BodyCollector {
            done: Some(sender),
            ..Default::default()
        };
        let context = context.clone();
        spawn_blocking_task(async move {
            methods::fetch(request, &mut target, &context).await;
        });
        receiver.recv().unwrap()
    };

    for (range, first, last) in [
        ("bytes=1-3", 1, 3),
        ("bytes \t=\t 1 -\t 3", 1, 3),
        ("bytes=0-0", 0, 0),
        ("bytes=4-", 4, 6),
        ("bytes=4-100", 4, 6),
        ("bytes=-3", 4, 6),
        ("bytes=-100", 0, 6),
    ] {
        let (response, body) = fetch_ranges(&[range]);
        assert!(!response.is_network_error(), "{range:?}");
        assert_eq!(response.status, StatusCode::PARTIAL_CONTENT, "{range:?}");
        assert_eq!(
            response.headers[header::CONTENT_RANGE],
            format!("bytes {first}-{last}/7"),
            "{range:?}"
        );
        assert_eq!(
            response.headers[header::CONTENT_LENGTH],
            (last - first + 1).to_string(),
            "{range:?}"
        );
        assert_eq!(body, b"content"[first..=last], "{range:?}");
    }

    for ranges in [
        // Cannot be read.
        &[""][..],
        &["bytes=x"],
        &["bytes=-"],
        &["bytes=3-1"],
        &["Bytes=1-3"],
        &["items=1-3"],
        // Several.
        &["bytes=0-1,3-4"],
        &["bytes=0-1,"],
        &["bytes=0-1", "bytes=3-4"],
        // Cannot be satisfied.
        &["bytes=7-"],
        &["bytes=-0"],
    ] {
        assert!(fetch_ranges(ranges).0.is_network_error(), "{ranges:?}");
    }
}

#[test]
fn a_blob_answers_ranges_as_fetch_says() {
    let context = new_fetch_context(None, None, None);
    let bytes = b"content";
    let origin = ServoUrl::parse("http://www.example.org/").unwrap();
    let id = Uuid::new_v4();
    context.filemanager.promote_memory(
        id,
        net_traits::blob_url_store::BlobBuf {
            filename: None,
            type_string: "text/plain".into(),
            size: bytes.len() as u64,
            bytes: Bytes::from_static(bytes),
        },
        true,
        origin.origin(),
        None,
    );
    let url = ServoUrl::parse(&format!("blob:{}{}", origin.as_str(), id.simple())).unwrap();

    assert_local_ranges(&context, url, origin.origin());
}

#[test]
fn a_failed_timing_allow_check_hides_the_secure_connection_start() {
    let handler =
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            if request.uri().path() == "/allowed" {
                response
                    .headers_mut()
                    .insert("Timing-Allow-Origin", HeaderValue::from_static("*"));
            }
            *response.body_mut() = make_body(b"Yay!".to_vec());
        };
    let (server, mut url) = make_ssl_server(handler);
    url.as_mut_url().set_scheme("https").unwrap();

    // The path, what the answer is for, whether a frame asks, and whether the time is shown.
    let cases = [
        ("/", Destination::Image, false, false),
        ("/allowed", Destination::Image, false, true),
        // A new document is told of its own connection; the page around a frame is not,
        // which the script sees to.
        ("/", Destination::IFrame, false, true),
        // A link followed inside a frame.
        ("/", Destination::Document, true, true),
        // The tab's own page.
        ("/", Destination::Document, false, true),
    ];

    for (path, destination, is_nested_browsing_context, shown) in cases {
        let mut context = new_fetch_context(None, None, None);
        for certificate in server.certificates.as_ref().unwrap().iter() {
            context.state.override_manager.add_override(certificate);
        }

        let mut url = url.clone();
        url.as_mut_url().set_path(path);
        let navigation = destination != Destination::Image;
        let client = RequestClient {
            preloaded_resources: Default::default(),
            policy_container: Default::default(),
            origin: Origin::Origin(mock_origin()),
            is_nested_browsing_context,
            insecure_requests_policy: InsecureRequestsPolicy::DoNotUpgrade,
            upgrade_insecure_navigations_set: Default::default(),
            has_trustworthy_ancestor_origin: false,
            network_partition_key: None,
            top_level_url: None,
        };
        let request = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url, Referrer::NoReferrer)
            .destination(destination)
            .mode(if navigation {
                RequestMode::Navigate
            } else {
                RequestMode::NoCors
            })
            .origin(mock_origin())
            .pipeline_id(Some(TEST_PIPELINE_ID))
            .policy_container(Default::default())
            .client(client)
            .build();
        let response = fetch_with_context(request, &mut context);

        assert!(
            !response.is_network_error(),
            "{:?}",
            response.get_network_error()
        );
        // What the process that asked is told.
        let timing = response.resource_timing.inner().for_the_asker(navigation);
        if !shown {
            // Neither the lookup, the connection, the request, the answer nor a redirect.
            assert!(timing.final_connection_timing_info.is_none(), "{timing:?}");
            assert!(timing.request_start.is_none(), "{timing:?}");
            assert!(timing.response_start.is_none(), "{timing:?}");
            assert!(timing.redirect_start.is_none(), "{timing:?}");
            assert!(timing.redirect_end.is_none(), "{timing:?}");
            assert_eq!(timing.redirect_count, 0);
            assert_eq!(timing.fetch_start, timing.start_time);
        }
        let secure_connection_start = timing
            .final_connection_timing_info
            .as_ref()
            .and_then(|info| info.secure_connection_start_time);
        // Whoever may be told has every time of the answer, in order.
        if shown {
            let info = timing.final_connection_timing_info.clone().unwrap();
            let times = [
                timing.fetch_start,
                info.domain_lookup_start_time,
                info.connection_start_time,
                info.secure_connection_start_time,
                info.connection_end_time,
                timing.request_start,
                timing.response_start,
                timing.response_end,
            ];
            assert!(
                times.iter().all(Option::is_some) && times.is_sorted(),
                "{path} {destination:?}: {timing:?}"
            );
        }
        assert_eq!(
            secure_connection_start.is_some(),
            shown,
            "{path} {destination:?}, in a frame: {is_nested_browsing_context}"
        );
    }
    server.close();
}

#[test]
fn a_navigation_redirected_across_origins_fails_the_timing_allow_check() {
    let handler = |request: HyperRequest<Incoming>,
                   response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
        // This answer allows every origin, the others none.
        if request.uri().path() == "/allowed" {
            response
                .headers_mut()
                .insert("Timing-Allow-Origin", HeaderValue::from_static("*"));
        }
        *response.body_mut() = make_body(b"Yay!".to_vec());
    };
    let (server, url) = make_server(handler);
    // Another port is another origin.
    let (other_server, other_url) = make_server(handler);
    let allowed =
        UrlWithBlobClaim::from_url_without_having_claimed_blob(url.join("/allowed").unwrap());
    let other_allowed =
        UrlWithBlobClaim::from_url_without_having_claimed_blob(other_url.join("/allowed").unwrap());

    // The addresses that a navigation which `url` started has come to, and whether it passes.
    let cases = [
        (vec![url.clone(), url.clone()], true),
        (vec![url.clone(), other_url.clone(), url.clone()], false),
        (vec![url.clone(), other_url.clone(), allowed], false),
        (vec![other_url, other_allowed], false),
    ];
    for (addresses, passes) in cases {
        let mut context = new_fetch_context(None, None, None);
        let request = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url.clone(), Referrer::NoReferrer)
            .url_list(addresses.clone())
            .destination(Destination::IFrame)
            .mode(RequestMode::Navigate)
            .origin(url.origin())
            .pipeline_id(Some(TEST_PIPELINE_ID))
            .policy_container(Default::default())
            .build();
        let response = fetch_with_context(request, &mut context);

        assert!(
            response.get_network_error().is_none(),
            "{:?}",
            response.get_network_error()
        );
        let timing = response.resource_timing.inner().for_the_asker(true);
        assert_eq!(timing.timing_check_passed, passes, "{addresses:?}");
        if !passes {
            assert!(timing.redirect_start.is_none(), "{addresses:?}: {timing:?}");
            assert!(timing.redirect_end.is_none(), "{addresses:?}: {timing:?}");
            assert_eq!(timing.redirect_count, 0, "{addresses:?}");
        }
    }
    server.close();
    other_server.close();
}

#[test]
fn a_navigation_without_the_network_has_its_times() {
    let mut context = new_fetch_context(None, None, None);
    let url = ServoUrl::parse("data:text/html,Yay!").unwrap();
    let request = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::from_url_without_having_claimed_blob(url),
        Referrer::NoReferrer,
    )
    .destination(Destination::Document)
    .mode(RequestMode::Navigate)
    .origin(mock_origin())
    .pipeline_id(Some(TEST_PIPELINE_ID))
    .policy_container(Default::default())
    .build();
    let response = fetch_with_context(request, &mut context);

    let timing = response.resource_timing.inner().clone();
    assert!(timing.fetch_start.is_some(), "{timing:?}");
    assert!(timing.response_end >= timing.fetch_start, "{timing:?}");
    // There was no connection, and `data:` is not told of one.
    assert!(timing.final_connection_timing_info.is_none(), "{timing:?}");
}

#[test]
fn a_file_answers_ranges_as_fetch_says() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("content.txt");
    fs::write(&path, b"content").unwrap();
    let url = ServoUrl::from_file_path(path).unwrap();

    let context = new_fetch_context(None, None, None);
    assert_local_ranges(&context, url.clone(), url.origin());
}

/// Fetches a navigation to `host` from a TLS server on this machine and returns the
/// `Upgrade-Insecure-Requests` header that the server received.
fn upgrade_insecure_requests_header_of_navigation(
    host: &str,
    scheme: &str,
    destination: Destination,
    learned_from_header: bool,
) -> Option<String> {
    let received = Arc::new(Mutex::new(None));
    let received_by_server = received.clone();
    let handler =
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            *received_by_server.lock().unwrap() = Some(
                request
                    .headers()
                    .get("Upgrade-Insecure-Requests")
                    .map(|value| value.to_str().unwrap().to_owned()),
            );
            *response.body_mut() = make_body(b"Yay!".to_vec());
        };
    let (server, server_url) = make_ssl_server(handler);

    let ip = "127.0.0.1".parse().unwrap();
    replace_host_table(HashMap::from([(host.to_owned(), ip)]));
    let port = server_url.port().unwrap();
    let url = ServoUrl::parse(&format!("{scheme}://{host}:{port}/")).unwrap();

    let mut context = new_fetch_context(None, None, None);
    for certificate in server.certificates.as_ref().unwrap().iter() {
        context.state.override_manager.add_override(certificate);
    }
    if learned_from_header {
        context
            .state
            .hsts_list
            .write()
            .push(HstsEntry::new(host.to_owned(), IncludeSubdomains::NotIncluded, None).unwrap());
    }

    let origin = url.origin();
    let request = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::from_url_without_having_claimed_blob(url),
        Referrer::NoReferrer,
    )
    .method(Method::GET)
    .destination(destination)
    .origin(origin)
    .pipeline_id(Some(TEST_PIPELINE_ID))
    .policy_container(Default::default())
    .build();
    let response = fetch_with_context(request, &mut context);
    let _ = server.close();

    assert!(
        response.get_network_error().is_none(),
        "{:?}",
        response.get_network_error()
    );
    received
        .lock()
        .unwrap()
        .take()
        .expect("the server got no request")
}

const PRELOADED_HOST: &str = "accounts.google.com";

#[test]
fn test_upgrade_insecure_requests_header_is_not_sent_to_a_preloaded_host() {
    assert!(HstsPreloadList::from_servo_preload().is_host_secure(PRELOADED_HOST));
    for destination in [Destination::Document, Destination::IFrame] {
        let header = upgrade_insecure_requests_header_of_navigation(
            PRELOADED_HOST,
            "https",
            destination,
            false,
        );
        assert_eq!(header, None, "{destination:?}");
    }
}

#[test]
fn test_upgrade_insecure_requests_header_is_sent_to_an_http_address_of_a_preloaded_host() {
    // The header is set while the address is still `http`; HSTS upgrades it afterwards.
    let header = upgrade_insecure_requests_header_of_navigation(
        PRELOADED_HOST,
        "http",
        Destination::Document,
        false,
    );
    assert_eq!(header.as_deref(), Some("1"));
}

#[test]
fn test_upgrade_insecure_requests_header_is_sent_to_a_host_that_is_not_preloaded() {
    for destination in [Destination::Document, Destination::IFrame] {
        let header = upgrade_insecure_requests_header_of_navigation(
            "unlisted.test",
            "https",
            destination,
            false,
        );
        assert_eq!(header.as_deref(), Some("1"), "{destination:?}");
    }
}

#[test]
fn test_upgrade_insecure_requests_header_is_sent_to_a_host_learned_from_a_header() {
    for destination in [Destination::Document, Destination::IFrame] {
        let header = upgrade_insecure_requests_header_of_navigation(
            "learned.test",
            "https",
            destination,
            true,
        );
        assert_eq!(header.as_deref(), Some("1"), "{destination:?}");
    }
}
