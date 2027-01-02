// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The partition that each request has when it goes to the network
//! (`docs/design/kept-apart.md`, "For the network"). Which one a page has is tested in
//! `net_traits::third_party`; here, that every way to the network carries it.

use bytes::Bytes;
use embedder_traits::AuthenticationResponse;
use headers::{AccessControlAllowMethods, AccessControlAllowOrigin, HeaderMapExt};
use http::header::{self, HeaderValue};
use http::{Method, StatusCode};
use http_body_util::combinators::BoxBody;
use hyper::body::Incoming;
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::embedder::NetToEmbedderMsg;
use net::fetch::fetch_params::FetchParams;
use net::fetch::methods::FetchContext;
use net::hsts::HstsEntry;
use net::test_util::make_server;
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::pub_domains::Site;
use net_traits::request::{
    CacheMode, CredentialsMode, Destination, InsecureRequestsPolicy, Origin, RedirectMode,
    Referrer, RequestBuilder, RequestClient, RequestMode,
};
use net_traits::third_party::{self, Above, NetworkPartition};
use net_traits::{IncludeSubdomains, ResourceFetchTiming, ResourceTimingType};
use servo_base::id::{Index, PipelineId, PipelineNamespaceId, TEST_WEBVIEW_ID};
use servo_config::prefs::{self, Preferences};
use servo_url::{ImmutableOrigin, ServoUrl};

use crate::{create_generic_embedder_proxy_and_receiver, fetch_with_context, new_fetch_context};

const TOP: &str = "http://top.example/";

type Answer = HyperResponse<BoxBody<Bytes, hyper::Error>>;

/// A page with `above` above it, which the first process has noted.
fn page(index: u32, above: Above) -> PipelineId {
    let page = PipelineId {
        namespace_id: PipelineNamespaceId(2737),
        index: Index::new(index).unwrap(),
    };
    third_party::note_page(page, above, false);
    page
}

fn origin(address: &str) -> ImmutableOrigin {
    ServoUrl::parse(address).unwrap().origin()
}

fn site(address: &str) -> Site {
    Site::from_origin(&origin(address))
}

fn below_top() -> Above {
    Above::Nothing.with(&origin(TOP))
}

/// A request that a document of `document` in `page` makes, or a navigation of `page`.
fn request(
    url: &UrlWithBlobClaim,
    page: PipelineId,
    document: Option<&ImmutableOrigin>,
) -> RequestBuilder {
    let builder = RequestBuilder::new(Some(TEST_WEBVIEW_ID), url.clone(), Referrer::NoReferrer)
        .pipeline_id(Some(page))
        .policy_container(Default::default());
    match document {
        Some(document) => builder.origin(document.clone()),
        None => builder
            .origin(url.origin())
            .mode(RequestMode::Navigate)
            .destination(Destination::Document),
    }
}

/// The method of each request that went to the network since the last call, with the sites of its
/// partition.
fn asked(context: &FetchContext) -> Vec<(Method, Site, Option<Site>)> {
    std::mem::take(&mut *context.state.partitions_asked.lock())
        .into_iter()
        .map(|(method, partition)| (method, partition.top().clone(), partition.inner().cloned()))
        .collect()
}

#[test]
fn test_each_address_of_a_redirect_has_its_own_partition() {
    let (destination_server, destination) =
        make_server(|_: HyperRequest<Incoming>, _: &mut Answer| {});
    // Another site at the same server: an address of the loopback network is a site by itself.
    let other = format!("http://127.0.0.1:{}/", destination.url().port().unwrap());
    let location = HeaderValue::from_str(&other).unwrap();
    let (server, url) = make_server(move |_: HyperRequest<Incoming>, response: &mut Answer| {
        *response.status_mut() = StatusCode::FOUND;
        response
            .headers_mut()
            .insert(header::LOCATION, location.clone());
    });
    let (first, second) = (site(url.url().as_str()), site(&other));
    let document = origin("http://embedded.example/");
    let embedded = site("http://embedded.example/");

    let mut context = new_fetch_context(None, None, None);
    for (index, above, asks, expected) in [
        // A tab, a frame, and a document in a frame.
        (
            1,
            Above::Nothing,
            None,
            [(first.clone(), None), (second.clone(), None)],
        ),
        (
            2,
            below_top(),
            None,
            [(site(TOP), Some(first)), (site(TOP), Some(second))],
        ),
        (
            3,
            below_top(),
            Some(&document),
            [
                (site(TOP), Some(embedded.clone())),
                (site(TOP), Some(embedded)),
            ],
        ),
    ] {
        let request = request(&url, page(index, above), asks).build();
        let response = fetch_with_context(request, &mut context);
        assert!(!response.is_network_error(), "{response:?}");
        let expected = expected.map(|(top, inner)| (Method::GET, top, inner));
        assert_eq!(asked(&context), expected, "page {index}");
    }
    let _ = server.close();
    let _ = destination_server.close();
}

#[test]
fn test_a_preflight_has_the_partition_of_its_request() {
    let (server, url) = make_server(|_: HyperRequest<Incoming>, response: &mut Answer| {
        let headers = response.headers_mut();
        headers.typed_insert(AccessControlAllowOrigin::ANY);
        headers.typed_insert(AccessControlAllowMethods::from_iter([Method::PUT]));
    });
    let document = origin("http://embedded.example/");
    let request = request(&url, page(1, below_top()), Some(&document))
        .method(Method::PUT)
        .mode(RequestMode::CorsMode)
        .unsafe_request(true)
        .build();
    let mut context = new_fetch_context(None, None, None);
    let response = fetch_with_context(request, &mut context);
    let _ = server.close();
    assert!(!response.is_network_error(), "{response:?}");
    let embedded = Some(site("http://embedded.example/"));
    assert_eq!(
        asked(&context),
        [
            (Method::OPTIONS, site(TOP), embedded.clone()),
            (Method::PUT, site(TOP), embedded),
        ]
    );
}

/// The stored answer matches only until the validator is added, so the 304 renews nothing and the
/// server is asked a third time (`ask_again`).
#[test]
fn test_a_request_that_is_repeated_keeps_its_partition() {
    let (server, url) = make_server(|request: HyperRequest<Incoming>, response: &mut Answer| {
        if request.headers().contains_key(header::IF_NONE_MATCH) {
            *response.status_mut() = StatusCode::NOT_MODIFIED;
            return;
        }
        for (name, value) in [
            (header::ETAG, "\"a\""),
            (header::VARY, "If-None-Match"),
            (header::CACHE_CONTROL, "max-age=1000"),
        ] {
            response
                .headers_mut()
                .insert(name, HeaderValue::from_static(value));
        }
    });
    let document = url.origin();
    let page = page(1, below_top());
    let mut context = new_fetch_context(None, None, None);
    for mode in [CacheMode::Default, CacheMode::NoCache] {
        let request = request(&url, page, Some(&document))
            .cache_mode(mode)
            .build();
        let response = fetch_with_context(request, &mut context);
        assert!(!response.is_network_error(), "{response:?}");
    }
    let _ = server.close();
    let expected = (Method::GET, site(TOP), Some(site(url.url().as_str())));
    assert_eq!(asked(&context), vec![expected; 3]);
}

#[test]
fn test_the_request_after_a_sign_in_keeps_its_partition() {
    let (server, url) = make_server(|request: HyperRequest<Incoming>, response: &mut Answer| {
        if !request.headers().contains_key(header::AUTHORIZATION) {
            *response.status_mut() = StatusCode::UNAUTHORIZED;
            response
                .headers_mut()
                .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Basic"));
        }
    });
    let (embedder_proxy, embedder_receiver) = create_generic_embedder_proxy_and_receiver();
    std::thread::spawn(move || {
        while let Ok(message) = embedder_receiver.recv() {
            if let NetToEmbedderMsg::RequestAuthentication(_, _, _, answer) = message {
                let _ = answer.send(Some(AuthenticationResponse {
                    username: "username".to_owned(),
                    password: "test".to_owned(),
                }));
            }
        }
    });
    let request = request(&url, page(1, Above::Nothing), None)
        .credentials_mode(CredentialsMode::Include)
        .build();
    let mut context = new_fetch_context(None, Some(embedder_proxy), None);
    let response = fetch_with_context(request, &mut context);
    let _ = server.close();
    assert_eq!(response.status.code(), StatusCode::OK);
    let expected = (Method::GET, site(url.url().as_str()), None);
    assert_eq!(asked(&context), vec![expected; 2]);
}

/// A navigation by `http:` that is upgraded in place, by the HSTS list or as an insecure request,
/// has the partition of the `https:` address. A frame of the top site is then no longer embedded.
#[test]
fn test_an_upgraded_navigation_has_the_partition_of_the_address_it_asks() {
    // It does not speak TLS. The partition is noted before the connection is made.
    let (server, url) = make_server(|_: HyperRequest<Incoming>, _: &mut Answer| {});
    let (plain, secure) = (site("http://localhost/"), site("https://localhost/"));
    let below = |address| Above::Nothing.with(&origin(address));

    let mut index = 0;
    for (by_hsts, by_policy) in [(false, false), (true, false), (false, true)] {
        let own = |upgraded| if upgraded { &secure } else { &plain }.clone();
        // What the host asked for itself counts in a tab alone.
        let in_a_tab = by_hsts || by_policy;
        for (above, upgraded, top, inner) in [
            (Above::Nothing, in_a_tab, own(in_a_tab), None),
            (below_top(), by_policy, site(TOP), Some(own(by_policy))),
            (
                below("https://localhost/"),
                by_policy,
                secure.clone(),
                (!by_policy).then(|| plain.clone()),
            ),
        ] {
            index += 1;
            let mut context = new_fetch_context(None, None, None);
            if by_hsts {
                let entry =
                    HstsEntry::new("localhost".to_owned(), IncludeSubdomains::NotIncluded, None);
                context.state.hsts_list.write().push(entry.unwrap());
            }
            let insecure_requests_policy = if by_policy {
                InsecureRequestsPolicy::Upgrade
            } else {
                InsecureRequestsPolicy::DoNotUpgrade
            };
            let request = request(&url, page(index, above), None)
                .client(RequestClient {
                    preloaded_resources: Default::default(),
                    policy_container: Default::default(),
                    origin: Origin::Origin(url.origin()),
                    // So that the policy counts for a navigation.
                    is_nested_browsing_context: true,
                    insecure_requests_policy,
                    upgrade_insecure_navigations_set: Default::default(),
                    has_trustworthy_ancestor_origin: false,
                    network_partition_key: None,
                    top_level_url: None,
                })
                .redirect_mode(RedirectMode::Manual)
                .build();
            let response = fetch_with_context(request, &mut context);
            assert_eq!(response.is_network_error(), upgraded, "page {index}");
            assert_eq!(asked(&context), [(Method::GET, top, inner)], "page {index}");
        }
    }
    let _ = server.close();
}

#[test]
fn test_who_is_not_known_shares_with_nobody() {
    let (server, url) = make_server(|_: HyperRequest<Incoming>, _: &mut Answer| {});
    let known = page(1, Above::Nothing);
    let never_noted = PipelineId {
        namespace_id: PipelineNamespaceId(2738),
        ..known
    };
    let mut context = new_fetch_context(None, None, None);
    let mut partition_of = |page| {
        let request = request(&url, known, Some(&url.origin()))
            .pipeline_id(page)
            .cache_mode(CacheMode::NoStore)
            .build();
        fetch_with_context(request, &mut context);
        let (_, partition) = context.state.partitions_asked.lock().pop().unwrap();
        partition
    };
    assert_eq!(partition_of(Some(known)), partition_of(Some(known)));
    assert_ne!(
        partition_of(Some(never_noted)),
        partition_of(Some(never_noted))
    );
    // Only what names no page is the browser's own.
    assert_eq!(partition_of(None), NetworkPartition::of_the_browser());
    let _ = server.close();

    // Nor does a request whose partition is not worked out yet.
    let params = || {
        FetchParams::new(
            request(&url, known, None).build(),
            ResourceFetchTiming::new(ResourceTimingType::None).into(),
            None,
        )
    };
    let params = [params(), params()];
    assert_ne!(params[0].network_partition(), params[1].network_partition());
    assert_ne!(
        params[0].network_partition(),
        NetworkPartition::of_the_browser()
    );
}

#[test]
fn test_all_requests_share_one_partition_if_the_preference_is_off() {
    prefs::set(Preferences {
        network_apart_enabled: false,
        ..Default::default()
    });
    let (server, url) = make_server(|_: HyperRequest<Incoming>, _: &mut Answer| {});
    let mut context = new_fetch_context(None, None, None);
    for (index, above) in [(1, Above::Nothing), (2, below_top())] {
        fetch_with_context(
            request(&url, page(index, above), None).build(),
            &mut context,
        );
    }
    let _ = server.close();
    let asked = std::mem::take(&mut *context.state.partitions_asked.lock());
    let shared = (Method::GET, NetworkPartition::of_the_browser());
    assert_eq!(asked, vec![shared; 2]);
}
