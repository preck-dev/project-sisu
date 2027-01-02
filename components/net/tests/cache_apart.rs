// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The HTTP cache and the cache of preflights are kept apart by site (`docs/design/kept-apart.md`).
//! Counted at the server: what it is asked for again was not found by the page that asked.

use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use bytes::Bytes;
use headers::{
    AccessControlAllowMethods, AccessControlAllowOrigin, AccessControlMaxAge, HeaderMapExt,
};
use http::Method;
use http::header::{self, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::Incoming;
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::fetch::methods::FetchContext;
use net::test_util::{Server, make_server, replace_host_table};
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{Destination, Referrer, RequestBuilder, RequestMode};
use net_traits::response::Response;
use net_traits::third_party::{self, Above};
use net_traits::{CoreResourceThread, ResourceThreads};
use parking_lot::Mutex;
use servo_base::id::{Index, PipelineId, PipelineNamespaceId, TEST_WEBVIEW_ID};
use servo_url::{ImmutableOrigin, ServoUrl};

use crate::resource_thread::{CLEARINGS, exit, is_answered, network_threads_that_trust_anyone};
use crate::{fetch_with_context, new_fetch_context};

const A: &str = "http://a.test/";
const B: &str = "http://b.test/";

fn origin(address: &str) -> ImmutableOrigin {
    ServoUrl::parse(address).unwrap().origin()
}

/// A server whose answers may be kept, as two sites: `localhost` and an address of the loopback
/// network, which is a site by itself.
struct Site {
    server: Server,
    c: ServoUrl,
    d: ServoUrl,
    asked: Arc<Mutex<Vec<(Method, String)>>>,
    /// The answers, but not those to preflights, may not be read by another origin.
    denies: Arc<AtomicBool>,
    /// Somebody has asked whether a kept answer is still good.
    revalidated: Arc<AtomicBool>,
    context: FetchContext,
}

impl Site {
    fn new() -> Self {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let denies = Arc::new(AtomicBool::new(false));
        let revalidated = Arc::new(AtomicBool::new(false));
        let (noted, denied) = (asked.clone(), denies.clone());
        let conditional = revalidated.clone();
        let (server, url) = make_server(
            move |request: HyperRequest<Incoming>,
                  response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
                let is_preflight = request.method() == Method::OPTIONS;
                let path = request.uri().path().to_owned();
                noted.lock().push((request.method().clone(), path));
                if request.headers().contains_key(header::IF_NONE_MATCH) {
                    conditional.store(true, Ordering::SeqCst);
                }
                let headers = response.headers_mut();
                headers.insert(header::ETAG, HeaderValue::from_static("\"mark\""));
                headers.insert(
                    header::CACHE_CONTROL,
                    HeaderValue::from_static("max-age=3600"),
                );
                headers.insert(header::LOCATION, HeaderValue::from_static("/related"));
                if is_preflight || !denied.load(Ordering::SeqCst) {
                    headers.typed_insert(AccessControlAllowOrigin::ANY);
                }
                headers.typed_insert(AccessControlAllowMethods::from_iter([Method::PUT]));
                headers.typed_insert(AccessControlMaxAge::from(std::time::Duration::from_secs(
                    600,
                )));
            },
        );
        let port = url.port().unwrap();
        // The server listens on IPv4 alone. Windows tries `localhost` on IPv6 before that, which
        // takes two seconds for each connection. `a.test` is the same server, as one of a.
        replace_host_table(HashMap::from(
            ["localhost", "a.test"].map(|host| (host.to_owned(), Ipv4Addr::LOCALHOST.into())),
        ));
        Site {
            server,
            c: ServoUrl::parse(&format!("http://localhost:{port}/")).unwrap(),
            d: ServoUrl::parse(&format!("http://127.0.0.1:{port}/")).unwrap(),
            asked,
            denies,
            revalidated,
            context: new_fetch_context(None, None, None),
        }
    }

    /// What `document` in a new page below `above` asks for, or the page itself for `None`. Gives
    /// the response and the methods that the server saw.
    fn ask(
        &mut self,
        method: Method,
        above: &[&str],
        document: Option<&ImmutableOrigin>,
        url: &ServoUrl,
    ) -> (Response, Vec<Method>) {
        static PAGES: Mutex<u32> = Mutex::new(0);
        let index = {
            let mut pages = PAGES.lock();
            *pages += 1;
            *pages
        };
        let page = PipelineId {
            namespace_id: PipelineNamespaceId(2739),
            index: Index::new(index).unwrap(),
        };
        let above = above
            .iter()
            .fold(Above::Nothing, |above, page| above.with(&origin(page)));
        third_party::note_page(page, above, false);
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
        self.asked.lock().clear();
        let response = fetch_with_context(request.build(), &mut self.context);
        let asked = std::mem::take(&mut *self.asked.lock());
        (
            response,
            asked.into_iter().map(|(method, _)| method).collect(),
        )
    }

    /// Whether the server is asked for `url`.
    fn is_asked(
        &mut self,
        above: &[&str],
        document: Option<&ImmutableOrigin>,
        url: &ServoUrl,
    ) -> bool {
        let (response, asked) = self.ask(Method::GET, above, document, url);
        assert!(!response.is_network_error(), "{response:?}");
        !asked.is_empty()
    }

    /// The methods that the server sees when a document in `page`, which is noted already, asks a
    /// network thread for `url`, or the browser itself for `None`.
    fn ask_thread(
        &self,
        thread: &CoreResourceThread,
        method: Method,
        page: Option<PipelineId>,
        document: &ImmutableOrigin,
        url: &ServoUrl,
    ) -> Vec<Method> {
        let needs_preflight = method == Method::PUT;
        let mut request = RequestBuilder::new(
            None,
            UrlWithBlobClaim::from_url_without_having_claimed_blob(url.clone()),
            Referrer::NoReferrer,
        )
        .method(method)
        .origin(document.clone())
        .pipeline_id(page)
        .policy_container(Default::default());
        if needs_preflight {
            request = request.mode(RequestMode::CorsMode).unsafe_request(true);
        }
        self.asked.lock().clear();
        assert!(is_answered(thread, request));
        let asked = std::mem::take(&mut *self.asked.lock());
        asked.into_iter().map(|(method, _)| method).collect()
    }
}

#[test]
fn test_an_answer_is_found_only_by_the_same_sites() {
    let mut site = Site::new();
    let (c, d) = (site.c.clone(), site.d.clone());
    let (a, b) = (origin(A), origin(B));
    let (of_c, of_d) = (c.origin(), d.origin());

    // Each row is a new page. Something of c in the page of a tab.
    let picture = c.join("picture").unwrap();
    for (above, document, asked) in [
        (&[][..], &a, true),
        (&[], &a, false),
        (&[], &b, true),
        (&[], &b, false),
        // c itself, as a site of its own.
        (&[], &of_c, true),
        (&[], &of_c, false),
        // A frame of c, and one of d, in the page of a.
        (&[A], &of_c, true),
        (&[A], &of_c, false),
        (&[A], &of_d, true),
        // The same frame in the page of b.
        (&[B], &of_c, true),
        // A frame of a in its own page is as the page, and is not if another site is between.
        (&[A], &a, false),
        (&[A, B], &a, true),
        // The frames of c below a are one, however deep.
        (&[A, B], &of_c, false),
    ] {
        assert_eq!(
            site.is_asked(above, Some(document), &picture),
            asked,
            "{above:?}, {document:?}"
        );
    }

    // The page of a frame, and of a tab.
    let page = c.join("page").unwrap();
    for (above, asked) in [
        (&[A][..], true),
        (&[A], false),
        (&[B], true),
        (&[B], false),
        (&[], true),
        (&[], false),
    ] {
        assert_eq!(site.is_asked(above, None, &page), asked, "{above:?}");
    }
    let _ = site.server.close();
}

/// An unsafe request has the answers at its address and at related ones asked for again, but
/// another site does not learn of it.
#[test]
fn test_an_unsafe_request_drops_the_answers_of_its_sites_only() {
    let mut site = Site::new();
    let c = site.c.clone();
    let of_c = c.origin();
    let related = c.join("related").unwrap();
    for url in [&c, &related] {
        for above in [A, B] {
            assert!(site.is_asked(&[above], Some(&of_c), url));
            assert!(!site.is_asked(&[above], Some(&of_c), url));
        }
    }
    let (response, _) = site.ask(Method::POST, &[A], Some(&of_c), &c);
    assert!(!response.is_network_error(), "{response:?}");
    for url in [&c, &related] {
        assert!(!site.is_asked(&[B], Some(&of_c), url), "{url} below b");
        assert!(site.is_asked(&[A], Some(&of_c), url), "{url} below a");
    }
    let _ = site.server.close();
}

/// These requests have no client, like those of a worker that says no top-level site.
#[test]
fn test_a_preflight_counts_only_for_the_same_sites() {
    let mut site = Site::new();
    let d = site.d.clone();
    let of_c = site.c.origin();
    let both = [Method::OPTIONS, Method::PUT];
    let mut asked = |above| {
        let (response, asked) = site.ask(Method::PUT, &[above], Some(&of_c), &d);
        (response.is_network_error(), asked)
    };
    assert_eq!(asked(A), (false, both.to_vec()));
    assert_eq!(asked(A), (false, vec![Method::PUT]));
    assert_eq!(asked(B), (false, both.to_vec()));
    assert_eq!(asked(B), (false, vec![Method::PUT]));

    // What goes wrong below b takes away what is kept there, and not what is kept below a.
    let denies = site.denies.clone();
    let mut asked = |above| {
        let (response, asked) = site.ask(Method::PUT, &[above], Some(&of_c), &d);
        (response.is_network_error(), asked)
    };
    denies.store(true, Ordering::SeqCst);
    assert_eq!(asked(B), (true, vec![Method::PUT]));
    denies.store(false, Ordering::SeqCst);
    assert_eq!(asked(A), (false, vec![Method::PUT]));
    assert_eq!(asked(B), (false, both.to_vec()));
    let _ = site.server.close();
}

/// Clearing the cookies of every site, or the cached files, forgets the preflights, in ordinary and
/// in private windows. Asked of the network's own threads.
#[test]
fn test_clearing_forgets_the_preflights() {
    let site = Site::new();
    let page = PipelineId {
        namespace_id: PipelineNamespaceId(2743),
        index: Index::new(1).unwrap(),
    };
    let (public, private) = network_threads_that_trust_anyone();
    for (thread, is_private) in [(&public, false), (&private, true)] {
        third_party::note_page(page, Above::Nothing, is_private);
        let ask = || site.ask_thread(thread, Method::PUT, Some(page), &origin(A), &site.d);
        let both = [Method::OPTIONS, Method::PUT];
        assert_eq!(ask(), both);
        for (name, clear) in CLEARINGS {
            let what = format!("{name}, private: {is_private}");
            assert_eq!(ask(), [Method::PUT], "before clearing {what}");
            clear(&ResourceThreads::new(thread.clone()));
            assert_eq!(ask(), both, "after clearing {what}");
        }
    }
    exit(&public);
    let _ = site.server.close();
}

/// Clearing one site drops the answers and the preflights that it keeps as its own, with what it
/// embeds, those that it keeps embedded below another one, and those that its server gave to
/// anybody else, and no others; in ordinary and in private windows.
#[test]
fn test_clearing_a_site_drops_its_answers_and_preflights() {
    let site = Site::new();
    let numbered = |index| PipelineId {
        namespace_id: PipelineNamespaceId(2746),
        index: Index::new(index).unwrap(),
    };
    let below = |address| Above::Nothing.with(&origin(address));
    let of_c = site.c.origin();
    let pages = [
        // A page of a, and a frame of c in it.
        (Some(numbered(1)), origin(A), Above::Nothing, true),
        (Some(numbered(2)), of_c.clone(), below(A), true),
        // A page of b, and in it a frame of a and one of c.
        (Some(numbered(3)), origin(B), Above::Nothing, false),
        (Some(numbered(4)), origin(A), below(B), true),
        (Some(numbered(5)), of_c, below(B), false),
        // The browser itself.
        (None, origin(B), Above::Nothing, false),
    ];
    let mut of_a = site.c.clone();
    of_a.as_mut_url().set_host(Some("a.test")).unwrap();
    let (public, private) = network_threads_that_trust_anyone();
    for (thread, is_private) in [(&public, false), (&private, true)] {
        for (page, _, above, _) in &pages {
            if let Some(page) = page {
                third_party::note_page(*page, above.clone(), is_private);
            }
        }
        // What the server sees of a picture, and of a request that needs a preflight, first at the
        // addresses of other sites and then at that of a.
        let ask = || {
            pages
                .iter()
                .map(|(page, document, ..)| {
                    [(&site.c, &site.d), (&of_a, &of_a)].map(|(pictures, changed)| {
                        let picture = pictures.join("picture").unwrap();
                        (
                            site.ask_thread(thread, Method::GET, *page, document, &picture),
                            site.ask_thread(thread, Method::PUT, *page, document, changed),
                        )
                    })
                })
                .collect::<Vec<_>>()
        };
        let nothing_kept = (vec![Method::GET], vec![Method::OPTIONS, Method::PUT]);
        let kept = (vec![], vec![Method::PUT]);
        let all_kept = vec![[kept.clone(), kept.clone()]; pages.len()];
        assert_eq!(
            ask(),
            vec![[nothing_kept.clone(), nothing_kept.clone()]; pages.len()]
        );
        assert_eq!(ask(), all_kept, "private: {is_private}");
        ResourceThreads::new(thread.clone()).clear_cookies_for_sites(&["a.test"]);
        let expected: Vec<_> = pages
            .iter()
            .map(|(.., goes)| {
                let elsewhere = if *goes { &nothing_kept } else { &kept };
                [elsewhere.clone(), nothing_kept.clone()]
            })
            .collect();
        assert_eq!(ask(), expected, "after clearing, private: {is_private}");
        assert_eq!(ask(), all_kept, "later, private: {is_private}");
    }
    // The server gets no mark back that it gave before.
    assert!(!site.revalidated.load(Ordering::SeqCst));
    exit(&public);
    let _ = site.server.close();
}
