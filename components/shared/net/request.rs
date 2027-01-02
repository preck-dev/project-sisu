/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, OnceLock};
use std::thread;

use content_security_policy::{self as csp};
use data_url::mime::Mime;
use http::header::{AUTHORIZATION, HeaderName};
use http::{HeaderMap, Method};
use ipc_channel::ipc::{self, IpcReceiver, IpcSender};
use ipc_channel::router::ROUTER;
use log::{error, warn};
use malloc_size_of_derive::MallocSizeOf;
use parking_lot::Mutex;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{GenericSharedMemory, RouterGroup, use_ipc};
use servo_base::id::{PipelineId, WebViewId};
use servo_url::{ImmutableOrigin, ServoUrl};
use tokio::sync::oneshot::Sender as TokioSender;
use url::Position;
use uuid::Uuid;

use crate::ReferrerPolicy;
use crate::blob_url_store::UrlWithBlobClaim;
use crate::policy_container::{PolicyContainer, RequestPolicyContainer};
use crate::pub_domains::{Site, is_same_site};
use crate::resource_fetch_timing::ResourceTimingType;
use crate::response::{RedirectTaint, Response};

/// A [network partition key](https://fetch.spec.whatwg.org/#network-partition-keys).
/// Currently consists of a top-level site, or null if unpartitioned.
pub type NetworkPartitionKey = Option<Site>;

/// What a listener does with the error of a message that could not be read.
type UnreadableHandler = Arc<dyn Fn(&str) + Send + Sync>;

/// What a listener does when a callback for its process's messages has panicked.
type PanicHandler = Arc<dyn Fn() + Send + Sync>;

/// What an [`UnreadableReport`] tells, for each listener that lives.
static UNREADABLE_LISTENERS: LazyLock<Mutex<FxHashMap<u64, (UnreadableHandler, PanicHandler)>>> =
    LazyLock::new(Default::default);

/// Who the network tells that a message of a request's own channel (a chunk of its body, an
/// action on its WebSocket) could not be read: the first process's gate of the content process
/// that made the request, which counts it against that process (`preck-broker`).
///
/// It is a number, because the request is serialized again on its way from the gate to the
/// network. The content process writes every field of a request; the gate writes this one over.
#[derive(
    Clone, Copy, Debug, Default, Deserialize, Eq, Hash, MallocSizeOf, PartialEq, Serialize,
)]
pub struct UnreadableReport(Option<u64>);

impl UnreadableReport {
    /// The group of the router that the channels of this request count against: one for each
    /// content process (issue #645). The group that routes without one share, if there is nobody
    /// to tell.
    pub fn group(&self) -> RouterGroup {
        self.0
            .map_or_else(RouterGroup::default, |id| RouterGroup::new(id + 1))
    }

    /// Tell the listener, if there is one.
    pub fn tell(&self, error: &str) {
        let Some(id) = self.0 else {
            return;
        };
        // Not called under the lock.
        let listener = UNREADABLE_LISTENERS.lock().get(&id).cloned();
        if let Some((unreadable, _)) = listener {
            unreadable(error);
        }
    }

    /// To be held by a callback of the router for a route in [`group`](Self::group), from its
    /// start to its end: if the callback panics, the listener is told, which ends the process
    /// whose route it was (issue #917). The router drops the callback, and the process would
    /// otherwise go on without it. The panic goes on to the router.
    pub fn end_at_panic(&self) -> EndAtPanic {
        EndAtPanic(*self)
    }
}

/// See [`UnreadableReport::end_at_panic`].
#[must_use]
pub struct EndAtPanic(UnreadableReport);

impl Drop for EndAtPanic {
    fn drop(&mut self) {
        let UnreadableReport(Some(id)) = self.0 else {
            return;
        };
        if !thread::panicking() {
            return;
        }
        let listener = UNREADABLE_LISTENERS.lock().get(&id).cloned();
        if let Some((_, panicked)) = listener {
            panicked();
        }
    }
}

/// Listens for the reports of [`report`](UnreadableListener::report) until it is dropped.
pub struct UnreadableListener(u64);

impl UnreadableListener {
    pub fn new(
        unreadable: impl Fn(&str) + Send + Sync + 'static,
        panicked: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        UNREADABLE_LISTENERS
            .lock()
            .insert(id, (Arc::new(unreadable), Arc::new(panicked)));
        UnreadableListener(id)
    }

    pub fn report(&self) -> UnreadableReport {
        UnreadableReport(Some(self.0))
    }
}

impl Drop for UnreadableListener {
    fn drop(&mut self) {
        let listener = UNREADABLE_LISTENERS.lock().remove(&self.0);
        // Dropped outside the lock.
        drop(listener);
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, MallocSizeOf, PartialEq, Serialize)]
/// An id to differentiate one network request from another.
pub struct RequestId(pub Uuid);

impl Default for RequestId {
    fn default() -> Self {
        Self(Uuid::new_v4())
    }
}

/// An [initiator](https://fetch.spec.whatwg.org/#concept-request-initiator)
#[derive(Clone, Copy, Debug, Deserialize, MallocSizeOf, PartialEq, Serialize)]
pub enum Initiator {
    None,
    Download,
    ImageSet,
    Manifest,
    XSLT,
    Prefetch,
    Link,
}

/// Servo internal: why the engine made a request. The embedder is told of this in
/// `WebResourceRequest`, so that it can tell a page's own request from one that the
/// engine made on its own.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, MallocSizeOf, PartialEq, Serialize)]
pub enum RequestPurpose {
    /// The page, or the engine on the page's behalf, asked for this at this moment.
    #[default]
    Normal,
    /// The engine is reading ahead in the page's text and fetching what the page will
    /// need. The page has not asked for it yet.
    ReadingAhead,
    /// The engine used a kept copy of a file and is fetching a fresh one in the
    /// background (stale-while-revalidate). The page asked once, and was answered.
    BackgroundRefresh,
    /// The embedder asked for a file of its own accord, to download it or to go on with a
    /// download (`NetworkManager::fetch_download`). No page causes this request.
    OwnDownload,
}

/// A request [destination](https://fetch.spec.whatwg.org/#concept-request-destination)
pub use csp::Destination;

/// A request [origin](https://fetch.spec.whatwg.org/#concept-request-origin)
#[derive(Clone, Debug, Deserialize, MallocSizeOf, PartialEq, Serialize)]
pub enum Origin {
    Client,
    Origin(ImmutableOrigin),
}

impl Origin {
    pub fn is_opaque(&self) -> bool {
        matches!(self, Origin::Origin(ImmutableOrigin::Opaque(_)))
    }
}

/// A [referer](https://fetch.spec.whatwg.org/#concept-request-referrer)
#[derive(Clone, Debug, Deserialize, MallocSizeOf, PartialEq, Serialize)]
pub enum Referrer {
    NoReferrer,
    /// Contains the url that "client" would be resolved to. See
    /// [https://w3c.github.io/webappsec-referrer-policy/#determine-requests-referrer](https://w3c.github.io/webappsec-referrer-policy/#determine-requests-referrer)
    ///
    /// If you are unsure you should probably use
    /// [`GlobalScope::get_referrer`](https://doc.servo.org/script/dom/globalscope/struct.GlobalScope.html#method.get_referrer)
    Client(ServoUrl),
    ReferrerUrl(ServoUrl),
}

/// A [request mode](https://fetch.spec.whatwg.org/#concept-request-mode)
#[derive(Clone, Debug, Deserialize, Eq, Hash, MallocSizeOf, PartialEq, Serialize)]
pub enum RequestMode {
    Navigate,
    SameOrigin,
    NoCors,
    CorsMode,
    WebSocket {
        protocols: Vec<String>,
        original_url: ServoUrl,
    },
}

/// Request [credentials mode](https://fetch.spec.whatwg.org/#concept-request-credentials-mode)
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, MallocSizeOf, PartialEq, Serialize)]
pub enum CredentialsMode {
    Omit,
    CredentialsSameOrigin,
    Include,
}

/// [Cache mode](https://fetch.spec.whatwg.org/#concept-request-cache-mode)
#[derive(Clone, Copy, Debug, Deserialize, MallocSizeOf, PartialEq, Serialize)]
pub enum CacheMode {
    Default,
    NoStore,
    Reload,
    NoCache,
    ForceCache,
    OnlyIfCached,
}

/// [Service-workers mode](https://fetch.spec.whatwg.org/#request-service-workers-mode)
#[derive(Clone, Copy, Debug, Deserialize, MallocSizeOf, PartialEq, Serialize)]
pub enum ServiceWorkersMode {
    All,
    None,
}

/// [Redirect mode](https://fetch.spec.whatwg.org/#concept-request-redirect-mode)
#[derive(Clone, Copy, Debug, Deserialize, MallocSizeOf, PartialEq, Serialize)]
pub enum RedirectMode {
    Follow,
    Error,
    Manual,
}

/// [Response tainting](https://fetch.spec.whatwg.org/#concept-request-response-tainting)
#[derive(Clone, Copy, Debug, Deserialize, MallocSizeOf, PartialEq, Serialize)]
pub enum ResponseTainting {
    Basic,
    CorsTainting,
    Opaque,
}

/// Servo-internal to keep track of which requests originate from Servo internal implementation
#[derive(Clone, Copy, Debug, Default, Deserialize, MallocSizeOf, PartialEq, Serialize)]
pub enum InternalRequest {
    Yes,
    #[default]
    No,
}

/// Servo-internal. Indicates whether fetch of the HTTP response body shoulld be throttled.
///
/// By default, all HTTP response bodies are streamed into memory as fast as the underlying
/// connection is capable of. This is generally the desired outcome, particularly if the response
/// is being consumed in-memory. In some cases, a consumer may wish to control the flow of data
/// being drained from the HTTP connection. This could for instance be to constrain memory usage
/// while a file is being written.
///
/// # Usage instructions
/// Applying backpressure on a fetch might look something like this:
/// 1. A requester requests a HTTP [`crate::CoreResourceMsg::Fetch`] with
///    [`BackpressureMode::Controlled`] with an initial number of bytes.
/// 2. Intermediate responses such as automatic redirects are handled like normal.
/// 3. `net` starts emitting response body chunks. At least one chunk is always emitted, unless the
///    response body was empty.
/// 4. Response handling gets suspended if more bytes than requested are ever emitted from the
///    body. To continue receiving chunks, a new limit must be set by sending
///    [`crate::CoreResourceMsg::SetResponseBackpressure`].
///
/// Care must be taken to eventually request more bytes or to cancel the request to avoid deadlock.
///
/// As always, remote servers may close the connection at any time. A server implementation might
/// close the connection if they deem that we are reading too slowly.
#[derive(Clone, Copy, Debug, Default, Deserialize, MallocSizeOf, PartialEq, Serialize)]
pub enum BackpressureMode {
    /// Bytes are forwarded to the fetch target as soon as possible.
    #[default]
    Disabled,
    /// Requests up to a certain number of HTTP response bytes before backpressure kicks in.
    /// See [BackpressureMode].
    Controlled { initial_bytes: u64 },
}

/// <https://html.spec.whatwg.org/multipage/#preload-key>
#[derive(Clone, Debug, Eq, Hash, Deserialize, MallocSizeOf, Serialize, PartialEq)]
pub struct PreloadKey {
    /// <https://html.spec.whatwg.org/multipage/#preload-url>
    pub url: ServoUrl,
    /// <https://html.spec.whatwg.org/multipage/#preload-destination>
    pub destination: Destination,
    /// <https://html.spec.whatwg.org/multipage/#preload-mode>
    pub mode: RequestMode,
    /// <https://html.spec.whatwg.org/multipage/#preload-credentials-mode>
    pub credentials_mode: CredentialsMode,
}

impl PreloadKey {
    pub fn new(request: &RequestBuilder) -> Self {
        Self {
            url: request.url.url(),
            destination: request.destination,
            mode: request.mode.clone(),
            credentials_mode: request.credentials_mode,
        }
    }
}

#[derive(PartialEq, Eq, Clone, Debug, Serialize, Deserialize, Hash, MallocSizeOf)]
pub struct PreloadId(pub Uuid);

impl Default for PreloadId {
    fn default() -> Self {
        Self(Uuid::new_v4())
    }
}

/// <https://html.spec.whatwg.org/multipage/#preload-entry>
#[derive(Debug, MallocSizeOf)]
pub struct PreloadEntry {
    /// <https://html.spec.whatwg.org/multipage/#preload-integrity-metadata>
    pub integrity_metadata: String,
    /// <https://html.spec.whatwg.org/multipage/#preload-response>
    pub response: Option<Response>,
    /// <https://html.spec.whatwg.org/multipage/#preload-on-response-available>
    pub on_response_available: Option<TokioSender<Response>>,
}

impl PreloadEntry {
    pub fn new(integrity_metadata: String) -> Self {
        Self {
            integrity_metadata,
            response: None,
            on_response_available: None,
        }
    }

    /// Part of step 11.5 of <https://html.spec.whatwg.org/multipage/#preload>
    pub fn with_response(&mut self, response: Response) {
        // Step 11.5. If entry's on response available is null, then set entry's response to response;
        // otherwise call entry's on response available given response.
        if let Some(sender) = self.on_response_available.take() {
            let _ = sender.send(response);
        } else {
            self.response = Some(response);
        }
    }
}

pub type PreloadedResources = FxHashMap<PreloadKey, PreloadId>;

/// <https://fetch.spec.whatwg.org/#concept-request-client>
#[derive(Clone, Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct RequestClient {
    /// <https://html.spec.whatwg.org/multipage/#map-of-preloaded-resources>
    pub preloaded_resources: PreloadedResources,
    /// <https://html.spec.whatwg.org/multipage/#concept-settings-object-policy-container>
    #[conditional_malloc_size_of]
    pub policy_container: Arc<PolicyContainer>,
    /// <https://html.spec.whatwg.org/multipage/#concept-settings-object-origin>
    pub origin: Origin,
    /// <https://html.spec.whatwg.org/multipage/#nested-browsing-context>
    pub is_nested_browsing_context: bool,
    /// <https://w3c.github.io/webappsec-upgrade-insecure-requests/#insecure-requests-policy>
    pub insecure_requests_policy: InsecureRequestsPolicy,
    /// <https://w3c.github.io/webappsec-upgrade-insecure-requests/#upgrade-insecure-navigations-set>
    pub upgrade_insecure_navigations_set: HashSet<UpgradeInsecureNavigations>,
    /// <https://w3c.github.io/webappsec-secure-contexts/#potentially-trustworthy-origin>
    pub has_trustworthy_ancestor_origin: bool,
    /// <https://fetch.spec.whatwg.org/#determining-the-network-partition-key>
    pub network_partition_key: NetworkPartitionKey,
    /// The address of the tab's own page (its top-level document) as the document that made
    /// the request knows it: the document's own address for a top-level document, the
    /// top-level document's for a frame in it when that is in the same process. `None` for
    /// what no document makes (a worker, a worklet, a navigation) and for a frame whose
    /// top-level document is in another process. It is read from the document when the
    /// request is made, so it is never the address of the page that the tab showed before
    /// (`WebResourceRequest::page_url`).
    pub top_level_url: Option<ServoUrl>,
}

/// <https://html.spec.whatwg.org/multipage/#system-visibility-state>
#[derive(Clone, Copy, Default, MallocSizeOf, PartialEq)]
pub enum SystemVisibilityState {
    #[default]
    Hidden,
    Visible,
}

/// <https://html.spec.whatwg.org/multipage/#traversable-navigable>
#[derive(Clone, Copy, Default, MallocSizeOf, PartialEq)]
pub struct TraversableNavigable {
    /// <https://html.spec.whatwg.org/multipage/#tn-current-session-history-step>
    current_session_history_step: u8,
    // TODO: https://html.spec.whatwg.org/multipage/#tn-session-history-entries
    // TODO: https://html.spec.whatwg.org/multipage/#tn-session-history-traversal-queue
    /// <https://html.spec.whatwg.org/multipage/#tn-running-nested-apply-history-step>
    running_nested_apply_history_step: bool,
    /// <https://html.spec.whatwg.org/multipage/#system-visibility-state>
    system_visibility_state: SystemVisibilityState,
    /// <https://html.spec.whatwg.org/multipage/#is-created-by-web-content>
    is_created_by_web_content: bool,
}

/// <https://fetch.spec.whatwg.org/#concept-request-window>
#[derive(Clone, Copy, MallocSizeOf, PartialEq)]
pub enum TraversableForUserPrompts {
    NoTraversable,
    Client,
    TraversableNavigable(TraversableNavigable),
}

/// [CORS settings attribute](https://html.spec.whatwg.org/multipage/#attr-crossorigin-anonymous)
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, MallocSizeOf, PartialEq, Serialize)]
pub enum CorsSettings {
    Anonymous,
    UseCredentials,
}

impl CorsSettings {
    /// <https://html.spec.whatwg.org/multipage/#cors-settings-attribute>
    pub fn from_enumerated_attribute(value: &str) -> CorsSettings {
        if value.eq_ignore_ascii_case("use-credentials") {
            CorsSettings::UseCredentials
        } else {
            CorsSettings::Anonymous
        }
    }
}

/// [Parser Metadata](https://fetch.spec.whatwg.org/#concept-request-parser-metadata)
#[derive(Clone, Copy, Debug, Deserialize, MallocSizeOf, PartialEq, Serialize)]
pub enum ParserMetadata {
    Default,
    ParserInserted,
    NotParserInserted,
}

/// <https://fetch.spec.whatwg.org/#concept-body-source>
#[derive(Clone, Debug, Deserialize, MallocSizeOf, PartialEq, Serialize)]
pub enum BodySource {
    Null,
    Object,
}

/// Messages used to implement <https://fetch.spec.whatwg.org/#concept-request-transmit-body>
/// which are sent from script to net.
#[derive(Debug, Deserialize, Serialize)]
pub enum BodyChunkResponse {
    /// A chunk of bytes.
    Chunk(GenericSharedMemory),
    /// The body is done.
    Done,
    /// There was an error streaming the body,
    /// terminate fetch.
    Error,
}

/// Messages used to implement [request body transmission] which are sent from
/// net to script.
///
/// [request body transmission]: <https://fetch.spec.whatwg.org/#concept-request-transmit-body>
#[derive(Debug, Deserialize, Serialize)]
pub enum BodyChunkRequest {
    /// Connect a fetch in `net`, with a stream of bytes from `script`.
    Connect(IpcSender<BodyChunkResponse>),
    /// Re-extract a new stream from the source, following a redirect.
    Extract(IpcReceiver<BodyChunkRequest>),
    /// Ask for another chunk.
    Chunk,
    /// The request has ended: nothing more is asked for, and the sender that
    /// [`BodyChunkRequest::Connect`] brought is to be let go of.
    End,
}

/// A process local view into <https://fetch.spec.whatwg.org/#bodies>.
/// After IPC serialization, each process gets its own shared sender state for the same body
/// stream. the net side fetch entry points own clearing their local copy once that fetch invocation
/// reaches its terminal state. Redirect replay can later deserialize a fresh "RequestBody", so
/// lower level fetch steps cannot always clean up immediately.
#[derive(Clone, Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct RequestBody {
    /// Net's channel to communicate with script re this body.
    #[conditional_malloc_size_of]
    body_chunk_request_channel: Arc<Mutex<Option<IpcSender<BodyChunkRequest>>>>,
    /// <https://fetch.spec.whatwg.org/#concept-body-source>
    source: BodySource,
    /// <https://fetch.spec.whatwg.org/#concept-body-total-bytes>
    total_bytes: Option<usize>,
    /// Who is told that a chunk of this body cannot be read: the process that wrote the body,
    /// which in a navigation need not be the one that makes the request. The first process writes
    /// it (`preck-broker`), so that what a content process wrote in it is never used.
    unreadable_report: UnreadableReport,
    /// The bytes of a `keepalive` request's body, shared by the copies of this value in one
    /// process: the process of the page may be gone when the request is sent, or when a redirect
    /// asks for the body again. A content process writes its own body here or in the chunks, so
    /// this gives it nothing to say that it could not say there.
    #[serde(with = "kept_body")]
    #[ignore_malloc_size_of = "At most 64 KiB, held while the fetch lasts"]
    kept: Arc<OnceLock<Vec<u8>>>,
    /// Makes the stream when the request is sent: see [`RequestBody::on_demand`].
    #[serde(skip)]
    #[ignore_malloc_size_of = "A closure"]
    opener: Option<Opener>,
}

type OpenStream = dyn FnMut() -> std::io::Result<IpcSender<BodyChunkRequest>> + Send;

/// See [`RequestBody::on_demand`].
#[derive(Clone)]
struct Opener(Arc<Mutex<Box<OpenStream>>>);

impl std::fmt::Debug for Opener {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Opener")
    }
}

/// <https://fetch.spec.whatwg.org/#concept-http-network-or-cache-fetch>, step 8.10.5: the most
/// that a `keepalive` request's body may hold.
const KEPT_BODY_LIMIT: usize = 64 * 1024;

/// [`RequestBody::kept`] in a message.
mod kept_body {
    use std::sync::{Arc, OnceLock};

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub(super) fn serialize<S: Serializer>(
        kept: &Arc<OnceLock<Vec<u8>>>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        kept.get().serialize(serializer)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Arc<OnceLock<Vec<u8>>>, D::Error> {
        // The sender may be a content process that does not keep to the limit: what is longer
        // was not kept.
        let bytes = Option::<Vec<u8>>::deserialize(deserializer)?
            .filter(|bytes| bytes.len() <= super::KEPT_BODY_LIMIT);
        Ok(Arc::new(bytes.map(OnceLock::from).unwrap_or_default()))
    }
}

impl RequestBody {
    pub fn new(
        body_chunk_request_channel: IpcSender<BodyChunkRequest>,
        source: BodySource,
        total_bytes: Option<usize>,
    ) -> Self {
        RequestBody {
            body_chunk_request_channel: Arc::new(Mutex::new(Some(body_chunk_request_channel))),
            source,
            total_bytes,
            unreadable_report: UnreadableReport::default(),
            kept: Arc::default(),
            opener: None,
        }
    }

    /// A body that has no stream yet, and so holds no descriptors: `open` makes one when the
    /// request is sent ([`RequestBody::open`]). A request may wait for its turn for a long
    /// time, and a page may have thousands that wait (issue #2590).
    ///
    /// Whoever sends the request to the network must call [`RequestBody::open`] first. The
    /// fetch thread does.
    pub fn on_demand(
        source: BodySource,
        total_bytes: Option<usize>,
        open: impl FnMut() -> std::io::Result<IpcSender<BodyChunkRequest>> + Send + 'static,
    ) -> Self {
        RequestBody {
            body_chunk_request_channel: Arc::default(),
            source,
            total_bytes,
            unreadable_report: UnreadableReport::default(),
            kept: Arc::default(),
            opener: Some(Opener(Arc::new(Mutex::new(Box::new(open))))),
        }
    }

    /// Make the stream of a body from [`RequestBody::on_demand`], for the request that is sent
    /// now; any other body has its stream already. The stream belongs to this value alone: a
    /// copy that was made before stays without one and can be sent by itself.
    ///
    /// `false` if no stream could be made: the request fails.
    #[must_use]
    pub fn open(&mut self) -> bool {
        let Some(opener) = self.opener.take() else {
            return true;
        };
        let opened = (opener.0.lock())();
        match opened {
            Ok(stream) => {
                self.body_chunk_request_channel = Arc::new(Mutex::new(Some(stream)));
                true
            },
            Err(error) => {
                warn!("No channel for a request body: {error}");
                self.opener = Some(opener);
                false
            },
        }
    }

    /// Keep what was read of this body, to send it again without its writer. A body over the
    /// limit is not kept: the length that its writer declared is not trusted.
    pub fn keep(&self, bytes: &[u8]) {
        if bytes.len() <= KEPT_BODY_LIMIT {
            // A body that was kept is read only from the copy, so there is nothing to replace.
            let _ = self.kept.set(bytes.to_vec());
        }
    }

    /// The bytes that [`Self::keep`] kept.
    pub fn kept(&self) -> Option<&[u8]> {
        self.kept.get().map(Vec::as_slice)
    }

    pub fn unreadable_report(&self) -> UnreadableReport {
        self.unreadable_report
    }

    pub fn set_unreadable_report(&mut self, report: UnreadableReport) {
        self.unreadable_report = report;
    }

    /// Step 12 of <https://fetch.spec.whatwg.org/#concept-http-redirect-fetch>
    ///
    /// `false` if no channel to ask for the body again could be made: the request fails.
    #[must_use]
    pub fn extract_source(&mut self) -> bool {
        if self.kept().is_some() {
            return true;
        }
        match self.source {
            // The redirect fetch ends with a network error before it comes here.
            BodySource::Null => error!("A request body without a source cannot be sent again."),
            BodySource::Object => {
                let (chan, port) = match ipc::channel() {
                    Ok(channel) => channel,
                    Err(error) => {
                        error!("Could not ask for the request body again: {error}");
                        return false;
                    },
                };
                let mut lock = self.body_chunk_request_channel.lock();
                let Some(selfchan) = lock.as_mut() else {
                    error!(
                        "Could not re-extract the request body source because the body stream has already been closed."
                    );
                    return true;
                };
                if let Err(error) = selfchan.send(BodyChunkRequest::Extract(port)) {
                    error!(
                        "Could not re-extract the request body source because the body stream has already been closed: {error}"
                    );
                    return true;
                }
                *selfchan = chan;
            },
        }
        true
    }

    /// This is the current process shared optional sender for requesting body chunks.
    pub fn clone_stream(&self) -> Arc<Mutex<Option<IpcSender<BodyChunkRequest>>>> {
        self.body_chunk_request_channel.clone()
    }

    /// A copy with a stream end of its own: unlike a clone, [`close_stream`](Self::close_stream)
    /// on the one leaves the other open.
    pub fn detached_copy(&self) -> RequestBody {
        let stream = self.body_chunk_request_channel.lock().clone();
        RequestBody {
            body_chunk_request_channel: Arc::new(Mutex::new(stream)),
            ..self.clone()
        }
    }

    /// Clears the current process shared sender state for this "RequestBody" copy.
    ///
    /// This does not notify or mutate other deserialized "RequestBody" values in other processes.
    /// Can be called multiple times.
    pub fn close_stream(&self) {
        self.body_chunk_request_channel.lock().take();
    }

    pub fn source_is_null(&self) -> bool {
        self.source == BodySource::Null
    }

    #[expect(clippy::len_without_is_empty)]
    pub fn len(&self) -> Option<usize> {
        self.total_bytes
    }
}

trait RequestBodySize {
    fn body_length(&self) -> usize;
}

impl RequestBodySize for Option<RequestBody> {
    fn body_length(&self) -> usize {
        self.as_ref()
            .and_then(|body| body.len())
            .unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug, Deserialize, MallocSizeOf, PartialEq, Serialize)]
pub enum InsecureRequestsPolicy {
    DoNotUpgrade,
    Upgrade,
}

#[derive(Clone, Debug, Deserialize, MallocSizeOf, PartialEq, Eq, Hash, Serialize)]
pub struct UpgradeInsecureNavigations {
    pub host: String,
    pub port: u16,
}

pub trait RequestHeadersSize {
    fn total_size(&self) -> usize;
}

impl RequestHeadersSize for HeaderMap {
    fn total_size(&self) -> usize {
        self.iter()
            .map(|(name, value)| name.as_str().len() + value.len())
            .sum()
    }
}

#[derive(Clone, Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct RequestBuilder {
    pub id: RequestId,

    pub preload_id: Option<PreloadId>,

    /// <https://fetch.spec.whatwg.org/#concept-request-method>
    #[serde(
        deserialize_with = "::hyper_serde::deserialize",
        serialize_with = "::hyper_serde::serialize"
    )]
    pub method: Method,

    /// <https://fetch.spec.whatwg.org/#concept-request-url>
    pub url: UrlWithBlobClaim,

    /// <https://fetch.spec.whatwg.org/#concept-request-header-list>
    #[serde(
        deserialize_with = "::hyper_serde::deserialize",
        serialize_with = "::hyper_serde::serialize"
    )]
    pub headers: HeaderMap,

    /// <https://fetch.spec.whatwg.org/#unsafe-request-flag>
    pub unsafe_request: bool,

    /// <https://fetch.spec.whatwg.org/#concept-request-body>
    pub body: Option<RequestBody>,
    /// <https://fetch.spec.whatwg.org/#concept-request-reload-navigation-flag>
    /// A request has an associated reload-navigation flag. Unless stated otherwise, it is unset.
    pub reload_navigation: bool,
    /// <https://fetch.spec.whatwg.org/#concept-request-history-navigation-flag>
    /// A request has an associated history-navigation flag. Unless stated otherwise, it is unset.
    pub history_navigation: bool,
    /// Whether the person made this navigation with the browser itself, see
    /// <https://w3c.github.io/webappsec-fetch-metadata/#directly-user-initiated>.
    pub user_navigation: bool,

    /// <https://fetch.spec.whatwg.org/#request-service-workers-mode>
    pub service_workers_mode: ServiceWorkersMode,
    pub client: Option<RequestClient>,
    /// <https://fetch.spec.whatwg.org/#concept-request-destination>
    pub destination: Destination,
    pub synchronous: bool,
    /// Whether the sender asks the first process to say that it has passed the request on
    /// ([`crate::FetchResponseMsg::Accepted`]). Only the fetch thread sets it.
    pub wants_acceptance: bool,
    pub mode: RequestMode,

    /// <https://fetch.spec.whatwg.org/#concept-request-cache-mode>
    pub cache_mode: CacheMode,

    /// <https://fetch.spec.whatwg.org/#use-cors-preflight-flag>
    pub use_cors_preflight: bool,

    /// <https://fetch.spec.whatwg.org/#request-keepalive-flag>
    pub keep_alive: bool,

    /// <https://fetch.spec.whatwg.org/#concept-request-credentials-mode>
    pub credentials_mode: CredentialsMode,
    pub use_url_credentials: bool,

    /// <https://fetch.spec.whatwg.org/#concept-request-origin>
    pub origin: Origin,

    /// <https://fetch.spec.whatwg.org/#concept-request-policy-container>
    pub policy_container: RequestPolicyContainer,

    /// <https://fetch.spec.whatwg.org/#request-user-activation>
    pub user_activation: bool,

    /// <https://fetch.spec.whatwg.org/#concept-request-referrer>
    pub referrer: Referrer,

    /// <https://fetch.spec.whatwg.org/#concept-request-referrer-policy>
    pub referrer_policy: ReferrerPolicy,
    pub pipeline_id: Option<PipelineId>,
    pub target_webview_id: Option<WebViewId>,

    /// <https://fetch.spec.whatwg.org/#concept-request-redirect-mode>
    pub redirect_mode: RedirectMode,

    /// <https://fetch.spec.whatwg.org/#concept-request-integrity-metadata>
    pub integrity_metadata: String,

    /// <https://fetch.spec.whatwg.org/#concept-request-nonce-metadata>
    pub cryptographic_nonce_metadata: String,

    /// <https://fetch.spec.whatwg.org/#concept-request-url-list>
    pub url_list: Vec<UrlWithBlobClaim>,

    /// <https://fetch.spec.whatwg.org/#concept-request-parser-metadata>
    pub parser_metadata: ParserMetadata,

    /// <https://fetch.spec.whatwg.org/#concept-request-initiator>
    pub initiator: Initiator,
    pub response_tainting: ResponseTainting,
    /// Servo internal: if crash details are present, trigger a crash error page with these details.
    pub crash: Option<String>,
    /// Servo internal: whether this request originates from Servo internal implementation
    pub is_internal_request: InternalRequest,

    /// Servo internal: Whether the response body is potentially throttled
    pub backpressure_mode: BackpressureMode,

    /// Servo internal: why the engine made this request (reading ahead, a background refresh,
    /// or neither).
    pub purpose: RequestPurpose,
    /// Servo internal: who is told that a message of one of the request's own channels could not
    /// be read (issue #835).
    pub unreadable_report: UnreadableReport,
    pub retain_response_for_cache: bool,
}

impl RequestBuilder {
    /// <https://fetch.spec.whatwg.org/#concept-request>
    pub fn new(
        webview_id: Option<WebViewId>,
        url: UrlWithBlobClaim,
        referrer: Referrer,
    ) -> RequestBuilder {
        RequestBuilder {
            id: RequestId::default(),
            preload_id: None,
            method: Method::GET,
            url,
            headers: HeaderMap::new(),
            unsafe_request: false,
            body: None,
            reload_navigation: false,
            history_navigation: false,
            user_navigation: false,
            service_workers_mode: ServiceWorkersMode::All,
            destination: Destination::None,
            synchronous: false,
            wants_acceptance: false,
            mode: RequestMode::NoCors,
            cache_mode: CacheMode::Default,
            use_cors_preflight: false,
            keep_alive: false,
            credentials_mode: CredentialsMode::CredentialsSameOrigin,
            use_url_credentials: false,
            user_activation: false,
            origin: Origin::Client,
            client: None,
            policy_container: RequestPolicyContainer::default(),
            referrer,
            referrer_policy: ReferrerPolicy::EmptyString,
            pipeline_id: None,
            target_webview_id: webview_id,
            redirect_mode: RedirectMode::Follow,
            integrity_metadata: String::new(),
            cryptographic_nonce_metadata: String::new(),
            url_list: vec![],
            parser_metadata: ParserMetadata::Default,
            initiator: Initiator::None,
            response_tainting: ResponseTainting::Basic,
            is_internal_request: Default::default(),
            crash: None,
            backpressure_mode: BackpressureMode::Disabled,
            purpose: RequestPurpose::Normal,
            unreadable_report: UnreadableReport::default(),
            retain_response_for_cache: false,
        }
    }

    /// Servo internal: why the engine makes this request.
    pub fn purpose(mut self, purpose: RequestPurpose) -> RequestBuilder {
        self.purpose = purpose;
        self
    }

    pub fn preload_id(mut self, preload_id: PreloadId) -> RequestBuilder {
        self.preload_id = Some(preload_id);
        self
    }

    /// <https://fetch.spec.whatwg.org/#concept-request-initiator>
    pub fn initiator(mut self, initiator: Initiator) -> RequestBuilder {
        self.initiator = initiator;
        self
    }

    /// <https://fetch.spec.whatwg.org/#concept-request-method>
    pub fn method(mut self, method: Method) -> RequestBuilder {
        self.method = method;
        self
    }

    /// <https://fetch.spec.whatwg.org/#concept-request-header-list>
    pub fn headers(mut self, headers: HeaderMap) -> RequestBuilder {
        self.headers = headers;
        self
    }

    /// <https://fetch.spec.whatwg.org/#unsafe-request-flag>
    pub fn unsafe_request(mut self, unsafe_request: bool) -> RequestBuilder {
        self.unsafe_request = unsafe_request;
        self
    }

    /// <https://fetch.spec.whatwg.org/#concept-request-body>
    pub fn body(mut self, body: Option<RequestBody>) -> RequestBuilder {
        self.body = body;
        self
    }

    /// <https://fetch.spec.whatwg.org/#concept-request-destination>
    pub fn destination(mut self, destination: Destination) -> RequestBuilder {
        self.destination = destination;
        self
    }

    pub fn synchronous(mut self, synchronous: bool) -> RequestBuilder {
        self.synchronous = synchronous;
        self
    }

    pub fn mode(mut self, mode: RequestMode) -> RequestBuilder {
        self.mode = mode;
        self
    }

    /// <https://fetch.spec.whatwg.org/#use-cors-preflight-flag>
    pub fn use_cors_preflight(mut self, use_cors_preflight: bool) -> RequestBuilder {
        self.use_cors_preflight = use_cors_preflight;
        self
    }

    /// <https://fetch.spec.whatwg.org/#request-keepalive-flag>
    pub fn keep_alive(mut self, keep_alive: bool) -> RequestBuilder {
        self.keep_alive = keep_alive;
        self
    }

    /// See [`Request::user_navigation`].
    pub fn user_navigation(mut self, user_navigation: bool) -> RequestBuilder {
        self.user_navigation = user_navigation;
        self
    }

    /// <https://fetch.spec.whatwg.org/#request-user-activation>
    pub fn user_activation(mut self, user_activation: bool) -> RequestBuilder {
        self.user_activation = user_activation;
        self
    }

    /// <https://fetch.spec.whatwg.org/#concept-request-credentials-mode>
    pub fn credentials_mode(mut self, credentials_mode: CredentialsMode) -> RequestBuilder {
        self.credentials_mode = credentials_mode;
        self
    }

    pub fn use_url_credentials(mut self, use_url_credentials: bool) -> RequestBuilder {
        self.use_url_credentials = use_url_credentials;
        self
    }

    /// <https://fetch.spec.whatwg.org/#concept-request-origin>
    pub fn origin(mut self, origin: ImmutableOrigin) -> RequestBuilder {
        self.origin = Origin::Origin(origin);
        self
    }

    /// <https://fetch.spec.whatwg.org/#concept-request-referrer-policy>
    pub fn referrer_policy(mut self, referrer_policy: ReferrerPolicy) -> RequestBuilder {
        self.referrer_policy = referrer_policy;
        self
    }

    /// <https://fetch.spec.whatwg.org/#concept-request-url-list>
    pub fn url_list(mut self, url_list: Vec<UrlWithBlobClaim>) -> RequestBuilder {
        self.url_list = url_list;
        self
    }

    pub fn pipeline_id(mut self, pipeline_id: Option<PipelineId>) -> RequestBuilder {
        self.pipeline_id = pipeline_id;
        self
    }

    /// <https://fetch.spec.whatwg.org/#concept-request-redirect-mode>
    pub fn redirect_mode(mut self, redirect_mode: RedirectMode) -> RequestBuilder {
        self.redirect_mode = redirect_mode;
        self
    }

    /// <https://fetch.spec.whatwg.org/#concept-request-integrity-metadata>
    pub fn integrity_metadata(mut self, integrity_metadata: String) -> RequestBuilder {
        self.integrity_metadata = integrity_metadata;
        self
    }

    /// <https://fetch.spec.whatwg.org/#concept-request-nonce-metadata>
    pub fn cryptographic_nonce_metadata(mut self, nonce_metadata: String) -> RequestBuilder {
        self.cryptographic_nonce_metadata = nonce_metadata;
        self
    }

    /// <https://fetch.spec.whatwg.org/#concept-request-parser-metadata>
    pub fn parser_metadata(mut self, parser_metadata: ParserMetadata) -> RequestBuilder {
        self.parser_metadata = parser_metadata;
        self
    }

    pub fn response_tainting(mut self, response_tainting: ResponseTainting) -> RequestBuilder {
        self.response_tainting = response_tainting;
        self
    }

    pub fn crash(mut self, crash: Option<String>) -> Self {
        self.crash = crash;
        self
    }

    /// <https://fetch.spec.whatwg.org/#concept-request-policy-container>
    pub fn policy_container(mut self, policy_container: Arc<PolicyContainer>) -> RequestBuilder {
        self.policy_container = RequestPolicyContainer::PolicyContainer(policy_container);
        self
    }

    /// <https://fetch.spec.whatwg.org/#concept-request-client>
    pub fn client(mut self, client: RequestClient) -> RequestBuilder {
        self.client = Some(client);
        self
    }

    /// <https://fetch.spec.whatwg.org/#request-service-workers-mode>
    pub fn service_workers_mode(
        mut self,
        service_workers_mode: ServiceWorkersMode,
    ) -> RequestBuilder {
        self.service_workers_mode = service_workers_mode;
        self
    }

    /// <https://fetch.spec.whatwg.org/#concept-request-cache-mode>
    pub fn cache_mode(mut self, cache_mode: CacheMode) -> RequestBuilder {
        self.cache_mode = cache_mode;
        self
    }

    pub fn is_internal_request(mut self, is_internal_request: InternalRequest) -> RequestBuilder {
        self.is_internal_request = is_internal_request;
        self
    }

    pub fn backpressure_mode(mut self, backpressure_mode: BackpressureMode) -> RequestBuilder {
        self.backpressure_mode = backpressure_mode;
        self
    }

    pub fn build(self) -> Request {
        let mut request = Request::new(
            self.id,
            self.url.clone(),
            Some(self.origin),
            self.referrer,
            self.pipeline_id,
            self.target_webview_id,
        );
        request.preload_id = self.preload_id;
        request.initiator = self.initiator;
        request.method = self.method;
        request.headers = self.headers;
        request.unsafe_request = self.unsafe_request;
        request.body = self.body;
        request.reload_navigation = self.reload_navigation;
        request.history_navigation = self.history_navigation;
        request.user_navigation = self.user_navigation;
        request.service_workers_mode = self.service_workers_mode;
        request.destination = self.destination;
        request.synchronous = self.synchronous;
        request.mode = self.mode;
        request.use_cors_preflight = self.use_cors_preflight;
        request.keep_alive = self.keep_alive;
        request.credentials_mode = self.credentials_mode;
        request.use_url_credentials = self.use_url_credentials;
        request.cache_mode = self.cache_mode;
        request.referrer_policy = self.referrer_policy;
        request.redirect_mode = self.redirect_mode;
        let mut url_list = self.url_list;
        if url_list.is_empty() {
            url_list.push(self.url);
        }
        request.redirect_count = url_list.len() as u32 - 1;
        request.url_list = url_list;
        request.integrity_metadata = self.integrity_metadata;
        request.cryptographic_nonce_metadata = self.cryptographic_nonce_metadata;
        request.parser_metadata = self.parser_metadata;
        request.response_tainting = self.response_tainting;
        request.crash = self.crash;
        request.client = self.client;
        request.user_activation = self.user_activation;
        request.policy_container = self.policy_container;
        request.is_internal_request = self.is_internal_request;
        request.backpressure_mode = self.backpressure_mode;
        request.purpose = self.purpose;
        request.unreadable_report = self.unreadable_report;
        request
    }

    /// The body length for a keep-alive request. Is 0 if this request is not keep-alive
    pub fn keep_alive_body_length(&self) -> u64 {
        assert!(self.keep_alive);
        self.body.body_length() as u64
    }
}

/// A [Request](https://fetch.spec.whatwg.org/#concept-request) as defined by
/// the Fetch spec.
#[derive(Clone, MallocSizeOf)]
pub struct Request {
    /// The unique id of this request so that the task that triggered it can route
    /// messages to the correct listeners. This is a UUID that is generated when a request
    /// is being built.
    pub id: RequestId,
    pub preload_id: Option<PreloadId>,
    /// <https://fetch.spec.whatwg.org/#concept-request-method>
    pub method: Method,
    /// <https://fetch.spec.whatwg.org/#local-urls-only-flag>
    pub local_urls_only: bool,
    /// <https://fetch.spec.whatwg.org/#concept-request-header-list>
    pub headers: HeaderMap,
    /// <https://fetch.spec.whatwg.org/#unsafe-request-flag>
    pub unsafe_request: bool,
    /// <https://fetch.spec.whatwg.org/#concept-request-body>
    pub body: Option<RequestBody>,
    /// <https://fetch.spec.whatwg.org/#concept-request-reload-navigation-flag>
    /// A request has an associated reload-navigation flag. Unless stated otherwise, it is unset.
    pub reload_navigation: bool,
    /// <https://fetch.spec.whatwg.org/#concept-request-history-navigation-flag>
    /// A request has an associated history-navigation flag. Unless stated otherwise, it is unset.
    pub history_navigation: bool,
    /// Whether the person made this navigation with the browser itself, see
    /// <https://w3c.github.io/webappsec-fetch-metadata/#directly-user-initiated>.
    pub user_navigation: bool,
    /// <https://fetch.spec.whatwg.org/#concept-request-client>
    pub client: Option<RequestClient>,
    /// <https://fetch.spec.whatwg.org/#concept-request-window>
    pub traversable_for_user_prompts: TraversableForUserPrompts,
    pub target_webview_id: Option<WebViewId>,
    /// <https://fetch.spec.whatwg.org/#request-keepalive-flag>
    pub keep_alive: bool,
    /// <https://fetch.spec.whatwg.org/#request-service-workers-mode>
    pub service_workers_mode: ServiceWorkersMode,
    /// <https://fetch.spec.whatwg.org/#concept-request-initiator>
    pub initiator: Initiator,
    /// <https://fetch.spec.whatwg.org/#concept-request-destination>
    pub destination: Destination,
    // TODO: priority object
    /// <https://fetch.spec.whatwg.org/#concept-request-origin>
    pub origin: Origin,
    /// <https://fetch.spec.whatwg.org/#concept-request-referrer>
    pub referrer: Referrer,
    /// <https://fetch.spec.whatwg.org/#concept-request-referrer-policy>
    pub referrer_policy: ReferrerPolicy,
    pub pipeline_id: Option<PipelineId>,
    /// <https://fetch.spec.whatwg.org/#synchronous-flag>
    pub synchronous: bool,
    /// <https://fetch.spec.whatwg.org/#concept-request-mode>
    pub mode: RequestMode,
    /// <https://fetch.spec.whatwg.org/#use-cors-preflight-flag>
    pub use_cors_preflight: bool,
    /// <https://fetch.spec.whatwg.org/#concept-request-credentials-mode>
    pub credentials_mode: CredentialsMode,
    /// <https://fetch.spec.whatwg.org/#concept-request-use-url-credentials-flag>
    pub use_url_credentials: bool,
    /// <https://fetch.spec.whatwg.org/#concept-request-cache-mode>
    pub cache_mode: CacheMode,
    /// <https://fetch.spec.whatwg.org/#concept-request-redirect-mode>
    pub redirect_mode: RedirectMode,
    /// <https://fetch.spec.whatwg.org/#concept-request-integrity-metadata>
    pub integrity_metadata: String,
    /// <https://fetch.spec.whatwg.org/#concept-request-nonce-metadata>
    pub cryptographic_nonce_metadata: String,
    /// <https://fetch.spec.whatwg.org/#concept-request-url-list>
    pub url_list: Vec<UrlWithBlobClaim>,
    /// <https://fetch.spec.whatwg.org/#concept-request-redirect-count>
    pub redirect_count: u32,
    /// <https://fetch.spec.whatwg.org/#concept-request-response-tainting>
    pub response_tainting: ResponseTainting,
    /// <https://fetch.spec.whatwg.org/#concept-request-parser-metadata>
    pub parser_metadata: ParserMetadata,
    /// <https://fetch.spec.whatwg.org/#concept-request-policy-container>
    pub policy_container: RequestPolicyContainer,
    /// <https://fetch.spec.whatwg.org/#request-user-activation>
    pub user_activation: bool,
    /// Servo internal: if crash details are present, trigger a crash error page with these details.
    pub crash: Option<String>,
    /// Servo internal: whether this request originates from Servo internal implementation
    pub is_internal_request: InternalRequest,
    /// Servo internal: Whether the response body is potentially throttled
    pub backpressure_mode: BackpressureMode,
    /// Servo internal: why the engine made this request (reading ahead, a background refresh,
    /// or neither). The embedder is told in `WebResourceRequest`.
    pub purpose: RequestPurpose,
    /// Servo internal: who is told that a message of one of the request's own channels could not
    /// be read (issue #835).
    pub unreadable_report: UnreadableReport,
    /// Servo internal: the names of the headers that fetch added by itself, as the page had not
    /// set them. They are not the page's, so CORS does not judge them.
    #[ignore_malloc_size_of = "Standard names, which own no memory"]
    pub headers_added_by_fetch: Vec<HeaderName>,
}

impl Request {
    pub fn new(
        id: RequestId,
        url: UrlWithBlobClaim,
        origin: Option<Origin>,
        referrer: Referrer,
        pipeline_id: Option<PipelineId>,
        webview_id: Option<WebViewId>,
    ) -> Request {
        Request {
            id,
            preload_id: None,
            method: Method::GET,
            local_urls_only: false,
            headers: HeaderMap::new(),
            unsafe_request: false,
            body: None,
            reload_navigation: false,
            history_navigation: false,
            user_navigation: false,
            client: None,
            traversable_for_user_prompts: TraversableForUserPrompts::Client,
            keep_alive: false,
            service_workers_mode: ServiceWorkersMode::All,
            initiator: Initiator::None,
            destination: Destination::None,
            origin: origin.unwrap_or(Origin::Client),
            referrer,
            referrer_policy: ReferrerPolicy::EmptyString,
            pipeline_id,
            target_webview_id: webview_id,
            synchronous: false,
            mode: RequestMode::NoCors,
            use_cors_preflight: false,
            credentials_mode: CredentialsMode::CredentialsSameOrigin,
            use_url_credentials: false,
            user_activation: false,
            cache_mode: CacheMode::Default,
            redirect_mode: RedirectMode::Follow,
            integrity_metadata: String::new(),
            cryptographic_nonce_metadata: String::new(),
            url_list: vec![url],
            parser_metadata: ParserMetadata::Default,
            redirect_count: 0,
            response_tainting: ResponseTainting::Basic,
            policy_container: RequestPolicyContainer::Client,
            is_internal_request: Default::default(),
            crash: None,
            backpressure_mode: BackpressureMode::Disabled,
            purpose: RequestPurpose::Normal,
            unreadable_report: UnreadableReport::default(),
            headers_added_by_fetch: Vec::new(),
        }
    }

    /// The [CORS-unsafe request-header names] of the headers that the page set. `Accept` and
    /// `Accept-Language` of fetch's own do not count towards the 1,024 bytes, as the web platform
    /// tests have it.
    ///
    /// [CORS-unsafe request-header names]: https://fetch.spec.whatwg.org/#cors-unsafe-request-header-names
    pub fn cors_unsafe_header_names(&self) -> Vec<HeaderName> {
        let mut headers = self.headers.clone();
        for name in &self.headers_added_by_fetch {
            headers.remove(name);
        }
        get_cors_unsafe_header_names(&headers)
    }

    /// <https://fetch.spec.whatwg.org/#concept-request-url>
    pub fn url(&self) -> ServoUrl {
        self.url_list.first().unwrap().url()
    }

    pub fn url_with_blob_claim(&self) -> UrlWithBlobClaim {
        self.url_list.first().unwrap().clone()
    }

    pub fn original_url(&self) -> ServoUrl {
        match self.mode {
            RequestMode::WebSocket {
                protocols: _,
                ref original_url,
            } => original_url.clone(),
            _ => self.url(),
        }
    }

    /// <https://fetch.spec.whatwg.org/#concept-request-current-url>
    pub fn current_url(&self) -> ServoUrl {
        self.current_url_with_blob_claim().url()
    }

    /// <https://fetch.spec.whatwg.org/#concept-request-current-url>
    pub fn current_url_with_blob_claim(&self) -> UrlWithBlobClaim {
        self.url_list.last().unwrap().clone()
    }

    /// <https://fetch.spec.whatwg.org/#concept-request-current-url>
    pub fn current_url_mut(&mut self) -> &mut ServoUrl {
        self.url_list.last_mut().unwrap()
    }

    /// <https://fetch.spec.whatwg.org/#navigation-request>
    pub fn is_navigation_request(&self) -> bool {
        matches!(
            self.destination,
            Destination::Document |
                Destination::Embed |
                Destination::Frame |
                Destination::IFrame |
                Destination::Object
        )
    }

    /// <https://fetch.spec.whatwg.org/#subresource-request>
    pub fn is_subresource_request(&self) -> bool {
        matches!(
            self.destination,
            Destination::Audio |
                Destination::AudioWorklet |
                Destination::Font |
                Destination::Image |
                Destination::Json |
                Destination::Manifest |
                Destination::PaintWorklet |
                Destination::Script |
                Destination::Style |
                Destination::Text |
                Destination::Track |
                Destination::Video |
                Destination::Xslt |
                Destination::None
        )
    }

    pub fn timing_type(&self) -> ResourceTimingType {
        if self.is_navigation_request() {
            ResourceTimingType::Navigation
        } else {
            ResourceTimingType::Resource
        }
    }

    /// <https://fetch.spec.whatwg.org/#populate-request-from-client>
    pub fn populate_request_from_client(&mut self) {
        // Step 1. If request’s traversable for user prompts is "client":
        if self.traversable_for_user_prompts == TraversableForUserPrompts::Client {
            // Step 1.1. Set request’s traversable for user prompts to "no-traversable".
            self.traversable_for_user_prompts = TraversableForUserPrompts::NoTraversable;
            // Step 1.2. If request’s client is non-null:
            if self.client.is_some() {
                // Step 1.2.1. Let global be request’s client’s global object.
                // TODO
                // Step 1.2.2. If global is a Window object and global’s navigable is not null,
                // then set request’s traversable for user prompts to global’s navigable’s traversable navigable.
                self.traversable_for_user_prompts =
                    TraversableForUserPrompts::TraversableNavigable(Default::default());
            }
        }
        // Step 2. If request’s origin is "client":
        if self.origin == Origin::Client {
            let Some(client) = self.client.as_ref() else {
                // Step 2.1. Assert: request’s client is non-null.
                unreachable!();
            };
            // Step 2.2. Set request’s origin to request’s client’s origin.
            self.origin = client.origin.clone();
        }
        // Step 3. If request’s policy container is "client":
        if matches!(self.policy_container, RequestPolicyContainer::Client) {
            // Step 3.1. If request’s client is non-null, then set request’s
            // policy container to a clone of request’s client’s policy container. [HTML]
            if let Some(client) = self.client.as_ref() {
                self.policy_container =
                    RequestPolicyContainer::PolicyContainer(client.policy_container.clone());
            } else {
                // Step 3.2. Otherwise, set request’s policy container to a new policy container.
                self.policy_container =
                    RequestPolicyContainer::PolicyContainer(Arc::new(PolicyContainer::default()));
            }
        }
    }

    /// The body length for a keep-alive request. Is 0 if this request is not keep-alive
    pub fn keep_alive_body_length(&self) -> u64 {
        assert!(self.keep_alive);
        self.body.body_length() as u64
    }

    /// <https://fetch.spec.whatwg.org/#total-request-length>
    pub fn total_request_length(&self) -> usize {
        // Step 1. Let totalRequestLength be the length of request’s URL, serialized with exclude fragment set to true.
        let mut total_request_length = self.url()[..Position::AfterQuery].len();
        // Step 2. Increment totalRequestLength by the length of request’s referrer, serialized.
        total_request_length += self
            .referrer
            .to_url()
            .map(|url| url.as_str().len())
            .unwrap_or_default();
        // Step 3. For each (name, value) of request’s header list, increment totalRequestLength
        // by name’s length + value’s length.
        total_request_length += self.headers.total_size();
        // Step 4. Increment totalRequestLength by request’s body’s length.
        total_request_length += self.body.body_length();
        // Step 5. Return totalRequestLength.
        total_request_length
    }

    /// <https://fetch.spec.whatwg.org/#concept-request-tainted-origin>
    pub fn redirect_taint_for_request(&self) -> RedirectTaint {
        // Step 1. Assert: request’s origin is not "client".
        let Origin::Origin(request_origin) = &self.origin else {
            unreachable!("origin cannot be \"client\" at this point in time");
        };

        // Step 2. Let lastURL be null.
        let mut last_url = None;

        // Step 3. Let taint be "same-origin".
        let mut taint = RedirectTaint::SameOrigin;

        // Step 4. For each url of request’s URL list:
        for url in &self.url_list {
            // Step 4.1 If lastURL is null, then set lastURL to url and continue.
            let Some(last_url) = &mut last_url else {
                last_url = Some(url);
                continue;
            };

            // Step 4.2. If url’s origin is not same site with lastURL’s origin and
            // request’s origin is not same site with lastURL’s origin, then return "cross-site".
            if !is_same_site(&url.origin(), &last_url.origin()) &&
                !is_same_site(request_origin, &last_url.origin())
            {
                return RedirectTaint::CrossSite;
            }

            // Step 4.3. If url’s origin is not same origin with lastURL’s origin
            // and request’s origin is not same origin with lastURL’s origin, then set taint to "same-site".
            if url.origin() != last_url.origin() && *request_origin != last_url.origin() {
                taint = RedirectTaint::SameSite;
            }

            // Step 4.4 Set lastURL to url.
            *last_url = url;
        }

        // Step 5. Return taint.
        taint
    }
}

impl Referrer {
    pub fn to_url(&self) -> Option<&ServoUrl> {
        match *self {
            Referrer::NoReferrer => None,
            Referrer::Client(ref url) => Some(url),
            Referrer::ReferrerUrl(ref url) => Some(url),
        }
    }
}

// https://fetch.spec.whatwg.org/#cors-unsafe-request-header-byte
// TODO: values in the control-code range are being quietly stripped out by
// HeaderMap and never reach this function to be loudly rejected!
fn is_cors_unsafe_request_header_byte(value: &u8) -> bool {
    matches!(value,
        0x00..=0x08 |
        0x0A..=0x1F |
        0x22 |
        0x28 |
        0x29 |
        0x3A |
        0x3C |
        0x3E |
        0x3F |
        0x40 |
        0x5B |
        0x5C |
        0x5D |
        0x7B |
        0x7D |
        0x7F
    )
}

// https://fetch.spec.whatwg.org/#cors-safelisted-request-header
// subclause `accept`
fn is_cors_safelisted_request_accept(value: &[u8]) -> bool {
    !(value.iter().any(is_cors_unsafe_request_header_byte))
}

// https://fetch.spec.whatwg.org/#cors-safelisted-request-header
// subclauses `accept-language`, `content-language`
fn is_cors_safelisted_language(value: &[u8]) -> bool {
    value.iter().all(|&x| {
        matches!(x,
            0x30..=0x39 |
            0x41..=0x5A |
            0x61..=0x7A |
            0x20 |
            0x2A |
            0x2C |
            0x2D |
            0x2E |
            0x3B |
            0x3D
        )
    })
}

// https://fetch.spec.whatwg.org/#cors-safelisted-request-header
// subclause `content-type`
pub fn is_cors_safelisted_request_content_type(value: &[u8]) -> bool {
    // step 1
    if value.iter().any(is_cors_unsafe_request_header_byte) {
        return false;
    }
    // step 2: parse the isomorphic decoding of the value, as the MIME type standard says.
    // A parameter that the parser cannot read is left out, and the type is kept.
    let value_string: String = value.iter().copied().map(char::from).collect();
    match value_string.parse::<Mime>() {
        Err(_) => false, // step 3
        Ok(value_mime) => matches!(
            (value_mime.type_.as_str(), value_mime.subtype.as_str()),
            ("application", "x-www-form-urlencoded") |
                ("multipart", "form-data") |
                ("text", "plain")
        ), // step 4
    }
}

// TODO: "DPR", "Downlink", "Save-Data", "Viewport-Width", "Width":
// ... once parsed, the value should not be failure.
// https://fetch.spec.whatwg.org/#cors-safelisted-request-header
pub fn is_cors_safelisted_request_header<N: AsRef<str>, V: AsRef<[u8]>>(
    name: &N,
    value: &V,
) -> bool {
    let name: &str = name.as_ref();
    let value: &[u8] = value.as_ref();
    if value.len() > 128 {
        return false;
    }
    match name {
        "accept" => is_cors_safelisted_request_accept(value),
        "accept-language" | "content-language" => is_cors_safelisted_language(value),
        "content-type" => is_cors_safelisted_request_content_type(value),
        "range" => is_cors_safelisted_request_range(value),
        _ => false,
    }
}

pub fn is_cors_safelisted_request_range(value: &[u8]) -> bool {
    if let Ok(value_str) = std::str::from_utf8(value) {
        return validate_range_header(value_str);
    }
    false
}

fn validate_range_header(value: &str) -> bool {
    let trimmed = value.trim();
    if !trimmed.starts_with("bytes=") {
        return false;
    }

    if let Some(range) = trimmed.strip_prefix("bytes=") {
        let mut parts = range.split('-');
        let start = parts.next();
        let end = parts.next();

        if let Some(start) = start &&
            let Ok(start_num) = start.parse::<u64>()
        {
            return match end {
                Some(e) if !e.is_empty() => {
                    e.parse::<u64>().is_ok_and(|end_num| start_num <= end_num)
                },
                _ => true,
            };
        }
    }
    false
}

/// <https://fetch.spec.whatwg.org/#cors-safelisted-method>
pub fn is_cors_safelisted_method(method: &Method) -> bool {
    matches!(*method, Method::GET | Method::HEAD | Method::POST)
}

/// <https://fetch.spec.whatwg.org/#cors-non-wildcard-request-header-name>
pub fn is_cors_non_wildcard_request_header_name(name: &HeaderName) -> bool {
    name == AUTHORIZATION
}

/// <https://fetch.spec.whatwg.org/#cors-unsafe-request-header-names>
pub fn get_cors_unsafe_header_names(headers: &HeaderMap) -> Vec<HeaderName> {
    // Step 1
    let mut unsafe_names: Vec<&HeaderName> = vec![];
    // Step 2
    let mut potentillay_unsafe_names: Vec<&HeaderName> = vec![];
    // Step 3
    let mut safelist_value_size = 0;

    // Step 4
    for (name, value) in headers.iter() {
        if !is_cors_safelisted_request_header(&name, &value) {
            unsafe_names.push(name);
        } else {
            potentillay_unsafe_names.push(name);
            safelist_value_size += value.as_ref().len();
        }
    }

    // Step 5
    if safelist_value_size > 1024 {
        unsafe_names.extend_from_slice(&potentillay_unsafe_names);
    }

    // Step 6
    convert_header_names_to_sorted_lowercase_set(unsafe_names)
}

/// <https://fetch.spec.whatwg.org/#ref-for-convert-header-names-to-a-sorted-lowercase-set>
pub fn convert_header_names_to_sorted_lowercase_set(
    mut header_names: Vec<&HeaderName>,
) -> Vec<HeaderName> {
    // HeaderName does not implement the needed traits to use a BTreeSet
    // So sort the Vec, then dedup
    header_names.sort_by(|a, b| a.as_str().partial_cmp(b.as_str()).unwrap());
    header_names.dedup();
    header_names.into_iter().cloned().collect()
}

/// The most of a body's bytes that one [`BodyChunkResponse::Chunk`] holds in one process, where
/// the bytes travel inside the message. A chunk is sent on the router thread, and in one process
/// the same thread reads it: a message that does not fit into the pipe's buffer (about 64 KiB)
/// would wait for ever for its own reader.
const INLINE_CHUNK_LIMIT: usize = 32 * 1024;

/// The most that one [`BodyChunkResponse::Chunk`] of a streamed body (one without a source) may
/// hold. The network refuses a larger one, so the writer cuts what the page gives it into pieces
/// (issue #2845).
pub const BODY_PIECE_LIMIT: usize = 256 * 1024;

/// The next piece of a streamed body, of `data` after the `sent` bytes that went before: at most
/// [`BODY_PIECE_LIMIT`] bytes, and in one process at most what [`next_body_chunk`] gives.
pub fn next_body_piece(data: &[u8], sent: &mut usize) -> GenericSharedMemory {
    let limit = if use_ipc() {
        BODY_PIECE_LIMIT
    } else {
        INLINE_CHUNK_LIMIT
    };
    let start = *sent;
    *sent = data.len().min(start + limit);
    GenericSharedMemory::from_bytes(&data[start..*sent])
}

/// The next chunk of a body whose bytes are all at hand, after the `sent` bytes that went before.
/// Call it once for each [`BodyChunkRequest::Chunk`], so that one chunk at most waits to be read.
pub fn next_body_chunk(data: &GenericSharedMemory, sent: &mut usize) -> GenericSharedMemory {
    let start = *sent;
    // In several processes the message holds only the handle of the shared memory.
    *sent = if use_ipc() {
        data.len()
    } else {
        data.len().min(start + INLINE_CHUNK_LIMIT)
    };
    if *sent - start == data.len() {
        data.clone()
    } else {
        GenericSharedMemory::from_bytes(&data[start..*sent])
    }
}

/// Send a piece of a request's body to the network. A piece for which no shared memory can be
/// made is not sent: the network is told that the body has failed, and the request ends in a
/// network error.
///
/// `false` if the piece was not sent.
pub fn send_body_chunk(sender: &IpcSender<BodyChunkResponse>, chunk: GenericSharedMemory) -> bool {
    let Err(error) = sender.send(BodyChunkResponse::Chunk(chunk)) else {
        return true;
    };
    warn!("A piece of a request body is not sent: {error}");
    // Holds no shared memory. It fails too if the network no longer listens.
    let _ = sender.send(BodyChunkResponse::Error);
    false
}

/// From this length on, a body that was sent stays as the shared memory it was sent in: see
/// [`BodyBytes::share`].
pub const SHARED_BODY_FROM: usize = 1024 * 1024;

/// The bytes of a request body that is in memory, kept so that it can be sent.
pub enum BodyBytes {
    Plain(Arc<Vec<u8>>),
    Shared(GenericSharedMemory),
}

impl BodyBytes {
    pub fn new(bytes: Vec<u8>) -> Self {
        BodyBytes::Plain(Arc::new(bytes))
    }

    /// The bytes, to send them. In one process they are the same bytes, not a copy. In several
    /// processes the shared memory is a copy, so a body of [`SHARED_BODY_FROM`] bytes or more
    /// is from then on kept there and nowhere else, and a later send shares it. A smaller one
    /// is not: shared memory holds a descriptor, as long as somebody may send the body again
    /// (issue #2590).
    pub fn share(&mut self) -> GenericSharedMemory {
        match self {
            BodyBytes::Shared(memory) => memory.clone(),
            BodyBytes::Plain(bytes) => {
                let memory = GenericSharedMemory::from_arc_vec(bytes.clone());
                if bytes.len() >= SHARED_BODY_FROM {
                    *self = BodyBytes::Shared(memory.clone());
                }
                memory
            },
        }
    }
}

/// A body of `content`, from [`RequestBody::on_demand`].
pub fn request_body_on_demand_with_content(content: String) -> RequestBody {
    let content = content.into_bytes();
    let content_len = content.len();

    RequestBody::on_demand(BodySource::Object, Some(content_len), move || {
        let (chunk_request_sender, chunk_request_receiver) = ipc::channel()?;
        let content_bytes = GenericSharedMemory::from_bytes(&content);
        let mut reader = None;
        let mut sent = 0;
        ROUTER.add_typed_route(
            chunk_request_receiver,
            Box::new(move |message| match message.unwrap() {
                BodyChunkRequest::Connect(sender) => {
                    reader = Some(sender);
                    sent = 0;
                },
                BodyChunkRequest::Chunk => {
                    let Some(sender) = reader.as_ref() else {
                        return;
                    };
                    if sent < content_bytes.len() {
                        let chunk = next_body_chunk(&content_bytes, &mut sent);
                        send_body_chunk(sender, chunk);
                    } else {
                        let _ = sender.send(BodyChunkResponse::Done);
                        reader = None;
                    }
                },
                BodyChunkRequest::Extract(_) => {},
                BodyChunkRequest::End => reader = None,
            }),
        );
        Ok(chunk_request_sender)
    })
}

/// [`request_body_on_demand_with_content`] with its stream made now, for a request that does not
/// pass through the fetch thread.
pub fn create_request_body_with_content(content: String) -> Option<RequestBody> {
    let mut body = request_body_on_demand_with_content(content);
    body.open().then_some(body)
}

#[cfg(test)]
mod kept_body_tests {
    use std::time::Duration;

    use ipc_channel::ipc;

    use super::{
        BodyBytes, BodyChunkRequest, BodyChunkResponse, BodySource, KEPT_BODY_LIMIT, RequestBody,
        SHARED_BODY_FROM, create_request_body_with_content,
    };

    #[test]
    fn in_one_process_the_bytes_of_a_body_are_not_copied_to_send_them() {
        let bytes = vec![7; SHARED_BODY_FROM];
        let first = bytes.as_ptr();
        let mut body = BodyBytes::new(bytes);
        assert_eq!(body.share().as_ptr(), first);
        assert_eq!(body.share().as_ptr(), first);
    }

    #[test]
    fn a_large_body_of_content_comes_one_small_chunk_for_each_request() {
        let content: String = (0..20_000).map(|number| format!("{number:07};")).collect();
        let body = create_request_body_with_content(content.clone()).expect("a body");
        let (writer, reader) = ipc::channel().unwrap();
        let requester = body.clone_stream();
        let ask = |request| {
            requester
                .lock()
                .as_mut()
                .expect("an open stream")
                .send(request)
                .expect("the body listens");
        };
        ask(BodyChunkRequest::Connect(writer));
        let mut got = Vec::new();
        loop {
            ask(BodyChunkRequest::Chunk);
            match reader.try_recv_timeout(Duration::from_secs(20)) {
                Ok(BodyChunkResponse::Chunk(chunk)) => {
                    assert!(chunk.len() <= 32 * 1024, "{} bytes", chunk.len());
                    got.extend_from_slice(&chunk);
                },
                Ok(BodyChunkResponse::Done) => break,
                other => panic!("{other:?} after {} bytes", got.len()),
            }
            // Nothing comes that was not asked for.
            assert!(reader.try_recv_timeout(Duration::from_millis(10)).is_err());
        }
        assert_eq!(got, content.as_bytes());
    }

    #[test]
    fn keep_takes_a_body_of_64_kib_and_not_one_byte_more() {
        // Written out, so that a change of the constant is seen too.
        for (length, is_kept) in [(64 * 1024, true), (64 * 1024 + 1, false)] {
            let (writer, _reader) = ipc::channel().unwrap();
            let body = RequestBody::new(writer, BodySource::Object, Some(length));
            body.keep(&vec![0; length]);
            assert_eq!(
                body.kept().map(<[u8]>::len),
                is_kept.then_some(length),
                "{length} bytes"
            );
        }
    }

    #[test]
    fn a_kept_body_over_the_limit_is_not_kept_when_read_from_a_message() {
        for (length, is_kept) in [(KEPT_BODY_LIMIT, true), (KEPT_BODY_LIMIT + 1, false)] {
            let (writer, _reader) = ipc::channel().unwrap();
            let body = RequestBody::new(writer, BodySource::Object, Some(length));
            // Not through `keep`, which a process that was taken over need not call.
            body.kept.set(vec![0; length]).unwrap();
            let (sender, receiver) = ipc::channel::<RequestBody>().unwrap();
            // Sent from another thread: a long message can be more than the channel buffers.
            let sending = std::thread::spawn(move || sender.send(body).unwrap());
            let read = receiver.recv().unwrap();
            sending.join().unwrap();
            assert_eq!(read.kept().is_some(), is_kept, "{length} bytes");
        }
    }
}
