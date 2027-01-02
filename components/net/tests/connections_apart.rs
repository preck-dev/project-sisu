// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Connections and TLS sessions are kept apart by the site in the address field
//! (`docs/design/kept-apart.md`). Counted at the server.

use std::collections::HashMap;
use std::net::{Ipv4Addr, TcpListener};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use std::{io, thread};

use http::header::{self, HeaderValue};
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::body::{Bytes, Incoming};
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo};
use net::connections::ConnectionLimits;
use net::connector::{CACertificates, CertificateErrorOverrideManager, Road, verifier_for};
use net::door::ProxyConfig;
use net::test_util::replace_host_table;
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{Destination, Referrer, RequestBuilder, RequestMode};
use net_traits::third_party::{self, Above};
use net_traits::{CookieSource, CoreResourceThread, ResourceThreads};
use parking_lot::{Mutex, RwLock};
use rustls::HandshakeKind;
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer};
use servo_base::id::{Index, PipelineId, PipelineNamespaceId, TEST_WEBVIEW_ID};
use servo_url::{ImmutableOrigin, ServoUrl};
use tokio::sync::Notify;

use crate::resource_thread::{CLEARINGS, exit, is_answered, network_threads_that_trust_anyone};
use crate::{fetch_with_context, new_fetch_context};

const A: &str = "https://a.test/";
const B: &str = "https://b.test/";
const E: &str = "https://e.test/";

fn origin(address: &str) -> ImmutableOrigin {
    ServoUrl::parse(address).unwrap().origin()
}

/// A TLS server and a road to it.
struct Site {
    url: ServoUrl,
    /// The handshake of each connection, in order.
    handshakes: Arc<Mutex<Vec<HandshakeKind>>>,
    /// The requests for `/slow`, and for `/slow-moved`, which leads to `/`, that have arrived, and
    /// what lets them be answered.
    slow: Arc<AtomicUsize>,
    go_on: Arc<Notify>,
    road: Arc<Road>,
}

impl Site {
    /// Speaks `protocol`, and ends each connection after one answer if `closes`.
    fn new(protocol: &'static str, closes: bool) -> Self {
        let certificate = CertificateDer::from_pem_slice(include_bytes!(
            "self_signed_certificate_for_testing.crt"
        ))
        .unwrap();
        let key =
            PrivateKeyDer::from_pem_slice(include_bytes!("privatekey_for_testing.key")).unwrap();
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let mut config = rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(vec![certificate.clone()], key)
            .unwrap();
        config.alpn_protocols = vec![protocol.as_bytes().to_vec()];
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));

        // Both names lead to this server.
        let address = Ipv4Addr::LOCALHOST;
        replace_host_table(HashMap::from(
            ["localhost", "a.test"].map(|name| (name.to_owned(), address.into())),
        ));
        let listener = TcpListener::bind((address, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let handshakes = Arc::new(Mutex::new(Vec::new()));
        let slow = Arc::new(AtomicUsize::new(0));
        let go_on = Arc::new(Notify::new());
        let (noted, arrived, released) = (handshakes.clone(), slow.clone(), go_on.clone());
        thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                loop {
                    let (stream, _) = listener.accept().await.unwrap();
                    let acceptor = acceptor.clone();
                    let noted = noted.clone();
                    let (arrived, released) = (arrived.clone(), released.clone());
                    tokio::spawn(async move {
                        let Ok(stream) = acceptor.accept(stream).await else {
                            return;
                        };
                        noted
                            .lock()
                            .push(stream.get_ref().1.handshake_kind().unwrap());
                        let answered = AtomicUsize::new(0);
                        let service = service_fn(move |request: hyper::Request<Incoming>| {
                            let (arrived, released) = (arrived.clone(), released.clone());
                            let before = answered.fetch_add(1, Ordering::SeqCst);
                            async move {
                                // Closes the connection if it was used before.
                                if request.uri().path() == "/lost" && before > 0 {
                                    return Err(io::Error::other("lost"));
                                }
                                if request.uri().path().starts_with("/slow") {
                                    arrived.fetch_add(1, Ordering::SeqCst);
                                    released.notified().await;
                                }
                                let mut response =
                                    hyper::Response::new(Full::new(Bytes::from_static(b"here")));
                                for (name, value) in [
                                    (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
                                    (header::ACCESS_CONTROL_ALLOW_METHODS, "GET"),
                                ] {
                                    response
                                        .headers_mut()
                                        .insert(name, HeaderValue::from_static(value));
                                }
                                if request.uri().path() == "/slow-moved" {
                                    *response.status_mut() = StatusCode::FOUND;
                                    response
                                        .headers_mut()
                                        .insert(header::LOCATION, HeaderValue::from_static("/"));
                                }
                                Ok::<_, io::Error>(response)
                            }
                        });
                        let stream = TokioIo::new(stream);
                        let _ = if protocol == "h2" {
                            hyper::server::conn::http2::Builder::new(TokioExecutor::new())
                                .serve_connection(stream, service)
                                .await
                        } else {
                            hyper::server::conn::http1::Builder::new()
                                .keep_alive(!closes)
                                .serve_connection(stream, service)
                                .await
                        };
                    });
                }
            });
        });

        let proxy = ProxyConfig::direct();
        let verifier = verifier_for(&proxy);
        let exceptions = CertificateErrorOverrideManager::default();
        exceptions.add_override(&certificate);
        let road = Road::with_limits(
            Arc::new(proxy),
            verifier,
            CACertificates::Default,
            false,
            exceptions,
            ConnectionLimits::new(256, 64),
        );
        Site {
            url: ServoUrl::parse(&format!("https://localhost:{port}/")).unwrap(),
            handshakes,
            slow,
            go_on,
            road: Arc::new(road),
        }
    }

    /// Ask for `path` from a new page below `above`, as `document`, or as a navigation for `None`.
    /// Gives the handshakes that the server saw for it. The server refuses a `PUT` in its answer to
    /// the preflight, so nothing but the preflight is sent for one.
    fn ask(
        &self,
        method: Method,
        above: &[&str],
        document: Option<&ImmutableOrigin>,
        path: &str,
    ) -> Vec<HandshakeKind> {
        static PAGES: AtomicUsize = AtomicUsize::new(1);
        let index = PAGES.fetch_add(1, Ordering::SeqCst) as u32;
        let page = PipelineId {
            namespace_id: PipelineNamespaceId(2740),
            index: Index::new(index).unwrap(),
        };
        let above = above
            .iter()
            .fold(Above::Nothing, |above, page| above.with(&origin(page)));
        third_party::note_page(page, above, false);
        let url = self.url.join(path).unwrap();
        let needs_preflight = method == Method::PUT;
        let request = RequestBuilder::new(
            Some(TEST_WEBVIEW_ID),
            UrlWithBlobClaim::from_url_without_having_claimed_blob(url.clone()),
            Referrer::NoReferrer,
        )
        .method(method)
        .pipeline_id(Some(page))
        .policy_container(Default::default());
        let request = match document {
            Some(document) if needs_preflight => request
                .origin(document.clone())
                .mode(RequestMode::CorsMode)
                .unsafe_request(true),
            Some(document) => request.origin(document.clone()),
            None => request
                .origin(url.origin())
                .mode(RequestMode::Navigate)
                .destination(Destination::Document),
        };
        // A context of its own, so that no answer comes from the cache.
        let mut context = new_fetch_context(None, None, None);
        Arc::get_mut(&mut context.state).unwrap().road = RwLock::new(self.road.clone());
        let before = self.handshakes.lock().len();
        let response = fetch_with_context(request.build(), &mut context);
        assert_eq!(response.is_network_error(), needs_preflight, "{response:?}");
        // Time for the connection to be given back to the pool.
        thread::sleep(Duration::from_millis(100));
        self.handshakes.lock()[before..].to_vec()
    }

    fn connects(&self, above: &[&str], document: Option<&ImmutableOrigin>) -> bool {
        !self.ask(Method::GET, above, document, "/").is_empty()
    }

    /// [`Self::ask`] of a network thread, by a document in `page`, which is noted already. `path`
    /// can be a whole address too.
    fn ask_thread(
        &self,
        thread: &CoreResourceThread,
        page: PipelineId,
        document: &ImmutableOrigin,
        path: &str,
    ) -> Vec<HandshakeKind> {
        let request = RequestBuilder::new(
            None,
            UrlWithBlobClaim::from_url_without_having_claimed_blob(self.url.join(path).unwrap()),
            Referrer::NoReferrer,
        )
        .origin(document.clone())
        .pipeline_id(Some(page))
        .policy_container(Default::default());
        let before = self.handshakes.lock().len();
        assert!(is_answered(thread, request));
        // Time for the connection to be given back to the pool.
        thread::sleep(Duration::from_millis(100));
        self.handshakes.lock()[before..].to_vec()
    }
}

fn connections_are_found_only_by_the_same_site_at_the_top(protocol: &'static str) {
    let site = Site::new(protocol, false);
    let (a, b, e) = (origin(A), origin(B), origin(E));
    let of_c = site.url.origin();
    for (above, document, connects) in [
        // A picture of c in the page of a tab.
        (&[][..], Some(&a), true),
        (&[], Some(&a), false),
        // A frame of c in the same page, and its page.
        (&[A], Some(&of_c), true),
        (&[A], Some(&of_c), false),
        (&[A], None, false),
        // What is embedded in one page shares.
        (&[A], Some(&e), false),
        // The same below b.
        (&[], Some(&b), true),
        (&[B], Some(&of_c), true),
        (&[B], Some(&of_c), false),
        // c in a tab of its own.
        (&[], None, true),
        (&[], Some(&of_c), false),
        // What a has is still there.
        (&[], Some(&a), false),
    ] {
        assert_eq!(
            site.connects(above, document),
            connects,
            "{protocol}: {above:?}, {document:?}"
        );
    }
    // A preflight goes where its request goes.
    assert_eq!(site.ask(Method::PUT, &[], Some(&a), "/").len(), 0);
    assert_eq!(site.ask(Method::PUT, &[], Some(&e), "/").len(), 1);
    assert!(!site.connects(&[], Some(&e)));
}

#[test]
fn test_connections_are_found_only_by_the_same_site_at_the_top() {
    connections_are_found_only_by_the_same_site_at_the_top("http/1.1");
}

#[test]
fn test_http2_connections_are_found_only_by_the_same_site_at_the_top() {
    connections_are_found_only_by_the_same_site_at_the_top("h2");
}

#[test]
fn test_tls_sessions_are_taken_up_only_by_the_same_site_at_the_top() {
    let site = Site::new("http/1.1", true);
    let (a, b) = (origin(A), origin(B));
    let of_c = site.url.origin();
    let (full, resumed) = (HandshakeKind::Full, HandshakeKind::Resumed);
    for (above, document, handshake) in [
        (&[][..], &a, full),
        (&[], &a, resumed),
        (&[], &b, full),
        (&[], &b, resumed),
        (&[A], &of_c, full),
        (&[A], &of_c, resumed),
    ] {
        assert_eq!(
            site.ask(Method::GET, above, Some(document), "/"),
            [handshake],
            "{above:?}, {document:?}"
        );
    }
}

#[test]
fn test_the_65th_client_ends_the_oldest_and_breaks_off_no_request() {
    let site = Site::new("http/1.1", false);
    let of = |number: usize| origin(&format!("https://site{number}.test/"));
    thread::scope(|scope| {
        let slow = scope.spawn(|| site.ask(Method::GET, &[], Some(&of(0)), "/slow"));
        while site.slow.load(Ordering::SeqCst) == 0 {
            assert!(!slow.is_finished());
            thread::sleep(Duration::from_millis(10));
        }
        for number in 1..64 {
            assert!(site.connects(&[], Some(&of(number))), "{number}");
        }
        assert_eq!(site.road.clients(), 64);
        // Used again, so it is not the oldest any more.
        assert!(!site.connects(&[], Some(&of(1))));
        for number in 64..66 {
            assert!(site.connects(&[], Some(&of(number))), "{number}");
        }
        assert_eq!(site.road.clients(), 64);
        // Its client went. `ask` fails if the answer does not come.
        site.go_on.notify_one();
        slow.join().unwrap();
    });
    assert!(!site.connects(&[], Some(&of(1))));
    assert!(site.connects(&[], Some(&of(2))));
    assert!(site.connects(&[], Some(&of(0))));
}

/// A page that was never noted shares with nobody, and takes no other's client away.
#[test]
fn test_requests_of_nobody_keep_no_client() {
    let site = Site::new("http/1.1", false);
    let a = origin(A);
    assert!(site.connects(&[], Some(&a)));
    assert_eq!(site.road.clients(), 1);
    let url = site.url.clone();
    for _ in 0..2 {
        // A page's request that does not say who asks.
        let mut context = new_fetch_context(None, None, None);
        Arc::get_mut(&mut context.state).unwrap().road = RwLock::new(site.road.clone());
        let request = RequestBuilder::new(
            Some(TEST_WEBVIEW_ID),
            UrlWithBlobClaim::from_url_without_having_claimed_blob(url.clone()),
            Referrer::NoReferrer,
        )
        .origin(ImmutableOrigin::new_opaque())
        .pipeline_id(Some(PipelineId {
            namespace_id: PipelineNamespaceId(2741),
            index: Index::new(1).unwrap(),
        }))
        .policy_container(Default::default())
        .build();
        let before = site.handshakes.lock().len();
        let response = fetch_with_context(request, &mut context);
        assert!(!response.is_network_error(), "{response:?}");
        assert_eq!(site.handshakes.lock().len(), before + 1);
    }
    assert_eq!(site.road.clients(), 1);
    assert!(!site.connects(&[], Some(&a)));
}

/// A request that a closed connection lost is sent again over a new one (issue #2786), which takes
/// up a TLS session of the same site at the top and of no other.
#[test]
fn test_a_repeat_takes_up_the_tls_sessions_of_its_site() {
    let site = Site::new("http/1.1", false);
    for page in [A, B] {
        let document = origin(page);
        for (path, handshake) in [
            ("/", HandshakeKind::Full),
            ("/lost", HandshakeKind::Resumed),
        ] {
            assert_eq!(
                site.ask(Method::GET, &[], Some(&document), path),
                [handshake],
                "{page}, {path}"
            );
        }
    }
    assert_eq!(site.road.clients(), 2);
}

/// Clearing the cookies of every site, or the cached files, closes idle connections and forgets TLS
/// sessions, in ordinary and in private windows. Asked of the network's own threads.
#[test]
fn test_clearing_ends_connections_and_tls_sessions() {
    let page = PipelineId {
        namespace_id: PipelineNamespaceId(2742),
        index: Index::new(1).unwrap(),
    };
    let (full, resumed) = (HandshakeKind::Full, HandshakeKind::Resumed);
    // A server that keeps connections open, and one that ends each after one answer.
    for (closes, again) in [(false, vec![]), (true, vec![resumed])] {
        let (public, private) = network_threads_that_trust_anyone();
        for (thread, is_private) in [(&public, false), (&private, true)] {
            third_party::note_page(page, Above::Nothing, is_private);
            let site = Site::new("http/1.1", closes);
            let ask = || site.ask_thread(thread, page, &origin(A), "/");
            assert_eq!(ask(), [full]);
            for (name, clear) in CLEARINGS {
                let what = format!("{name}, closes: {closes}, private: {is_private}");
                assert_eq!(ask(), again, "before clearing {what}");
                clear(&ResourceThreads::new(thread.clone()));
                assert_eq!(ask(), [full], "after clearing {what}");
            }
        }
        exit(&public);
    }
}

/// Clearing one site ends the idle connections and forgets the TLS sessions of its pages and of all
/// that they embed, and those to its own server, whoever asked there, in ordinary and in private
/// windows. The pages stay open and go on with new ones. `closes` says whether the server ends each
/// connection after one answer.
fn clearing_a_site_ends_its_connections_and_tls_sessions(closes: bool) {
    let numbered = |index| PipelineId {
        namespace_id: PipelineNamespaceId(2744),
        index: Index::new(index).unwrap(),
    };
    let below = |address| Above::Nothing.with(&origin(address));
    let full = HandshakeKind::Full;
    let again = if closes {
        vec![HandshakeKind::Resumed]
    } else {
        vec![]
    };
    let (public, private) = network_threads_that_trust_anyone();
    for (thread, is_private) in [(&public, false), (&private, true)] {
        let site = Site::new("http/1.1", closes);
        // The same server, as one of a.
        let of_a = format!("https://a.test:{}/", site.url.port().unwrap());
        let of_a = of_a.as_str();
        let pages = [
            // A page of a, and a frame of another site in it.
            (numbered(1), origin(A), Above::Nothing, "/", true),
            (numbered(2), origin(E), below(A), "/", true),
            // A page of b, and a frame of a in it, which ask the server of a. A frame of e there
            // shares its client with that of a, and has to connect anew as well.
            (numbered(3), origin(B), Above::Nothing, of_a, true),
            (numbered(4), origin(E), below(B), "/", true),
            (numbered(5), origin(A), below(B), of_a, true),
            // A page of e, and a frame of b in it: nothing there has asked the server of a.
            (numbered(6), origin(E), Above::Nothing, "/", false),
            (numbered(7), origin(B), below(E), "/", false),
        ];
        for (page, _, above, ..) in &pages {
            third_party::note_page(*page, above.clone(), is_private);
        }
        let ask = || {
            pages
                .iter()
                .map(|(page, document, _, url, _)| site.ask_thread(thread, *page, document, url))
                .collect::<Vec<_>>()
        };
        let what = format!("closes: {closes}, private: {is_private}");
        let kept = vec![again.clone(); pages.len()];
        assert_eq!(ask(), vec![vec![full]; pages.len()], "{what}");
        assert_eq!(ask(), kept, "{what}");
        ResourceThreads::new(thread.clone()).clear_cookies_for_sites(&["a.test"]);
        let expected: Vec<_> = pages
            .iter()
            .map(|(.., goes)| if *goes { vec![full] } else { again.clone() })
            .collect();
        assert_eq!(ask(), expected, "after clearing, {what}");
        assert_eq!(ask(), kept, "later, {what}");
    }
    exit(&public);
}

#[test]
fn test_clearing_a_site_ends_its_connections() {
    clearing_a_site_ends_its_connections_and_tls_sessions(false);
}

#[test]
fn test_clearing_a_site_forgets_its_tls_sessions() {
    clearing_a_site_ends_its_connections_and_tls_sessions(true);
}

/// A request that is under way when its site is cleared gets its whole answer, and its connection
/// is not used again.
#[test]
fn test_clearing_a_site_breaks_off_no_request() {
    let page = PipelineId {
        namespace_id: PipelineNamespaceId(2745),
        index: Index::new(1).unwrap(),
    };
    third_party::note_page(page, Above::Nothing, false);
    let a = origin(A);
    for (clears, later) in [(false, vec![]), (true, vec![HandshakeKind::Full])] {
        let (public, _private) = network_threads_that_trust_anyone();
        let site = Site::new("http/1.1", false);
        thread::scope(|scope| {
            let asking = public.clone();
            let (site, a) = (&site, &a);
            let slow = scope.spawn(move || site.ask_thread(&asking, page, a, "/slow"));
            while site.slow.load(Ordering::SeqCst) == 0 {
                assert!(!slow.is_finished());
                thread::sleep(Duration::from_millis(10));
            }
            if clears {
                ResourceThreads::new(public.clone()).clear_cookies_for_sites(&["a.test"]);
            }
            site.go_on.notify_one();
            // `ask_thread` fails if the answer does not come.
            assert_eq!(slow.join().unwrap(), [HandshakeKind::Full]);
        });
        assert_eq!(
            site.ask_thread(&public, page, &a, "/"),
            later,
            "clears: {clears}"
        );
        exit(&public);
    }
}

/// A request that began before a clearing and connects after it, here by a redirect, can carry a
/// cookie that was cleared. No later request uses its connection or its TLS session.
#[test]
fn test_a_connection_made_after_a_clearing_by_a_request_from_before_is_not_kept() {
    let page = PipelineId {
        namespace_id: PipelineNamespaceId(2889),
        index: Index::new(1).unwrap(),
    };
    third_party::note_page(page, Above::Nothing, false);
    let a = origin(A);
    let full = HandshakeKind::Full;
    let of_sites: [(&str, fn(&ResourceThreads)); 3] = [
        ("the page's site", |threads| {
            threads.clear_cookies_for_sites(&["a.test"]);
        }),
        ("the server's site", |threads| {
            threads.clear_cookies_for_sites(&["localhost"]);
        }),
        ("another site", |threads| {
            threads.clear_cookies_for_sites(&["e.test"]);
        }),
    ];
    for (name, clear) in CLEARINGS.into_iter().chain(of_sites) {
        let (public, _private) = network_threads_that_trust_anyone();
        let site = Site::new("http/1.1", false);
        let (during, later) = if name == "another site" {
            (vec![full], vec![])
        } else {
            (vec![full, full], vec![full])
        };
        thread::scope(|scope| {
            let asking = public.clone();
            let (site, a) = (&site, &a);
            let slow = scope.spawn(move || site.ask_thread(&asking, page, a, "/slow-moved"));
            while site.slow.load(Ordering::SeqCst) == 0 {
                assert!(!slow.is_finished());
                thread::sleep(Duration::from_millis(10));
            }
            let threads = ResourceThreads::new(public.clone());
            clear(&threads);
            // Waits until a clearing that is not waited for is over.
            let _ = threads.cookies_for_url(site.url.clone(), CookieSource::HTTP);
            site.go_on.notify_one();
            assert_eq!(slow.join().unwrap(), during, "{name}");
        });
        assert_eq!(site.ask_thread(&public, page, &a, "/"), later, "{name}");
        exit(&public);
    }
}
