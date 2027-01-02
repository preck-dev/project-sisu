/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

#![deny(unsafe_code)]

use std::collections::VecDeque;
use std::collections::hash_map::Entry;
use std::fmt::{self, Debug, Display};
use std::net::SocketAddr;
use std::sync::{LazyLock, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use bytes::Bytes;
use content_security_policy::{self as csp};
use cookie::Cookie;
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, unbounded};
use headers::{ContentType, HeaderMapExt, ReferrerPolicy as ReferrerPolicyHeader};
use http::{HeaderMap, HeaderValue, StatusCode, header};
use hyper_serde::Serde;
use hyper_util::client::legacy::Error as HyperError;
use malloc_size_of::malloc_size_of_is_0;
use malloc_size_of_derive::MallocSizeOf;
use mime::Mime;
use parking_lot::RwLock;
use pixels::CorsStatus;
use profile_traits::generic_callback::GenericCallback as ProfileGenericCallback;
use profile_traits::mem::ReportsChan;
use profile_traits::time::ProfilerChan;
use profile_traits::{
    generic_callback as profile_generic_callback, generic_channel as profile_generic_channel,
};
use rand::{Rng, rng};
use request::{RequestId, UnreadableReport};
use rustc_hash::FxHashMap;
use rustls::{CipherSuite, NamedGroup, ProtocolVersion};
use rustls_pki_types::CertificateDer;
use serde::{Deserialize, Serialize};
use serde_with::{FromInto, serde_as};
use servo_base::generic_channel::{
    self, CallbackSetter, GenericCallback, GenericOneshotSender, GenericReceiver, GenericSend,
    GenericSender, SendResult,
};
use servo_base::id::{CookieStoreId, HistoryStateId, PipelineId};
use servo_url::{ImmutableOrigin, ServoUrl};
use uuid::Uuid;

use crate::response::RedirectTaint;
use crate::third_party::Partition;
pub use crate::turns::{MOST_FETCHES_AHEAD, MOST_FETCHES_AT_ONCE};
use crate::turns::{Turns, goes_ahead};

/// Identifies a pending asynchronous cookie operation initiated by the embedder.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct CookieOperationId(pub u64);

use crate::fetch::headers::determine_nosniff;
use crate::filemanager_thread::{FileManagerThreadMsg, ReadFileProgress, RelativePos};
use crate::http_status::HttpStatus;
use crate::mime_classifier::{ApacheBugFlag, MimeClassifier};
use crate::request::{Request, RequestBuilder, RequestMode};
use crate::response::{
    OpaqueResponseBody, OpaqueResponseBodySender, Response, ResponseInit, opaque_response_body,
};

pub mod blob_url_store;
pub mod fetch;
pub mod filemanager_thread;
pub mod http_status;
pub mod image_cache;
pub mod mime_classifier;
pub mod policy_container;
pub mod pub_domains;
pub mod quality;
pub mod request;
pub(crate) mod resource_fetch_timing;
pub mod response;
pub mod third_party;
#[doc(hidden)]
pub mod turns;
pub use resource_fetch_timing::{
    ConnectionTimingInfo, RedirectEndValue, RedirectStartValue, ResourceAttribute,
    ResourceFetchTiming, ResourceFetchTimingContainer, ResourceTimeValue, ResourceTimingType,
};

/// <https://fetch.spec.whatwg.org/#document-accept-header-value>
pub const DOCUMENT_ACCEPT_HEADER_VALUE: HeaderValue =
    HeaderValue::from_static("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8");

/// How long a caller that clears cookies waits to hear that the file on the disk holds it. A
/// disk that does not answer holds up the clearing, and not the caller for ever.
pub const CLEARING_WAIT: Duration = Duration::from_secs(5);

/// A loading context, for context-specific sniffing, as defined in
/// <https://mimesniff.spec.whatwg.org/#context-specific-sniffing>
#[derive(Clone, Debug, Deserialize, MallocSizeOf, Serialize)]
pub enum LoadContext {
    Browsing,
    Image,
    AudioVideo,
    Plugin,
    Style,
    Script,
    Font,
    TextTrack,
    CacheManifest,
}

#[derive(Clone, Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct CustomResponse {
    #[serde(
        deserialize_with = "::hyper_serde::deserialize",
        serialize_with = "::hyper_serde::serialize"
    )]
    pub headers: HeaderMap,
    #[serde(
        deserialize_with = "::hyper_serde::deserialize",
        serialize_with = "::hyper_serde::serialize"
    )]
    pub raw_status: (StatusCode, String),
    pub body: Vec<u8>,
}

impl CustomResponse {
    pub fn new(
        headers: HeaderMap,
        raw_status: (StatusCode, String),
        body: Vec<u8>,
    ) -> CustomResponse {
        CustomResponse {
            headers,
            raw_status,
            body,
        }
    }
}

#[derive(Clone, Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct CustomResponseMediator {
    pub response_chan: GenericCallback<Option<CustomResponse>>,
    pub load_url: ServoUrl,
}

/// [Policies](https://w3c.github.io/webappsec-referrer-policy/#referrer-policy-states)
/// for providing a referrer header for a request
#[derive(Clone, Copy, Debug, Default, Deserialize, MallocSizeOf, PartialEq, Serialize)]
pub enum ReferrerPolicy {
    /// ""
    EmptyString,
    /// "no-referrer"
    NoReferrer,
    /// "no-referrer-when-downgrade"
    NoReferrerWhenDowngrade,
    /// "origin"
    Origin,
    /// "same-origin"
    SameOrigin,
    /// "origin-when-cross-origin"
    OriginWhenCrossOrigin,
    /// "unsafe-url"
    UnsafeUrl,
    /// "strict-origin"
    StrictOrigin,
    /// "strict-origin-when-cross-origin"
    #[default]
    StrictOriginWhenCrossOrigin,
}

impl ReferrerPolicy {
    /// <https://html.spec.whatwg.org/multipage/#meta-referrer>
    pub fn from_with_legacy(value: &str) -> Self {
        // Step 5. If value is one of the values given in the first column of the following table,
        // then set value to the value given in the second column:
        if value.eq_ignore_ascii_case("never") {
            ReferrerPolicy::NoReferrer
        } else if value.eq_ignore_ascii_case("default") {
            ReferrerPolicy::StrictOriginWhenCrossOrigin
        } else if value.eq_ignore_ascii_case("always") {
            ReferrerPolicy::UnsafeUrl
        } else if value.eq_ignore_ascii_case("origin-when-crossorigin") {
            ReferrerPolicy::OriginWhenCrossOrigin
        } else {
            ReferrerPolicy::from(value)
        }
    }

    /// <https://w3c.github.io/webappsec-referrer-policy/#parse-referrer-policy-from-header>
    pub fn parse_header_for_response(headers: &Option<Serde<HeaderMap>>) -> Self {
        // Step 4. Return policy.
        headers
            .as_ref()
            // Step 1. Let policy-tokens be the result of extracting header list values given `Referrer-Policy` and response’s header list.
            .and_then(|headers| headers.typed_get::<ReferrerPolicyHeader>())
            // Step 2-3.
            .into()
    }
}

impl From<&str> for ReferrerPolicy {
    /// <https://html.spec.whatwg.org/multipage/#referrer-policy-attribute>
    fn from(value: &str) -> Self {
        if value.eq_ignore_ascii_case("no-referrer") {
            ReferrerPolicy::NoReferrer
        } else if value.eq_ignore_ascii_case("no-referrer-when-downgrade") {
            ReferrerPolicy::NoReferrerWhenDowngrade
        } else if value.eq_ignore_ascii_case("origin") {
            ReferrerPolicy::Origin
        } else if value.eq_ignore_ascii_case("same-origin") {
            ReferrerPolicy::SameOrigin
        } else if value.eq_ignore_ascii_case("strict-origin") {
            ReferrerPolicy::StrictOrigin
        } else if value.eq_ignore_ascii_case("strict-origin-when-cross-origin") {
            ReferrerPolicy::StrictOriginWhenCrossOrigin
        } else if value.eq_ignore_ascii_case("origin-when-cross-origin") {
            ReferrerPolicy::OriginWhenCrossOrigin
        } else if value.eq_ignore_ascii_case("unsafe-url") {
            ReferrerPolicy::UnsafeUrl
        } else {
            ReferrerPolicy::EmptyString
        }
    }
}

impl Display for ReferrerPolicy {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let string = match self {
            ReferrerPolicy::EmptyString => "",
            ReferrerPolicy::NoReferrer => "no-referrer",
            ReferrerPolicy::NoReferrerWhenDowngrade => "no-referrer-when-downgrade",
            ReferrerPolicy::Origin => "origin",
            ReferrerPolicy::SameOrigin => "same-origin",
            ReferrerPolicy::OriginWhenCrossOrigin => "origin-when-cross-origin",
            ReferrerPolicy::UnsafeUrl => "unsafe-url",
            ReferrerPolicy::StrictOrigin => "strict-origin",
            ReferrerPolicy::StrictOriginWhenCrossOrigin => "strict-origin-when-cross-origin",
        };
        write!(formatter, "{string}")
    }
}

/// <https://w3c.github.io/webappsec-referrer-policy/#parse-referrer-policy-from-header>
impl From<Option<ReferrerPolicyHeader>> for ReferrerPolicy {
    fn from(header: Option<ReferrerPolicyHeader>) -> Self {
        // Step 2. Let policy be the empty string.
        // Step 3. For each token in policy-tokens, if token is a referrer policy and token is not the empty string, then set policy to token.
        header.map_or(ReferrerPolicy::EmptyString, |policy| match policy {
            ReferrerPolicyHeader::NO_REFERRER => ReferrerPolicy::NoReferrer,
            ReferrerPolicyHeader::NO_REFERRER_WHEN_DOWNGRADE => {
                ReferrerPolicy::NoReferrerWhenDowngrade
            },
            ReferrerPolicyHeader::SAME_ORIGIN => ReferrerPolicy::SameOrigin,
            ReferrerPolicyHeader::ORIGIN => ReferrerPolicy::Origin,
            ReferrerPolicyHeader::ORIGIN_WHEN_CROSS_ORIGIN => ReferrerPolicy::OriginWhenCrossOrigin,
            ReferrerPolicyHeader::UNSAFE_URL => ReferrerPolicy::UnsafeUrl,
            ReferrerPolicyHeader::STRICT_ORIGIN => ReferrerPolicy::StrictOrigin,
            ReferrerPolicyHeader::STRICT_ORIGIN_WHEN_CROSS_ORIGIN => {
                ReferrerPolicy::StrictOriginWhenCrossOrigin
            },
        })
    }
}

impl From<ReferrerPolicy> for ReferrerPolicyHeader {
    fn from(referrer_policy: ReferrerPolicy) -> Self {
        match referrer_policy {
            ReferrerPolicy::NoReferrer => ReferrerPolicyHeader::NO_REFERRER,
            ReferrerPolicy::NoReferrerWhenDowngrade => {
                ReferrerPolicyHeader::NO_REFERRER_WHEN_DOWNGRADE
            },
            ReferrerPolicy::SameOrigin => ReferrerPolicyHeader::SAME_ORIGIN,
            ReferrerPolicy::Origin => ReferrerPolicyHeader::ORIGIN,
            ReferrerPolicy::OriginWhenCrossOrigin => ReferrerPolicyHeader::ORIGIN_WHEN_CROSS_ORIGIN,
            ReferrerPolicy::UnsafeUrl => ReferrerPolicyHeader::UNSAFE_URL,
            ReferrerPolicy::StrictOrigin => ReferrerPolicyHeader::STRICT_ORIGIN,
            ReferrerPolicy::EmptyString | ReferrerPolicy::StrictOriginWhenCrossOrigin => {
                ReferrerPolicyHeader::STRICT_ORIGIN_WHEN_CROSS_ORIGIN
            },
        }
    }
}

// FIXME: https://github.com/servo/servo/issues/34591
#[expect(clippy::large_enum_variant)]
#[derive(Debug, Deserialize, Serialize)]
pub enum FetchResponseMsg {
    /// The first process of a browser with content processes has read the request and passed it
    /// on. Only a request with [`RequestBuilder::wants_acceptance`] is answered so, and the
    /// [`FetchThread`] keeps it to itself.
    Accepted(RequestId),
    // todo: should have fields for transmitted/total bytes
    ProcessRequestBody(RequestId),
    // todo: send more info about the response (or perhaps the entire Response)
    ProcessResponse(RequestId, Result<FetchMetadata, NetworkError>),
    ProcessResponseChunk(RequestId, Bytes),
    ProcessResponseEOF(RequestId, Result<(), NetworkError>, ResourceFetchTiming),
    ProcessCspViolations(RequestId, Vec<csp::Violation>),
    ProcessContentLength(RequestId, usize),
}

impl FetchResponseMsg {
    pub fn request_id(&self) -> RequestId {
        match self {
            FetchResponseMsg::Accepted(id) |
            FetchResponseMsg::ProcessRequestBody(id) |
            FetchResponseMsg::ProcessResponse(id, ..) |
            FetchResponseMsg::ProcessResponseChunk(id, ..) |
            FetchResponseMsg::ProcessResponseEOF(id, ..) |
            FetchResponseMsg::ProcessCspViolations(id, ..) |
            FetchResponseMsg::ProcessContentLength(id, _) => *id,
        }
    }
}

pub trait FetchTaskTarget {
    /// <https://fetch.spec.whatwg.org/#process-request-body>
    ///
    /// Fired when a chunk of the request body is transmitted
    fn process_request_body(&mut self, request: &Request);

    /// <https://fetch.spec.whatwg.org/#process-response>
    ///
    /// Fired when headers are received
    fn process_response(&mut self, request: &Request, response: &Response);

    /// Fired when a chunk of response content is received
    fn process_response_chunk(&mut self, request: &Request, chunk: bytes::Bytes);

    /// <https://fetch.spec.whatwg.org/#process-response-end-of-file>
    ///
    /// Fired when the response is fully fetched
    fn process_response_eof(&mut self, request: &Request, response: &Response);

    fn process_csp_violations(&mut self, request: &Request, violations: Vec<csp::Violation>);

    /// Tell the listener that have a hint of how long the content is. This will be sent at most once.
    fn process_response_length_hint(&mut self, request_id: &Request, length: usize);

    /// Servo internal. Called at most once per HTTP response when backpressure has been requested.
    /// Returning true here means that this target takes responsibility for requesting more bytes.
    /// Returning false will automatically request all bytes until a new limit is requested.
    ///
    /// Returning true and failing to request more bytes may result in a deadlock.
    fn accept_backpressure(&mut self) -> bool {
        false
    }
}

/// <https://fetch.spec.whatwg.org/#concept-filtered-response>
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ExposedMetadata {
    pub final_url: ServoUrl,
    pub headers: Serde<HeaderMap>,
    pub status: HttpStatus,
    pub redirected: bool,
}

impl From<Metadata> for ExposedMetadata {
    fn from(value: Metadata) -> Self {
        ExposedMetadata {
            final_url: value.final_url,
            headers: value.headers.unwrap_or_else(|| Serde(HeaderMap::new())),
            status: value.status,
            redirected: value.redirected,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub enum FilteredMetadata {
    Basic(ExposedMetadata),
    Cors(ExposedMetadata),
    Opaque,
    OpaqueRedirect(ServoUrl),
}

impl From<FetchMetadata> for Metadata {
    fn from(value: FetchMetadata) -> Self {
        match value {
            FetchMetadata::Unfiltered(metadata) => metadata,
            FetchMetadata::Filtered {
                filtered: _,
                unsafe_,
            } => unsafe_,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub enum FetchMetadata {
    Unfiltered(Metadata),
    Filtered {
        filtered: FilteredMetadata,
        unsafe_: Metadata,
    },
}

impl FetchMetadata {
    pub fn metadata(&self) -> &Metadata {
        match self {
            Self::Unfiltered(metadata) => metadata,
            Self::Filtered { unsafe_, .. } => unsafe_,
        }
    }

    /// <https://html.spec.whatwg.org/multipage/#cors-cross-origin>
    pub fn cors_status(&self) -> CorsStatus {
        if let Self::Filtered { filtered, .. } = self {
            match filtered {
                FilteredMetadata::Basic(_) | FilteredMetadata::Cors(_) => CorsStatus::Safe,
                FilteredMetadata::Opaque | FilteredMetadata::OpaqueRedirect(_) => {
                    CorsStatus::Unsafe
                },
            }
        } else {
            CorsStatus::Safe
        }
    }
}

pub struct ChannelFetchTaskTarget {
    pub sender: GenericCallback<FetchResponseMsg>,
    pub expect_backpressure: bool,
    retain_response_for_cache: bool,
    opaque_body: Option<OpaqueResponseBodySender>,
    /// The process that asked (issue #1450).
    writer: UnreadableReport,
}

impl ChannelFetchTaskTarget {
    /// <https://fetch.spec.whatwg.org/#concept-fetch>
    #[expect(clippy::fn_params_excessive_bools)]
    pub fn new(
        sender: GenericCallback<FetchResponseMsg>,
        expect_backpressure: bool,
        retain_response_for_cache: bool,
        writer: UnreadableReport,
    ) -> Self {
        Self {
            sender,
            expect_backpressure,
            retain_response_for_cache,
            opaque_body: None,
            writer,
        }
    }
}

impl FetchTaskTarget for ChannelFetchTaskTarget {
    fn process_request_body(&mut self, request: &Request) {
        let _ = self
            .sender
            .send(FetchResponseMsg::ProcessRequestBody(request.id));
    }

    /// <https://fetch.spec.whatwg.org/#fetch-finale>
    fn process_response(&mut self, request: &Request, response: &Response) {
        let metadata = response.metadata().and_then(|mut metadata| {
            // A new document has the times of its request while it is being parsed.
            if request.mode == RequestMode::Navigate {
                let timing = Some(response.get_resource_timing().inner().for_the_asker(true));
                match &mut metadata {
                    FetchMetadata::Unfiltered(metadata) => metadata.timing = timing,
                    FetchMetadata::Filtered { unsafe_, .. } => unsafe_.timing = timing,
                }
            }
            if !self.retain_response_for_cache {
                return Ok(metadata);
            }
            // Step 6: Let internalResponse be response, if response is a network error; otherwise
            // response’s internal response.
            let internal = response.actual_response();
            let mut cached = CacheResponseMetadata::from_internal_response(internal, None);
            let internal_metadata = match &mut metadata {
                FetchMetadata::Unfiltered(metadata) => metadata,
                FetchMetadata::Filtered { filtered, unsafe_ } => {
                    if matches!(
                        filtered,
                        FilteredMetadata::Opaque | FilteredMetadata::OpaqueRedirect(_)
                    ) {
                        let (body, completion) =
                            opaque_response_body(self.writer).map_err(|error| {
                                NetworkError::ResourceLoadError(format!(
                                    "Could not create opaque response body channel: {error:?}"
                                ))
                            })?;
                        cached.opaque_body = Some(body);
                        self.opaque_body = Some(completion);
                    }
                    unsafe_
                },
            };
            internal_metadata.cache_response = Some(Box::new(cached));
            Ok(metadata)
        });
        // Step 5: If fetchParams’s process response is non-null, then queue a fetch task given
        // fetchParams’s task destination to run fetchParams’s process response given response.
        let _ = self
            .sender
            .send(FetchResponseMsg::ProcessResponse(request.id, metadata));
    }

    fn process_response_chunk(&mut self, request: &Request, chunk: bytes::Bytes) {
        let _ = self
            .sender
            .send(FetchResponseMsg::ProcessResponseChunk(request.id, chunk));
    }

    /// <https://fetch.spec.whatwg.org/#fetch-finale>
    fn process_response_eof(&mut self, request: &Request, response: &Response) {
        let result = response
            .get_network_error()
            .map_or_else(|| Ok(()), |network_error| Err(network_error.clone()));
        let timing = response
            .get_resource_timing()
            .inner()
            .for_the_asker(request.mode == RequestMode::Navigate);

        if let Some(completion) = self.opaque_body.take() {
            let body = if response.aborted.load(std::sync::atomic::Ordering::Acquire) {
                Err(NetworkError::LoadCancelled)
            } else {
                result
                    .clone()
                    .map(|()| response.actual_response().body.clone())
            };
            let _ = completion.send(Some(body));
        }
        // Step 4.3.2: If fetchParams’s process response end-of-body is non-null, then run
        // fetchParams’s process response end-of-body given response.
        let _ = self.sender.send(FetchResponseMsg::ProcessResponseEOF(
            request.id, result, timing,
        ));
    }

    fn process_csp_violations(&mut self, request: &Request, violations: Vec<csp::Violation>) {
        let _ = self.sender.send(FetchResponseMsg::ProcessCspViolations(
            request.id, violations,
        ));
    }

    fn process_response_length_hint(&mut self, request: &Request, length: usize) {
        let _ = self
            .sender
            .send(FetchResponseMsg::ProcessContentLength(request.id, length));
    }

    fn accept_backpressure(&mut self) -> bool {
        self.expect_backpressure
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, MallocSizeOf, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TlsSecurityState {
    /// The connection used to fetch this resource was not secure.
    #[default]
    Insecure,
    /// This resource was transferred over a connection that used weak encryption.
    Weak,
    /// A security error prevented the resource from being loaded.
    Broken,
    /// The connection used to fetch this resource was secure.
    Secure,
}

impl Display for TlsSecurityState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = match self {
            TlsSecurityState::Insecure => "insecure",
            TlsSecurityState::Weak => "weak",
            TlsSecurityState::Broken => "broken",
            TlsSecurityState::Secure => "secure",
        };
        f.write_str(text)
    }
}

#[serde_as]
#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct ServoProtocolVersion(#[serde_as(as = "FromInto<u16>")] pub ProtocolVersion);

impl malloc_size_of::MallocSizeOf for ServoProtocolVersion {
    fn size_of(&self, _: &mut malloc_size_of::MallocSizeOfOps) -> usize {
        0
    }
}

impl std::fmt::Debug for ServoProtocolVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            ProtocolVersion::SSLv2 => write!(f, "SSL 2.0"),
            ProtocolVersion::SSLv3 => write!(f, "SSL 3.0"),
            ProtocolVersion::TLSv1_0 => write!(f, "TLS 1.0"),
            ProtocolVersion::TLSv1_1 => write!(f, "TLS 1.1"),
            ProtocolVersion::TLSv1_2 => write!(f, "TLS 1.2"),
            ProtocolVersion::TLSv1_3 => write!(f, "TLS 1.3"),
            ProtocolVersion::DTLSv1_0 => write!(f, "DTLS 1.0"),
            ProtocolVersion::DTLSv1_2 => write!(f, "DTLS 1.2"),
            ProtocolVersion::DTLSv1_3 => write!(f, "DTLS 1.3"),
            ProtocolVersion::Unknown(value) => write!(f, "Unknown ({value})"),
            _ => write!(f, "Not yet implemented"),
        }
    }
}

#[serde_as]
#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct ServoCipherSuite(#[serde_as(as = "FromInto<u16>")] pub CipherSuite);

impl malloc_size_of::MallocSizeOf for ServoCipherSuite {
    fn size_of(&self, _: &mut malloc_size_of::MallocSizeOfOps) -> usize {
        0
    }
}

impl std::fmt::Debug for ServoCipherSuite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.0)
    }
}

#[serde_as]
#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct ServoNamedGroup(#[serde_as(as = "FromInto<u16>")] pub NamedGroup);

impl malloc_size_of::MallocSizeOf for ServoNamedGroup {
    fn size_of(&self, _: &mut malloc_size_of::MallocSizeOfOps) -> usize {
        0
    }
}

impl std::fmt::Debug for ServoNamedGroup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.0)
    }
}

#[derive(Clone, Debug, Default, Deserialize, MallocSizeOf, PartialEq, Serialize)]
pub struct TlsSecurityInfo {
    // "insecure", "weak", "broken", "secure".
    #[serde(default)]
    pub state: TlsSecurityState,
    // Reasons explaining why the negotiated parameters are considered weak.
    pub weakness_reasons: Vec<String>,
    // Negotiated TLS protocol version (e.g. "TLS 1.3").
    pub protocol_version: Option<ServoProtocolVersion>,
    // Negotiated cipher suite identifier.
    pub cipher_suite: Option<ServoCipherSuite>,
    // Negotiated key exchange group.
    pub kea_group_name: Option<ServoNamedGroup>,
    // Signature scheme used for certificate verification.
    pub signature_scheme_name: Option<String>,
    // Negotiated ALPN protocol (e.g. "h2" for HTTP/2, "http/1.1" for HTTP/1.1).
    pub alpn_protocol: Option<String>,
    // Server certificate chain encoded as DER bytes, leaf first.
    pub certificate_chain_der: Vec<Vec<u8>>,
    // Certificate Transparency status, if provided.
    pub certificate_transparency: Option<String>,
    // HTTP Strict Transport Security flag.
    pub hsts: bool,
    // HTTP Public Key Pinning flag (always false, kept for parity).
    pub hpkp: bool,
    // Encrypted Client Hello usage flag.
    pub used_ech: bool,
    // Delegated credentials usage flag.
    pub used_delegated_credentials: bool,
    // OCSP stapling usage flag.
    pub used_ocsp: bool,
    // Private DNS usage flag.
    pub used_private_dns: bool,
}

impl FetchTaskTarget for ProfileGenericCallback<WebSocketNetworkEvent> {
    fn process_request_body(&mut self, _: &Request) {}
    fn process_response(&mut self, _: &Request, response: &Response) {
        if response.is_network_error() {
            let _ = self.send(WebSocketNetworkEvent::Fail);
        }
    }
    fn process_response_chunk(&mut self, _: &Request, _: bytes::Bytes) {}
    fn process_response_eof(&mut self, _: &Request, _: &Response) {}
    fn process_csp_violations(&mut self, _: &Request, violations: Vec<csp::Violation>) {
        let _ = self.send(WebSocketNetworkEvent::ReportCSPViolations(violations));
    }
    fn process_response_length_hint(&mut self, _: &Request, _: usize) {}
}

/// A fetch task that discards all data it's sent,
/// useful when speculatively prefetching data that we don't need right
/// now, but might need in the future.
pub struct DiscardFetch;

impl FetchTaskTarget for DiscardFetch {
    fn process_request_body(&mut self, _: &Request) {}
    fn process_response(&mut self, _: &Request, _: &Response) {}
    fn process_response_chunk(&mut self, _: &Request, _: bytes::Bytes) {}
    fn process_response_eof(&mut self, _: &Request, _: &Response) {}
    fn process_csp_violations(&mut self, _: &Request, _: Vec<csp::Violation>) {}
    fn process_response_length_hint(&mut self, _: &Request, _: usize) {}
}

/// Handle to an async runtime,
/// only used to shut it down for now.
pub trait AsyncRuntime: Send {
    fn shutdown(&mut self);
}

/// Handle to a resource thread
pub type CoreResourceThread = GenericSender<CoreResourceMsg>;

// FIXME: Originally we will construct an Arc<ResourceThread> from ResourceThread
// in script_thread to avoid some performance pitfall. Now we decide to deal with
// the "Arc" hack implicitly in future.
// See discussion: http://logs.glob.uno/?c=mozilla%23servo&s=16+May+2016&e=16+May+2016#c430412
// See also: https://github.com/servo/servo/blob/735480/components/script/script_thread.rs#L313
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ResourceThreads {
    pub core_thread: CoreResourceThread,
}

impl ResourceThreads {
    pub fn new(core_thread: CoreResourceThread) -> ResourceThreads {
        ResourceThreads { core_thread }
    }

    // A private session's thread leaves when the session is over, maybe while it is asked. Then
    // no answer comes: each call here that waits for one returns, with nothing.

    /// A blob URL entry for a slice of the file `parent`. `None` if the file manager refuses,
    /// or does not answer.
    pub fn add_sliced_blob_url_entry(
        &self,
        parent: Uuid,
        rel_pos: RelativePos,
        type_string: String,
        origin: ImmutableOrigin,
        partition: Partition,
        time_profiler: ProfilerChan,
    ) -> Option<Uuid> {
        let Some((sender, receiver)) = profile_generic_channel::channel(time_profiler) else {
            log::warn!("A slice of a blob is not made: no channel could be made");
            return None;
        };
        let _ = self.core_thread.send(CoreResourceMsg::ToFileManager(
            FileManagerThreadMsg::AddSlicedURLEntry(
                parent,
                rel_pos,
                type_string,
                sender,
                origin,
                partition,
            ),
        ));
        receiver.recv().ok()?.ok()
    }

    /// Make the blob URL of the file `id` valid. `false` if that fails or is not answered.
    pub fn activate_blob_url(
        &self,
        id: Uuid,
        origin: ImmutableOrigin,
        partition: Partition,
        time_profiler: ProfilerChan,
    ) -> bool {
        let Some((sender, receiver)) = profile_generic_channel::channel(time_profiler) else {
            log::warn!("A blob URL is not made valid: no channel could be made");
            return false;
        };
        let _ = self.core_thread.send(CoreResourceMsg::ToFileManager(
            FileManagerThreadMsg::ActivateBlobURL(id, sender, origin, partition),
        ));
        matches!(receiver.recv(), Ok(Ok(())))
    }

    pub fn revoke_blob_url(
        &self,
        id: Uuid,
        origin: ImmutableOrigin,
        partition: Partition,
        time_profiler: ProfilerChan,
    ) {
        let Some((sender, receiver)) = profile_generic_channel::channel(time_profiler) else {
            log::warn!("A blob URL is not revoked: no channel could be made");
            return;
        };
        let _ = self.core_thread.send(CoreResourceMsg::ToFileManager(
            FileManagerThreadMsg::RevokeBlobURL(id, origin, sender, partition),
        ));
        let _ = receiver.recv();
    }

    /// The bytes of the file `id`. An error if it cannot be read, or if no answer comes.
    #[expect(clippy::result_unit_err)]
    pub fn read_blob_file(
        &self,
        id: Uuid,
        origin: ImmutableOrigin,
        time_profiler: ProfilerChan,
    ) -> Result<Vec<u8>, ()> {
        let (callback, receiver) =
            profile_generic_callback::GenericCallback::new_blocking(time_profiler)
                .map_err(|_| ())?;
        let _ = self.core_thread.send(CoreResourceMsg::ToFileManager(
            FileManagerThreadMsg::ReadFile(callback, id, RelativePos::full_range(), origin),
        ));
        let mut bytes = Vec::new();
        loop {
            match receiver.recv().map_err(|_| ())?.map_err(|_| ())? {
                ReadFileProgress::Meta(blob_buf) => bytes.extend_from_slice(&blob_buf.bytes),
                ReadFileProgress::Partial(bytes_in) => bytes.extend_from_slice(&bytes_in),
                ReadFileProgress::EOF => return Ok(bytes),
            }
        }
    }

    pub fn cache_entries(&self) -> Vec<CacheEntryDescriptor> {
        let Some((sender, receiver)) = generic_channel::channel() else {
            log::warn!("The cache is not listed: no channel could be made");
            return Vec::new();
        };
        let _ = self
            .core_thread
            .send(CoreResourceMsg::GetCacheEntries(sender));
        receiver.recv().unwrap_or_default()
    }

    pub fn clear_cache(&self) {
        // NOTE: Messages used in these methods are currently handled
        // synchronously on the backend without consulting other threads, so
        // waiting for the response here cannot deadlock. If the backend
        // handling ever becomes asynchronous or involves sending messages
        // back to the originating thread, this code will need to be revisited
        // to avoid potential deadlocks.
        let Some((sender, receiver)) = generic_channel::channel() else {
            log::warn!("The cache is not cleared: no channel could be made");
            return;
        };
        let _ = self
            .core_thread
            .send(CoreResourceMsg::ClearCache(Some(sender)));
        let _ = receiver.recv();
    }

    pub fn cookies(&self) -> Vec<SiteDescriptor> {
        let Some((sender, receiver)) = generic_channel::channel() else {
            log::warn!("Cookies are not listed: no channel could be made");
            return Vec::new();
        };
        let _ = self.core_thread.send(CoreResourceMsg::ListCookies(sender));
        receiver.recv().unwrap_or_default()
    }

    /// Clear the cookies of `sites`, and what else the network keeps for them
    /// ([`CoreResourceMsg::DeleteCookiesForSites`]).
    ///
    /// Returns whether the clearing is on the disk: false if the file could not be written, or
    /// if there is no answer within [`CLEARING_WAIT`].
    pub fn clear_cookies_for_sites(&self, sites: &[&str]) -> bool {
        let sites = sites.iter().map(|site| site.to_string()).collect();
        let Some((sender, receiver)) = generic_channel::channel() else {
            log::warn!("Cookies of sites are not cleared: no channel could be made");
            return false;
        };
        let _ = self
            .core_thread
            .send(CoreResourceMsg::DeleteCookiesForSites(sites, sender));
        receiver.try_recv_timeout(CLEARING_WAIT).unwrap_or(false)
    }

    /// Clear all cookies. Returns what [`Self::clear_cookies_for_sites`] does.
    pub fn clear_cookies(&self) -> bool {
        let Some((sender, receiver)) = generic_channel::channel() else {
            log::warn!("Cookies are not cleared: no channel could be made");
            return false;
        };
        let _ = self
            .core_thread
            .send(CoreResourceMsg::DeleteCookies(None, Some(sender)));
        receiver.try_recv_timeout(CLEARING_WAIT).unwrap_or(false)
    }

    pub fn cookies_for_url(&self, url: ServoUrl, source: CookieSource) -> Vec<Cookie<'static>> {
        let Some((sender, receiver)) = generic_channel::channel() else {
            log::warn!("The cookies of an address are not read: no channel could be made");
            return Vec::new();
        };
        let _ = self
            .core_thread
            .send(CoreResourceMsg::GetCookiesForUrl(url, sender, source));
        receiver
            .recv()
            .unwrap_or_default()
            .into_iter()
            .map(|cookie| cookie.into_inner())
            .collect()
    }

    /// Clear the cookies with no expiry. Returns what [`Self::clear_cookies_for_sites`] does.
    pub fn clear_session_cookies(&self) -> bool {
        let Some((sender, receiver)) = generic_channel::channel() else {
            log::warn!("Session cookies are not cleared: no channel could be made");
            return false;
        };
        let _ = self
            .core_thread
            .send(CoreResourceMsg::DeleteSessionCookies(sender));
        receiver.try_recv_timeout(CLEARING_WAIT).unwrap_or(false)
    }

    pub fn set_cookie_for_url(&self, url: ServoUrl, cookie: Cookie<'static>, source: CookieSource) {
        let _ = self.core_thread.send(CoreResourceMsg::SetCookieForUrl(
            url,
            Serde(cookie),
            source,
            None,
        ));
    }

    pub fn set_cookie_for_url_sync(
        &self,
        url: ServoUrl,
        cookie: Cookie<'static>,
        source: CookieSource,
    ) {
        let Some((sender, receiver)) = generic_channel::channel() else {
            log::warn!("A cookie is not set: no channel could be made");
            return;
        };
        let _ = self.core_thread.send(CoreResourceMsg::SetCookieForUrl(
            url,
            Serde(cookie),
            source,
            Some(sender),
        ));
        let _ = receiver.recv();
    }

    pub fn cookies_for_url_async(
        &self,
        id: CookieOperationId,
        url: ServoUrl,
        source: CookieSource,
    ) {
        let _ = self
            .core_thread
            .send(CoreResourceMsg::EmbedderGetCookiesForUrl(id, url, source));
    }

    pub fn set_cookie_for_url_async(
        &self,
        id: CookieOperationId,
        url: ServoUrl,
        cookie: Cookie<'static>,
        source: CookieSource,
    ) {
        let _ = self
            .core_thread
            .send(CoreResourceMsg::EmbedderSetCookieForUrl(
                id,
                url,
                Serde(cookie),
                source,
            ));
    }

    pub fn clear_cookies_async(&self, id: CookieOperationId) {
        let _ = self
            .core_thread
            .send(CoreResourceMsg::EmbedderClearCookies(id));
    }

    pub fn clear_session_cookies_async(&self, id: CookieOperationId) {
        let _ = self
            .core_thread
            .send(CoreResourceMsg::EmbedderClearSessionCookies(id));
    }

    pub fn store_cache_to_disk(&self, sender: GenericSender<()>) {
        let _ = self
            .core_thread
            .send(CoreResourceMsg::StoreCacheToDisk(sender));
    }
}

impl GenericSend<CoreResourceMsg> for ResourceThreads {
    fn send(&self, msg: CoreResourceMsg) -> SendResult {
        self.core_thread.send(msg)
    }

    fn sender(&self) -> GenericSender<CoreResourceMsg> {
        self.core_thread.clone()
    }
}

// Ignore the sub-fields
malloc_size_of_is_0!(ResourceThreads);

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub enum IncludeSubdomains {
    Included,
    NotIncluded,
}

#[derive(Debug, Deserialize, MallocSizeOf, Serialize)]
pub enum MessageData {
    Text(String),
    Binary(Vec<u8>),
}

#[derive(Debug, Deserialize, Serialize, MallocSizeOf)]
pub enum WebSocketDomAction {
    /// Abort connection establishment, even if the network has already connected.
    Abort,
    SendMessage(MessageData),
    Close(Option<u16>, Option<String>),
}

#[derive(Debug, Deserialize, Serialize)]
pub enum WebSocketNetworkEvent {
    ReportCSPViolations(Vec<csp::Violation>),
    ConnectionEstablished { protocol_in_use: Option<String> },
    MessageReceived(MessageData),
    Close(Option<u16>, String),
    Fail,
}

/// What a page says to its datagram socket ([`CoreResourceMsg::OpenDatagrams`]).
#[derive(Debug, Deserialize, Serialize)]
pub enum DatagramAction {
    Send(SocketAddr, Vec<u8>),
    Close,
}

/// What the first process says of a datagram socket. No address of the socket itself is among it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum DatagramEvent {
    Opened,
    Received(SocketAddr, Vec<u8>),
    /// A datagram to this address was not sent.
    NotSent(SocketAddr, DatagramRefusal),
    /// The socket is closed, or was not opened.
    Closed(DatagramRefusal),
}

/// Why a datagram was not sent, or why a socket is closed.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum DatagramRefusal {
    /// The page asked for the close.
    Asked,
    /// WebRTC is off (`dom_webrtc_enabled`).
    Off,
    /// A proxy is set, or its setting has changed.
    Proxy,
    PageGone,
    /// The system gave no socket, or the socket failed.
    Failed,
    /// Refused by the broker.
    Broker,
    TooManySockets,
    TooManyAddresses,
    TooManyChecks,
    TooManyBytes,
    TooLarge,
    /// Not an address that one computer can have, or not of the socket's family.
    NoSuchAddress,
    /// An address of the local network from which no check has come.
    LocalAddress,
    /// The address has answered no check, and this is none.
    NotAnswered,
}

#[derive(Debug, Deserialize, Serialize)]
/// IPC channels to communicate with the script thread about network or DOM events.
pub enum FetchChannels {
    ResponseMsg(GenericCallback<FetchResponseMsg>),
    WebSocket {
        event_sender: ProfileGenericCallback<WebSocketNetworkEvent>,
        action_receiver: CallbackSetter<WebSocketDomAction>,
    },
    /// If the fetch is just being done to populate the cache,
    /// not because the data is needed now.
    Prefetch,
}

#[derive(Debug, Deserialize, Serialize)]
pub enum CoreResourceMsg {
    Fetch(RequestBuilder, FetchChannels),
    /// A UDP socket for a page (`docs/design/calls.md`, step 1), of IPv6 or of IPv4. The first
    /// process holds it: `net::datagrams` says what it lets through.
    OpenDatagrams {
        page: PipelineId,
        ipv6: bool,
        events: GenericCallback<DatagramEvent>,
        actions: CallbackSetter<DatagramAction>,
        /// The first process's gate writes this over.
        unreadable_report: UnreadableReport,
    },
    Cancel(Vec<RequestId>),
    /// The page is gone: forget the answers that are kept for its preloads and that no request
    /// has used, and start the time limit of its `keepalive` requests. The page's navigations,
    /// what its parser read ahead and its web fonts that still run are cancelled (#743). Only the
    /// constellation sends this.
    ForgetPreloadsOfPage(PipelineId),
    /// The last private page is closed: cancel every request of private pages and drop all
    /// that is kept for them. Only the constellation sends this.
    EndPrivateSession,
    /// No page of an ended private session is left: its thread may end. Only the constellation
    /// sends this.
    RetirePrivateSession,
    /// Set the minimum number of bytes to be sent before response reading is suspended.
    /// This has no effect outside HTTP or if backpressure was never requested to begin with.
    /// See [`crate::request::BackpressureMode`] for more details.
    SetResponseBackpressure(RequestId, u64),
    /// Initiate a fetch in response to processing a redirection
    FetchRedirect(
        RequestBuilder,
        ResponseInit,
        GenericCallback<FetchResponseMsg>,
    ),
    /// Store a cookie for a given originating URL.
    /// If a sender is provided, the caller will block until the cookie is stored.
    SetCookieForUrl(
        ServoUrl,
        Serde<Cookie<'static>>,
        CookieSource,
        Option<GenericSender<()>>,
    ),
    /// Store a set of cookies for a given originating URL
    SetCookiesForUrl(ServoUrl, Vec<Serde<Cookie<'static>>>, CookieSource),
    SetCookieForUrlAsync(
        CookieStoreId,
        ServoUrl,
        Serde<Cookie<'static>>,
        CookieSource,
    ),
    /// Retrieve the stored cookies as a header string for a given URL.
    GetCookieStringForUrl(ServoUrl, GenericSender<Option<String>>, CookieSource),
    /// Retrieve the stored cookies as a vector for the given URL.
    /// The response is sent via the provided sender.
    GetCookiesForUrl(
        ServoUrl,
        GenericSender<Vec<Serde<Cookie<'static>>>>,
        CookieSource,
    ),
    /// Retrieve cookies for a URL for embedder. The response is
    /// sent via [`NetToEmbedderMsg::EmbedderGetCookiesForUrlResponse`].
    EmbedderGetCookiesForUrl(CookieOperationId, ServoUrl, CookieSource),
    /// Set a cookie for a URL on behalf of the embedder. The response is
    /// sent via [`NetToEmbedderMsg::EmbedderSetCookieForUrlResponse`].
    EmbedderSetCookieForUrl(
        CookieOperationId,
        ServoUrl,
        Serde<Cookie<'static>>,
        CookieSource,
    ),
    /// Clear all cookies on behalf of the embedder. The response is sent via NetToEmbedderMsg.
    EmbedderClearCookies(CookieOperationId),
    /// Clear session cookies on behalf of the embedder. The response is sent via NetToEmbedderMsg.
    EmbedderClearSessionCookies(CookieOperationId),
    GetCookieDataForUrlAsync(CookieStoreId, ServoUrl, Option<String>),
    GetAllCookieDataForUrlAsync(CookieStoreId, ServoUrl, Option<String>),
    /// Delete the cookies of these sites, which are given by name (registered domains or addresses,
    /// without a scheme), and all else that the network keeps for them: answers in the cache,
    /// preflights, idle connections, TLS sessions, what their hosts asked for by HSTS, and the
    /// passwords of their HTTP sign-ins.
    DeleteCookiesForSites(Vec<String>, GenericSender<bool>),
    /// This currently is used by unit tests and WebDriver only.
    /// When url is `None`, this clears cookies across all origins.
    DeleteCookies(Option<ServoUrl>, Option<GenericSender<bool>>),
    /// Delete all session cookies (cookies without an expiry or max-age).
    DeleteSessionCookies(GenericSender<bool>),
    DeleteCookie(ServoUrl, String),
    NewCookieListener(
        CookieStoreId,
        GenericCallback<CookieAsyncResponse>,
        ServoUrl,
    ),
    RemoveCookieListener(CookieStoreId),
    ListCookies(GenericSender<Vec<SiteDescriptor>>),
    /// Get a history state by a given history state id
    GetHistoryState(HistoryStateId, GenericSender<Option<Vec<u8>>>),
    /// Set a history state for a given history state id, and answer once it is stored. The
    /// constellation hears of the id on another channel, and reads the state for a document that
    /// is loaded again: a page names the id to it only after this answer (issue #2923).
    SetHistoryState(HistoryStateId, Vec<u8>, GenericSender<()>),
    /// Removes history states for the given ids
    RemoveHistoryStates(Vec<HistoryStateId>),
    /// Gets a list of origin descriptors derived from entries in the cache
    GetCacheEntries(GenericSender<Vec<CacheEntryDescriptor>>),
    /// Clear the network cache.
    ClearCache(Option<GenericSender<()>>),
    /// Send the service worker network mediator for an origin to CoreResourceThread
    NetworkMediator(GenericSender<CustomResponseMediator>, ImmutableOrigin),
    /// Message forwarded to file manager's handler
    ToFileManager(FileManagerThreadMsg),
    /// [`ToFileManager`](Self::ToFileManager) of a content process, with the number that the
    /// first process gave it, so that what it makes is counted as its own. The first process's
    /// gate writes this; a content process may not send it.
    FileManagerForProcess(u64, FileManagerThreadMsg),
    /// The content process of this number has ended: the file manager lets go of what only it
    /// held. The first process's gate sends this; a content process may not.
    ProcessFilesEnded(u64),
    TotalSizeOfInFlightKeepAliveRecords(PipelineId, GenericSender<u64>),
    /// Break the load handler loop, send a reply when done cleaning up local resources
    /// and exit
    Exit(GenericOneshotSender<()>),
    CollectMemoryReport(ReportsChan),
    RevokeTokenForFile(BlobTokenRevocationRequest),
    RefreshTokenForFile(BlobTokenRefreshRequest),
    StoreCacheToDisk(GenericSender<()>),
}

#[derive(Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct BlobTokenRevocationRequest {
    pub blob_id: Uuid,
    pub token: Uuid,
}

#[derive(Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct BlobTokenRefreshRequest {
    pub blob_id: Uuid,
    pub new_token_sender: GenericSender<Uuid>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SiteDescriptor {
    pub name: String,
}

impl SiteDescriptor {
    pub fn new(name: String) -> Self {
        SiteDescriptor { name }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct CacheEntryDescriptor {
    pub key: String,
}

impl CacheEntryDescriptor {
    pub fn new(key: String) -> Self {
        Self { key }
    }
}

enum ToFetchThreadMessage {
    Cancel {
        request_ids: Vec<RequestId>,
        forget: bool,
        core_resource_thread: CoreResourceThread,
    },
    StartFetch(
        /* request_builder */ RequestBuilder,
        /* response_init */ Option<ResponseInit>,
        /* callback  */ BoxedFetchCallback,
        /* core resource thread channel */ CoreResourceThread,
    ),
    FetchResponse(FetchResponseMsg),
    /// A thread waits for a turn for a request that it sends itself.
    WaitForTurn(RequestId, Sender<()>),
    /// The request of that thread is over.
    EndTurn(RequestId),
    /// See [`keep_alive_bytes_of_page`].
    KeepAliveBytes(PipelineId, Sender<u64>),
    /// Stop the background thread.
    Exit,
}

pub type BoxedFetchCallback = Box<dyn FnMut(FetchResponseMsg) + Send + 'static>;

/// What waits for a turn.
enum Waiting {
    /// What [`FetchThread::start`] sends.
    Fetch(Box<WaitingFetch>),
    /// A thread that stands still until it may send its request itself
    /// ([`send_blocking_fetch`]).
    Blocked(RequestId, Sender<()>),
}

struct WaitingFetch {
    request_builder: RequestBuilder,
    response_init: Option<ResponseInit>,
    callback: BoxedFetchCallback,
    core_resource_thread: CoreResourceThread,
}

/// A thread to handle fetches in a Servo process. This thread is responsible for
/// listening for new fetch requests as well as updates on those operations and forwarding
/// them to crossbeam channels.
pub struct FetchThread {
    /// A list of active fetches. A fetch is no longer active once the
    /// [`FetchResponseMsg::ProcessResponseEOF`] is received.
    active_fetches: FxHashMap<RequestId, BoxedFetchCallback>,
    /// A crossbeam receiver attached to the router proxy which converts incoming fetch
    /// updates from IPC messages to crossbeam messages as well as another sender which
    /// handles requests from clients wanting to do fetches.
    receiver: Receiver<ToFetchThreadMessage>,
    /// An [`IpcSender`] that's sent with every fetch request and leads back to our
    /// router proxy.
    to_fetch_sender: GenericCallback<FetchResponseMsg>,
    /// In a process whose requests go to another process: how many are under way, and those
    /// that wait for their turn (see [`MOST_FETCHES_AT_ONCE`]).
    turns: Turns<Waiting>,
    /// The `keepalive` requests that wait for a turn or are under way: the page of each, and
    /// the length of its body.
    keep_alive: FxHashMap<RequestId, (PipelineId, u64)>,
}

impl FetchThread {
    fn spawn() -> FetchThreadHandle {
        let (sender, receiver) = unbounded();

        let sender_clone = sender.clone();
        let to_fetch_sender = GenericCallback::new(move |message| {
            // A message that does not read was given up by its sender (the first process, on
            // Windows: a large answer that was not taken in time), which then says so in a
            // message of its own (issue #1617).
            match message {
                Ok(message) => {
                    let _ = sender_clone.send(ToFetchThreadMessage::FetchResponse(message));
                },
                Err(error) => log::warn!("An answer to a fetch does not read: {error:?}"),
            }
        })
        .expect("Couldn't create fetch callback");
        let join_handle = thread::Builder::new()
            .name("FetchThread".to_owned())
            .spawn(move || {
                let mut fetch_thread = FetchThread {
                    active_fetches: FxHashMap::default(),
                    receiver,
                    to_fetch_sender,
                    turns: Turns::new(if generic_channel::use_ipc() {
                        MOST_FETCHES_AT_ONCE
                    } else {
                        usize::MAX
                    }),
                    keep_alive: FxHashMap::default(),
                };
                fetch_thread.run();
            })
            .expect("Thread spawning failed");
        FetchThreadHandle {
            sender,
            join_handle: RwLock::new(Some(join_handle)),
        }
    }

    fn run(&mut self) {
        loop {
            // Wake up for a request that has had no answer for too long, while others wait.
            let received = match self.turns.next_expiry() {
                Some(deadline) => self.receiver.recv_deadline(deadline),
                None => self
                    .receiver
                    .recv()
                    .map_err(|_| RecvTimeoutError::Disconnected),
            };
            // Looked at on every round: a stream of other answers must not put it off.
            let expired = self.turns.expire(Instant::now());
            self.start_all(expired);
            match received {
                Err(RecvTimeoutError::Timeout) => {},
                Ok(ToFetchThreadMessage::StartFetch(
                    request_builder,
                    response_init,
                    callback,
                    core_resource_thread,
                )) => {
                    let id = request_builder.id;
                    if request_builder.keep_alive &&
                        let Some(page) = request_builder.pipeline_id
                    {
                        let length = request_builder.keep_alive_body_length();
                        self.keep_alive.insert(id, (page, length));
                    }
                    let ahead = goes_ahead(&request_builder);
                    let fetch = Waiting::Fetch(Box::new(WaitingFetch {
                        request_builder,
                        response_init,
                        callback,
                        core_resource_thread,
                    }));
                    let now = self.turns.arrive(id, fetch, ahead, Instant::now());
                    if let Some(fetch) = now {
                        self.start_all(vec![fetch]);
                    }
                },
                // A thread that stands still goes ahead, as a navigation does.
                Ok(ToFetchThreadMessage::WaitForTurn(id, go)) => {
                    let blocked = Waiting::Blocked(id, go);
                    let now = self.turns.arrive(id, blocked, true, Instant::now());
                    if let Some(blocked) = now {
                        self.start_all(vec![blocked]);
                    }
                },
                Ok(ToFetchThreadMessage::EndTurn(id)) => {
                    self.end_turns(&[id]);
                },
                Ok(ToFetchThreadMessage::KeepAliveBytes(page, answer)) => {
                    let bytes = self
                        .keep_alive
                        .values()
                        .filter(|(of, _)| *of == page)
                        .fold(0u64, |sum, (_, length)| sum.saturating_add(*length));
                    let _ = answer.send(bytes);
                },
                Ok(ToFetchThreadMessage::FetchResponse(fetch_response_msg)) => {
                    let request_id = fetch_response_msg.request_id();
                    let fetch_finished =
                        matches!(fetch_response_msg, FetchResponseMsg::ProcessResponseEOF(..));
                    // Also for a request that was cancelled or forgotten: the network holds
                    // its bytes until it has ended there.
                    if fetch_finished {
                        self.keep_alive.remove(&request_id);
                        self.end_turns(&[request_id]);
                    }
                    self.turns.answered(request_id);
                    if matches!(fetch_response_msg, FetchResponseMsg::Accepted(..)) {
                        continue;
                    }
                    let mut active_fetch = match self.active_fetches.entry(request_id) {
                        Entry::Occupied(occupied_entry) => occupied_entry,
                        Entry::Vacant(..) => {
                            // The callback might no longer be in the map if it was cancelled and forgotten
                            // (for instance, during a Document teardown).
                            continue;
                        },
                    };

                    active_fetch.get_mut()(fetch_response_msg);
                    if fetch_finished {
                        let _ = active_fetch.remove();
                    }
                },
                Ok(ToFetchThreadMessage::Cancel {
                    request_ids,
                    forget,
                    core_resource_thread,
                }) => {
                    // The network is told only of those that were sent to it and have not
                    // ended: the first process refuses a list whole if it does not know one of
                    // its numbers (issue #2611). Asked before the callbacks are forgotten.
                    let sent: Vec<RequestId> = request_ids
                        .iter()
                        .copied()
                        .filter(|request_id| self.active_fetches.contains_key(request_id))
                        .collect();

                    if forget {
                        for request_id in &request_ids {
                            self.active_fetches.remove(request_id);
                        }
                    }

                    // A request that still waited for its turn is never sent: its caller, unless
                    // it has forgotten it, is told that it was cancelled.
                    for (request_id, waiting) in self.turns.leave(&request_ids) {
                        // A thread that waited sees its channel close.
                        let Waiting::Fetch(mut fetch) = waiting else {
                            continue;
                        };
                        self.keep_alive.remove(&request_id);
                        if forget {
                            continue;
                        }
                        (fetch.callback)(FetchResponseMsg::ProcessResponse(
                            request_id,
                            Err(NetworkError::LoadCancelled),
                        ));
                        (fetch.callback)(FetchResponseMsg::ProcessResponseEOF(
                            request_id,
                            Err(NetworkError::LoadCancelled),
                            ResourceFetchTiming::new(ResourceTimingType::Resource),
                        ));
                    }

                    // Errors are ignored here, because Servo sends many cancellation requests when shutting down.
                    // At this point the networking task might be shut down completely, so just ignore errors
                    // during this time.
                    if !sent.is_empty() {
                        let _ = core_resource_thread.send(CoreResourceMsg::Cancel(sent));
                    }
                    self.end_turns(&request_ids);
                },
                Ok(ToFetchThreadMessage::Exit) | Err(RecvTimeoutError::Disconnected) => {
                    self.hand_on_keep_alive();
                    break;
                },
            }
        }
    }

    /// Send the `keepalive` requests that still wait for a turn, as this thread ends and its
    /// process with it: they outlive their page (issue #1509). They go without a turn, for
    /// there is no later one. The first process holds them to the 64 KiB of the standard and
    /// to its budgets, as it does any request.
    fn hand_on_keep_alive(&mut self) {
        for waiting in self.turns.take_waiting() {
            if matches!(&waiting, Waiting::Fetch(fetch) if fetch.request_builder.keep_alive) {
                self.start(waiting);
            }
        }
    }

    /// Send a request to the network, or let the thread that waits send its own. The request
    /// that could not be sent is given back: it has been answered and is over.
    fn start(&mut self, waiting: Waiting) -> Option<RequestId> {
        let fetch = match waiting {
            Waiting::Fetch(fetch) => *fetch,
            Waiting::Blocked(id, go) => {
                // Its answers do not pass through here: it holds the turn until it says so.
                self.turns.answered(id);
                let _ = go.send(());
                return None;
            },
        };
        let WaitingFetch {
            mut request_builder,
            response_init,
            callback,
            core_resource_thread,
        } = fetch;
        let request_builder_id = request_builder.id;
        request_builder.wants_acceptance = generic_channel::use_ipc();

        // The stream of the body is made now and not while the request waited (issue #2590).
        if let Some(body) = &mut request_builder.body &&
            !body.open()
        {
            self.keep_alive.remove(&request_builder_id);
            Self::fail(request_builder_id, callback);
            return Some(request_builder_id);
        }

        // Only redirects have a `response_init` field.
        let message = match response_init {
            Some(response_init) => CoreResourceMsg::FetchRedirect(
                request_builder,
                response_init,
                self.to_fetch_sender.clone(),
            ),
            None => CoreResourceMsg::Fetch(
                request_builder,
                FetchChannels::ResponseMsg(self.to_fetch_sender.clone()),
            ),
        };

        if core_resource_thread.send(message).is_err() {
            // The network thread of this request has ended: that of a private session ends
            // while the browser runs. Only this request fails.
            self.keep_alive.remove(&request_builder_id);
            Self::fail(request_builder_id, callback);
            return Some(request_builder_id);
        }

        let preexisting_fetch = self.active_fetches.insert(request_builder_id, callback);
        // When we terminate a fetch group, all deferred fetches are processed.
        // In case we were already processing a deferred fetch, we should not
        // process the second call. This should be handled by [`DeferredFetchRecord::process`]
        assert!(preexisting_fetch.is_none());
        None
    }

    /// The requests `ended` are over: start those that now have a turn.
    fn end_turns(&mut self, ended: &[RequestId]) {
        let next = self.turns.end(ended, Instant::now());
        self.start_all(next);
    }

    /// Start those whose turn it now is. One that cannot be sent gives its turn to the next.
    fn start_all(&mut self, waiting: Vec<Waiting>) {
        let mut waiting = VecDeque::from(waiting);
        while let Some(next) = waiting.pop_front() {
            if let Some(failed) = self.start(next) {
                waiting.extend(self.turns.end(&[failed], Instant::now()));
            }
        }
    }

    /// Answer a request that could not be sent.
    fn fail(request_id: RequestId, mut callback: BoxedFetchCallback) {
        let error = NetworkError::ConnectionFailure;
        callback(FetchResponseMsg::ProcessResponse(
            request_id,
            Err(error.clone()),
        ));
        callback(FetchResponseMsg::ProcessResponseEOF(
            request_id,
            Err(error),
            ResourceFetchTiming::new(ResourceTimingType::Error),
        ));
    }

    fn fetch_async(
        core_resource_thread: &CoreResourceThread,
        request: RequestBuilder,
        response_init: Option<ResponseInit>,
        callback: BoxedFetchCallback,
    ) {
        let _ = FETCH_THREAD.get_or_init(FetchThread::spawn).sender.send(
            ToFetchThreadMessage::StartFetch(
                request,
                response_init,
                callback,
                core_resource_thread.clone(),
            ),
        );
    }

    fn cancel_async_fetch(
        request_ids: Vec<RequestId>,
        core_resource_thread: &CoreResourceThread,
        forget: bool,
    ) {
        if let Some(fetch_thread) = FETCH_THREAD.get() {
            let _ = fetch_thread.sender.send(ToFetchThreadMessage::Cancel {
                request_ids,
                forget,
                core_resource_thread: core_resource_thread.clone(),
            });
        }
    }

    /// If the `FetchThread` is running, send the exit message and wait for it to exit.
    pub fn exit() {
        let Some(fetch_thread) = FETCH_THREAD.get() else {
            return;
        };
        let _ = fetch_thread.sender.send(ToFetchThreadMessage::Exit);
        if let Some(join_handle) = fetch_thread.join_handle.write().take() {
            join_handle
                .join()
                .expect("Failed to join on the FetchThread join handle.");
        }
    }
}

struct FetchThreadHandle {
    sender: Sender<ToFetchThreadMessage>,
    join_handle: RwLock<Option<JoinHandle<()>>>,
}

static FETCH_THREAD: OnceLock<FetchThreadHandle> = OnceLock::new();

/// Instruct the fetch thread to start a new asynchronous fetch request.
pub fn fetch_async(
    core_resource_thread: &CoreResourceThread,
    request: RequestBuilder,
    response_init: Option<ResponseInit>,
    callback: BoxedFetchCallback,
) {
    FetchThread::fetch_async(core_resource_thread, request, response_init, callback);
}

/// Whether a `keepalive` body of `length` bytes is more than may still be sent while `in_flight`
/// bytes are on their way. An `in_flight` of `u64::MAX` says that a thread could not be asked, and
/// then nothing more may be sent.
pub fn keep_alive_quota_exceeded(length: u64, in_flight: u64) -> bool {
    length.saturating_add(in_flight) > 64 * 1024
}

/// The bytes of the bodies of the `keepalive` requests of `page` that this process has asked for
/// and that have not ended: those that wait for a turn too, which the network knows nothing of
/// (issue #1684). The request of every [`fetch_async`] that this thread made before is counted.
/// `u64::MAX` if the fetch thread has ended, so that nothing more is allowed.
pub fn keep_alive_bytes_of_page(page: PipelineId) -> u64 {
    let Some(fetch_thread) = FETCH_THREAD.get() else {
        return 0;
    };
    let (answer, bytes) = unbounded();
    let _ = fetch_thread
        .sender
        .send(ToFetchThreadMessage::KeepAliveBytes(page, answer));
    bytes.recv().unwrap_or(u64::MAX)
}

/// Ask the resource thread for `request`, for a thread that then waits for the answer on the
/// channel that is given back.
///
/// The resource thread ends while the engine shuts down, and a worker's thread may still be running
/// then. A request that cannot be sent is a network error.
///
/// The thread waits for a turn first, ahead of the requests that wait ([`MOST_FETCHES_AT_ONCE`]),
/// and holds it until the [`Turn`] that is given back is dropped.
pub fn send_blocking_fetch(
    core_resource_thread: &CoreResourceThread,
    mut request: RequestBuilder,
) -> Result<(GenericReceiver<FetchResponseMsg>, Turn), NetworkError> {
    let fetch_thread = FETCH_THREAD.get_or_init(FetchThread::spawn);
    let (go, turn_has_come) = unbounded();
    let _ = fetch_thread
        .sender
        .send(ToFetchThreadMessage::WaitForTurn(request.id, go));
    turn_has_come
        .recv()
        .map_err(|_| NetworkError::ConnectionFailure)?;
    let turn = Turn(request.id);
    if let Some(body) = &mut request.body &&
        !body.open()
    {
        return Err(NetworkError::ConnectionFailure);
    }
    let (action_sender, action_receiver) = GenericCallback::new_blocking().map_err(|error| {
        log::warn!("A request fails: no channel for its answer: {error}");
        NetworkError::ConnectionFailure
    })?;
    core_resource_thread
        .send(CoreResourceMsg::Fetch(
            request,
            FetchChannels::ResponseMsg(action_sender),
        ))
        .map_err(|_| NetworkError::ConnectionFailure)?;
    Ok((action_receiver, turn))
}

/// The turn of a request that its caller sends itself, given back when this is dropped.
pub struct Turn(RequestId);

impl Drop for Turn {
    fn drop(&mut self) {
        if let Some(fetch_thread) = FETCH_THREAD.get() {
            let _ = fetch_thread
                .sender
                .send(ToFetchThreadMessage::EndTurn(self.0));
        }
    }
}

/// Instruct the resource thread to cancel an existing request. Does nothing if the
/// request has already completed or has not been fetched yet.
pub fn cancel_async_fetch(request_ids: Vec<RequestId>, core_resource_thread: &CoreResourceThread) {
    FetchThread::cancel_async_fetch(request_ids, core_resource_thread, false /* forget */);
}

/// Instruct the resource thread to cancel an existing request. Does nothing if the
/// request has already completed or has not been fetched yet. This also "forgets"
/// the request, which means that no further callbacks will be called when canceled.
pub fn cancel_and_forget_async_fetch(
    request_ids: Vec<RequestId>,
    core_resource_thread: &CoreResourceThread,
) {
    FetchThread::cancel_async_fetch(request_ids, core_resource_thread, true /* forget */);
}

#[derive(Clone, Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct ResourceCorsData {
    /// CORS Preflight flag
    pub preflight: bool,
    /// Origin of CORS Request
    pub origin: ServoUrl,
}

#[derive(Clone, Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct CacheResponseMetadata {
    pub url_list: Vec<ServoUrl>,
    pub cors_exposed_header_name_list: Vec<String>,
    pub range_requested: bool,
    pub request_includes_credentials: bool,
    pub cache_state: response::CacheState,
    pub opaque_body: Option<OpaqueResponseBody>,
}

impl CacheResponseMetadata {
    /// <https://fetch.spec.whatwg.org/#responses>
    pub fn from_internal_response(
        internal: &Response,
        opaque_body: Option<OpaqueResponseBody>,
    ) -> Self {
        Self {
            url_list: internal.url_list.clone(),
            cors_exposed_header_name_list: internal.cors_exposed_header_name_list.clone(),
            range_requested: internal.range_requested,
            request_includes_credentials: internal.request_includes_credentials,
            // A response has an associated cache state (the empty string, "local", or "validated").
            cache_state: internal.cache_state,
            opaque_body,
        }
    }
}

/// Metadata about a loaded resource, such as is obtained from HTTP headers.
#[derive(Clone, Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct Metadata {
    /// Final URL after redirects.
    pub final_url: ServoUrl,
    pub cache_response: Option<Box<CacheResponseMetadata>>,

    /// Location URL from the response headers.
    pub location_url: Option<Result<ServoUrl, String>>,

    /// MIME type / subtype.
    pub content_type: Option<Serde<ContentType>>,

    /// Character set.
    pub charset: Option<String>,

    /// Headers
    pub headers: Option<Serde<HeaderMap>>,

    /// HTTP Status
    pub status: HttpStatus,

    /// Referrer Url
    pub referrer: Option<ServoUrl>,

    /// Referrer Policy of the Request used to obtain Response
    pub referrer_policy: ReferrerPolicy,
    /// Performance information for navigation events
    pub timing: Option<ResourceFetchTiming>,
    /// True if the request comes from a redirection
    pub redirected: bool,
    /// Detailed TLS metadata associated with the response, if any.
    pub tls_security_info: Option<TlsSecurityInfo>,
    /// Redirect taint of response
    pub redirect_taint: RedirectTaint,
    /// The policies of the maker of a `blob:` URL, see [`policy_container::BlobUrlPolicy`].
    pub blob_url_policy: Option<Box<policy_container::BlobUrlPolicy>>,
}

impl Metadata {
    /// <https://fetch.spec.whatwg.org/#concept-response>
    pub fn default(url: ServoUrl) -> Self {
        Metadata {
            final_url: url,
            cache_response: None,
            location_url: None,
            content_type: None,
            charset: None,
            headers: None,
            status: HttpStatus::default(),
            referrer: None,
            referrer_policy: ReferrerPolicy::EmptyString,
            timing: None,
            redirected: false,
            tls_security_info: None,
            redirect_taint: Default::default(),
            blob_url_policy: None,
        }
    }

    /// Extract the parts of a Mime that we care about.
    pub fn set_content_type(&mut self, content_type: Option<&Mime>) {
        if self.headers.is_none() {
            self.headers = Some(Serde(HeaderMap::new()));
        }

        if let Some(mime) = content_type {
            self.headers
                .as_mut()
                .unwrap()
                .typed_insert(ContentType::from(mime.clone()));
            if let Some(charset) = mime.get_param(mime::CHARSET) {
                self.charset = Some(charset.to_string());
            }
            self.content_type = Some(Serde(ContentType::from(mime.clone())));
        }
    }

    /// Set the referrer policy associated with the loaded resource.
    pub fn set_referrer_policy(&mut self, referrer_policy: ReferrerPolicy) {
        if referrer_policy == ReferrerPolicy::EmptyString {
            return;
        }

        if self.headers.is_none() {
            self.headers = Some(Serde(HeaderMap::new()));
        }

        self.referrer_policy = referrer_policy;

        self.headers
            .as_mut()
            .unwrap()
            .typed_insert::<ReferrerPolicyHeader>(referrer_policy.into());
    }

    /// <https://html.spec.whatwg.org/multipage/#content-type>
    pub fn resource_content_type_metadata(&self, load_context: LoadContext, data: &[u8]) -> Mime {
        // The Content-Type metadata of a resource must be obtained and interpreted in a manner consistent with the requirements of MIME Sniffing. [MIMESNIFF]
        let no_sniff = self
            .headers
            .as_deref()
            .is_some_and(determine_nosniff)
            .into();
        let mime = self
            .content_type
            .clone()
            .map(|content_type| content_type.into_inner().into());
        MimeClassifier::default().classify(
            load_context,
            no_sniff,
            ApacheBugFlag::from_content_type(mime.as_ref()),
            &mime,
            data,
        )
    }
}

/// The creator of a given cookie
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub enum CookieSource {
    /// An HTTP API
    HTTP,
    /// A non-HTTP API
    NonHTTP,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct CookieChange {
    pub cookie: Serde<Cookie<'static>>,
    pub type_: CookieChangeType,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub enum CookieChangeType {
    Changed,
    Deleted,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub enum CookieData {
    Change(Vec<CookieChange>),
    Get(Option<Serde<Cookie<'static>>>),
    GetAll(Vec<Serde<Cookie<'static>>>),
    Set(Result<(), ()>),
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct CookieAsyncResponse {
    pub data: CookieData,
}

/// Network errors that have to be exported out of the loaders
#[derive(Clone, Deserialize, Eq, MallocSizeOf, PartialEq, Serialize)]
pub enum NetworkError {
    LoadCancelled,
    /// SSL validation error, to be converted to Resource::BadCertHTML in the HTML parser.
    SslValidation(String, Vec<u8>),
    /// Crash error, to be converted to Resource::Crash in the HTML parser.
    Crash(String),
    UnsupportedScheme,
    CorsGeneral,
    CrossOriginResponse,
    CorsCredentials,
    CorsAllowMethods,
    CorsAllowHeaders,
    CorsMethod,
    CorsAuthorization,
    CorsHeaders,
    ConnectionFailure,
    RedirectError,
    TooManyRedirects,
    TooManyInFlightKeepAliveRequests,
    InvalidMethod,
    ResourceLoadError(String),
    ContentSecurityPolicy,
    Nosniff,
    MimeType(String),
    SubresourceIntegrity,
    MixedContent,
    CacheError,
    InvalidPort,
    WebsocketConnectionFailure(String),
    LocalDirectoryError,
    PartialResponseToNonRangeRequestError,
    ProtocolHandlerSubstitutionError,
    BlobURLStoreError(String),
    HttpError(String),
    DecompressionError,
    /// The connection was reset or closed during the TLS handshake, on two tries.
    HandshakeCutOff,
    /// The connection or the stream ended before the body did: before its announced length, its
    /// last chunk or the end of its HTTP/2 stream. What arrived before is not the whole answer.
    BrokenOff,
}

impl fmt::Debug for NetworkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NetworkError::UnsupportedScheme => write!(f, "Unsupported scheme"),
            NetworkError::CorsGeneral => write!(f, "CORS check failed"),
            NetworkError::CrossOriginResponse => write!(f, "Cross-origin response"),
            NetworkError::CorsCredentials => write!(f, "Cross-origin credentials check failed"),
            NetworkError::CorsAllowMethods => write!(f, "CORS ACAM check failed"),
            NetworkError::CorsAllowHeaders => write!(f, "CORS ACAH check failed"),
            NetworkError::CorsMethod => write!(f, "CORS method check failed"),
            NetworkError::CorsAuthorization => write!(f, "CORS authorization check failed"),
            NetworkError::CorsHeaders => write!(f, "CORS headers check failed"),
            NetworkError::ConnectionFailure => write!(f, "Request failed"),
            NetworkError::RedirectError => write!(f, "Redirect failed"),
            NetworkError::TooManyRedirects => write!(f, "Too many redirects"),
            NetworkError::TooManyInFlightKeepAliveRequests => {
                write!(f, "Too many in flight keep-alive requests")
            },
            NetworkError::InvalidMethod => write!(f, "Unexpected method"),
            NetworkError::ResourceLoadError(s) => write!(f, "{}", s),
            NetworkError::ContentSecurityPolicy => write!(f, "Blocked by Content-Security-Policy"),
            NetworkError::Nosniff => write!(f, "Blocked by nosniff"),
            NetworkError::MimeType(s) => write!(f, "{}", s),
            NetworkError::SubresourceIntegrity => {
                write!(f, "Subresource integrity validation failed")
            },
            NetworkError::MixedContent => write!(f, "Blocked as mixed content"),
            NetworkError::CacheError => write!(f, "Couldn't find response in cache"),
            NetworkError::InvalidPort => write!(f, "Request attempted on bad port"),
            NetworkError::LocalDirectoryError => write!(f, "Local directory access failed"),
            NetworkError::LoadCancelled => write!(f, "Load cancelled"),
            NetworkError::SslValidation(s, _) => write!(f, "SSL validation error: {}", s),
            NetworkError::Crash(s) => write!(f, "Crash: {}", s),
            NetworkError::PartialResponseToNonRangeRequestError => write!(
                f,
                "Refusing to provide partial response from earlier ranged request to API that did not make a range request"
            ),
            NetworkError::ProtocolHandlerSubstitutionError => {
                write!(f, "Failed to parse substituted protocol handler url")
            },
            NetworkError::BlobURLStoreError(s) => write!(f, "Blob URL store error: {}", s),
            NetworkError::WebsocketConnectionFailure(s) => {
                write!(f, "Websocket connection failure: {}", s)
            },
            NetworkError::HttpError(s) => write!(f, "HTTP failure: {}", s),
            NetworkError::DecompressionError => write!(f, "Decompression error"),
            NetworkError::HandshakeCutOff => {
                write!(f, "Connection cut off while encryption was being set up")
            },
            NetworkError::BrokenOff => write!(f, "The answer broke off"),
        }
    }
}

/// Puts the reason of a failed load into an error page, as text and never as markup.
pub fn fill_reason(page: &str, reason: &str) -> String {
    let reason = reason
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    page.replace("${reason}", &reason)
}

impl NetworkError {
    pub fn is_permanent_failure(&self) -> bool {
        matches!(
            self,
            NetworkError::ContentSecurityPolicy |
                NetworkError::MixedContent |
                NetworkError::SubresourceIntegrity |
                NetworkError::Nosniff |
                NetworkError::InvalidPort |
                NetworkError::CorsGeneral |
                NetworkError::CrossOriginResponse |
                NetworkError::CorsCredentials |
                NetworkError::CorsAllowMethods |
                NetworkError::CorsAllowHeaders |
                NetworkError::CorsMethod |
                NetworkError::CorsAuthorization |
                NetworkError::CorsHeaders |
                NetworkError::UnsupportedScheme
        )
    }

    pub fn from_hyper_error(error: &HyperError, certificate: Option<CertificateDer>) -> Self {
        let mut error_string = error.to_string();
        // hyper's own words for a request that failed on its way say nothing of the reason.
        // Those of a failed connect are left as they are: they are told apart by them.
        if !error.is_connect() {
            let causes =
                std::iter::successors(std::error::Error::source(error), |cause| cause.source());
            let reason = causes
                .last()
                .and_then(|cause| match cause.downcast_ref::<h2::Error>() {
                    // h2's `Display` adds what the server sent with a GOAWAY, and no text
                    // of a server belongs in ours: only the words of the code, or of our
                    // transport.
                    Some(cause) => cause
                        .reason()
                        .map(|reason| reason.to_string())
                        .or_else(|| cause.get_io().map(ToString::to_string)),
                    None => Some(cause.to_string()),
                });
            if let Some(reason) = reason {
                error_string = format!("{error_string}: {reason}");
            }
        }
        match certificate {
            Some(certificate) => NetworkError::SslValidation(error_string, certificate.to_vec()),
            _ => NetworkError::HttpError(error_string),
        }
    }
}

/// Normalize `slice`, as defined by
/// [the Fetch Spec](https://fetch.spec.whatwg.org/#concept-header-value-normalize).
pub fn trim_http_whitespace(mut slice: &[u8]) -> &[u8] {
    const HTTP_WS_BYTES: &[u8] = b"\x09\x0A\x0D\x20";

    loop {
        match slice.split_first() {
            Some((first, remainder)) if HTTP_WS_BYTES.contains(first) => slice = remainder,
            _ => break,
        }
    }

    loop {
        match slice.split_last() {
            Some((last, remainder)) if HTTP_WS_BYTES.contains(last) => slice = remainder,
            _ => break,
        }
    }

    slice
}

/// Returns true if a given string has a given suffix with case-insensitive match.
pub fn ends_with_ignore_ascii_case(string: &str, suffix: &str) -> bool {
    string.len() >= suffix.len() &&
        string.as_bytes()[string.len() - suffix.len()..].eq_ignore_ascii_case(suffix.as_bytes())
}

/// The system's language, which only the first process asks for (issue #1976): on Windows that
/// reads the user's settings in the registry. The others are told it in their options.
pub fn system_locale() -> Option<String> {
    sys_locale::get_locale()
}

/// Returns the locale of the preference `intl_locale_override`, or else the system's as the
/// options hold it, or en-US. Cached.
pub fn get_current_locale() -> &'static (String, HeaderValue) {
    static CURRENT_LOCALE: OnceLock<(String, HeaderValue)> = OnceLock::new();

    CURRENT_LOCALE.get_or_init(|| {
        let locale_override = servo_config::pref!(intl_locale_override);
        let locale = if locale_override.is_empty() {
            servo_config::opts::get()
                .system_locale
                .clone()
                .unwrap_or_else(|| "en-US".into())
        } else {
            locale_override
        };
        let header_value = HeaderValue::from_str(&locale)
            .ok()
            .unwrap_or_else(|| HeaderValue::from_static("en-US"));
        (locale, header_value)
    })
}

/// Step 12 of <https://fetch.spec.whatwg.org/#concept-fetch>
pub fn set_default_accept_language(headers: &mut HeaderMap) {
    // If request’s header list does not contain `Accept-Language`,
    // then user agents should append (`Accept-Language, an appropriate header value) to request’s header list.
    if headers.contains_key(header::ACCEPT_LANGUAGE) {
        return;
    }

    // To reduce fingerprinting we set only a single language.
    headers.insert(header::ACCEPT_LANGUAGE, get_current_locale().1.clone());
}

pub static PRIVILEGED_SECRET: LazyLock<u32> = LazyLock::new(|| rng().next_u32());
