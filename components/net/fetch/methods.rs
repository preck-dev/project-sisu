/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use std::{io, mem, str};

use base64::Engine as _;
use base64::engine::general_purpose;
use bytes::Bytes;
use content_security_policy as csp;
use embedder_traits::resources::{self, Resource};
use headers::{AccessControlExposeHeaders, ContentType, HeaderMapExt};
use http::header::{self, HeaderMap, HeaderName, RANGE};
use http::{HeaderValue, Method, StatusCode};
use ipc_channel::ipc;
use log::{debug, trace, warn};
use malloc_size_of_derive::MallocSizeOf;
use mime::{self, Mime};
use net_traits::fetch::headers::{determine_nosniff, extract_mime_type_as_mime};
use net_traits::filemanager_thread::FileTokenCheck;
use net_traits::http_status::HttpStatus;
use net_traits::policy_container::{PolicyContainer, csp_lists_by_self_origin};
use net_traits::request::{
    BodyChunkRequest, BodyChunkResponse, CredentialsMode, Destination, Initiator,
    InsecureRequestsPolicy, InternalRequest, Origin, ParserMetadata, RedirectMode, Referrer,
    Request, RequestBody, RequestId, RequestMode, ResponseTainting, UpgradeInsecureNavigations,
    is_cors_safelisted_method,
};
use net_traits::response::{Response, ResponseBody, ResponseType, TerminationReason};
use net_traits::{
    FetchTaskTarget, NetworkError, ReferrerPolicy, ResourceAttribute, ResourceFetchTiming,
    ResourceFetchTimingContainer, ResourceTimeValue, ResourceTimingType, WebSocketDomAction,
    WebSocketNetworkEvent, set_default_accept_language,
};
use parking_lot::Mutex;
use profile_traits::generic_callback::GenericCallback as ProfileGenericCallback;
use rustc_hash::{FxHashMap, FxHashSet};
use rustls_pki_types::CertificateDer;
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::CallbackSetter;
use servo_base::id::PipelineId;
use servo_config::pref;
use servo_url::{Host, ImmutableOrigin, ServoUrl};
use tokio::sync::futures::OwnedNotified;
use tokio::sync::mpsc::{UnboundedReceiver as TokioReceiver, UnboundedSender as TokioSender};
use tokio::sync::{Mutex as TokioMutex, Notify, Semaphore, watch};

use crate::async_runtime::spawn_task;
use crate::clearings::Moment;
use crate::connector::CACertificates;
#[cfg(feature = "devtools")]
use crate::devtools::{DevtoolsBodyBuffer, body_for_devtools};
use crate::devtools::{
    send_early_httprequest_to_devtools, send_response_to_devtools, send_security_info_to_devtools,
};
use crate::fetch::fetch_params::{
    ConsumePreloadedResources, FetchParams, SharedPreloadedResources,
};
use crate::filemanager_thread::FileManager;
use crate::hsts::is_host_preloaded;
use crate::http_loader::{
    BackpressureGuard, HttpState, determine_requests_referrer, http_fetch, network_partition,
    set_default_accept, wait_for_the_note,
};
use crate::protocols::{ProtocolRegistry, is_url_potentially_trustworthy};
use crate::request_interceptor::RequestInterceptor;
use crate::subresource_integrity::is_response_integrity_valid;

pub type Target<'a> = &'a mut (dyn FetchTaskTarget + Send);

#[derive(Clone)]
pub enum Data {
    Payload(bytes::Bytes, Option<BackpressureGuard>),
    ContentLength(usize),
    Done,
    Cancelled,
    Error(NetworkError),
}

pub struct WebSocketChannel {
    pub sender: ProfileGenericCallback<WebSocketNetworkEvent>,
    pub receiver: Option<CallbackSetter<WebSocketDomAction>>,
}

impl WebSocketChannel {
    pub fn new(
        sender: ProfileGenericCallback<WebSocketNetworkEvent>,
        receiver: Option<CallbackSetter<WebSocketDomAction>>,
    ) -> Self {
        Self { sender, receiver }
    }
}

/// Used to keep track of keep-alive requests
#[derive(Clone, Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct InFlightKeepAliveRecord {
    pub(crate) request_id: RequestId,
    /// Used to keep track of size of keep-alive requests.
    pub(crate) keep_alive_body_length: u64,
}

/// The record of a `keepalive` request that is under way. To drop it is to set the done flag
/// (<https://fetch.spec.whatwg.org/#done-flag>): the record goes.
pub(crate) struct TrackedKeepAlive {
    records: SharedInflightKeepAliveRecords,
    page: PipelineId,
    request_id: RequestId,
    length: u64,
}

impl Drop for TrackedKeepAlive {
    fn drop(&mut self) {
        self.records
            .lock()
            .done(self.page, self.request_id, self.length);
    }
}

/// Steps 15.1 and 15.2 of <https://fetch.spec.whatwg.org/#concept-fetch>: append a record of a
/// `keepalive` request to the fetch group of its page. The standard does this for subresource
/// requests only. Here it is every such request with a page, so that none is left out of the
/// 64 KiB, or goes on without a time limit after its page: a split browser's first process does
/// not say what kind a request is that follows a redirect.
pub(crate) fn track_keep_alive_request(
    request: &Request,
    context: &FetchContext,
) -> Option<TrackedKeepAlive> {
    if !request.keep_alive {
        return None;
    }
    let tracked = TrackedKeepAlive {
        records: context.in_flight_keep_alive_records.clone(),
        page: request.pipeline_id?,
        request_id: request.id,
        length: request.keep_alive_body_length(),
    };
    tracked.records.lock().add(
        tracked.page,
        InFlightKeepAliveRecord {
            request_id: tracked.request_id,
            keep_alive_body_length: tracked.length,
        },
        context.cancellation_listener.clone(),
    );
    Some(tracked)
}

/// How many pages that have gone are remembered for requests of theirs that arrive late. The
/// records of `keepalive` requests remember at least as many (see [`GONE_PAGES_KEPT_FOR`]).
pub(crate) const MOST_GONE_PAGES: usize = 1024;

/// How long a page that has gone is remembered, however many go after it: longer than the first
/// process of a split browser takes a request for it (`preck-broker`'s `RELEASED_GRACE`), and
/// the request's way here.
const GONE_PAGES_KEPT_FOR: Duration = Duration::from_secs(60);

/// The `keepalive` requests that are under way, and the pages that are gone: such a request
/// goes on without its page, for `network_keepalive_time_after_page_ms` at most.
#[derive(Default)]
pub struct InFlightKeepAliveRecords {
    of_page: FxHashMap<PipelineId, Vec<(InFlightKeepAliveRecord, Arc<CancellationListener>)>>,
    gone: FxHashSet<PipelineId>,
    /// The same pages in the order in which they went, with the time.
    gone_since: VecDeque<(Instant, PipelineId)>,
}

impl InFlightKeepAliveRecords {
    fn add(
        &mut self,
        page: PipelineId,
        record: InFlightKeepAliveRecord,
        listener: Arc<CancellationListener>,
    ) {
        // The page may be gone before its last request gets here.
        if self.gone.contains(&page) {
            give_up_after_the_limit(vec![listener.clone()]);
        }
        self.of_page
            .entry(page)
            .or_default()
            .push((record, listener));
    }

    /// One record goes: the process of a page writes the number of a request, and may give it to
    /// several, so the number and the length together say which.
    fn done(&mut self, page: PipelineId, request_id: RequestId, length: u64) {
        if let Some(records) = self.of_page.get_mut(&page) {
            if let Some(position) = records.iter().position(|(record, _)| {
                record.request_id == request_id && record.keep_alive_body_length == length
            }) {
                records.swap_remove(position);
            }
            if records.is_empty() {
                self.of_page.remove(&page);
            }
        }
    }

    /// The records of the requests of `page` that are under way.
    pub(crate) fn of_page(
        &self,
        page: PipelineId,
    ) -> impl Iterator<Item = &InFlightKeepAliveRecord> {
        self.of_page
            .get(&page)
            .into_iter()
            .flatten()
            .map(|(record, _)| record)
    }

    /// The bytes of the requests of `page` that are under way, but for one with this number and
    /// this length, which is the request that asks.
    pub(crate) fn bytes_of_the_others(
        &self,
        page: PipelineId,
        request_id: RequestId,
        length: u64,
    ) -> u64 {
        let mut asking_is_left_out = false;
        self.of_page(page)
            .filter(|record| {
                let asks = !asking_is_left_out &&
                    record.request_id == request_id &&
                    record.keep_alive_body_length == length;
                asking_is_left_out |= asks;
                !asks
            })
            .fold(0, |sum, record| {
                sum.saturating_add(record.keep_alive_body_length)
            })
    }

    /// The page is gone: the time limit of its requests starts now.
    pub(crate) fn page_gone(&mut self, page: PipelineId) {
        let now = Instant::now();
        while self.gone_since.len() >= MOST_GONE_PAGES &&
            let Some(&(since, oldest)) = self.gone_since.front() &&
            now.duration_since(since) >= GONE_PAGES_KEPT_FOR
        {
            self.gone_since.pop_front();
            self.gone.remove(&oldest);
        }
        if self.gone.insert(page) {
            self.gone_since.push_back((now, page));
        }
        if let Some(records) = self.of_page.get(&page) {
            give_up_after_the_limit(
                records
                    .iter()
                    .map(|(_, listener)| listener.clone())
                    .collect(),
            );
        }
    }
}

fn give_up_after_the_limit(listeners: Vec<Arc<CancellationListener>>) {
    let limit = Duration::from_millis(pref!(network_keepalive_time_after_page_ms));
    spawn_task(async move {
        tokio::time::sleep(limit).await;
        for listener in listeners {
            listener.cancel();
        }
    });
}

pub type SharedInflightKeepAliveRecords = Arc<Mutex<InFlightKeepAliveRecords>>;

#[derive(Clone)]
pub struct FetchContext {
    pub state: Arc<HttpState>,
    /// When the fetch began, for [`HttpState::clearings`]. Its preflights, the redirects that it
    /// follows and a refresh in the background began with it.
    pub began: Moment,
    pub user_agent: String,
    #[cfg(feature = "devtools")]
    pub devtools_chan: Option<crossbeam_channel::Sender<devtools_traits::DevtoolsControlMsg>>,
    pub filemanager: FileManager,
    pub file_token: FileTokenCheck,
    pub request_interceptor: Arc<TokioMutex<RequestInterceptor>>,
    pub cancellation_listener: Arc<CancellationListener>,
    pub backpressure_listener: Option<BackpressureListener>,
    pub protocols: Arc<ProtocolRegistry>,
    pub websocket_chan: Option<Arc<Mutex<WebSocketChannel>>>,
    pub ca_certificates: CACertificates<'static>,
    pub ignore_certificate_errors: bool,
    pub preloaded_resources: SharedPreloadedResources,
    pub in_flight_keep_alive_records: SharedInflightKeepAliveRecords,
}

pub type BackpressureListener = watch::Receiver<u64>;

#[derive(Debug, Default)]
pub struct CancellationListener {
    cancelled: AtomicBool,
    session_ended: AtomicBool,
    closed_for_room: AtomicBool,
    notify: Arc<Notify>,
    /// Set once the answer is a file that is downloaded: the page's end no longer ends it.
    kept_for_download: AtomicBool,
    /// Where a test holds a cancelled load, right after its body was thrown away: the load
    /// sends on the first and waits for the second.
    #[cfg(feature = "test-util")]
    pub hold:
        std::sync::Mutex<Option<(std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>)>>,
}

impl CancellationListener {
    #[cfg(feature = "test-util")]
    pub(crate) fn hold_after_dropping_the_body(&self) {
        let hold = self.hold.lock().unwrap().take();
        if let Some((reached, go_on)) = hold {
            tokio::task::block_in_place(|| {
                let _ = reached.send(());
                // Bounded, so that a test that fails does not hang.
                let _ = go_on.recv_timeout(std::time::Duration::from_secs(30));
            });
        }
    }

    pub(crate) fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    /// Returns a Tokio OwnedNotified which completes after cancellation.
    /// The OwnedNotified is guaranteed to complete immediately if this listener
    /// has already been cancelled.
    pub(crate) fn cancellation_notified(self: Arc<Self>) -> OwnedNotified {
        let future = self.notify.clone().notified_owned();
        // If this CancellationListener is already cancelled, immediately notify the
        // newly created OwnedNotified
        if self.cancelled() {
            self.notify.notify_waiters();
        }
        future
    }

    /// The fetch is now a download, which belongs to the person and not to the page.
    pub(crate) fn keep_for_download(&self) {
        self.kept_for_download.store(true, Ordering::Release);
    }

    pub(crate) fn is_kept_for_download(&self) -> bool {
        self.kept_for_download.load(Ordering::Acquire)
    }

    /// A cancel that the page asked for, or that follows from its end.
    pub(crate) fn cancel_for_page(&self) {
        if !self.kept_for_download.load(Ordering::Acquire) {
            self.cancel();
        }
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
        self.notify.notify_waiters();
    }

    /// Cancel because the private session of the request is over. A body that is cut off by
    /// this ends in a network error, so that a download is not taken for a whole file.
    pub(crate) fn end_session(&self) {
        self.session_ended.store(true, Ordering::Relaxed);
        self.cancel();
    }

    /// Cancel because the connection of the request is closed to make room. The page may still
    /// be there, so a body that is cut off by this ends in a network error.
    pub(crate) fn close_for_room(&self) {
        self.closed_for_room.store(true, Ordering::SeqCst);
        self.cancel();
    }

    pub(crate) fn closed_for_room(&self) -> bool {
        self.closed_for_room.load(Ordering::SeqCst)
    }

    /// Whether a body that was cut off must not be taken for a whole one.
    fn cut_off_is_an_error(&self) -> bool {
        self.session_ended.load(Ordering::Relaxed) || self.closed_for_room()
    }
}

/// Closes the current process request body sender state when the net side fetch invocation ends.
/// Redirect replay for navigation requests happens in a later fetch invocation with a newly
/// deserialized "RequestBody", so each invocation owns closing only its local copy.
pub(crate) struct AutoRequestBodyStreamCloser {
    body: Option<RequestBody>,
}

impl AutoRequestBodyStreamCloser {
    pub(crate) fn new(body: Option<&RequestBody>) -> Self {
        Self {
            body: body.cloned(),
        }
    }

    pub(crate) fn disarm(&mut self) {
        self.body = None;
    }
}

impl Drop for AutoRequestBodyStreamCloser {
    fn drop(&mut self) {
        if let Some(body) = self.body.take() {
            body.close_stream();
        }
    }
}

/// A manual navigation redirect keeps the same request body alive for a later net side redirect
/// replay invocation. That later invocation becomes the next lifecycle owner and must close its
/// local shared sender state once it reaches a terminal response.
pub(crate) fn transfers_request_body_stream_to_later_manual_redirect(
    request: &Request,
    response: &Response,
) -> bool {
    request.mode == RequestMode::Navigate &&
        request.redirect_mode == RedirectMode::Manual &&
        request.body.is_some() &&
        !response.is_network_error() &&
        response
            .actual_response()
            .status
            .try_code()
            .is_some_and(|status| status.is_redirection())
}

pub type DoneChannel = Option<(TokioSender<Data>, TokioReceiver<Data>)>;

/// [Fetch](https://fetch.spec.whatwg.org#concept-fetch)
pub async fn fetch(request: Request, target: Target<'_>, context: &FetchContext) -> Response {
    // Step 7. Let timingInfo be a new fetch timing info whose start time
    // and post-redirect start time are the coarsened shared current time
    // given crossOriginIsolatedCapability,
    // and render-blocking is set to request’s render-blocking.
    let timing_info: ResourceFetchTimingContainer =
        ResourceFetchTiming::new(request.timing_type()).into();

    timing_info.set_attributes(&[
        ResourceAttribute::FetchStart,
        ResourceAttribute::StartTime(ResourceTimeValue::FetchStart),
    ]);

    // Step 8. Let fetchParams be a new fetch params whose request is request,
    // timing info is timingInfo,
    // process request body chunk length is processRequestBodyChunkLength,
    // process request end-of-body is processRequestEndOfBody,
    // process early hints response is processEarlyHintsResponse,
    // process response is processResponse,
    // process response consume body is processResponseConsumeBody,
    // process response end-of-body is processResponseEndOfBody,
    // task destination is taskDestination,
    // and cross-origin isolated capability is crossOriginIsolatedCapability.
    let mut fetch_params = FetchParams::new(request, timing_info, None);
    // Each net side fetch invocation owns closing its local deserialized request-body sender state
    // once this function returns, even if navigation redirect replay later starts a new fetch with
    // a fresh "RequestBody" copy.
    let mut request_body_stream_closer =
        AutoRequestBodyStreamCloser::new(fetch_params.request.body.as_ref());
    let request = &mut fetch_params.request;

    // Step 4. Populate request from client given request.
    request.populate_request_from_client();

    // Step 5. If request’s client is non-null, then:
    // TODO
    // Step 5.1. Set taskDestination to request’s client’s global object.
    // TODO
    // Step 5.2. Set crossOriginIsolatedCapability to request’s client’s cross-origin isolated capability.
    // TODO

    // Step 10. If all of the following conditions are true:
    if
    // - request’s URL’s scheme is an HTTP(S) scheme
    matches!(request.current_url().scheme(), "http" | "https")
        // - request’s mode is "same-origin", "cors", or "no-cors"
        && matches!(request.mode, RequestMode::SameOrigin | RequestMode::CorsMode | RequestMode::NoCors)
        // - request’s method is `GET`
        && matches!(request.method, Method::GET)
        // - request’s unsafe-request flag is not set or request’s header list is empty
        && (!request.unsafe_request || request.headers.is_empty())
    {
        // - request’s client is not null, and request’s client’s global object is a Window object
        if let Some(client) = request.client.as_ref() {
            // Step 10.1. Assert: request’s origin is same origin with request’s client’s origin.
            assert!(request.origin == client.origin);
            // Step 10.2. Let onPreloadedResponseAvailable be an algorithm that runs the
            // following step given a response response: set fetchParams’s preloaded response candidate to response.
            // Step 10.3. Let foundPreloadedResource be the result of invoking consume a preloaded resource
            // for request’s client, given request’s URL, request’s destination, request’s mode,
            // request’s credentials mode, request’s integrity metadata, and onPreloadedResponseAvailable.
            // Step 10.4. If foundPreloadedResource is true and fetchParams’s preloaded response candidate is null,
            // then set fetchParams’s preloaded response candidate to "pending".
            if let Some(candidate) =
                client.consume_preloaded_resource(request, context.preloaded_resources.clone())
            {
                fetch_params.preload_response_candidate = candidate;
            }
        }
    }

    // Remember which of the headers of steps 11 and 12 the page did not set itself.
    for name in [header::ACCEPT, header::ACCEPT_LANGUAGE] {
        if !request.headers.contains_key(&name) {
            request.headers_added_by_fetch.push(name);
        }
    }

    // Step 11. If request’s header list does not contain `Accept`, then:
    set_default_accept(request);

    // Step 12. If request’s header list does not contain `Accept-Language`, then user agents should
    // append (`Accept-Language, an appropriate header value) to request’s header list.
    set_default_accept_language(&mut request.headers);

    // Step 15. If request’s internal priority is null, then use request’s priority, initiator,
    // destination, and render-blocking in an implementation-defined manner to set request’s
    // internal priority to an implementation-defined object.
    // TODO: figure out what a Priority object is.

    // Step 15. If request is a subresource request: append its fetch record.
    let record = track_keep_alive_request(request, context);

    // Step 17: Run main fetch given fetchParams.
    let response = main_fetch(&mut fetch_params, false, target, &mut None, context).await;

    if transfers_request_body_stream_to_later_manual_redirect(&fetch_params.request, &response) {
        request_body_stream_closer.disarm();
    }

    drop(record);

    // Step 18: Return fetchParams’s controller.
    // TODO: We don't implement fetchParams as defined in the spec
    response
}

pub(crate) fn convert_request_to_csp_request(request: &Request) -> Option<csp::Request> {
    if request.is_internal_request == InternalRequest::Yes {
        return None;
    }
    let origin = match &request.origin {
        Origin::Client => return None,
        Origin::Origin(origin) => origin,
    };

    let csp_request = csp::Request {
        url: request.url().into_url(),
        current_url: request.current_url().into_url(),
        origin: origin.clone().into_url_origin(),
        redirect_count: request.redirect_count,
        destination: request.destination,
        initiator: match request.initiator {
            Initiator::Download => csp::Initiator::Download,
            Initiator::ImageSet => csp::Initiator::ImageSet,
            Initiator::Manifest => csp::Initiator::Manifest,
            Initiator::Prefetch => csp::Initiator::Prefetch,
            _ => csp::Initiator::None,
        },
        nonce: request.cryptographic_nonce_metadata.clone(),
        integrity_metadata: request.integrity_metadata.clone(),
        parser_metadata: match request.parser_metadata {
            ParserMetadata::ParserInserted => csp::ParserMetadata::ParserInserted,
            ParserMetadata::NotParserInserted => csp::ParserMetadata::NotParserInserted,
            ParserMetadata::Default => csp::ParserMetadata::None,
        },
    };
    Some(csp_request)
}

/// <https://www.w3.org/TR/CSP/#should-block-request>
pub fn should_request_be_blocked_by_csp(
    csp_request: &csp::Request,
    policy_container: &PolicyContainer,
) -> (csp::CheckResult, Vec<csp::Violation>) {
    check_by_self_origin(csp_request, policy_container, |csp_list, csp_request| {
        csp_list.should_request_be_blocked(csp_request)
    })
}

/// Runs `check` on each part of the CSP list, with the origin that `'self'` is for that part.
/// Blocked by one part is blocked.
fn check_by_self_origin(
    csp_request: &csp::Request,
    policy_container: &PolicyContainer,
    check: impl Fn(&csp::CspList, &csp::Request) -> (csp::CheckResult, Vec<csp::Violation>),
) -> (csp::CheckResult, Vec<csp::Violation>) {
    let mut result = csp::CheckResult::Allowed;
    let mut violations = Vec::new();
    let Some(csp_list) = policy_container.csp_list.as_ref() else {
        return (result, violations);
    };
    for (part, origin) in csp_lists_by_self_origin(
        csp_list,
        &policy_container.self_origins,
        &csp_request.origin,
    ) {
        let csp_request = csp::Request {
            origin,
            ..csp_request.clone()
        };
        let (part_result, part_violations) = check(&part, &csp_request);
        if part_result == csp::CheckResult::Blocked {
            result = part_result;
        }
        violations.extend(part_violations);
    }
    (result, violations)
}

/// <https://www.w3.org/TR/CSP/#report-for-request>
pub fn report_violations_for_request_by_csp(
    csp_request: &csp::Request,
    policy_container: &PolicyContainer,
) -> Vec<csp::Violation> {
    check_by_self_origin(csp_request, policy_container, |csp_list, csp_request| {
        (
            csp::CheckResult::Allowed,
            csp_list.report_violations_for_request(csp_request),
        )
    })
    .1
}

fn should_response_be_blocked_by_csp(
    csp_request: &csp::Request,
    response: &Response,
    policy_container: &PolicyContainer,
) -> (csp::CheckResult, Vec<csp::Violation>) {
    if response.is_network_error() {
        return (csp::CheckResult::Allowed, Vec::new());
    }
    let csp_response = csp::Response {
        url: response
            .actual_response()
            .url()
            .cloned()
            // NOTE(pylbrecht): for WebSocket connections, the URL scheme is converted to http(s)
            // to integrate with fetch(). We need to convert it back to ws(s) to get valid CSP
            // checks.
            // https://github.com/w3c/webappsec-csp/issues/532
            .map(|mut url| {
                match csp_request.url.scheme() {
                    "ws" | "wss" => {
                        url.as_mut_url()
                            .set_scheme(csp_request.url.scheme())
                            .expect("failed to set URL scheme");
                    },
                    _ => {},
                };
                url
            })
            .expect("response must have a url")
            .into_url(),
        redirect_count: csp_request.redirect_count,
    };
    check_by_self_origin(csp_request, policy_container, |csp_list, csp_request| {
        csp_list.should_response_to_request_be_blocked(csp_request, &csp_response)
    })
}

/// [Main fetch](https://fetch.spec.whatwg.org/#concept-main-fetch)
pub async fn main_fetch(
    fetch_params: &mut FetchParams,
    recursive_flag: bool,
    target: Target<'_>,
    done_chan: &mut DoneChannel,
    context: &FetchContext,
) -> Response {
    // Step 1: Let request be fetchParam's request.
    let request = &mut fetch_params.request;
    send_early_httprequest_to_devtools(request, context);
    // Step 2: Let response be null.
    let mut response = None;

    // With whom the request shares what the network keeps goes by the note of its page, and so do
    // its cookies and the blob URLs that it may read. A blank frame's page is noted on another
    // channel than its requests come on.
    wait_for_the_note(request.pipeline_id).await;
    let partition_before_upgrades = network_partition(request);
    fetch_params.network_partition = Some(partition_before_upgrades.clone());
    let scheme_before_upgrades = request.current_url().scheme().to_owned();

    // Servo internal: return a crash error when a crash error page is needed
    if let Some(ref details) = request.crash {
        response = Some(Response::network_error(NetworkError::Crash(
            details.clone(),
        )));
    }

    // Step 3: If request’s local-URLs-only flag is set and request’s
    // current URL is not local, then set response to a network error.
    if request.local_urls_only &&
        !matches!(
            request.current_url().scheme(),
            "about" | "blob" | "data" | "filesystem"
        )
    {
        response = Some(Response::network_error(NetworkError::UnsupportedScheme));
    }

    // The request should have a valid policy_container associated with it.
    // Step 4. Run report Content Security Policy violations for request.
    let csp_request = convert_request_to_csp_request(request);
    if let Some(csp_request) = csp_request.as_ref() {
        // Step 2.2.
        let violations = report_violations_for_request_by_csp(
            csp_request,
            request
                .policy_container
                .policy_container()
                .expect("Always has a valid policycontainer"),
        );

        if !violations.is_empty() {
            target.process_csp_violations(request, violations);
        }
    };

    // Step 5. Upgrade request to a potentially trustworthy URL, if appropriate.
    // Step 6. Upgrade a mixed content request to a potentially trustworthy URL, if appropriate.
    if should_upgrade_request_to_potentially_trustworthy(request, context) ||
        should_upgrade_mixed_content_request(request, &context.protocols)
    {
        trace!(
            "upgrading {} targeting {:?}",
            request.current_url(),
            request.destination
        );
        if let Some(new_scheme) = match request.current_url().scheme() {
            "http" => Some("https"),
            "ws" => Some("wss"),
            _ => None,
        } {
            request
                .current_url_mut()
                .as_mut_url()
                .set_scheme(new_scheme)
                .unwrap();
        }
    } else {
        let insecure_requests_policy = request
            .client
            .as_ref()
            .map(|client| client.insecure_requests_policy);
        trace!(
            "not upgrading {} targeting {:?} with {:?}",
            request.current_url(),
            request.destination,
            insecure_requests_policy
        );
    }
    if let Some(csp_request) = csp_request.as_ref() {
        // Step 7. If should request be blocked due to a bad port, should fetching request be blocked
        // as mixed content, or should request be blocked by Content Security Policy returns blocked,
        // then set response to a network error.

        let (check_result, violations) = should_request_be_blocked_by_csp(
            csp_request,
            request
                .policy_container
                .policy_container()
                .expect("Always has a valid policy container"),
        );

        if !violations.is_empty() {
            target.process_csp_violations(request, violations);
        }

        if check_result == csp::CheckResult::Blocked {
            warn!("Request blocked by CSP");
            response = Some(Response::network_error(NetworkError::ContentSecurityPolicy))
        }
    };
    if should_request_be_blocked_due_to_a_bad_port(&request.current_url()) {
        response = Some(Response::network_error(NetworkError::InvalidPort));
    }
    if should_request_be_blocked_as_mixed_content(request, &context.protocols) {
        response = Some(Response::network_error(NetworkError::MixedContent));
    }

    // Step 8: If request’s referrer policy is the empty string, then set request’s referrer policy
    // to request’s policy container’s referrer policy.
    if request.referrer_policy == ReferrerPolicy::EmptyString {
        request.referrer_policy = request
            .policy_container
            .policy_container()
            .expect("Always has a valid policycontainer")
            .get_referrer_policy();
    }

    // Step 9, If request’s referrer is not "no-referrer", then set request’s referrer to the result
    // of invoking determine request’s referrer.
    let referrer_url = match mem::replace(&mut request.referrer, Referrer::NoReferrer) {
        Referrer::NoReferrer => None,
        Referrer::ReferrerUrl(referrer_source) | Referrer::Client(referrer_source) => {
            request.headers.remove(header::REFERER);
            determine_requests_referrer(
                request.referrer_policy,
                referrer_source,
                request.current_url(),
            )
        },
    };
    request.referrer = referrer_url.map_or(Referrer::NoReferrer, Referrer::ReferrerUrl);

    // Step 10.
    context
        .state
        .hsts_list
        .read()
        .apply_hsts_rules(request.current_url_mut(), &partition_before_upgrades);

    // Steps 5, 6 and 10 upgrade the address in place, without a redirect. A navigation goes by its
    // address, and a site has a scheme: the page shares with the other pages at `https:`.
    if request.mode == RequestMode::Navigate &&
        request.current_url().scheme() != scheme_before_upgrades
    {
        fetch_params.network_partition = Some(network_partition(request));
    }

    // Step 11. If recursive is false, then run the remaining steps in parallel.
    // Not applicable: see fetch_async.

    let current_url = request.current_url();
    let current_scheme = current_url.scheme();

    // Intercept the request and maybe override the response.
    context
        .request_interceptor
        .lock()
        .await
        .intercept_request(request, &mut response, &fetch_params.timing_info)
        .await;

    let mut response = match response {
        Some(response) => response,
        // Step 12. If response is null, then set response to the result
        // of running the steps corresponding to the first matching statement:
        None => {
            let same_origin = if let Origin::Origin(ref origin) = request.origin {
                *origin == request.current_url_with_blob_claim().origin()
            } else {
                false
            };

            // fetchParams’s preloaded response candidate is non-null
            if let Some((response, preload_id)) =
                fetch_params.preload_response_candidate.response().await
            {
                response.get_resource_timing().inner().preloaded = true;
                context
                    .preloaded_resources
                    .lock()
                    .unwrap()
                    .remove(&preload_id);
                response
            }
            // request's current URL's origin is same origin with request's origin, and request's
            // response tainting is "basic"
            else if (same_origin && request.response_tainting == ResponseTainting::Basic) ||
                // request's current URL's scheme is "data"
                current_scheme == "data" ||
                // Note: Although it is not part of the specification, we make an exception here
                // for custom protocols that are explicitly marked as active for fetch.
                context.protocols.is_fetchable(current_scheme) ||
                // request's mode is "navigate" or "websocket"
                matches!(
                    request.mode,
                    RequestMode::Navigate | RequestMode::WebSocket { .. }
                )
            {
                // Substep 1. Set request's response tainting to "basic".
                request.response_tainting = ResponseTainting::Basic;

                // Substep 2. Return the result of running scheme fetch given fetchParams.
                scheme_fetch(fetch_params, target, done_chan, context).await
            } else if request.mode == RequestMode::SameOrigin {
                Response::network_error(NetworkError::CrossOriginResponse)
            } else if request.mode == RequestMode::NoCors {
                // Substep 1. If request's redirect mode is not "follow", then return a network error.
                if request.redirect_mode != RedirectMode::Follow {
                    Response::network_error(NetworkError::RedirectError)
                } else {
                    // Substep 2. Set request's response tainting to "opaque".
                    request.response_tainting = ResponseTainting::Opaque;

                    // Substep 3. Return the result of running scheme fetch given fetchParams.
                    scheme_fetch(fetch_params, target, done_chan, context).await
                }
            } else if !matches!(current_scheme, "http" | "https") {
                Response::network_error(NetworkError::UnsupportedScheme)
            } else if request.use_cors_preflight ||
                (request.unsafe_request &&
                    (!is_cors_safelisted_method(&request.method) ||
                        !request.cors_unsafe_header_names().is_empty()))
            {
                // Substep 1. Set request’s response tainting to "cors".
                request.response_tainting = ResponseTainting::CorsTainting;

                let origin = request.origin.clone();
                let url = request.current_url();
                let partition = fetch_params.network_partition();

                // Substep 2. Let corsWithPreflightResponse be the result of running override fetch
                // given "http-fetch", fetchParams, and true.
                let cors_with_preflight_response =
                    http_fetch(fetch_params, true, true, false, target, done_chan, context).await;
                // Substep 3. If corsWithPreflightResponse is a network error, then clear cache entries using request.
                if cors_with_preflight_response.is_network_error() {
                    context
                        .state
                        .cors_cache
                        .write()
                        .clear_entries_for_origin_and_url(&origin, &url, &partition);
                }
                // Substep 4. Return corsWithPreflightResponse.
                cors_with_preflight_response
            } else {
                // Substep 1. Set request’s response tainting to "cors".
                request.response_tainting = ResponseTainting::CorsTainting;

                // Substep 2. Return the result of running override fetch given "http-fetch" and fetchParams.
                http_fetch(fetch_params, true, false, false, target, done_chan, context).await
            }
        },
    };

    // Step 13. If recursive is true, then return response.
    if recursive_flag {
        return response;
    }

    // reborrow request to avoid double mutable borrow
    let request = &mut fetch_params.request;

    // Step 14. If response is not a network error and response is not a filtered response, then:
    if !response.is_network_error() && response.internal_response.is_none() {
        // Step 14.1 If request’s response tainting is "cors", then:
        if request.response_tainting == ResponseTainting::CorsTainting {
            // Step 14.1.1 Let headerNames be the result of extracting header list values given
            // `Access-Control-Expose-Headers` and response’s header list.
            let header_names: Option<Vec<HeaderName>> = response
                .headers
                .typed_get::<AccessControlExposeHeaders>()
                .map(|v| v.iter().collect());

            if let Some(ref list) = header_names {
                // Step 14.1.2. If request’s credentials mode is not "include" and headerNames
                // contains `*`, then set response’s CORS-exposed header-name list to all unique
                // header names in response’s header list.
                if request.credentials_mode != CredentialsMode::Include &&
                    list.iter().any(|header| header == "*")
                {
                    response.cors_exposed_header_name_list = response
                        .headers
                        .iter()
                        .map(|(name, _)| name.as_str().to_owned())
                        .collect();
                } else {
                    // Step 14.1.3. Otherwise, if headerNames is non-null or failure, then set
                    // response’s CORS-exposed header-name list to headerNames.
                    response.cors_exposed_header_name_list =
                        list.iter().map(|h| h.as_str().to_owned()).collect();
                }
            }
        }

        // Step 14.2 Set response to the following filtered response with response as its internal response,
        // depending on request’s response tainting:
        let response_type = match request.response_tainting {
            ResponseTainting::Basic => ResponseType::Basic,
            ResponseTainting::CorsTainting => ResponseType::Cors,
            ResponseTainting::Opaque => ResponseType::Opaque,
        };
        response = response.to_filtered(response_type);
    }

    let internal_error = {
        // Tests for steps 17 and 18, before step 15 for borrowing concerns.
        let response_is_network_error = response.is_network_error();
        let should_replace_with_nosniff_error = !response_is_network_error &&
            should_be_blocked_due_to_nosniff(request.destination, &response.headers);
        let should_replace_with_mime_type_error = !response_is_network_error &&
            should_be_blocked_due_to_mime_type(request.destination, &response.headers);
        let should_replace_with_mixed_content = !response_is_network_error &&
            should_response_be_blocked_as_mixed_content(request, &response, &context.protocols);
        let should_replace_with_csp_error = csp_request.is_some_and(|csp_request| {
            let (check_result, violations) = should_response_be_blocked_by_csp(
                &csp_request,
                &response,
                request
                    .policy_container
                    .policy_container()
                    .expect("Always has a valid policy container"),
            );
            if !violations.is_empty() {
                target.process_csp_violations(request, violations);
            }
            check_result == csp::CheckResult::Blocked
        });

        // Step 15.
        let mut network_error_response = response
            .get_network_error()
            .cloned()
            .map(Response::network_error);

        // Step 15. Let internalResponse be response, if response is a network error;
        // otherwise response’s internal response.
        let response_is_opaque = response.response_type == ResponseType::Opaque;
        let internal_response = if let Some(error_response) = network_error_response.as_mut() {
            error_response
        } else {
            response.actual_response_mut()
        };

        // Step 16. If internalResponse’s URL list is empty, then set it to a clone of request’s URL list.
        if internal_response.url_list.is_empty() {
            internal_response.url_list = request
                .url_list
                .iter()
                .map(|locked_url| locked_url.url())
                .collect();
        }

        // Step 17. Set internalResponse’s redirect taint to request’s redirect-taint.
        internal_response.redirect_taint = request.redirect_taint_for_request();

        // TODO Step 18. If request is a navigation request, then set internalResponse’s navigation
        // timing allow values list to a clone of request’s navigation timing allow values list.

        // TODO Step 19. If request’s timing allow failed flag is unset, then set internalResponse’s
        // timing allow passed flag.

        // Step 20. If response is not a network error and any of the following returns blocked
        // * should internalResponse to request be blocked as mixed content
        // * should internalResponse to request be blocked by Content Security Policy
        // * should internalResponse to request be blocked due to its MIME type
        // * should internalResponse to request be blocked due to nosniff
        let mut blocked_error_response;

        let internal_response = if should_replace_with_nosniff_error {
            // Defer rebinding result
            blocked_error_response = Response::network_error(NetworkError::Nosniff);
            &blocked_error_response
        } else if should_replace_with_mime_type_error {
            // Defer rebinding result
            blocked_error_response =
                Response::network_error(NetworkError::MimeType("Blocked by MIME type".into()));
            &blocked_error_response
        } else if should_replace_with_mixed_content {
            blocked_error_response = Response::network_error(NetworkError::MixedContent);
            &blocked_error_response
        } else if should_replace_with_csp_error {
            blocked_error_response = Response::network_error(NetworkError::ContentSecurityPolicy);
            &blocked_error_response
        } else {
            internal_response
        };

        // Step 21. If response’s type is "opaque", internalResponse’s status is a range status,
        // internalResponse’s range-requested flag is set, and request’s header list does not
        // contain `Range`, then set response and internalResponse to a network error.
        // Also checking if internal response is a network error to prevent crash from attemtping to
        // read status of a network error if we blocked the request above.
        let internal_response = if !internal_response.is_network_error() &&
            response_is_opaque &&
            internal_response.status.is_a_range_status() &&
            internal_response.range_requested &&
            !request.headers.contains_key(RANGE)
        {
            // Defer rebinding result
            blocked_error_response =
                Response::network_error(NetworkError::PartialResponseToNonRangeRequestError);
            &blocked_error_response
        } else {
            internal_response
        };

        // Step 22. If response is not a network error and either request’s method is `HEAD` or `CONNECT`,
        // or internalResponse’s status is a null body status, set internalResponse’s body to null and
        // disregard any enqueuing toward it (if any).
        // NOTE: We check `internal_response` since we did not mutate `response` in the previous steps.
        let not_network_error = !response_is_network_error && !internal_response.is_network_error();
        if not_network_error &&
            (is_null_body_status(&internal_response.status) ||
                matches!(request.method, Method::HEAD | Method::CONNECT))
        {
            // when Fetch is used only asynchronously, we will need to make sure
            // that nothing tries to write to the body at this point
            let mut body = internal_response.body.lock();
            *body = ResponseBody::Empty;
        }

        internal_response.get_network_error().cloned()
    };

    // Execute deferred rebinding of response.
    if let Some(error) = internal_error {
        response = Response::network_error(error);
    }

    // Step 19. If response is not a network error and any of the following returns blocked
    let mut response_loaded = false;
    let mut response = if !response.is_network_error() && !request.integrity_metadata.is_empty() {
        // Step 19.1.
        wait_for_response(request, &mut response, target, done_chan, context).await;
        response_loaded = true;

        // Step 19.2.
        let integrity_metadata = &request.integrity_metadata;
        if response.termination_reason.is_none() &&
            !is_response_integrity_valid(integrity_metadata, &response)
        {
            Response::network_error(NetworkError::SubresourceIntegrity)
        } else {
            response
        }
    } else {
        response
    };

    let navigation = request.mode == RequestMode::Navigate && !response.is_network_error();
    if navigation {
        let fetch_start = fetch_params.timing_info.inner().fetch_start;
        response
            .get_resource_timing()
            .inner()
            .fill_times_of_navigation(
                fetch_start,
                matches!(current_scheme, "http" | "https"),
                current_scheme == "https",
            );
    }

    // Step 20.
    if request.synchronous {
        // process_response is not supposed to be used
        // by sync fetch, but we overload it here for simplicity
        target.process_response(request, &response);
        if !response_loaded {
            wait_for_response(request, &mut response, target, done_chan, context).await;
        }
        // overloaded similarly to process_response
        target.process_response_eof(request, &response);
        return response;
    }

    // Step 21.
    if request.body.is_some() && matches!(current_scheme, "http" | "https") {
        // XXXManishearth: We actually should be calling process_request
        // in http_network_fetch. However, we can't yet follow the request
        // upload progress, so I'm keeping it here for now and pretending
        // the body got sent in one chunk
        target.process_request_body(request);
    }

    // Step 22.
    target.process_response(request, &response);
    // Send Response to Devtools
    send_response_to_devtools(request, context, &response, None);
    send_security_info_to_devtools(request, context, &response);

    // Step 23.
    if !response_loaded {
        wait_for_response(request, &mut response, target, done_chan, context).await;
    }

    // Only a body from the network ends its own time.
    if navigation {
        let mut timing = response.get_resource_timing().inner();
        if timing.response_end.is_none() {
            timing.set_attribute(ResourceAttribute::ResponseEnd);
        }
    }

    // Step 24.
    target.process_response_eof(request, &response);
    // Send Response to Devtools
    // This is done after process_response_eof to ensure that the body is fully
    // processed before sending the response to Devtools.
    send_response_to_devtools(request, context, &response, None);

    // Steps 25-27.
    // TODO: remove this line when only asynchronous fetches are used
    response
}

async fn wait_for_response(
    request: &Request,
    response: &mut Response,
    target: Target<'_>,
    done_chan: &mut DoneChannel,
    context: &FetchContext,
) {
    if let Some(ref mut ch) = *done_chan {
        #[cfg(feature = "devtools")]
        let mut devtools_body = context
            .devtools_chan
            .as_ref()
            .map(|_| DevtoolsBodyBuffer::default());
        loop {
            match ch.1.recv().await {
                Some(Data::ContentLength(length)) => {
                    target.process_response_length_hint(request, length);
                },
                Some(Data::Payload(bytes, backpressure_guard)) => {
                    if let Some(guard) = backpressure_guard &&
                        target.accept_backpressure()
                    {
                        guard.disarm();
                    }
                    #[cfg(feature = "devtools")]
                    if let Some(body) = devtools_body.as_mut() {
                        body.append_chunk(&bytes);
                    }
                    target.process_response_chunk(request, bytes);
                },
                Some(Data::Error(network_error)) => {
                    if network_error == NetworkError::DecompressionError {
                        response.termination_reason = Some(TerminationReason::Fatal);
                    }
                    response.set_network_error(network_error);

                    break;
                },
                Some(Data::Done) => {
                    #[cfg(feature = "devtools")]
                    let devtools_response_body =
                        devtools_body.map(DevtoolsBodyBuffer::into_response_body);
                    #[cfg(feature = "devtools")]
                    send_response_to_devtools(request, context, response, devtools_response_body);
                    break;
                },
                Some(Data::Cancelled) => {
                    response.aborted.store(true, Ordering::Release);
                    if context.cancellation_listener.cut_off_is_an_error() {
                        response.set_network_error(NetworkError::LoadCancelled);
                    }
                    break;
                },

                None => {
                    panic!("fetch worker should always send Done before terminating");
                },
            }
        }
    } else {
        match *response.actual_response().body.lock() {
            ResponseBody::Done(ref vec) if !vec.is_empty() => {
                // in case there was no channel to wait for, the body was
                // obtained synchronously via scheme_fetch for data/file/about/etc
                // We should still send the body across as a chunk
                target.process_response_chunk(request, Bytes::copy_from_slice(vec));
                #[cfg(feature = "devtools")]
                if context.devtools_chan.is_some() {
                    // Now that we've replayed the entire cached body,
                    // notify the DevTools server with the full Response.
                    let (data, truncated, content_size) = body_for_devtools(vec);
                    send_response_to_devtools(
                        request,
                        context,
                        response,
                        Some(devtools_traits::HttpResponseBody {
                            data: Bytes::from(data),
                            truncated,
                            content_size,
                        }),
                    );
                }
            },
            ResponseBody::Done(_) | ResponseBody::Empty => {},
            _ => unreachable!(),
        }
    }
}

fn create_blank_reply(url: ServoUrl, timing_type: ResourceTimingType) -> Response {
    let mut response = Response::new(url, ResourceFetchTiming::new(timing_type));
    response
        .headers
        .typed_insert(ContentType::from(mime::TEXT_HTML_UTF_8));
    *response.body.lock() = ResponseBody::Done(vec![]);
    response.status = HttpStatus::default();
    response
}

fn create_about_memory(url: ServoUrl, timing_type: ResourceTimingType) -> Response {
    let mut response = Response::new(url, ResourceFetchTiming::new(timing_type));
    response
        .headers
        .typed_insert(ContentType::from(mime::TEXT_HTML_UTF_8));
    *response.body.lock() =
        ResponseBody::Done(resources::read_bytes(Resource::AboutMemoryHTML).into_vec());
    response.status = HttpStatus::default();
    response
}

/// How long the body of a `chrome:allowcert` request is waited for. The page that sends it holds
/// the whole body (a short string) when it starts the request, so it arrives at once; a page that
/// never writes it must not keep anything of the first process waiting for ever.
pub const ALLOWCERT_BODY_WAIT: Duration = Duration::from_secs(5);

/// One body of a `chrome:allowcert` request is waited for at a time. Each wait holds a thread for
/// blocking work, and the name lookups of every tab need those threads too.
static ALLOWCERT_BODY_WAITING: Semaphore = Semaphore::const_new(1);

/// Handle a request from the user interface to ignore validation errors for a certificate.
///
/// A content process in several processes never gets here: the gate refuses it every `chrome:`
/// address (check 40 of `docs/design/process-broker.md`).
async fn handle_allowcert_request(request: &mut Request, context: &FetchContext) -> io::Result<()> {
    let error = |string| Err(io::Error::other(string));

    let body = match request.body.as_mut() {
        Some(body) => body,
        None => return error("No body found"),
    };

    // While another body is waited for, this one is not asked for.
    let Ok(waiting) = ALLOWCERT_BODY_WAITING.try_acquire() else {
        return error("Another certificate is being waited for");
    };

    // The lock on the stream is not held while the body is waited for.
    let body_port = {
        let stream = body.clone_stream();
        let mut stream = stream.lock();
        let (body_chan, body_port) = ipc::channel().map_err(|error| {
            log::warn!("No certificate is allowed: no channel could be made: {error}");
            io::Error::other("Could not make a channel for the request body")
        })?;
        let Some(chunk_requester) = stream.as_mut() else {
            log::error!(
                "Could not connect to the request body stream because it has already been closed."
            );
            return Err(std::io::Error::other("Could not send BodyChunkRequest"));
        };
        chunk_requester
            .send(BodyChunkRequest::Connect(body_chan))
            .map_err(|error| {
                log::error!(
                    "Could not connect to the request body stream because it has already been closed: {error}"
                );
                std::io::Error::other("Could not connect to request body stream")
            })?;
        chunk_requester
            .send(BodyChunkRequest::Chunk)
            .map_err(|error| {
                log::error!(
                    "Could not request the first request body chunk because the body stream has already been closed: {error}"
                );
                std::io::Error::other("Could not request request body chunk")
            })?;
        body_port
    };

    // The wait is on a thread for blocking work. It ends after `ALLOWCERT_BODY_WAIT`, or at once
    // if the other end is closed, and the receiving end is dropped with it.
    let received = tokio::task::spawn_blocking(move || {
        // Held as long as the thread waits, also if the fetch is given up.
        let _waiting = waiting;
        body_port.try_recv_timeout(ALLOWCERT_BODY_WAIT)
    })
    .await
    .map_err(io::Error::other)?;
    let body_bytes = match received.ok() {
        Some(BodyChunkResponse::Chunk(bytes)) => bytes,
        _ => return error("Certificate not sent in a single chunk in time"),
    };

    let split_idx = match body_bytes.iter().position(|b| *b == b'&') {
        Some(split_idx) => split_idx,
        None => return error("Could not find ampersand in data"),
    };
    let (secret, cert_base64) = body_bytes.split_at(split_idx);

    let secret = str::from_utf8(secret).ok().and_then(|s| s.parse().ok());
    if secret != Some(*net_traits::PRIVILEGED_SECRET) {
        return error("Invalid secret sent. Ignoring request");
    }

    let cert_bytes = match general_purpose::STANDARD_NO_PAD.decode(&cert_base64[1..]) {
        Ok(bytes) => bytes,
        Err(_) => return error("Could not decode certificate base64"),
    };

    context
        .state
        .override_manager
        .add_override(&CertificateDer::from_slice(&cert_bytes).into_owned());
    Ok(())
}

/// [Scheme fetch](https://fetch.spec.whatwg.org#scheme-fetch)
async fn scheme_fetch(
    fetch_params: &mut FetchParams,
    target: Target<'_>,
    done_chan: &mut DoneChannel,
    context: &FetchContext,
) -> Response {
    // Step 1: If fetchParams is canceled, then return the appropriate network error for fetchParams.

    // Step 2: Let request be fetchParams’s request.
    let request = &mut fetch_params.request;
    let url_and_blob_lock = request.current_url_with_blob_claim();

    let scheme = url_and_blob_lock.scheme();
    match scheme {
        "about" if url_and_blob_lock.path() == "blank" => {
            create_blank_reply(url_and_blob_lock.url(), request.timing_type())
        },
        "about" if url_and_blob_lock.path() == "memory" => {
            create_about_memory(url_and_blob_lock.url(), request.timing_type())
        },

        "chrome" if url_and_blob_lock.path() == "allowcert" => {
            if let Err(error) = handle_allowcert_request(request, context).await {
                warn!("Could not handle allowcert request: {error}");
            }
            create_blank_reply(url_and_blob_lock.url(), request.timing_type())
        },

        "http" | "https" => {
            http_fetch(
                fetch_params,
                false,
                false,
                false,
                target,
                done_chan,
                context,
            )
            .await
        },

        _ => match context.protocols.get(scheme) {
            Some(handler) => handler.load(request, done_chan, context).await,
            None => Response::network_error(NetworkError::UnsupportedScheme),
        },
    }
}

fn is_null_body_status(status: &HttpStatus) -> bool {
    matches!(
        status.try_code(),
        Some(StatusCode::SWITCHING_PROTOCOLS) |
            Some(StatusCode::NO_CONTENT) |
            Some(StatusCode::RESET_CONTENT) |
            Some(StatusCode::NOT_MODIFIED)
    )
}

/// <https://fetch.spec.whatwg.org/#should-response-to-request-be-blocked-due-to-nosniff?>
pub fn should_be_blocked_due_to_nosniff(
    destination: Destination,
    response_headers: &HeaderMap,
) -> bool {
    // Step 1
    if !determine_nosniff(response_headers) {
        return false;
    }

    // Step 2
    // Note: an invalid MIME type will produce a `None`.
    let mime_type = extract_mime_type_as_mime(response_headers);

    /// <https://html.spec.whatwg.org/multipage/#scriptingLanguages>
    #[inline]
    fn is_javascript_mime_type(mime_type: &Mime) -> bool {
        let javascript_mime_types: [Mime; 16] = [
            "application/ecmascript".parse().unwrap(),
            "application/javascript".parse().unwrap(),
            "application/x-ecmascript".parse().unwrap(),
            "application/x-javascript".parse().unwrap(),
            "text/ecmascript".parse().unwrap(),
            "text/javascript".parse().unwrap(),
            "text/javascript1.0".parse().unwrap(),
            "text/javascript1.1".parse().unwrap(),
            "text/javascript1.2".parse().unwrap(),
            "text/javascript1.3".parse().unwrap(),
            "text/javascript1.4".parse().unwrap(),
            "text/javascript1.5".parse().unwrap(),
            "text/jscript".parse().unwrap(),
            "text/livescript".parse().unwrap(),
            "text/x-ecmascript".parse().unwrap(),
            "text/x-javascript".parse().unwrap(),
        ];

        javascript_mime_types
            .iter()
            .any(|mime| mime.type_() == mime_type.type_() && mime.subtype() == mime_type.subtype())
    }

    match mime_type {
        // Step 4
        Some(ref mime_type) if destination.is_script_like() => !is_javascript_mime_type(mime_type),
        // Step 5
        Some(ref mime_type) if destination == Destination::Style => {
            mime_type.type_() != mime::TEXT || mime_type.subtype() != mime::CSS
        },

        None if destination == Destination::Style || destination.is_script_like() => true,
        // Step 6
        _ => false,
    }
}

/// <https://fetch.spec.whatwg.org/#should-response-to-request-be-blocked-due-to-mime-type?>
fn should_be_blocked_due_to_mime_type(
    destination: Destination,
    response_headers: &HeaderMap,
) -> bool {
    // Step 1: Let mimeType be the result of extracting a MIME type from response’s header list.
    let mime_type: mime::Mime = match extract_mime_type_as_mime(response_headers) {
        Some(mime_type) => mime_type,
        // Step 2: If mimeType is failure, then return allowed.
        None => return false,
    };

    // Step 3: Let destination be request’s destination.
    // Step 4: If destination is script-like and one of the following is true, then return blocked:
    //    - mimeType’s essence starts with "audio/", "image/", or "video/".
    //    - mimeType’s essence is "text/csv".
    // Step 5: Return allowed.
    destination.is_script_like() &&
        match mime_type.type_() {
            mime::AUDIO | mime::VIDEO | mime::IMAGE => true,
            mime::TEXT if mime_type.subtype() == mime::CSV => true,
            _ => false,
        }
}

/// <https://fetch.spec.whatwg.org/#block-bad-port>
pub fn should_request_be_blocked_due_to_a_bad_port(url: &ServoUrl) -> bool {
    // Step 1. Let url be request’s current URL.
    // NOTE: We receive the request url as an argument

    // Step 2. If url’s scheme is an HTTP(S) scheme and url’s port is a bad port, then return blocked.
    let is_http_scheme = matches!(url.scheme(), "http" | "https");
    let is_bad_port = url.port().is_some_and(is_bad_port);
    if is_http_scheme && is_bad_port {
        return true;
    }

    // Step 3. Return allowed.
    false
}

/// <https://w3c.github.io/webappsec-mixed-content/#should-block-fetch>
pub fn should_request_be_blocked_as_mixed_content(
    request: &Request,
    protocol_registry: &ProtocolRegistry,
) -> bool {
    // Step 1. Return allowed if one or more of the following conditions are met:
    // 1.1. Does settings prohibit mixed security contexts?
    // returns "Does Not Restrict Mixed Security Contexts" when applied to request’s client.
    if do_settings_prohibit_mixed_security_contexts(request) ==
        MixedSecurityProhibited::NotProhibited
    {
        return false;
    }

    // 1.2. request’s URL is a potentially trustworthy URL.
    if is_url_potentially_trustworthy(protocol_registry, &request.current_url()) {
        return false;
    }

    // 1.3. The user agent has been instructed to allow mixed content.

    // 1.4. request’s destination is "document", and request’s target browsing context has
    // no parent browsing context.
    if request.destination == Destination::Document {
        // TODO: request's target browsing context has no parent browsing context
        return false;
    }

    true
}

/// <https://w3c.github.io/webappsec-mixed-content/#should-block-response>
pub fn should_response_be_blocked_as_mixed_content(
    request: &Request,
    response: &Response,
    protocol_registry: &ProtocolRegistry,
) -> bool {
    // Step 1. Return allowed if one or more of the following conditions are met:
    // 1.1. Does settings prohibit mixed security contexts? returns Does Not Restrict Mixed Content
    // when applied to request’s client.
    if do_settings_prohibit_mixed_security_contexts(request) ==
        MixedSecurityProhibited::NotProhibited
    {
        return false;
    }

    // 1.2. response’s url is a potentially trustworthy URL.
    if response
        .actual_response()
        .url()
        .is_some_and(|response_url| is_url_potentially_trustworthy(protocol_registry, response_url))
    {
        return false;
    }

    // 1.3. TODO: The user agent has been instructed to allow mixed content.

    // 1.4. request’s destination is "document", and request’s target browsing context
    // has no parent browsing context.
    if request.destination == Destination::Document {
        // TODO: if requests target browsing context has no parent browsing context
        return false;
    }

    true
}

/// <https://fetch.spec.whatwg.org/#bad-port>
fn is_bad_port(port: u16) -> bool {
    static BAD_PORTS: [u16; 83] = [
        0, 1, 7, 9, 11, 13, 15, 17, 19, 20, 21, 22, 23, 25, 37, 42, 43, 53, 69, 77, 79, 87, 95,
        101, 102, 103, 104, 109, 110, 111, 113, 115, 117, 119, 123, 135, 137, 139, 143, 161, 179,
        389, 427, 465, 512, 513, 514, 515, 526, 530, 531, 532, 540, 548, 554, 556, 563, 587, 601,
        636, 989, 990, 993, 995, 1719, 1720, 1723, 2049, 3659, 4045, 4190, 5060, 5061, 6000, 6566,
        6665, 6666, 6667, 6668, 6669, 6679, 6697, 10080,
    ];

    BAD_PORTS.binary_search(&port).is_ok()
}

// TODO : Investigate and need to revisit again
pub fn is_form_submission_request(request: &Request) -> bool {
    let content_type = request.headers.typed_get::<ContentType>();
    content_type.is_some_and(|ct| {
        let mime: Mime = ct.into();
        mime.type_() == mime::APPLICATION && mime.subtype() == mime::WWW_FORM_URLENCODED
    })
}

/// <https://w3c.github.io/webappsec-upgrade-insecure-requests/#upgrade-request>
fn should_upgrade_request_to_potentially_trustworthy(
    request: &mut Request,
    context: &FetchContext,
) -> bool {
    fn should_upgrade_navigation_request(request: &Request) -> bool {
        // Step 2.1 If request is a form submission, skip the remaining substeps, and continue upgrading request.
        if is_form_submission_request(request) {
            return true;
        }

        // Step 2.2 If request’s client's target browsing context is a nested browsing context,
        // skip the remaining substeps and continue upgrading request.
        if request
            .client
            .as_ref()
            .is_some_and(|client| client.is_nested_browsing_context)
        {
            return true;
        }

        // Step 2.3  Let tuple be a tuple of request’s URL's host and port.
        let tuple = match request.url().origin() {
            ImmutableOrigin::Opaque(_) => None,
            ImmutableOrigin::Tuple(_, host, port) => Some(UpgradeInsecureNavigations {
                host: host.to_string(),
                port,
            }),
        };

        // Step 2.4 If tuple is contained in client's upgrade insecure navigations set,
        // then skip the remaining substeps, and continue upgrading request.
        if let Some(tuple) = tuple &&
            request
                .client
                .as_ref()
                .is_some_and(|client| client.upgrade_insecure_navigations_set.contains(&tuple))
        {
            return true;
        }

        // Step 2.5 Return without further modifying request
        false
    }

    // Step 1. If request is a navigation request,
    if request.is_navigation_request() {
        // Append a header named Upgrade-Insecure-Requests with a value of 1 to
        // request’s header list if any of the following criteria are met:
        // * request’s URL is not a potentially trustworthy URL
        // * request’s URL's host is not a preloadable HSTS host
        // Only the preloaded list is asked, not the hosts learned from response headers.
        if !is_url_potentially_trustworthy(&context.protocols, &request.current_url()) ||
            request
                .current_url()
                .domain()
                .is_none_or(|domain| !is_host_preloaded(domain))
        {
            debug!("Appending the Upgrade-Insecure-Requests header to request’s header list");
            request
                .headers
                .insert("Upgrade-Insecure-Requests", HeaderValue::from_static("1"));
        }

        if !should_upgrade_navigation_request(request) {
            return false;
        }
    }

    // Step 3. Let upgrade state be the result of executing
    // §4.2 Should insecure requests be upgraded for client? upon request's client.
    // Step 4. If upgrade state is "Do Not Upgrade", return without modifying request.
    request
        .client
        .as_ref()
        .is_some_and(|client| client.insecure_requests_policy == InsecureRequestsPolicy::Upgrade)
}

#[derive(Debug, PartialEq)]
pub enum MixedSecurityProhibited {
    Prohibited,
    NotProhibited,
}

/// <https://w3c.github.io/webappsec-mixed-content/#categorize-settings-object>
fn do_settings_prohibit_mixed_security_contexts(request: &Request) -> MixedSecurityProhibited {
    let Some(ref client) = request.client else {
        return MixedSecurityProhibited::NotProhibited;
    };

    let Origin::Origin(ref origin) = client.origin else {
        unreachable!("Settings' origin is never a \"client\"");
    };

    // Step 1. If settings’ origin is a potentially trustworthy origin,
    // then return "Prohibits Mixed Security Contexts".
    // NOTE: Workers created from a data: url are secure if they were created from secure contexts
    if origin.is_potentially_trustworthy() || origin.is_for_data_worker_from_secure_context() {
        return MixedSecurityProhibited::Prohibited;
    }

    // Step 2.2. For each navigable navigable in document’s ancestor navigables:
    // Step 2.2.1. If navigable’s active document's origin is a potentially trustworthy origin,
    // then return "Prohibits Mixed Security Contexts".
    if client.has_trustworthy_ancestor_origin {
        return MixedSecurityProhibited::Prohibited;
    }

    MixedSecurityProhibited::NotProhibited
}

/// <https://w3c.github.io/webappsec-mixed-content/#upgrade-algorithm>
fn should_upgrade_mixed_content_request(
    request: &Request,
    protocol_registry: &ProtocolRegistry,
) -> bool {
    let url = request.url();
    // Step 1.1 : request’s URL is a potentially trustworthy URL.
    if is_url_potentially_trustworthy(protocol_registry, &url) {
        return false;
    }

    // Step 1.2 : request’s URL’s host is an IP address.
    match url.host() {
        Some(Host::Ipv4(_)) | Some(Host::Ipv6(_)) => return false,
        _ => (),
    }

    // Step 1.3
    if do_settings_prohibit_mixed_security_contexts(request) ==
        MixedSecurityProhibited::NotProhibited
    {
        return false;
    }

    // Step 1.4 : request’s destination is not "image", "audio", or "video".
    if !matches!(
        request.destination,
        Destination::Audio | Destination::Image | Destination::Video
    ) {
        return false;
    }

    // Step 1.5 : request’s destination is "image" and request’s initiator is "imageset".
    if request.destination == Destination::Image && request.initiator == Initiator::ImageSet {
        return false;
    }

    true
}
