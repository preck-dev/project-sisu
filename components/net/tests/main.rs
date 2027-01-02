/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

#![cfg(test)]
#![expect(dead_code)]

mod blob;
mod body_ends;
mod broken_off;
mod broken_uploads;
mod cache_apart;
mod cache_wait;
mod certificates;
mod clearing_under_way;
mod closed_connection;
mod connections;
mod connections_apart;
mod cookie;
mod cookie_http_state;
mod data_loader;
mod decoder;
mod disk_cache;
mod fetch;

fn fetch(request: Request, dc: Option<Sender<DevtoolsControlMsg>>) -> Response {
    fetch_with_context(request, &mut new_fetch_context(dc, None, None))
}
mod file_loader;
mod filemanager_thread;
mod hsts;
mod hsts_apart;
mod http_cache;
mod http_loader;
mod image_cache;
mod network_partition;
mod packed_bodies;
mod preload;
mod profile_saver;
mod proxy;
mod request_details;
mod resource_thread;
mod subresource_integrity;
mod websocket_ends;
mod zstd;
use std::path::PathBuf;
use std::sync::Arc;

use content_security_policy as csp;
use crossbeam_channel::{Receiver, Sender, unbounded};
use devtools_traits::DevtoolsControlMsg;
use embedder_traits::{AuthenticationResponse, EmbedderMsg, EmbedderProxy, GenericEmbedderProxy};
use net::async_runtime::spawn_blocking_task;
use net::connector::{CACertificates, Road, verifier_for};
use net::door::ProxyConfig;
use net::embedder::NetToEmbedderMsg;
use net::fetch::cors_cache::CorsCache;
use net::fetch::methods::{self, BackpressureListener, FetchContext};
use net::filemanager_thread::FileManager;
use net::protocols::ProtocolRegistry;
use net::request_interceptor::RequestInterceptor;
use net::test::HttpState;
use net::test_util::{
    create_generic_embedder_proxy, make_body, make_server, make_ssl_server, replace_host_table,
};
use net_traits::FetchTaskTarget;
use net_traits::blob_url_store::BlobTokenCommunicator;
use net_traits::filemanager_thread::FileTokenCheck;
use net_traits::request::Request;
use net_traits::response::Response;
use net_traits::third_party::{self, Above};
use parking_lot::RwLock;
use rustc_hash::FxHashMap;
use servo_base::id::{PipelineId, TEST_PIPELINE_ID};
use servo_url::{ImmutableOrigin, ServoUrl};
use tokio::sync::Mutex as TokioMutex;

const DEFAULT_USER_AGENT: &'static str = "Such Browser. Very Layout. Wow.";

/// The page that most tests ask for, noted as the page of a tab. The network shares what it keeps
/// only between requests of pages that it knows.
fn noted_page() -> Option<PipelineId> {
    third_party::note_page(TEST_PIPELINE_ID, Above::Nothing, false);
    Some(TEST_PIPELINE_ID)
}

struct FetchResponseCollector {
    sender: Option<tokio::sync::oneshot::Sender<Response>>,
}

fn create_embedder_proxy_and_receiver() -> (EmbedderProxy, Receiver<EmbedderMsg>) {
    create_generic_embedder_proxy_and_receiver::<EmbedderMsg>()
}

fn create_generic_embedder_proxy_and_receiver<T>() -> (GenericEmbedderProxy<T>, Receiver<T>) {
    let (sender, receiver) = unbounded();
    let event_loop_waker = || {
        struct DummyEventLoopWaker {}
        impl DummyEventLoopWaker {
            fn new() -> DummyEventLoopWaker {
                DummyEventLoopWaker {}
            }
        }
        impl embedder_traits::EventLoopWaker for DummyEventLoopWaker {
            fn wake(&self) {}
            fn clone_box(&self) -> Box<dyn embedder_traits::EventLoopWaker> {
                Box::new(DummyEventLoopWaker {})
            }
        }

        Box::new(DummyEventLoopWaker::new())
    };

    let embedder_proxy = embedder_traits::GenericEmbedderProxy {
        sender,
        event_loop_waker: event_loop_waker(),
    };

    (embedder_proxy, receiver)
}

fn receive_credential_prompt_msgs(
    embedder_receiver: Receiver<NetToEmbedderMsg>,
    response: Option<AuthenticationResponse>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        loop {
            let embedder_msg = embedder_receiver.recv().unwrap();
            match embedder_msg {
                NetToEmbedderMsg::RequestAuthentication(_, _, _, response_sender) => {
                    let _ = response_sender.send(response);
                    break;
                },
                NetToEmbedderMsg::WebResourceRequested(..) => {},
                _ => unreachable!(),
            }
        }
    })
}

fn create_http_state(
    fc: Option<GenericEmbedderProxy<NetToEmbedderMsg>>,
    disk_cache_path: Option<PathBuf>,
) -> HttpState {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();

    let override_manager = net::connector::CertificateErrorOverrideManager::new();
    let assignment = if let Some(disk_cache_path) = disk_cache_path {
        net::http_cache::HttpCacheAssignment::Public(disk_cache_path)
    } else {
        net::http_cache::HttpCacheAssignment::Private
    };
    HttpState {
        hsts_list: RwLock::new(net::hsts::HstsList::default()),
        cookie_jar: RwLock::new(net::cookie_storage::CookieStorage::new(150)),
        auth_cache: RwLock::new(net::resource_thread::AuthCache::default()),
        cors_cache: RwLock::new(net::fetch::cors_cache::CorsCache::default()),
        history_states: RwLock::new(FxHashMap::default()),
        http_cache: net::http_cache::HttpCache::new(assignment),
        road: RwLock::new(Arc::new(road(
            ProxyConfig::direct(),
            CACertificates::Default,
            override_manager.clone(),
        ))),
        verifier_for,
        override_manager,
        embedder_proxy: fc.unwrap_or_else(|| create_generic_embedder_proxy()),
        is_private: false,
        partitions_asked: Default::default(),
    }
}

fn road(
    config: ProxyConfig,
    ca_certificates: CACertificates<'static>,
    override_manager: net::connector::CertificateErrorOverrideManager,
) -> Road {
    let verifier = verifier_for(&config);
    Road::new(
        Arc::new(config),
        verifier,
        ca_certificates,
        false, /* ignore_certificate_errors */
        override_manager,
    )
}

/// Give a state that nobody else holds yet another proxy configuration.
fn set_proxy(state: &mut HttpState, config: ProxyConfig, ca_certificates: CACertificates<'static>) {
    let road = road(config, ca_certificates, state.override_manager.clone());
    state.road = RwLock::new(Arc::new(road));
}

fn new_fetch_context(
    devtools_chan: Option<Sender<DevtoolsControlMsg>>,
    fc: Option<GenericEmbedderProxy<NetToEmbedderMsg>>,
    backpressure_listener: Option<BackpressureListener>,
) -> FetchContext {
    new_fetch_context_with_cache(devtools_chan, fc, backpressure_listener, None)
}

fn new_fetch_context_with_cache(
    devtools_chan: Option<Sender<DevtoolsControlMsg>>,
    fc: Option<GenericEmbedderProxy<NetToEmbedderMsg>>,
    backpressure_listener: Option<BackpressureListener>,
    disk_cache_path: Option<PathBuf>,
) -> FetchContext {
    let sender = fc.unwrap_or_else(|| create_generic_embedder_proxy());

    FetchContext {
        state: Arc::new(create_http_state(Some(sender.clone()), disk_cache_path)),
        began: Default::default(),
        user_agent: DEFAULT_USER_AGENT.into(),
        devtools_chan,
        filemanager: FileManager::new(sender.clone(), BlobTokenCommunicator::stub_for_testing()),
        file_token: FileTokenCheck::NotRequired,
        request_interceptor: Arc::new(TokioMutex::new(RequestInterceptor::new(sender))),
        cancellation_listener: Arc::new(Default::default()),
        backpressure_listener,
        protocols: Arc::new(ProtocolRegistry::with_internal_protocols()),
        websocket_chan: None,
        ca_certificates: CACertificates::Default,
        ignore_certificate_errors: false,
        preloaded_resources: Default::default(),
        in_flight_keep_alive_records: Default::default(),
    }
}
impl FetchTaskTarget for FetchResponseCollector {
    fn process_request_body(&mut self, _: &Request) {}
    fn process_response(&mut self, _: &Request, _: &Response) {}
    fn process_response_chunk(&mut self, _: &Request, _: bytes::Bytes) {}
    /// Fired when the response is fully fetched
    fn process_response_eof(&mut self, _: &Request, response: &Response) {
        let _ = self.sender.take().unwrap().send(response.clone());
    }
    fn process_csp_violations(&mut self, _: &Request, _: Vec<csp::Violation>) {}

    fn process_response_length_hint(&mut self, _: &Request, _: usize) {}
}

fn fetch_with_context(request: Request, mut context: &mut FetchContext) -> Response {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let mut target = FetchResponseCollector {
        sender: Some(sender),
    };
    spawn_blocking_task(async move {
        methods::fetch(request, &mut target, &mut context).await;
        receiver.await.unwrap()
    })
}

fn fetch_with_cors_cache(request: Request, cache: &mut CorsCache) -> Response {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let mut target = FetchResponseCollector {
        sender: Some(sender),
    };
    let mut fetch_context = new_fetch_context(None, None, None);
    // Pre-seed the shared CORS cache in the context, then read it back after.
    *fetch_context.state.cors_cache.write() = cache.clone();
    let (response, new_cors_cache) = spawn_blocking_task(async move {
        methods::fetch(request, &mut target, &mut fetch_context).await;
        (
            receiver.await.unwrap(),
            fetch_context.state.cors_cache.read().clone(),
        )
    });
    *cache = new_cors_cache;
    response
}

pub(crate) fn mock_origin() -> ImmutableOrigin {
    ServoUrl::parse("http://servo.org").unwrap().origin()
}
