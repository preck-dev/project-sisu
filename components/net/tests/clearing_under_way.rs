// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What was asked for before the person cleared the data is not stored when its answer comes
//! (`docs/design/kept-apart.md`, "What was under way"). A server holds the answer back during the
//! clearing. Connections are in `connections_apart.rs`, the disk in `disk_cache.rs`, and
//! WebSockets in `websocket_ends.rs`.

use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use bytes::Bytes;
use crossbeam_channel::{Receiver, Sender, unbounded};
use http::header::{self, HeaderValue};
use http::{Method, StatusCode};
use http_body_util::combinators::BoxBody;
use hyper::body::Incoming;
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{Server, make_body, make_server, make_ssl_server, replace_host_table};
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{CredentialsMode, Referrer, RequestBuilder, RequestMode};
use net_traits::third_party::{self, Above};
use net_traits::{CookieSource, CoreResourceThread, ResourceThreads};
use parking_lot::Mutex;
use servo_base::id::{Index, PipelineId, PipelineNamespaceId};
use servo_url::{ImmutableOrigin, ServoUrl};

use crate::resource_thread::{CLEARINGS, exit, is_answered, network_threads_that_trust_anyone};

const WAIT: Duration = Duration::from_secs(20);

type Clearing = (&'static str, fn(&ResourceThreads));

/// Clearing the site of the server, and clearing another one.
const OF_SITES: [Clearing; 2] = [
    ("the site", |threads| {
        threads.clear_cookies_for_sites(&["other.test", "localhost"]);
    }),
    ("another site", |threads| {
        threads.clear_cookies_for_sites(&["other.test"]);
    }),
];

/// Stops the next request at the server, if it is told to.
#[derive(Clone)]
struct Hold {
    next: Arc<AtomicBool>,
    arrived: (Sender<()>, Receiver<()>),
    go_on: (Sender<()>, Receiver<()>),
}

impl Hold {
    fn new() -> Self {
        Hold {
            next: Default::default(),
            arrived: unbounded(),
            go_on: unbounded(),
        }
    }

    /// Called by the server for each request.
    fn stop(&self) {
        if self.next.swap(false, Ordering::SeqCst) {
            tokio::task::block_in_place(|| {
                let _ = self.arrived.0.send(());
                let _ = self.go_on.1.recv_timeout(WAIT);
            });
        }
    }

    /// Send `request`, and do `meanwhile` while the server holds back its first answer.
    fn during(
        &self,
        thread: &CoreResourceThread,
        request: RequestBuilder,
        meanwhile: impl FnOnce(),
    ) {
        self.next.store(true, Ordering::SeqCst);
        let thread = thread.clone();
        thread::scope(|scope| {
            let answered = scope.spawn(move || is_answered(&thread, request));
            self.arrived.1.recv_timeout(WAIT).expect("no request");
            meanwhile();
            self.go_on.0.send(()).unwrap();
            assert!(answered.join().unwrap(), "the answer did not come whole");
        });
    }
}

/// The servers listen on IPv4 alone. Windows tries `localhost` on IPv6 before that, which takes two
/// seconds for each connection, and these tests open dozens.
fn find_localhost_at_once() {
    replace_host_table(HashMap::from([(
        "localhost".to_owned(),
        Ipv4Addr::LOCALHOST.into(),
    )]));
}

/// The method of each request, and whether it asked if an answer that is kept still holds.
type Asked = Arc<Mutex<Vec<(Method, bool)>>>;

/// A server whose answers set a cookie and may be kept for as long as `cache_control` says.
fn server(hold: &Hold, cache_control: &'static str) -> (Server, ServoUrl, Asked) {
    let asked = Asked::default();
    let (noted, hold) = (asked.clone(), hold.clone());
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let asks_if_it_holds = request.headers().contains_key(header::IF_NONE_MATCH);
            noted
                .lock()
                .push((request.method().clone(), asks_if_it_holds));
            for (name, value) in [
                (header::CACHE_CONTROL, cache_control),
                (header::ETAG, "\"1\""),
                (header::SET_COOKIE, "kept=1; Max-Age=3600"),
                (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
                (header::ACCESS_CONTROL_ALLOW_METHODS, "PUT"),
                (header::ACCESS_CONTROL_MAX_AGE, "600"),
            ] {
                response
                    .headers_mut()
                    .insert(name, HeaderValue::from_static(value));
            }
            if asks_if_it_holds {
                *response.status_mut() = StatusCode::NOT_MODIFIED;
            } else {
                *response.body_mut() = make_body(b"page".to_vec());
            }
            hold.stop();
        },
    );
    (server, url.url(), asked)
}

/// A page of a tab, which is noted for the windows of one kind.
fn page(is_private: bool) -> PipelineId {
    let page = PipelineId {
        namespace_id: PipelineNamespaceId(2888),
        index: Index::new(1).unwrap(),
    };
    third_party::note_page(page, Above::Nothing, is_private);
    page
}

/// What `document` in `page` asks for.
fn request(page: PipelineId, document: ImmutableOrigin, url: &ServoUrl) -> RequestBuilder {
    RequestBuilder::new(
        None,
        UrlWithBlobClaim::from_url_without_having_claimed_blob(url.clone()),
        Referrer::NoReferrer,
    )
    .origin(document)
    .pipeline_id(Some(page))
    .policy_container(Default::default())
}

/// Cookies, answers in the cache and preflights, in ordinary and in private windows: each clearing
/// keeps out what it clears, and nothing else.
#[test]
fn test_what_was_under_way_during_a_clearing_is_not_stored() {
    find_localhost_at_once();
    for (name, clear) in CLEARINGS.into_iter().chain(OF_SITES) {
        // Whether the cookie, the answer and the preflight are there afterwards.
        let stays = match name {
            "cached files" => (true, false, false),
            "the site" => (false, false, false),
            "another site" => (true, true, true),
            _ => (false, true, false),
        };
        let (public, private) = network_threads_that_trust_anyone();
        for (thread, is_private) in [(&public, false), (&private, true)] {
            let what = format!("{name}, private: {is_private}");
            let threads = ResourceThreads::new(thread.clone());
            let hold = Hold::new();
            let (server, url, asked) = server(&hold, "max-age=3600");
            let page = page(is_private);

            let visit =
                || request(page, url.origin(), &url).credentials_mode(CredentialsMode::Include);
            hold.during(thread, visit(), || clear(&threads));
            let cookies = threads.cookies_for_url(url.clone(), CookieSource::HTTP);
            assert_eq!(!cookies.is_empty(), stays.0, "the cookie, {what}");
            asked.lock().clear();
            assert!(is_answered(thread, visit()));
            let expected = if stays.1 {
                vec![]
            } else {
                vec![(Method::GET, false)]
            };
            assert_eq!(*asked.lock(), expected, "the answer, {what}");

            let a = ServoUrl::parse("http://a.test/").unwrap().origin();
            let put = || {
                request(page, a.clone(), &url)
                    .method(Method::PUT)
                    .mode(RequestMode::CorsMode)
                    .unsafe_request(true)
            };
            hold.during(thread, put(), || clear(&threads));
            asked.lock().clear();
            assert!(is_answered(thread, put()));
            let preflight = (!stays.2).then_some((Method::OPTIONS, false));
            let expected: Vec<_> = preflight
                .into_iter()
                .chain([(Method::PUT, false)])
                .collect();
            assert_eq!(*asked.lock(), expected, "the preflight, {what}");

            let _ = server.close();
        }
        exit(&public);
    }
}

/// The server says that an answer still holds, which was cleared since it was asked about. Another
/// one that is stored by then is not taken for it, and the server is asked for the whole.
#[test]
fn test_an_answer_stored_after_a_clearing_is_not_renewed_by_a_request_from_before() {
    find_localhost_at_once();
    let (public, _private) = network_threads_that_trust_anyone();
    let threads = ResourceThreads::new(public.clone());
    let hold = Hold::new();
    let (server, url, asked) = server(&hold, "no-cache");
    let page = page(false);
    let visit = || request(page, url.origin(), &url);
    let (whole, asks_if_it_holds) = ((Method::GET, false), (Method::GET, true));

    assert!(is_answered(&public, visit()));
    hold.during(&public, visit(), || {
        threads.clear_cache();
        assert!(is_answered(&public, visit()));
    });
    assert_eq!(
        *asked.lock(),
        [
            whole.clone(),
            asks_if_it_holds.clone(),
            whole.clone(),
            whole
        ]
    );
    // The one from after the clearing is still there.
    asked.lock().clear();
    assert!(is_answered(&public, visit()));
    assert_eq!(*asked.lock(), [asks_if_it_holds]);

    exit(&public);
    let _ = server.close();
}

/// What a host asks for by HSTS. Only clearing its site clears that.
#[test]
fn test_hsts_under_way_during_a_clearing_is_not_stored() {
    find_localhost_at_once();
    for (name, clear) in CLEARINGS.into_iter().chain(OF_SITES) {
        let (public, private) = network_threads_that_trust_anyone();
        for (thread, is_private) in [(&public, false), (&private, true)] {
            let hold = Hold::new();
            let holds = hold.clone();
            let (server, url) = make_ssl_server(
                move |_: HyperRequest<Incoming>,
                      response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
                    for (name, value) in [
                        (header::STRICT_TRANSPORT_SECURITY, "max-age=31536000"),
                        (header::CACHE_CONTROL, "no-store"),
                        // The server has one connection at a time.
                        (header::CONNECTION, "close"),
                    ] {
                        response
                            .headers_mut()
                            .insert(name, HeaderValue::from_static(value));
                    }
                    *response.body_mut() = make_body(b"page".to_vec());
                    holds.stop();
                },
            );
            // The server speaks TLS alone, so the `http` address is answered only if the list has
            // its host.
            let plain = url.url();
            let mut encrypted = plain.clone();
            encrypted.as_mut_url().set_scheme("https").unwrap();
            let page = page(is_private);

            let visit = |url: &ServoUrl| request(page, url.origin(), url);
            hold.during(thread, visit(&encrypted), || {
                clear(&ResourceThreads::new(thread.clone()))
            });
            assert_eq!(
                is_answered(thread, visit(&plain)),
                name != "the site",
                "{name}, private: {is_private}"
            );
            let _ = server.close();
        }
        exit(&public);
    }
}
