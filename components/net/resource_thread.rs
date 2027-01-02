/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A thread that takes a URL and streams back the binary data.

use std::borrow::ToOwned;
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufReader};
use std::path::PathBuf;
use std::sync::{Arc, Weak};
use std::thread;

use cookie::Cookie;
use embedder_traits::GenericEmbedderProxy;
use hyper_serde::Serde;
use log::{debug, trace};
use malloc_size_of_derive::MallocSizeOf;
use net_traits::blob_url_store::{BlobTokenCommunicator, parse_blob_url};
use net_traits::filemanager_thread::{FileManagerThreadMsg, FileTokenCheck};
use net_traits::pub_domains::{public_suffix_list_size_of, registered_domain_name};
use net_traits::request::{
    BackpressureMode, Destination, PreloadEntry, PreloadId, RequestBuilder, RequestId, RequestMode,
    RequestPurpose,
};
use net_traits::response::{Response, ResponseInit};
use net_traits::{
    AsyncRuntime, ChannelFetchTaskTarget, CookieData, CookieSource, CoreResourceMsg,
    CoreResourceThread, CustomResponseMediator, DatagramEvent, DatagramRefusal, DiscardFetch,
    FetchChannels, FetchTaskTarget, NetworkError, ResourceFetchTiming, ResourceThreads,
    ResourceTimingType, WebSocketDomAction, WebSocketNetworkEvent,
};
use parking_lot::{Mutex, RwLock};
use profile_traits::generic_callback::GenericCallback as ProfileGenericCallback;
use profile_traits::mem::{
    ProcessReports, ProfilerChan as MemProfilerChan, Report, ReportKind, ReportsChan,
    perform_memory_report,
};
use profile_traits::path;
use profile_traits::time::ProfilerChan;
use rustc_hash::{FxHashMap, FxHashSet};
use rustls_pki_types::CertificateDer;
use rustls_pki_types::pem::PemObject;
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{
    self, CallbackSetter, GenericReceiver, GenericReceiverSet, GenericSelectionResult,
    GenericSender,
};
use servo_base::id::PipelineId;
use servo_config::pref;
use servo_config::prefs::{self, PrefValue, PreferencesObserver};
use servo_url::{ImmutableOrigin, ServoUrl};
use tokio::sync::{Mutex as TokioMutex, watch};
use uuid::Uuid;

use crate::async_runtime::{init_async_runtime, spawn_task};
use crate::connector::{CACertificates, CertificateErrorOverrideManager, Road, verifier_for};
use crate::cookie::ServoCookie;
use crate::cookie_storage::CookieStorage;
use crate::datagrams;
use crate::door::ProxyConfig;
use crate::download::DownloadSplitter;
use crate::embedder::NetToEmbedderMsg;
use crate::fetch::cors_cache::CorsCache;
use crate::fetch::fetch_params::{FetchParams, SharedPreloadedResources};
use crate::fetch::methods::{
    AutoRequestBodyStreamCloser, BackpressureListener, CancellationListener, FetchContext,
    SharedInflightKeepAliveRecords, WebSocketChannel, fetch, track_keep_alive_request,
    transfers_request_body_stream_to_later_manual_redirect,
};
use crate::filemanager_thread::FileManager;
use crate::hsts::{self, HstsList};
use crate::http_cache::{HttpCache, HttpCacheAssignment};
use crate::http_loader::{HttpState, change_proxy, http_redirect_fetch, wait_for_the_note};
use crate::profile_saver::ProfileSaver;
use crate::protocols::ProtocolRegistry;
use crate::request_interceptor::RequestInterceptor;
use crate::websocket_loader::create_handshake_request;

/// Load a file with CA certificate and produce a RootCertStore with the results.
fn load_root_cert_store_from_file(file_path: String) -> io::Result<Vec<CertificateDer<'static>>> {
    let mut pem = BufReader::new(File::open(file_path)?);

    let certs = CertificateDer::pem_reader_iter(&mut pem)
        .filter_map(|cert| {
            cert.inspect_err(|e| log::error!("Could not load certificate ({e}). Ignoring it."))
                .ok()
        })
        .collect();
    Ok(certs)
}

/// What it takes to start the network thread of a later private session (PV4). A session's
/// thread is never used again after the session: what still holds its sender cannot reach the
/// next one.
#[derive(Clone)]
pub struct PrivateResourceThreadFactory {
    devtools_sender: Option<crossbeam_channel::Sender<DevtoolsMessage>>,
    time_profiler_chan: ProfilerChan,
    mem_profiler_chan: MemProfilerChan,
    embedder_proxy: GenericEmbedderProxy<NetToEmbedderMsg>,
    ca_certificates: CACertificates<'static>,
    ignore_certificate_errors: bool,
    protocols: Arc<ProtocolRegistry>,
    follower: FollowProxyPreferences,
    spawned: u64,
}

impl PrivateResourceThreadFactory {
    /// Start a network thread for private pages only, with nothing stored. `None`, with no
    /// thread started, if a channel to it cannot be made.
    pub fn spawn(&mut self) -> Option<ResourceThreads> {
        self.spawn_core().map(ResourceThreads::new)
    }

    fn spawn_core(&mut self) -> Option<CoreResourceThread> {
        self.spawned += 1;
        let (setup_chan, setup_port) = generic_channel::channel()?;
        spawn_resource_manager(
            self.clone(),
            true,
            setup_port,
            PathBuf::new(),
            PathBuf::new(),
            format!("network-cache-reporter-private-{}", self.spawned),
        )?;
        Some(setup_chan)
    }
}

/// Returns the (public, private) senders to the new threads, the factory for the threads of later
/// private sessions, and the async runtime.
#[expect(clippy::too_many_arguments)]
pub fn new_resource_threads(
    devtools_sender: Option<crossbeam_channel::Sender<DevtoolsMessage>>,
    time_profiler_chan: ProfilerChan,
    mem_profiler_chan: MemProfilerChan,
    embedder_proxy: GenericEmbedderProxy<NetToEmbedderMsg>,
    storage_directory: PathBuf,
    cache_directory: PathBuf,
    certificate_path: Option<String>,
    ignore_certificate_errors: bool,
    protocols: Arc<ProtocolRegistry>,
) -> (
    ResourceThreads,
    ResourceThreads,
    PrivateResourceThreadFactory,
    Box<dyn AsyncRuntime>,
) {
    // Initialize the async runtime, and get a handle to it for use in clean shutdown.
    let async_runtime = init_async_runtime();

    let ca_certificates = certificate_path
        .and_then(|path| {
            Some(CACertificates::Override(
                load_root_cert_store_from_file(path).ok()?,
            ))
        })
        .unwrap_or_default();

    let follower = FollowProxyPreferences::new(ca_certificates.clone(), ignore_certificate_errors);
    let mut factory = PrivateResourceThreadFactory {
        devtools_sender,
        time_profiler_chan,
        mem_profiler_chan,
        embedder_proxy,
        ca_certificates,
        ignore_certificate_errors,
        protocols,
        follower,
        spawned: 0,
    };
    let (public_core, private_core) =
        new_public_and_private(&mut factory, storage_directory, cache_directory);
    (
        ResourceThreads::new(public_core),
        ResourceThreads::new(private_core),
        factory,
        async_runtime,
    )
}

/// Create a CoreResourceThread
#[expect(clippy::too_many_arguments)]
pub fn new_core_resource_thread(
    devtools_sender: Option<crossbeam_channel::Sender<DevtoolsMessage>>,
    time_profiler_chan: ProfilerChan,
    mem_profiler_chan: MemProfilerChan,
    embedder_proxy: GenericEmbedderProxy<NetToEmbedderMsg>,
    storage_directory: PathBuf,
    cache_directory: PathBuf,
    ca_certificates: CACertificates<'static>,
    ignore_certificate_errors: bool,
    protocols: Arc<ProtocolRegistry>,
) -> (CoreResourceThread, CoreResourceThread) {
    let follower = FollowProxyPreferences::new(ca_certificates.clone(), ignore_certificate_errors);
    let mut factory = PrivateResourceThreadFactory {
        devtools_sender,
        time_profiler_chan,
        mem_profiler_chan,
        embedder_proxy,
        ca_certificates,
        ignore_certificate_errors,
        protocols,
        follower,
        spawned: 0,
    };
    new_public_and_private(&mut factory, storage_directory, cache_directory)
}

/// A thread for ordinary pages, and one for the first private session. Each kind of page has a
/// thread of its own, so that the one of a private session can end with it.
fn new_public_and_private(
    factory: &mut PrivateResourceThreadFactory,
    storage_directory: PathBuf,
    cache_directory: PathBuf,
) -> (CoreResourceThread, CoreResourceThread) {
    // Once for all threads, before the first state is made: an observer is never removed.
    prefs::add_observer(Box::new(factory.follower.clone()));
    // At the start of the browser, which cannot go on without them.
    let (public_setup_chan, public_setup_port) =
        generic_channel::channel().expect("the channel to the network thread of the start");
    spawn_resource_manager(
        factory.clone(),
        false,
        public_setup_port,
        storage_directory,
        cache_directory,
        String::from("network-cache-reporter"),
    )
    .expect("the channels of the network thread of the start");
    (
        public_setup_chan,
        factory
            .spawn_core()
            .expect("the network thread of the first private session"),
    )
}

/// Start a thread that serves the pages of one kind.
fn spawn_resource_manager(
    factory: PrivateResourceThreadFactory,
    is_private: bool,
    setup_port: GenericReceiver<CoreResourceMsg>,
    storage_directory: PathBuf,
    cache_directory: PathBuf,
    reporter_name: String,
) -> Option<()> {
    let PrivateResourceThreadFactory {
        devtools_sender,
        time_profiler_chan,
        mem_profiler_chan,
        embedder_proxy,
        ca_certificates,
        ignore_certificate_errors,
        protocols,
        follower,
        spawned: _,
    } = factory;
    let (report_chan, report_port) = generic_channel::channel()?;
    let (revoke_sender, revoke_receiver) = generic_channel::channel()?;
    let (refresh_sender, refresh_receiver) = generic_channel::channel()?;
    // The receiver set is made on the thread, which on Windows it cannot be moved to. Who
    // starts the thread waits to hear whether there is one.
    let (set_sender, set_made) = std::sync::mpsc::sync_channel(1);

    let blob_token_communicator = Arc::new(Mutex::new(BlobTokenCommunicator {
        revoke_sender,
        refresh_token_sender: refresh_sender,
    }));
    thread::Builder::new()
        .name("ResourceManager".to_owned())
        .spawn(move || {
            let receiver_set = GenericReceiverSet::new();
            let _ = set_sender.send(receiver_set.is_some());
            let Some(receiver_set) = receiver_set else {
                return;
            };
            let resource_manager = CoreResourceManager::new(
                devtools_sender,
                time_profiler_chan,
                embedder_proxy.clone(),
                ca_certificates,
                ignore_certificate_errors,
                blob_token_communicator.clone(),
            );

            let mut channel_manager = ResourceChannelManager {
                resource_manager,
                storage_directory,
                cancellation_listeners: Default::default(),
                ending_with_page: Default::default(),
                gone_pages: Default::default(),
                backpressure_channels: Default::default(),
                blob_token_communicator,
                follower,
                is_private,
                private_session_over: false,
                saver: None,
            };

            mem_profiler_chan.run_with_memory_reporting(
                || {
                    channel_manager.start(
                        receiver_set,
                        setup_port,
                        report_port,
                        revoke_receiver,
                        refresh_receiver,
                        protocols,
                        embedder_proxy,
                        cache_directory,
                    )
                },
                reporter_name,
                report_chan,
                CoreResourceMsg::CollectMemoryReport,
            );
        })
        .expect("Thread spawning failed");
    set_made.recv().unwrap_or(false).then_some(())
}

/// The ways to cancel the fetches that are going on, by the number of their request. Each fetch
/// has a listener of its own, also when another has the same number, and a `Cancel` of the
/// number goes to all of them.
#[derive(Default)]
struct CancellationListeners(FxHashMap<RequestId, Vec<Weak<CancellationListener>>>);

impl CancellationListeners {
    fn add(&mut self, request_id: RequestId) -> Arc<CancellationListener> {
        // Clear away any cancellation listeners that are no longer valid.
        self.0.retain(|_, listeners| {
            listeners.retain(|listener| listener.strong_count() > 0);
            !listeners.is_empty()
        });
        let listener: Arc<CancellationListener> = Default::default();
        self.0
            .entry(request_id)
            .or_default()
            .push(Arc::downgrade(&listener));
        listener
    }

    /// Cancel for the page every fetch of `request_id`.
    fn cancel(&self, request_id: RequestId) {
        for listener in self
            .0
            .get(&request_id)
            .into_iter()
            .flatten()
            .filter_map(Weak::upgrade)
        {
            listener.cancel_for_page();
        }
    }

    /// Every listener, and none is kept.
    fn take(&mut self) -> Vec<Arc<CancellationListener>> {
        std::mem::take(&mut self.0)
            .into_values()
            .flatten()
            .filter_map(|listener| listener.upgrade())
            .collect()
    }
}

struct ResourceChannelManager {
    resource_manager: CoreResourceManager,
    storage_directory: PathBuf,
    cancellation_listeners: CancellationListeners,
    blob_token_communicator: Arc<Mutex<BlobTokenCommunicator>>,
    follower: FollowProxyPreferences,
    /// Whether this thread serves the pages of a private session, not the ordinary ones.
    is_private: bool,
    /// Set when the private session of this thread has ended: what a page of it still asks is
    /// cancelled before it starts, and nothing more is kept for it.
    private_session_over: bool,
    /// The requests of each page that nothing but this thread ends with the page: navigations,
    /// what the parser reads ahead and web fonts (#743). Without that, a server that stays
    /// silent keeps their connections for as long as the browser runs.
    ending_with_page: FxHashMap<PipelineId, Vec<Weak<CancellationListener>>>,
    /// The pages that are gone. One may still ask for something of the above, such as the next
    /// source of a web font whose first one has just been cancelled.
    gone_pages: FxHashSet<PipelineId>,
    backpressure_channels: FxHashMap<RequestId, watch::Sender<u64>>,
    /// Writes the profile while the thread runs. Private pages have none.
    saver: Option<ProfileSaver>,
}

/// After the end of its session the thread of private pages keeps nothing more. A message that
/// would store something is dropped, or only answered if its sender waits; `None` then. Reads go
/// on to the new, empty state.
fn refuse_to_keep(msg: CoreResourceMsg) -> Option<CoreResourceMsg> {
    match msg {
        CoreResourceMsg::SetCookieForUrl(_, _, _, sender) => {
            if let Some(sender) = sender {
                let _ = sender.send(());
            }
            None
        },
        // No call goes on after the end of the session.
        CoreResourceMsg::OpenDatagrams { events, .. } => {
            let _ = events.send(DatagramEvent::Closed(DatagramRefusal::PageGone));
            None
        },
        CoreResourceMsg::SetHistoryState(_, _, stored) => {
            stored.send_or_ignore(());
            None
        },
        CoreResourceMsg::SetCookiesForUrl(..) |
        CoreResourceMsg::SetCookieForUrlAsync(..) |
        CoreResourceMsg::NewCookieListener(..) |
        CoreResourceMsg::NetworkMediator(..) |
        CoreResourceMsg::ToFileManager(
            FileManagerThreadMsg::PromoteMemory(..) |
            FileManagerThreadMsg::SetBlobURLPolicy(..) |
            FileManagerThreadMsg::SelectFiles(..),
        ) |
        CoreResourceMsg::FileManagerForProcess(
            _,
            FileManagerThreadMsg::PromoteMemory(..) |
            FileManagerThreadMsg::SetBlobURLPolicy(..) |
            FileManagerThreadMsg::SelectFiles(..),
        ) => None,
        // The request is cancelled before it starts, but its preload would still be noted.
        CoreResourceMsg::Fetch(mut request_builder, channels) => {
            request_builder.preload_id = None;
            Some(CoreResourceMsg::Fetch(request_builder, channels))
        },
        msg => Some(msg),
    }
}

/// Makes the states of all network threads, and takes a change of the proxy preferences over into
/// each of them while the browser runs (XP10). It is called on the thread that sets the
/// preferences, so the old connections are closed when that returns.
#[derive(Clone)]
struct FollowProxyPreferences {
    /// Every state that is still in use. Locked while one is made, so that no change is missed.
    states: Arc<Mutex<Vec<Weak<HttpState>>>>,
    ca_certificates: CACertificates<'static>,
    ignore_certificate_errors: bool,
}

impl FollowProxyPreferences {
    fn new(ca_certificates: CACertificates<'static>, ignore_certificate_errors: bool) -> Self {
        Self {
            states: Default::default(),
            ca_certificates,
            ignore_certificate_errors,
        }
    }

    /// Make a state that connects under the configuration of this moment, and follow it.
    fn add(
        &self,
        state: impl FnOnce(RwLock<Arc<Road>>, CertificateErrorOverrideManager) -> HttpState,
    ) -> Arc<HttpState> {
        let mut states = self.states.lock();
        let proxy = Arc::new(ProxyConfig::from_preferences());
        let override_manager = CertificateErrorOverrideManager::new();
        let road = Road::new(
            proxy.clone(),
            verifier_for(&proxy),
            self.ca_certificates.clone(),
            self.ignore_certificate_errors,
            override_manager.clone(),
        );
        let state = Arc::new(state(RwLock::new(Arc::new(road)), override_manager));
        states.retain(|state| state.strong_count() > 0);
        states.push(Arc::downgrade(&state));
        state
    }

    fn follow(&self) {
        let states = self.states.lock();
        // A state of an ended session is in use as long as one of its requests is under way.
        let states: Vec<_> = states.iter().filter_map(Weak::upgrade).collect();
        if states.is_empty() {
            return;
        }
        change_proxy(
            &states.iter().map(Arc::as_ref).collect::<Vec<_>>(),
            ProxyConfig::from_preferences,
            self.ca_certificates.clone(),
            self.ignore_certificate_errors,
        );
    }
}

impl PreferencesObserver for FollowProxyPreferences {
    fn prefs_changed(&self, changes: &[(&'static str, PrefValue)]) {
        if changes
            .iter()
            .any(|(name, _)| name.starts_with("network_proxy_"))
        {
            self.follow();
        }
    }
}

/// The state of ordinary pages, read from the profile.
fn create_public_http_state(
    storage_directory: PathBuf,
    cache_directory: PathBuf,
    follower: &FollowProxyPreferences,
    embedder_proxy: GenericEmbedderProxy<NetToEmbedderMsg>,
) -> Arc<HttpState> {
    let auth_cache =
        servo_base::read_json_from_file(&storage_directory, "auth_cache.json").unwrap_or_default();
    let hsts_list =
        servo_base::read_json_from_file(&storage_directory, "hsts_list.json").unwrap_or_default();
    let cookie_jar = servo_base::read_json_from_file(&storage_directory, "cookie_jar.json")
        .unwrap_or_else(|_| CookieStorage::new(150));

    follower.add(|road, override_manager| HttpState {
        hsts_list: RwLock::new(hsts_list),
        cookie_jar: RwLock::new(cookie_jar),
        auth_cache: RwLock::new(auth_cache),
        cors_cache: RwLock::new(CorsCache::default()),
        history_states: RwLock::new(FxHashMap::default()),
        http_cache: HttpCache::new(HttpCacheAssignment::Public(cache_directory)),
        road,
        verifier_for,
        override_manager,
        embedder_proxy,
        is_private: false,
        #[cfg(feature = "test-util")]
        partitions_asked: Default::default(),
    })
}

/// The state of private pages, with nothing in it: no cookie, file, connection or TLS session.
fn create_private_http_state(
    follower: &FollowProxyPreferences,
    embedder_proxy: GenericEmbedderProxy<NetToEmbedderMsg>,
) -> Arc<HttpState> {
    follower.add(|road, override_manager| HttpState {
        hsts_list: RwLock::new(HstsList::default()),
        cookie_jar: RwLock::new(CookieStorage::new(150)),
        auth_cache: RwLock::new(AuthCache::default()),
        cors_cache: RwLock::new(CorsCache::default()),
        history_states: RwLock::new(FxHashMap::default()),
        http_cache: HttpCache::new(HttpCacheAssignment::Private),
        road,
        verifier_for,
        override_manager,
        embedder_proxy,
        is_private: true,
        #[cfg(feature = "test-util")]
        partitions_asked: Default::default(),
    })
}

impl ResourceChannelManager {
    #[expect(clippy::too_many_arguments)]
    fn start(
        &mut self,
        mut rx_set: GenericReceiverSet<CoreResourceMsg>,
        receiver: GenericReceiver<CoreResourceMsg>,
        memory_reporter: GenericReceiver<CoreResourceMsg>,
        revoke_receiver: GenericReceiver<CoreResourceMsg>,
        refresh_receiver: GenericReceiver<CoreResourceMsg>,
        protocols: Arc<ProtocolRegistry>,
        embedder_proxy: GenericEmbedderProxy<NetToEmbedderMsg>,
        cache_directory: PathBuf,
    ) {
        let mut http_state = if self.is_private {
            self.new_private_http_state(&embedder_proxy)
        } else {
            create_public_http_state(
                self.storage_directory.clone(),
                cache_directory,
                &self.follower,
                embedder_proxy.clone(),
            )
        };

        if !self.is_private {
            self.saver = Some(ProfileSaver::new(
                http_state.clone(),
                self.storage_directory.clone(),
            ));
        }

        let pages_id = rx_set.add(receiver);
        let reporter_id = rx_set.add(memory_reporter);
        let revoker_id = rx_set.add(revoke_receiver);
        let refresh_id = rx_set.add(refresh_receiver);
        let mut selector = rx_set.selector();

        'outer: loop {
            for received in selector.select().into_iter() {
                match received {
                    // Handles case where profiler thread shuts down before resource thread.
                    GenericSelectionResult::ChannelClosed(_) => continue,
                    GenericSelectionResult::Error(error) => {
                        log::error!("Found selection error: {error}")
                    },
                    GenericSelectionResult::AllChannelsClosed(_) => break 'outer,
                    GenericSelectionResult::MessageReceived(id, msg) => {
                        if id == revoker_id {
                            let CoreResourceMsg::RevokeTokenForFile(revocation_request) = msg
                            else {
                                log::error!("Blob revocation channel received unexpected message");
                                continue;
                            };
                            // The channel serves both kinds of page. A token is a random
                            // number that only the store which gave it knows.
                            for is_private in [false, true] {
                                self.resource_manager
                                    .filemanager(is_private)
                                    .invalidate_token(
                                        &FileTokenCheck::Required(revocation_request.token),
                                        &revocation_request.blob_id,
                                    );
                            }
                        } else if id == refresh_id {
                            let CoreResourceMsg::RefreshTokenForFile(refresh_request) = msg else {
                                log::error!("Blob revocation channel received unexpected message");
                                continue;
                            };

                            // The blob is in one of the two stores, or in none: it went with
                            // its private session. The one who asks is then given a token
                            // that no store knows, so that only its own fetch fails.
                            let token = [false, true]
                                .into_iter()
                                .find_map(|is_private| {
                                    match self
                                        .resource_manager
                                        .filemanager(is_private)
                                        .get_token_for_file(&refresh_request.blob_id, true)
                                    {
                                        FileTokenCheck::Required(token) => Some(token),
                                        _ => None,
                                    }
                                })
                                .unwrap_or_else(Uuid::new_v4);
                            let _ = refresh_request.new_token_sender.send(token);
                        } else if id == reporter_id {
                            if let CoreResourceMsg::CollectMemoryReport(report_chan) = msg {
                                self.process_report(report_chan, &http_state);
                                continue;
                            } else {
                                log::error!("memory reporter should only send CollectMemoryReport");
                            }
                        } else {
                            assert_eq!(id, pages_id);
                            match msg {
                                CoreResourceMsg::EndPrivateSession if self.is_private => {
                                    self.end_private_session();
                                    // A request that is still under way keeps the old state until
                                    // it notices that it was cancelled. Nothing else reaches it.
                                    http_state = self.new_private_http_state(&embedder_proxy);
                                },
                                // Leaving drops the state and the receivers: a late message
                                // fails to be sent, and nobody waits for an answer to it.
                                CoreResourceMsg::RetirePrivateSession if self.is_private => {
                                    break 'outer;
                                },
                                msg => {
                                    let msg = if self.private_session_over {
                                        refuse_to_keep(msg)
                                    } else {
                                        Some(msg)
                                    };
                                    let Some(msg) = msg else {
                                        continue;
                                    };
                                    if !self.process_msg(
                                        msg,
                                        &http_state,
                                        self.is_private,
                                        Arc::clone(&protocols),
                                    ) {
                                        return;
                                    }
                                },
                            }
                        }
                    },
                }
            }
        }
        log::info!("Resource thread terminated");
    }

    fn new_private_http_state(
        &self,
        embedder_proxy: &GenericEmbedderProxy<NetToEmbedderMsg>,
    ) -> Arc<HttpState> {
        create_private_http_state(&self.follower, embedder_proxy.clone())
    }

    fn process_report(&mut self, msg: ReportsChan, http_state: &Arc<HttpState>) {
        let preload_bytes = self
            .resource_manager
            .preloaded_resources
            .lock()
            .unwrap()
            .total()
            .1;
        let is_private = self.is_private;
        perform_memory_report(|ops| {
            let kind = if is_private { "private" } else { "public" };
            let mut reports = http_state.memory_reports(kind, ops);
            reports.push(Report {
                path: path!["preloaded-resources"],
                kind: ReportKind::ExplicitJemallocHeapSize,
                size: preload_bytes,
            });
            // These are one for the whole process.
            if !is_private {
                reports.extend(vec![
                    Report {
                        path: path!["hsts-preload-list"],
                        kind: ReportKind::ExplicitJemallocHeapSize,
                        size: hsts::hsts_preload_size_of(ops),
                    },
                    Report {
                        path: path!["public-suffix-list"],
                        kind: ReportKind::ExplicitJemallocHeapSize,
                        size: public_suffix_list_size_of(ops),
                    },
                ]);
            }
            msg.send(ProcessReports::new(reports));
        })
    }

    /// PV4: cancel every request of private pages, and forget their blobs, preloads and service
    /// worker managers. The caller drops the rest with the state.
    fn end_private_session(&mut self) {
        self.private_session_over = true;
        for listener in self.cancellation_listeners.take() {
            listener.end_session();
        }
        let manager = &mut self.resource_manager;
        manager.private_filemanager = FileManager::new(
            manager.embedder_proxy.clone(),
            self.blob_token_communicator.clone(),
        );
        manager.preloaded_resources = Default::default();
        manager.sw_managers.clear();
    }

    fn new_cancellation_listener(&mut self, request_id: RequestId) -> Arc<CancellationListener> {
        let cancellation_listener = self.cancellation_listeners.add(request_id);
        if self.private_session_over {
            cancellation_listener.end_session();
        }
        cancellation_listener
    }

    /// Cancel the request of `listener` when the page of `pipeline_id` is gone, or at once if it
    /// already is. A download stays ([`CancellationListener::cancel_for_page`]).
    fn end_with_page(
        &mut self,
        pipeline_id: Option<PipelineId>,
        listener: &Arc<CancellationListener>,
    ) {
        let Some(pipeline_id) = pipeline_id else {
            return;
        };
        if self.gone_pages.contains(&pipeline_id) {
            listener.cancel_for_page();
            return;
        }
        let listeners = self.ending_with_page.entry(pipeline_id).or_default();
        listeners.retain(|listener| listener.strong_count() > 0);
        listeners.push(Arc::downgrade(listener));
    }

    fn page_is_gone(&mut self, pipeline_id: PipelineId) {
        self.gone_pages.insert(pipeline_id);
        let listeners = self.ending_with_page.remove(&pipeline_id);
        for listener in listeners.iter().flatten().filter_map(Weak::upgrade) {
            listener.cancel_for_page();
        }
    }

    /// The listener of a fetch whose answer goes to a page. A page's own `fetch`, its scripts,
    /// images and so on are cancelled by the page. Navigations and web fonts are not.
    fn listener_of_fetch(&mut self, request: &RequestBuilder) -> Arc<CancellationListener> {
        let listener = self.new_cancellation_listener(request.id);
        if request.mode == RequestMode::Navigate || request.destination == Destination::Font {
            self.end_with_page(request.pipeline_id, &listener);
        }
        listener
    }

    fn backpressure_sender(&self, request_id: RequestId) -> Option<&watch::Sender<u64>> {
        self.backpressure_channels.get(&request_id)
    }

    fn create_backpressure_channel(
        &mut self,
        request_id: RequestId,
        initial: u64,
    ) -> watch::Receiver<u64> {
        self.backpressure_channels
            .retain(|_, sender| !sender.is_closed());

        let (sender, receiver) = watch::channel(initial);
        self.backpressure_channels.insert(request_id, sender);
        receiver
    }

    /// For a message that clears: `answer` is told whether what is left is on the disk, so that
    /// its sender does not hear of the clearing before. This thread does not wait for that.
    fn save_after_clearing(&self, all_cookies: bool, answer: impl FnOnce(bool) + Send + 'static) {
        match &self.saver {
            Some(saver) => saver.save_after_clearing(all_cookies, Box::new(answer)),
            // Private pages keep nothing on the disk.
            None => answer(true),
        }
    }

    /// Returns false if the thread should exit.
    /// <https://fetch.spec.whatwg.org/#concept-fetch>
    fn process_msg(
        &mut self,
        msg: CoreResourceMsg,
        http_state: &Arc<HttpState>,
        is_private: bool,
        protocols: Arc<ProtocolRegistry>,
    ) -> bool {
        match msg {
            CoreResourceMsg::Fetch(request_builder, channels) => match channels {
                FetchChannels::ResponseMsg(sender) => {
                    let cancellation_listener = self.listener_of_fetch(&request_builder);
                    let backpressure_listener = match request_builder.backpressure_mode {
                        BackpressureMode::Disabled => None,
                        BackpressureMode::Controlled { initial_bytes } => Some(
                            self.create_backpressure_channel(request_builder.id, initial_bytes),
                        ),
                    };
                    let target = ChannelFetchTaskTarget::new(
                        sender,
                        backpressure_listener.is_some(),
                        request_builder.retain_response_for_cache,
                        request_builder.unreadable_report,
                    );

                    // Step 17: Run main fetch given fetchParams.
                    self.resource_manager.fetch(
                        request_builder,
                        None,
                        target,
                        http_state,
                        is_private,
                        cancellation_listener,
                        backpressure_listener,
                        protocols,
                    );
                },
                FetchChannels::WebSocket {
                    event_sender,
                    action_receiver,
                } => {
                    let cancellation_listener = self.new_cancellation_listener(request_builder.id);

                    self.resource_manager.websocket_connect(
                        request_builder,
                        event_sender,
                        action_receiver,
                        http_state,
                        is_private,
                        cancellation_listener,
                        protocols,
                    )
                },
                FetchChannels::Prefetch => {
                    // The page has not asked for this yet; tell the embedder (the blocker
                    // does not count a stop of it, the page's own request comes later).
                    let request_builder = request_builder.purpose(RequestPurpose::ReadingAhead);
                    let cancellation_listener = self.new_cancellation_listener(request_builder.id);
                    self.end_with_page(request_builder.pipeline_id, &cancellation_listener);
                    self.resource_manager.fetch(
                        request_builder,
                        None,
                        DiscardFetch,
                        http_state,
                        is_private,
                        cancellation_listener,
                        None,
                        protocols,
                    )
                },
            },
            CoreResourceMsg::OpenDatagrams {
                page,
                ipv6,
                events,
                actions,
                unreadable_report,
            } => {
                let road = http_state.road();
                let refused = if !pref!(dom_webrtc_enabled) {
                    Some(DatagramRefusal::Off)
                } else if !road.proxy.is_direct() {
                    Some(DatagramRefusal::Proxy)
                } else if self.gone_pages.contains(&page) {
                    Some(DatagramRefusal::PageGone)
                } else {
                    None
                };
                match refused {
                    Some(why) => {
                        let _ = events.send(DatagramEvent::Closed(why));
                    },
                    None => datagrams::open(
                        datagrams::Datagrams::shared(),
                        page,
                        ipv6,
                        events,
                        actions,
                        road.gate.clone(),
                        unreadable_report,
                    ),
                }
            },
            CoreResourceMsg::Cancel(request_ids) => {
                for request_id in request_ids {
                    self.cancellation_listeners.cancel(request_id);
                }
            },
            CoreResourceMsg::SetResponseBackpressure(request_id, num_bytes) => {
                if let Some(sender) = self.backpressure_sender(request_id) {
                    let _ = sender.send(num_bytes);
                }
            },
            CoreResourceMsg::ForgetPreloadsOfPage(pipeline_id) => {
                self.resource_manager
                    .in_flight_keep_alive_records
                    .lock()
                    .page_gone(pipeline_id);
                self.resource_manager
                    .preloaded_resources
                    .lock()
                    .unwrap()
                    .forget_page(pipeline_id);
                self.page_is_gone(pipeline_id);
                datagrams::Datagrams::shared().page_gone(pipeline_id);
                http_state.road().limits.page_gone(pipeline_id);
            },
            CoreResourceMsg::DeleteCookiesForSites(sites, sender) => {
                http_state.forget_sites(&sites);
                self.save_after_clearing(false, move |saved| {
                    let _ = sender.send(saved);
                });
            },
            CoreResourceMsg::DeleteSessionCookies(sender) => {
                http_state.cookie_jar.write().clear_session_cookies();
                self.save_after_clearing(false, move |saved| {
                    let _ = sender.send(saved);
                });
            },
            CoreResourceMsg::DeleteCookies(request, sender) => {
                match &request {
                    Some(url) => http_state.cookie_jar.write().clear_storage(Some(url)),
                    None => http_state.clear_cookies(),
                }
                self.save_after_clearing(request.is_none(), move |saved| {
                    if let Some(sender) = sender {
                        let _ = sender.send(saved);
                    }
                });
                return true;
            },
            CoreResourceMsg::DeleteCookie(request, name) => {
                http_state
                    .cookie_jar
                    .write()
                    .delete_cookie_with_name(&request, name);
                return true;
            },
            CoreResourceMsg::FetchRedirect(request_builder, res_init, sender) => {
                let cancellation_listener = self.listener_of_fetch(&request_builder);
                let backpressure_listener = match request_builder.backpressure_mode {
                    BackpressureMode::Disabled => None,
                    BackpressureMode::Controlled { initial_bytes } => {
                        Some(self.create_backpressure_channel(request_builder.id, initial_bytes))
                    },
                };
                let target = ChannelFetchTaskTarget::new(
                    sender,
                    backpressure_listener.is_some(),
                    request_builder.retain_response_for_cache,
                    request_builder.unreadable_report,
                );

                self.resource_manager.fetch(
                    request_builder,
                    Some(res_init),
                    target,
                    http_state,
                    is_private,
                    cancellation_listener,
                    backpressure_listener,
                    protocols,
                )
            },
            CoreResourceMsg::SetCookieForUrl(request, cookie, source, sender) => {
                self.resource_manager.set_cookie_for_url(
                    &request,
                    cookie.into_inner().to_owned(),
                    source,
                    http_state,
                );
                if let Some(sender) = sender {
                    let _ = sender.send(());
                }
            },
            CoreResourceMsg::SetCookiesForUrl(request, cookies, source) => {
                for cookie in cookies {
                    self.resource_manager.set_cookie_for_url(
                        &request,
                        cookie.into_inner(),
                        source,
                        http_state,
                    );
                }
            },
            CoreResourceMsg::SetCookieForUrlAsync(cookie_store_id, url, cookie, source) => {
                self.resource_manager.set_cookie_for_url(
                    &url,
                    cookie.into_inner().to_owned(),
                    source,
                    http_state,
                );
                http_state
                    .cookie_jar
                    .read()
                    .send_response(cookie_store_id, CookieData::Set(Ok(())));
            },
            CoreResourceMsg::GetCookieStringForUrl(url, consumer, source) => {
                let mut cookie_jar = http_state.cookie_jar.write();
                cookie_jar.remove_expired_cookies_for_url(&url);
                consumer.send_or_ignore(cookie_jar.cookies_for_url(&url, source));
            },
            CoreResourceMsg::GetCookiesForUrl(url, consumer, source) => {
                let mut cookie_jar = http_state.cookie_jar.write();
                cookie_jar.remove_expired_cookies_for_url(&url);
                let cookies = cookie_jar
                    .cookies_data_for_url(&url, source)
                    .map(Serde)
                    .collect();
                consumer.send_or_ignore(cookies);
            },
            CoreResourceMsg::GetCookieDataForUrlAsync(cookie_store_id, url, name) => {
                let mut cookie_jar = http_state.cookie_jar.write();
                cookie_jar.remove_expired_cookies_for_url(&url);
                let cookie = cookie_jar
                    .query_cookies(&url, name)
                    .into_iter()
                    .map(Serde)
                    .next();
                cookie_jar.send_response(cookie_store_id, CookieData::Get(cookie));
            },
            CoreResourceMsg::GetAllCookieDataForUrlAsync(cookie_store_id, url, name) => {
                let mut cookie_jar = http_state.cookie_jar.write();
                cookie_jar.remove_expired_cookies_for_url(&url);
                let cookies = cookie_jar
                    .query_cookies(&url, name)
                    .into_iter()
                    .map(Serde)
                    .collect();
                cookie_jar.send_response(cookie_store_id, CookieData::GetAll(cookies));
            },
            CoreResourceMsg::EmbedderGetCookiesForUrl(operation_id, url, source) => {
                let mut cookie_jar = http_state.cookie_jar.write();
                cookie_jar.remove_expired_cookies_for_url(&url);
                let cookies: Vec<Cookie<'static>> =
                    cookie_jar.cookies_data_for_url(&url, source).collect();
                http_state.embedder_proxy.send(
                    NetToEmbedderMsg::EmbedderCookieOperationResponseWithCookies(
                        operation_id,
                        cookies,
                    ),
                );
            },
            CoreResourceMsg::EmbedderSetCookieForUrl(operation_id, url, cookie, source) => {
                self.resource_manager.set_cookie_for_url(
                    &url,
                    cookie.into_inner(),
                    source,
                    http_state,
                );
                http_state
                    .embedder_proxy
                    .send(NetToEmbedderMsg::EmbedderCookieOperationResponse(
                        operation_id,
                    ));
            },
            CoreResourceMsg::EmbedderClearCookies(operation_id) => {
                http_state.clear_cookies();
                let embedder = http_state.embedder_proxy.clone();
                self.save_after_clearing(true, move |_| {
                    embedder.send(NetToEmbedderMsg::EmbedderCookieOperationResponse(
                        operation_id,
                    ));
                });
            },
            CoreResourceMsg::EmbedderClearSessionCookies(operation_id) => {
                http_state.cookie_jar.write().clear_session_cookies();
                let embedder = http_state.embedder_proxy.clone();
                self.save_after_clearing(false, move |_| {
                    embedder.send(NetToEmbedderMsg::EmbedderCookieOperationResponse(
                        operation_id,
                    ));
                });
            },
            CoreResourceMsg::NewCookieListener(cookie_store_id, callback, url) => {
                http_state
                    .cookie_jar
                    .write()
                    .add_listener(cookie_store_id, url, callback);
            },
            CoreResourceMsg::RemoveCookieListener(cookie_store_id) => {
                http_state
                    .cookie_jar
                    .write()
                    .remove_listener(cookie_store_id);
            },
            CoreResourceMsg::NetworkMediator(mediator_chan, origin) => {
                self.resource_manager
                    .sw_managers
                    .insert((origin, is_private), mediator_chan);
            },
            CoreResourceMsg::ListCookies(sender) => {
                let mut cookie_jar = http_state.cookie_jar.write();
                cookie_jar.remove_all_expired_cookies();
                sender.send_or_ignore(cookie_jar.cookie_site_descriptors());
            },
            CoreResourceMsg::GetHistoryState(history_state_id, consumer) => {
                let history_states = http_state.history_states.read();
                consumer.send_or_ignore(history_states.get(&history_state_id).cloned().flatten());
            },
            CoreResourceMsg::SetHistoryState(history_state_id, structured_data, stored) => {
                let mut history_states = http_state.history_states.write();
                // A deleted state stays deleted: a process that does not wait for the answer
                // can send a state after the constellation has deleted it.
                if history_states.get(&history_state_id) != Some(&None) {
                    history_states.insert(history_state_id, Some(structured_data));
                }
                stored.send_or_ignore(());
            },
            CoreResourceMsg::RemoveHistoryStates(states_to_remove) => {
                let mut history_states = http_state.history_states.write();
                for history_state in states_to_remove {
                    history_states.insert(history_state, None);
                }
            },
            CoreResourceMsg::GetCacheEntries(sender) => {
                sender.send_or_ignore(http_state.http_cache.cache_entry_descriptors());
            },
            CoreResourceMsg::ClearCache(sender) => {
                http_state.http_cache.clear();
                http_state.forget_preflights_and_connections();
                if let Some(sender) = sender {
                    sender.send_or_ignore(());
                }
            },
            CoreResourceMsg::ToFileManager(msg) => {
                self.resource_manager.filemanager(is_private).handle(msg)
            },
            CoreResourceMsg::FileManagerForProcess(process, msg) => self
                .resource_manager
                .filemanager(is_private)
                .handle_for_process(process, msg),
            CoreResourceMsg::ProcessFilesEnded(process) => self
                .resource_manager
                .filemanager(is_private)
                .process_ended(process),
            CoreResourceMsg::TotalSizeOfInFlightKeepAliveRecords(pipeline_id, sender) => {
                let total = self
                    .resource_manager
                    .in_flight_keep_alive_records
                    .lock()
                    .of_page(pipeline_id)
                    .map(|record| record.keep_alive_body_length)
                    .sum();
                sender.send_or_ignore(total);
            },
            CoreResourceMsg::Exit(sender) => {
                // A private session leaves nothing in the profile.
                if is_private {
                    self.resource_manager.exit();
                    let _ = sender.send(());
                    return false;
                }
                // No write of the saver may follow these.
                self.saver = None;
                let auth_cache = http_state.auth_cache.read();
                servo_base::write_json_to_file(
                    &*auth_cache,
                    &self.storage_directory,
                    "auth_cache.json",
                );
                // Expired cookies, those marked as expired to delete them included, are
                // not written.
                let mut jar = http_state.cookie_jar.write();
                jar.remove_all_expired_cookies();
                servo_base::write_json_to_file(&*jar, &self.storage_directory, "cookie_jar.json");
                let hsts = http_state.hsts_list.read();
                servo_base::write_json_to_file(&*hsts, &self.storage_directory, "hsts_list.json");

                self.resource_manager.exit();

                let _ = sender.send(());
                return false;
            },
            CoreResourceMsg::StoreCacheToDisk(sender) => {
                let http_state = http_state.clone();
                spawn_task(async move {
                    http_state.http_cache.drain_to_disk().await;
                    let _ = sender.send(());
                })
            },
            // Ignore these messages as they are only sent on very specific channels.
            CoreResourceMsg::EndPrivateSession |
            CoreResourceMsg::RetirePrivateSession |
            CoreResourceMsg::CollectMemoryReport(_) |
            CoreResourceMsg::RevokeTokenForFile(..) |
            CoreResourceMsg::RefreshTokenForFile(..) => {},
        }
        true
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, MallocSizeOf)]
pub struct AuthCacheEntry {
    pub user_name: String,
    pub password: String,
}

impl Default for AuthCache {
    fn default() -> Self {
        Self {
            version: 1,
            entries: HashMap::new(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, MallocSizeOf)]
pub struct AuthCache {
    pub version: u32,
    /// By the origin of the server, as [`ImmutableOrigin::ascii_serialization`] writes it.
    pub entries: HashMap<String, AuthCacheEntry>,
}

impl AuthCache {
    /// Forget the passwords for the servers of the sites that are named `names`.
    pub fn clear_sites(&mut self, names: &[String]) {
        self.entries.retain(|origin, _| {
            ServoUrl::parse(origin)
                .ok()
                .and_then(|url| registered_domain_name(&url))
                .is_none_or(|site| !names.contains(&site.to_string()))
        });
    }
}

#[cfg(feature = "devtools")]
type DevtoolsMessage = devtools_traits::DevtoolsControlMsg;

#[cfg(not(feature = "devtools"))]
type DevtoolsMessage = ();

pub struct CoreResourceManager {
    devtools_sender: Option<crossbeam_channel::Sender<DevtoolsMessage>>,
    /// The service worker manager of each origin and kind of page. A manager exits when its sender
    /// here is dropped, so a private one must not take the place of an ordinary one.
    sw_managers: HashMap<(ImmutableOrigin, bool), GenericSender<CustomResponseMediator>>,
    /// The blobs and chosen files of ordinary pages.
    filemanager: FileManager,
    /// The blobs and chosen files of private pages. Each kind of page reaches only its own.
    private_filemanager: FileManager,
    request_interceptor: RequestInterceptor,
    /// Where an answer that is a file goes (`download.rs`).
    embedder_proxy: GenericEmbedderProxy<NetToEmbedderMsg>,
    ca_certificates: CACertificates<'static>,
    ignore_certificate_errors: bool,
    preloaded_resources: SharedPreloadedResources,
    /// <https://fetch.spec.whatwg.org/#concept-fetch-record>
    in_flight_keep_alive_records: SharedInflightKeepAliveRecords,
}

impl CoreResourceManager {
    pub fn new(
        devtools_sender: Option<crossbeam_channel::Sender<DevtoolsMessage>>,
        _profiler_chan: ProfilerChan,
        embedder_proxy: GenericEmbedderProxy<NetToEmbedderMsg>,
        ca_certificates: CACertificates<'static>,
        ignore_certificate_errors: bool,
        blob_token_communicator: Arc<Mutex<BlobTokenCommunicator>>,
    ) -> CoreResourceManager {
        CoreResourceManager {
            devtools_sender,
            sw_managers: Default::default(),
            filemanager: FileManager::new(embedder_proxy.clone(), blob_token_communicator.clone()),
            private_filemanager: FileManager::new(embedder_proxy.clone(), blob_token_communicator),
            request_interceptor: RequestInterceptor::new(embedder_proxy.clone()),
            embedder_proxy,
            ca_certificates,
            ignore_certificate_errors,
            preloaded_resources: Default::default(),
            in_flight_keep_alive_records: Default::default(),
        }
    }

    fn handle_preloaded_response(
        preloaded_resources: SharedPreloadedResources,
        preload_id: PreloadId,
        response: Response,
    ) {
        // https://html.spec.whatwg.org/multipage/#preload
        // Step 11.1. If bodyBytes is a byte sequence, then set response's body to bodyBytes as a body.
        // Step 11.2. Otherwise, set response to a network error.
        let response = response
            .get_network_error()
            .map(|_| {
                Response::network_error(NetworkError::ResourceLoadError("Failed to preload".into()))
            })
            .unwrap_or(response);
        let mut preloaded_resources = preloaded_resources.lock().unwrap();
        // Step 11.5. If entry's on response available is null, then set entry's response to response;
        // otherwise call entry's on response available given response.
        preloaded_resources.receive(&preload_id, response);
    }

    fn filemanager(&self, is_private: bool) -> &FileManager {
        if is_private {
            &self.private_filemanager
        } else {
            &self.filemanager
        }
    }

    /// Exit the core resource manager.
    pub fn exit(&mut self) {
        debug!("Exited CoreResourceManager");
    }

    fn set_cookie_for_url(
        &mut self,
        request: &ServoUrl,
        cookie: Cookie<'static>,
        source: CookieSource,
        http_state: &Arc<HttpState>,
    ) {
        if let Some(cookie) = ServoCookie::new_wrapped(cookie, request, source) {
            let mut cookie_jar = http_state.cookie_jar.write();
            cookie_jar.push(cookie, request, source)
        }
    }

    #[expect(clippy::too_many_arguments)]
    fn fetch<Target: 'static + FetchTaskTarget + Send>(
        &self,
        request_builder: RequestBuilder,
        res_init_: Option<ResponseInit>,
        sender: Target,
        http_state: &Arc<HttpState>,
        is_private: bool,
        cancellation_listener: Arc<CancellationListener>,
        backpressure_listener: Option<BackpressureListener>,
        protocols: Arc<ProtocolRegistry>,
    ) {
        let http_state = http_state.clone();
        // On the thread that also clears: what was asked for before a clearing began before it.
        let began = http_state.clearings().now();
        #[cfg(feature = "devtools")]
        let devtools_chan = self.devtools_sender.clone();
        let filemanager = self.filemanager(is_private).clone();
        let request_interceptor = self.request_interceptor.clone();
        // An answer to a navigation of a tab that is a file, not a page, goes to the embedder
        // (`download.rs`); every other answer goes on to the target as it is.
        let mut sender = DownloadSplitter::new(
            sender,
            self.embedder_proxy.clone(),
            cancellation_listener.clone(),
        );

        let timing_type = match request_builder.destination {
            Destination::Document => ResourceTimingType::Navigation,
            _ => ResourceTimingType::Resource,
        };

        let request = request_builder.build();
        let url = request.current_url();

        // In the case of a valid blob URL, acquiring a token granting access to a file,
        // regardless if the URL is revoked after token acquisition.
        //
        // Ideally all callers should have claimed the blob entry themselves, but we're not there
        // yet.
        let (file_token, blob_url_file_id) = match url.scheme() {
            "blob" => {
                if let Some(token) = request.current_url_with_blob_claim().token() {
                    (FileTokenCheck::Required(token.token), Some(token.file_id))
                } else if let Ok(id) = parse_blob_url(&url) {
                    // See https://github.com/servo/servo/issues/25226
                    log::warn!(
                        "Failed to claim blob URL entry of valid blob URL before passing it to `net`. This causes race conditions."
                    );
                    (filemanager.get_token_for_file(&id, false), Some(id))
                } else {
                    (FileTokenCheck::ShouldFail, None)
                }
            },
            _ => (FileTokenCheck::NotRequired, None),
        };

        let ca_certificates = self.ca_certificates.clone();
        let ignore_certificate_errors = self.ignore_certificate_errors;
        let in_flight_keep_alive_records = self.in_flight_keep_alive_records.clone();
        let preloaded_resources = self.preloaded_resources.clone();
        if let Some(ref preload_id) = request.preload_id {
            let mut preloaded_resources = self.preloaded_resources.lock().unwrap();
            let entry = PreloadEntry::new(request.integrity_metadata.clone());
            preloaded_resources.insert(request.pipeline_id, preload_id.clone(), entry);
        }

        spawn_task(async move {
            // XXXManishearth: Check origin against pipeline id (also ensure that the mode is allowed)
            // todo load context / mimesniff in fetch
            // todo referrer policy?
            // todo service worker stuff
            let context = FetchContext {
                state: http_state,
                began,
                user_agent: servo_config::pref!(user_agent),
                #[cfg(feature = "devtools")]
                devtools_chan,
                filemanager,
                file_token,
                request_interceptor: Arc::new(TokioMutex::new(request_interceptor)),
                cancellation_listener,
                backpressure_listener,
                protocols,
                websocket_chan: None,
                ca_certificates,
                ignore_certificate_errors,
                preloaded_resources: preloaded_resources.clone(),
                in_flight_keep_alive_records,
            };

            match res_init_ {
                Some(res_init) => {
                    let response = Response::from_init(res_init, timing_type);

                    let timing = ResourceFetchTiming::new(request.timing_type()).into();
                    let mut fetch_params = FetchParams::new(request, timing, None);
                    // A redirect that the page's process follows does not come through `fetch`.
                    let record = track_keep_alive_request(&fetch_params.request, &context);
                    let mut request_body_stream_closer =
                        AutoRequestBodyStreamCloser::new(fetch_params.request.body.as_ref());
                    let response = http_redirect_fetch(
                        &mut fetch_params,
                        response,
                        true,
                        &mut sender,
                        &mut None,
                        &context,
                    )
                    .await;
                    drop(record);
                    // A redirect that cannot be followed ends before main fetch, which is
                    // what tells the target. Tell it here, or the load never ends.
                    if !sender.answered() {
                        sender.process_response(&fetch_params.request, &response);
                        sender.process_response_eof(&fetch_params.request, &response);
                    }
                    if transfers_request_body_stream_to_later_manual_redirect(
                        &fetch_params.request,
                        &response,
                    ) {
                        request_body_stream_closer.disarm();
                    }
                },
                None => {
                    let preload_id = request.preload_id.clone();
                    let response = fetch(request, &mut sender, &context).await;
                    if let Some(preload_id) = preload_id {
                        Self::handle_preloaded_response(preloaded_resources, preload_id, response);
                    }
                },
            };

            // Remove token after fetch.
            if let Some(id) = blob_url_file_id.as_ref() {
                context
                    .filemanager
                    .invalidate_token(&context.file_token, id);
            }
        });
    }

    /// <https://websockets.spec.whatwg.org/#concept-websocket-establish>
    #[expect(clippy::too_many_arguments)]
    fn websocket_connect(
        &self,
        mut request: RequestBuilder,
        event_sender: ProfileGenericCallback<WebSocketNetworkEvent>,
        action_receiver: CallbackSetter<WebSocketDomAction>,
        http_state: &Arc<HttpState>,
        is_private: bool,
        cancellation_listener: Arc<CancellationListener>,
        protocols: Arc<ProtocolRegistry>,
    ) {
        let http_state = http_state.clone();
        // On the thread that also clears: what was asked for before a clearing began before it.
        let began = http_state.clearings().now();
        #[cfg(feature = "devtools")]
        let devtools_chan = self.devtools_sender.clone();
        let filemanager = self.filemanager(is_private).clone();
        let request_interceptor = self.request_interceptor.clone();

        let ca_certificates = self.ca_certificates.clone();
        let ignore_certificate_errors = self.ignore_certificate_errors;
        let in_flight_keep_alive_records = self.in_flight_keep_alive_records.clone();
        let preloaded_resources = self.preloaded_resources.clone();

        spawn_task(async move {
            let mut event_sender = event_sender;

            // Let requestURL be a copy of url, with its scheme set to "http", if url’s scheme is
            // "ws"; otherwise to "https"
            let scheme = match request.url.scheme() {
                "ws" => "http",
                _ => "https",
            };
            request
                .url
                .as_mut_url()
                .set_scheme(scheme)
                .unwrap_or_else(|_| panic!("Can't set scheme to {scheme}"));

            wait_for_the_note(request.pipeline_id).await;
            match create_handshake_request(request, http_state.clone()) {
                Ok(request) => {
                    let context = FetchContext {
                        state: http_state,
                        began,
                        user_agent: servo_config::pref!(user_agent),
                        #[cfg(feature = "devtools")]
                        devtools_chan,
                        filemanager,
                        file_token: FileTokenCheck::NotRequired,
                        request_interceptor: Arc::new(TokioMutex::new(request_interceptor)),
                        cancellation_listener,
                        backpressure_listener: Default::default(),
                        protocols: protocols.clone(),
                        websocket_chan: Some(Arc::new(Mutex::new(WebSocketChannel::new(
                            event_sender.clone(),
                            Some(action_receiver),
                        )))),
                        ca_certificates,
                        ignore_certificate_errors,
                        preloaded_resources,
                        in_flight_keep_alive_records,
                    };
                    fetch(request, &mut event_sender, &context).await;
                },
                Err(e) => {
                    trace!("unable to create websocket handshake request {:?}", e);
                    let _ = event_sender.send(WebSocketNetworkEvent::Fail);
                },
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_fetch_of_a_number_has_a_listener_of_its_own_and_a_cancel_reaches_all() {
        let mut listeners = CancellationListeners::default();
        let (number, other) = (RequestId::default(), RequestId::default());
        let first = listeners.add(number);
        let second = listeners.add(number);
        let third = listeners.add(other);
        assert!(!Arc::ptr_eq(&first, &second));

        listeners.cancel(number);
        assert!(first.cancelled() && second.cancelled());
        assert!(!third.cancelled());

        assert_eq!(listeners.take().len(), 3);
        assert!(listeners.take().is_empty());
    }
}
