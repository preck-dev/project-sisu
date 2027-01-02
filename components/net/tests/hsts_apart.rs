// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a host asks for itself (HSTS) is taken and followed only where its site is not embedded,
//! whatever the setting for cookies (`docs/design/kept-apart.md`, "HSTS").

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http::header::{self, HeaderValue};
use http::{Method, StatusCode};
use http_body_util::combinators::BoxBody;
use hyper::body::Incoming;
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::fetch::methods::{FetchContext, WebSocketChannel};
use net::hsts::HstsEntry;
use net::test_util::{Server, make_server, make_ssl_server, replace_host_table};
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::pub_domains::Site;
use net_traits::request::{Destination, Referrer, RequestBuilder, RequestMode};
use net_traits::response::Response;
use net_traits::third_party::{self, Above};
use net_traits::{IncludeSubdomains, WebSocketDomAction, WebSocketNetworkEvent};
use parking_lot::Mutex;
use profile_traits::generic_callback::GenericCallback;
use servo_base::generic_channel::lazy_callback;
use servo_base::id::{Index, PipelineId, PipelineNamespaceId, TEST_WEBVIEW_ID};
use servo_config::prefs::{self, Preferences};
use servo_url::{ImmutableOrigin, ServoUrl};

use crate::{fetch_with_context, new_fetch_context};

const TOP: &str = "http://top.test/";
/// The host that asks for itself, or is known to have asked.
const HOST: &str = "c.test";
/// A host on the list that comes with the browser.
const PRELOADED: &str = "accounts.google.com";

type Answer = HyperResponse<BoxBody<Bytes, hyper::Error>>;

/// Who asks the host for something.
#[derive(Clone, Copy, Debug)]
enum Asker {
    /// A tab that goes there.
    Tab,
    /// A document of the host's own site, in a tab, for a picture.
    OwnPage,
    /// The same for a WebSocket.
    OwnPageWebSocket,
    /// The page of another site, for a picture.
    OtherPage,
    /// The same for a WebSocket.
    OtherPageWebSocket,
    /// A frame in the page of another site, which goes there.
    Frame,
    /// The document in that frame, for a picture.
    InFrame,
    /// The same for a WebSocket.
    InFrameWebSocket,
}

const AS_ITSELF: [Asker; 3] = [Asker::Tab, Asker::OwnPage, Asker::OwnPageWebSocket];
const EMBEDDED: [Asker; 5] = [
    Asker::OtherPage,
    Asker::OtherPageWebSocket,
    Asker::Frame,
    Asker::InFrame,
    Asker::InFrameWebSocket,
];

impl Asker {
    fn is_websocket(self) -> bool {
        matches!(
            self,
            Asker::OwnPageWebSocket | Asker::OtherPageWebSocket | Asker::InFrameWebSocket
        )
    }

    /// The page that asks, and the origin of its document, `None` for a navigation.
    fn page(self, url: &ServoUrl) -> (PipelineId, Option<ImmutableOrigin>) {
        let top = ServoUrl::parse(TOP).unwrap().origin();
        let (above, document) = match self {
            Asker::Tab => (Above::Nothing, None),
            Asker::OwnPage | Asker::OwnPageWebSocket => (Above::Nothing, Some(url.origin())),
            Asker::OtherPage | Asker::OtherPageWebSocket => (Above::Nothing, Some(top)),
            Asker::Frame => (Above::Nothing.with(&top), None),
            Asker::InFrame | Asker::InFrameWebSocket => {
                (Above::Nothing.with(&top), Some(url.origin()))
            },
        };
        let page = PipelineId {
            namespace_id: PipelineNamespaceId(2738),
            index: Index::new(self as u32 + 1).unwrap(),
        };
        third_party::note_page(page, above, false);
        (page, document)
    }

    fn asks(self, url: &ServoUrl, context: &mut FetchContext) -> Response {
        let (page, document) = self.page(url);
        let mut request = RequestBuilder::new(
            Some(TEST_WEBVIEW_ID),
            UrlWithBlobClaim::from_url_without_having_claimed_blob(url.clone()),
            Referrer::NoReferrer,
        )
        .pipeline_id(Some(page))
        .policy_container(Default::default());
        request = match document {
            Some(document) => request.origin(document).destination(Destination::Image),
            None => request
                .origin(url.origin())
                .mode(RequestMode::Navigate)
                .destination(Destination::Document),
        };
        if !self.is_websocket() {
            return fetch_with_context(request.build(), context);
        }
        // As the network has it after `ws:` and `wss:` are turned into `http:` and `https:`.
        let mut original_url = url.clone();
        original_url.as_mut_url().set_scheme("wss").unwrap();
        let request = request
            .destination(Destination::WebSocket)
            .mode(RequestMode::WebSocket {
                protocols: Vec::new(),
                original_url,
            });
        let events = GenericCallback::new(|_: Result<WebSocketNetworkEvent, _>| {}).unwrap();
        // An end of the actions would end the handshake.
        let (_actions, action_receiver) = lazy_callback::<WebSocketDomAction>();
        context.websocket_chan = Some(Arc::new(Mutex::new(WebSocketChannel::new(
            events,
            Some(action_receiver),
        ))));
        fetch_with_context(request.build(), context)
    }
}

/// A server with TLS that sends `strict` with every answer, also with that to a WebSocket.
fn tls_server(strict: Option<&'static str>) -> (Server, u16) {
    let (server, url) = make_ssl_server(
        move |request: HyperRequest<Incoming>, response: &mut Answer| {
            let key = request.headers().get(header::SEC_WEBSOCKET_KEY).cloned();
            let headers = response.headers_mut();
            if let Some(strict) = strict {
                headers.insert(
                    header::STRICT_TRANSPORT_SECURITY,
                    HeaderValue::from_static(strict),
                );
            }
            headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            // The server answers one connection after the other.
            headers.insert(header::CONNECTION, HeaderValue::from_static("close"));
            if let Some(key) = key {
                let accept = tungstenite::handshake::derive_accept_key(key.as_bytes());
                headers.insert(
                    header::SEC_WEBSOCKET_ACCEPT,
                    HeaderValue::from_str(&accept).unwrap(),
                );
                headers.insert(header::CONNECTION, HeaderValue::from_static("Upgrade"));
                headers.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
                *response.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
            }
        },
    );
    let port = url.port().unwrap();
    (server, port)
}

fn names_lead_here() {
    let here = "127.0.0.1".parse().unwrap();
    replace_host_table(HashMap::from(
        [HOST, PRELOADED].map(|host| (host.to_owned(), here)),
    ));
}

fn address(scheme: &str, host: &str, port: u16) -> ServoUrl {
    ServoUrl::parse(&format!("{scheme}://{host}:{port}/")).unwrap()
}

fn context_for(server: &Server) -> FetchContext {
    let context = new_fetch_context(None, None, None);
    for certificate in server.certificates.iter().flatten() {
        context.state.override_manager.add_override(certificate);
    }
    context
}

/// The host has asked for itself earlier.
fn is_known(context: &FetchContext) {
    let entry = HstsEntry::new(
        HOST.to_owned(),
        IncludeSubdomains::NotIncluded,
        Some(Duration::from_secs(3600)),
    );
    context.state.hsts_list.write().push(entry.unwrap());
}

/// Whether a tab that is sent to the host by `http:` asks it over TLS.
fn a_tab_goes_there_over_tls(context: &mut FetchContext, port: u16) -> bool {
    context.state.partitions_asked.lock().clear();
    Asker::Tab.asks(&address("http", HOST, port), context);
    let asked = std::mem::take(&mut *context.state.partitions_asked.lock());
    let [(Method::GET, partition)] = &asked[..] else {
        panic!("not one request: {asked:?}");
    };
    let site = |scheme| Site::from_origin(&address(scheme, HOST, port).origin());
    if *partition.top() == site("https") {
        return true;
    }
    assert_eq!(*partition.top(), site("http"));
    false
}

/// The settings for cookies: refused to embedded sites, allowed, and allowed below the one site.
fn settings() -> [Preferences; 3] {
    [
        Preferences::default(),
        Preferences {
            network_cookies_third_party_blocked: false,
            ..Default::default()
        },
        Preferences {
            network_cookies_third_party_allowed_sites: vec!["top.test".to_owned()],
            ..Default::default()
        },
    ]
}

#[test]
fn test_what_a_host_asks_for_itself_is_taken_only_where_it_is_not_embedded() {
    names_lead_here();
    let (server, port) = tls_server(Some("max-age=3600"));
    for (setting, preferences) in settings().into_iter().enumerate() {
        prefs::set(preferences);
        for (askers, taken) in [(&AS_ITSELF[..], true), (&EMBEDDED[..], false)] {
            for asker in askers {
                let mut context = context_for(&server);
                let response = asker.asks(&address("https", HOST, port), &mut context);
                assert!(
                    !response.is_network_error(),
                    "{asker:?}, setting {setting}: {response:?}"
                );
                assert_eq!(
                    a_tab_goes_there_over_tls(&mut context, port),
                    taken,
                    "{asker:?}, setting {setting}"
                );
            }
        }
    }
    let _ = server.close();
}

/// The address is turned into `https:` without a redirect, and the answer counts for that one.
#[test]
fn test_a_known_host_that_is_opened_by_http_can_take_it_back() {
    names_lead_here();
    let (server, port) = tls_server(Some("max-age=0"));
    let mut context = context_for(&server);
    is_known(&context);
    assert!(a_tab_goes_there_over_tls(&mut context, port));
    assert!(!a_tab_goes_there_over_tls(&mut context, port));
    let _ = server.close();
}

#[test]
fn test_what_a_host_asked_for_itself_is_followed_only_where_it_is_not_embedded() {
    names_lead_here();
    // It does not speak TLS, so a request that is turned into `https:` fails.
    let (server, url) = make_server(|_: HyperRequest<Incoming>, response: &mut Answer| {
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    });
    let port = url.port().unwrap();
    let mut context = new_fetch_context(None, None, None);
    is_known(&context);
    for (setting, preferences) in settings().into_iter().enumerate() {
        prefs::set(preferences);
        for (asker, host, over_tls) in [
            (Asker::Tab, HOST, true),
            (Asker::OwnPage, HOST, true),
            (Asker::OtherPage, HOST, false),
            (Asker::Frame, HOST, false),
            (Asker::InFrame, HOST, false),
            // The list that comes with the browser holds for everybody.
            (Asker::OtherPage, PRELOADED, true),
            (Asker::Frame, PRELOADED, true),
        ] {
            let response = asker.asks(&address("http", host, port), &mut context);
            assert_eq!(
                response.is_network_error(),
                over_tls,
                "{asker:?}, {host}, setting {setting}: {response:?}"
            );
        }
    }
    let _ = server.close();
}

/// What the developer tools say of a connection goes by the same rule.
#[test]
fn test_the_details_of_a_connection_say_whether_the_host_is_known_here() {
    names_lead_here();
    let (server, port) = tls_server(None);
    let mut context = context_for(&server);
    is_known(&context);
    for (asker, known) in [(Asker::OwnPage, true), (Asker::OtherPage, false)] {
        let response = asker.asks(&address("https", HOST, port), &mut context);
        let details = response.actual_response().tls_security_info.as_ref();
        assert_eq!(details.map(|info| info.hsts), Some(known), "{asker:?}");
    }
    let _ = server.close();
}
