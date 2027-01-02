/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cell::RefCell;
use std::collections::HashSet;
use std::collections::hash_map::HashMap;
use std::convert::TryFrom;
use std::error::Error;
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::thread::JoinHandle;
use std::time::Duration;
use std::{fmt, io, iter};

use futures::task::{Context, Poll};
use futures::{Future, ready};
use http::uri::Uri as Destination;
use http_body_util::combinators::BoxBody;
use hyper::body::Bytes;
use hyper::rt::Executor;
use hyper_rustls::{HttpsConnector as HyperRustlsHttpsConnector, MaybeHttpsStream};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::{Connected, Connection};
use hyper_util::rt::TokioTimer;
use log::warn;
use net_traits::ConnectionTimingInfo;
use net_traits::pub_domains::Site;
use net_traits::third_party::NetworkPartition;
use parking_lot::Mutex;
use rustls::client::danger::ServerCertVerifier;
use rustls::client::{ClientConnection, EchStatus, Resumption};
use rustls::crypto::CryptoProvider;
use rustls::{CipherSuite, ClientConfig, NamedGroup, ProtocolVersion};
use rustls_pki_types::{CertificateDer, ServerName, TrustAnchor, UnixTime};
use servo_base::cross_process_instant::CrossProcessInstant;
use servo_config::pref;
use servo_url::ServoUrl;
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha384, Sha512};
use tokio::sync::Notify;
use tower::Service;

use crate::async_runtime::spawn_task;
use crate::connections::{ASKER, Asker, ConnectionLimits};
use crate::door::{Door, Gate, ProxyConfig};

pub const BUF_SIZE: usize = 32768;

/// ALPN identifier for HTTP/2 (RFC 7540 §3.1).
pub const ALPN_H2: &str = "h2";

const HTTP2_MAX_HEADER_LIST_SIZE: u32 = 64 * 1024;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

#[derive(Clone)]
pub struct InstrumentedConnector<T> {
    inner: HyperRustlsHttpsConnector<T>,
    /// How long setting up one connection may take, from when it has its place.
    setup_limit: Duration,
}

impl<T> InstrumentedConnector<T> {
    fn new(inner: HyperRustlsHttpsConnector<T>, setup_limit: Duration) -> Self {
        Self { inner, setup_limit }
    }
}

/// `connecting`, which fails when it is not done `limit` after `admitted` says that the
/// connection has its place. A server that says nothing would keep that place for good.
pub(crate) async fn within_setup_limit<T, E: From<io::Error>>(
    limit: Duration,
    admitted: Arc<Notify>,
    connecting: impl Future<Output = Result<T, E>>,
) -> Result<T, E> {
    let too_long = async {
        admitted.notified().await;
        tokio::time::sleep(limit).await;
    };
    tokio::select! {
        result = connecting => result,
        () = too_long => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "setting up the connection took too long",
        )
        .into()),
    }
}

/// What one connection has carried: whether a request that failed on it was lost because the
/// server had closed it, and may be sent again (issue #2786). The bytes are those that hyper
/// sees, above TLS, so the notice that ends a TLS connection is none of them.
#[derive(Clone)]
pub(crate) struct ConnectionUse(Arc<UseState>);

struct UseState {
    /// An answer has come on this connection before.
    served: AtomicBool,
    /// Something has been read since the last write.
    heard: AtomicBool,
}

impl ConnectionUse {
    fn new() -> Self {
        Self(Arc::new(UseState {
            served: AtomicBool::new(false),
            heard: AtomicBool::new(false),
        }))
    }

    pub(crate) fn set_served(&self) {
        self.0.served.store(true, Ordering::SeqCst);
    }

    pub(crate) fn served(&self) -> bool {
        self.0.served.load(Ordering::SeqCst)
    }

    /// Whether nothing at all has come back for what was written last.
    pub(crate) fn unanswered(&self) -> bool {
        !self.0.heard.load(Ordering::SeqCst)
    }

    fn wrote(&self) {
        self.0.heard.store(false, Ordering::SeqCst);
    }

    fn read(&self) {
        self.0.heard.store(true, Ordering::SeqCst);
    }
}

pub struct InstrumentedStream<T> {
    inner: MaybeHttpsStream<T>,
    used: ConnectionUse,
    tls_info: RefCell<Option<TlsHandshakeInfo>>,
    connection_timing_info: ConnectionTimingInfo,
}

impl<T: Unpin> Unpin for InstrumentedStream<T> {}

impl<T> fmt::Debug for InstrumentedStream<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InstrumentedStream")
            .field("tls_info", &self.tls_info)
            .finish()
    }
}

#[derive(Clone, Debug)]
pub struct TlsHandshakeInfo {
    pub protocol_version: Option<ProtocolVersion>,
    pub cipher_suite: Option<CipherSuite>,
    pub kea_group_name: Option<NamedGroup>,
    pub signature_scheme_name: Option<String>,
    pub alpn_protocol: Option<String>,
    pub certificate_chain_der: Vec<Vec<u8>>,
    pub used_ech: bool,
}

impl TlsHandshakeInfo {
    fn from_connection(conn: &ClientConnection) -> Self {
        let protocol_version = conn.protocol_version();
        let cipher_suite = conn.negotiated_cipher_suite().map(|suite| suite.suite());
        let kea_group_name = conn
            .negotiated_key_exchange_group()
            .map(|group| group.name());
        let certificate_chain_der = conn
            .peer_certificates()
            .map(|certs| certs.iter().map(|cert| cert.as_ref().to_vec()).collect())
            .unwrap_or_default();
        let alpn_protocol = conn
            .alpn_protocol()
            .map(|proto| String::from_utf8_lossy(proto).into_owned());
        let used_ech = matches!(conn.ech_status(), EchStatus::Accepted);

        Self {
            protocol_version,
            cipher_suite,
            kea_group_name,
            signature_scheme_name: None,
            alpn_protocol,
            certificate_chain_der,
            used_ech,
        }
    }
}

impl<T> InstrumentedStream<T>
where
    T: Connection + hyper::rt::Read + hyper::rt::Write + Unpin,
{
    fn from_maybe_https_stream(
        stream: MaybeHttpsStream<T>,
        connection_timing_info: ConnectionTimingInfo,
    ) -> Self {
        match stream {
            MaybeHttpsStream::Http(inner) => Self {
                inner: MaybeHttpsStream::Http(inner),
                used: ConnectionUse::new(),
                tls_info: RefCell::new(None),
                connection_timing_info,
            },
            MaybeHttpsStream::Https(tls_stream) => {
                let (_tcp, tls) = tls_stream.inner().get_ref();
                let tls_info = TlsHandshakeInfo::from_connection(tls);

                Self {
                    inner: MaybeHttpsStream::Https(tls_stream),
                    used: ConnectionUse::new(),
                    tls_info: RefCell::new(Some(tls_info)),
                    connection_timing_info,
                }
            },
        }
    }
}

impl<T> Connection for InstrumentedStream<T>
where
    T: Connection + hyper::rt::Read + hyper::rt::Write + Unpin,
{
    fn connected(&self) -> Connected {
        let connected = match &self.inner {
            MaybeHttpsStream::Http(stream) => stream.connected(),
            MaybeHttpsStream::Https(stream) => {
                let (tcp, tls) = stream.inner().get_ref();
                if tls.alpn_protocol() == Some(ALPN_H2.as_bytes()) {
                    tcp.inner().connected().negotiated_h2()
                } else {
                    tcp.inner().connected()
                }
            },
        };
        let connected = connected
            .extra(self.connection_timing_info.clone())
            .extra(self.used.clone());
        if let Some(info) = self.tls_info.borrow_mut().take() {
            connected.extra(info)
        } else {
            connected
        }
    }
}

impl<T> hyper::rt::Read for InstrumentedStream<T>
where
    T: Connection + hyper::rt::Read + hyper::rt::Write + Unpin,
{
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        cx: &mut Context<'_>,
        mut buf: hyper::rt::ReadBufCursor<'_>,
    ) -> Poll<Result<(), io::Error>> {
        let this = self.get_mut();
        if !this.used.unanswered() {
            return std::pin::Pin::new(&mut this.inner).poll_read(cx, buf);
        }
        // A cursor does not tell how much was put into it, so the first bytes of an answer
        // come through a small buffer of our own.
        let mut first = [MaybeUninit::uninit(); 512];
        let length = buf.remaining().min(first.len());
        let mut own = hyper::rt::ReadBuf::uninit(&mut first[..length]);
        ready!(std::pin::Pin::new(&mut this.inner).poll_read(cx, own.unfilled()))?;
        if !own.filled().is_empty() {
            this.used.read();
            buf.put_slice(own.filled());
        }
        Poll::Ready(Ok(()))
    }
}

impl<T> hyper::rt::Write for InstrumentedStream<T>
where
    T: Connection + hyper::rt::Read + hyper::rt::Write + Unpin,
{
    fn poll_write(
        self: std::pin::Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<Result<usize, io::Error>> {
        let this = self.get_mut();
        this.used.wrote();
        std::pin::Pin::new(&mut this.inner).poll_write(cx, buf)
    }

    fn poll_flush(
        self: std::pin::Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<(), io::Error>> {
        std::pin::Pin::new(&mut self.get_mut().inner).poll_flush(cx)
    }

    fn poll_shutdown(
        self: std::pin::Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<(), io::Error>> {
        std::pin::Pin::new(&mut self.get_mut().inner).poll_shutdown(cx)
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }

    fn poll_write_vectored(
        self: std::pin::Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<Result<usize, io::Error>> {
        let this = self.get_mut();
        this.used.wrote();
        std::pin::Pin::new(&mut this.inner).poll_write_vectored(cx, bufs)
    }
}

impl<T> Service<Destination> for InstrumentedConnector<T>
where
    T: Service<Destination>,
    T::Response: Connection + hyper::rt::Read + hyper::rt::Write + Send + Unpin + 'static,
    T::Future: Send + 'static,
    T::Error: Into<BoxError>,
    T: Clone + Send + 'static,
{
    type Response = InstrumentedStream<T::Response>;
    type Error = BoxError;
    type Future = std::pin::Pin<
        Box<dyn Future<Output = Result<InstrumentedStream<T::Response>, BoxError>> + Send>,
    >;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx).map_err(Into::into)
    }

    fn call(&mut self, dst: Destination) -> Self::Future {
        let mut again = self.inner.clone();
        // From: <https://fetch.spec.whatwg.org/#concept-connection-obtain>
        // Step 3. Let timingInfo be a new connection timing info.

        // From: <https://fetch.spec.whatwg.org/#create-a-connection>
        // Step 1. Set timingInfo's connection start time to the unsafe shared current time.
        //
        // TODO: Revisit when domain lookup start and end are implemented. Fetch
        // performs domain lookup before setting the connection start time, but the
        // inner connector performs DNS here, so this timestamp currently includes it.
        let connection_timing_info = ConnectionTimingInfo {
            // Fetch defaults these to 0 until their steps run.
            domain_lookup_start_time: None,
            connection_start_time: Some(CrossProcessInstant::now()),
            connection_end_time: None,
            secure_connection_start_time: None,
        };
        let admitted = Arc::new(Notify::new());
        let mut asker = Asker::current();
        asker.admitted = Some(admitted.clone());
        let future = ASKER.sync_scope(asker.clone(), || self.inner.call(dst.clone()));
        let connecting = ASKER.scope(asker, async move {
            let stream = match future.await {
                // One more try, on a new connection, when the first one was cut off during the
                // TLS handshake. No byte of any request has been sent yet, so this is safe for
                // every method. It is the same connector with the same configuration.
                Err(error) if is_cut_off_in_handshake(&error) => {
                    std::future::poll_fn(|cx| again.poll_ready(cx)).await?;
                    again.call(dst).await.map_err(|error| -> BoxError {
                        if is_cut_off_in_handshake(&error) {
                            Box::new(HandshakeCutOff(error))
                        } else {
                            error
                        }
                    })
                },
                result => result,
            }?;
            Ok(InstrumentedStream::from_maybe_https_stream(
                stream,
                ConnectionTimingInfo {
                    connection_end_time: Some(CrossProcessInstant::now()),
                    ..connection_timing_info
                },
            ))
        });
        Box::pin(within_setup_limit(self.setup_limit, admitted, connecting))
    }
}

/// The other end reset or closed the connection while TLS was being set up, on both tries.
#[derive(Debug)]
pub(crate) struct HandshakeCutOff(BoxError);

impl fmt::Display for HandshakeCutOff {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "connection cut off during the TLS handshake: {}", self.0)
    }
}

impl Error for HandshakeCutOff {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(&*self.0)
    }
}

/// Whether a connection was reset or closed during the TLS handshake. `hyper_rustls` gives a
/// failed handshake as an [`io::Error`] around the one of `tokio_rustls`; a failed TCP
/// connection or proxy tunnel is a [`ConnectionError`], and a certificate or protocol error is
/// [`io::ErrorKind::InvalidData`]. None of those counts.
fn is_cut_off_in_handshake(error: &BoxError) -> bool {
    error
        .downcast_ref::<io::Error>()
        .and_then(io::Error::get_ref)
        .and_then(|inner| inner.downcast_ref::<io::Error>())
        .is_some_and(|inner| {
            matches!(
                inner.kind(),
                io::ErrorKind::ConnectionReset |
                    io::ErrorKind::ConnectionAborted |
                    io::ErrorKind::BrokenPipe |
                    io::ErrorKind::UnexpectedEof
            )
        })
}

pub type TlsConfig = ClientConfig;

#[derive(Clone, Debug, Default)]
struct CertificateErrorOverrideManagerInternal {
    /// A mapping of certificates and their hosts, which have seen certificate errors.
    /// This is used to later create an override in this [CertificateErrorOverrideManager].
    certificates_failing_to_verify: HashMap<ServerName<'static>, CertificateDer<'static>>,
    /// A list of certificates that should be accepted despite encountering verification
    /// errors.
    overrides: Vec<CertificateDer<'static>>,
}

/// This data structure is used to track certificate verification errors and overrides.
/// It tracks:
///  - A list of [Certificate]s with verification errors mapped by their [ServerName]
///  - A list of [Certificate]s for which to ignore verification errors.
#[derive(Clone, Debug, Default)]
pub struct CertificateErrorOverrideManager(Arc<Mutex<CertificateErrorOverrideManagerInternal>>);

impl CertificateErrorOverrideManager {
    pub fn new() -> Self {
        Self(Default::default())
    }

    /// Add a certificate to this manager's list of certificates for which to ignore
    /// validation errors.
    pub fn add_override(&self, certificate: &CertificateDer<'static>) {
        self.0.lock().overrides.push(certificate.clone());
    }

    /// Given the a string representation of a sever host name, remove information about
    /// a [Certificate] with verification errors. If a certificate with
    /// verification errors was found, return it, otherwise None.
    pub(crate) fn remove_certificate_failing_verification(
        &self,
        host: &str,
    ) -> Option<CertificateDer<'static>> {
        let server_name = match ServerName::try_from(host) {
            Ok(name) => name.to_owned(),
            Err(error) => {
                warn!("Could not convert host string into RustTLS ServerName: {error:?}");
                return None;
            },
        };
        self.0
            .lock()
            .certificates_failing_to_verify
            .remove(&server_name)
    }
}

#[derive(Clone, Debug, Default)]
pub enum CACertificates<'de> {
    #[default]
    Default,
    Override(Vec<CertificateDer<'de>>),
}

/// What a server's certificate is checked with.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VerifierChoice {
    /// The system's own check. On Windows and macOS it may fetch revocation lists and missing
    /// certificates by itself, outside the door.
    Platform,
    /// The engine's own verifier with the built-in roots. It fetches nothing.
    BuiltInRoots,
    /// The same, with the roots that the system holds locally as well (XP14).
    BuiltInAndLocalRoots,
}

/// Rule XP14 of `docs/design/proxy.md`. `system_may_fetch` says whether the system's own check
/// can use the network, `built_in_only` whether only the built-in roots are wanted.
#[expect(clippy::fn_params_excessive_bools)]
pub fn choose_verifier(
    direct: bool,
    system_may_fetch: bool,
    built_in_only: bool,
) -> VerifierChoice {
    if !direct && system_may_fetch {
        VerifierChoice::BuiltInAndLocalRoots
    } else if built_in_only {
        VerifierChoice::BuiltInRoots
    } else {
        VerifierChoice::Platform
    }
}

/// [`choose_verifier`] for this system, these preferences and this proxy configuration.
pub fn verifier_for(proxy: &ProxyConfig) -> VerifierChoice {
    choose_verifier(
        proxy.is_direct(),
        cfg!(any(windows, target_os = "macos")),
        // Android's verifier needs a setup that we cannot count on embedders to do (see
        // [`tls_config_with`]).
        cfg!(target_os = "android") || pref!(network_use_webpki_roots),
    )
}

/// The roots that this system holds, read from its stores without using the network. On Windows
/// this is the `ROOT` store of the user, which includes those of the machine and of its
/// administrator, so a root that a workplace installed is among them. The store is read here and
/// not through `rustls-native-certs`, which would read the file that `SSL_CERT_FILE` names
/// instead of it.
#[cfg(windows)]
pub fn local_roots() -> Vec<CertificateDer<'static>> {
    use schannel::cert_context::ValidUses;
    use schannel::cert_store::CertStore;

    const SERVER_AUTHENTICATION: &str = "1.3.6.1.5.5.7.3.1";
    let store = match CertStore::open_current_user("ROOT") {
        Ok(store) => store,
        Err(error) => {
            warn!("Could not read the system's root certificates: {error}");
            return Vec::new();
        },
    };
    let roots = store
        .certs()
        .filter(|certificate| {
            certificate.is_time_valid().unwrap_or(false) &&
                match certificate.valid_uses() {
                    Ok(ValidUses::All) => true,
                    Ok(ValidUses::Oids(uses)) => {
                        uses.iter().any(|oid| oid == SERVER_AUTHENTICATION)
                    },
                    Err(_) => false,
                }
        })
        .map(|certificate| CertificateDer::from(certificate.to_der().to_vec()))
        .collect();
    roots
}

/// The roots that this system holds, read from its trust settings without using the network.
#[cfg(target_os = "macos")]
pub fn local_roots() -> Vec<CertificateDer<'static>> {
    let result = rustls_native_certs::load_native_certs();
    for error in &result.errors {
        warn!("Could not read some of the system's root certificates: {error}");
    }
    result.certs
}

/// Elsewhere the system's own check fetches nothing, and it is the one that is used.
#[cfg(not(any(windows, target_os = "macos")))]
pub fn local_roots() -> Vec<CertificateDer<'static>> {
    Vec::new()
}

/// What a system distrusts.
#[derive(Debug, Default)]
pub struct Distrusted {
    /// Certificates (DER).
    pub certificates: Vec<CertificateDer<'static>>,
    /// Keys, each named by the MD5 hash of the content of `subjectPublicKey`. Only Windows has
    /// such a list: elsewhere there is no way to compare them, and a certificate that would have
    /// to be compared with one counts as listed.
    pub keys: HashSet<[u8; 16]>,
    /// Single certificates, each named by the SHA-1 or SHA-2 hash of its signed part. Only the
    /// list of Windows names any. A built-in root, held without a certificate, cannot be matched.
    pub signed_parts: HashSet<Vec<u8>>,
}

/// What this system distrusts, read locally without using the network. On Windows this is the
/// `Disallowed` store of the user, which includes those of the machine and of its administrator,
/// and the list of hashes that Windows has downloaded from Microsoft (see
/// [`crate::distrust_list`]).
/// An expired certificate, or one that is not for servers, counts too. `None` if either is there
/// and cannot be read: no certificate is accepted then.
#[cfg(windows)]
pub fn local_distrusted() -> Option<Distrusted> {
    use schannel::cert_store::CertStore;

    use crate::distrust_list::{Signer, downloaded_list};

    let store = match CertStore::open_current_user("Disallowed") {
        Ok(store) => store,
        Err(error) => {
            warn!("Could not read the system's distrusted certificates: {error}");
            return None;
        },
    };
    let certificates = store
        .certs()
        .map(|certificate| CertificateDer::from(certificate.to_der().to_vec()))
        .collect();
    let listed = downloaded_hashes(downloaded_list(), Signer::Microsoft)?;
    Some(Distrusted {
        certificates,
        keys: listed.keys,
        signed_parts: listed.signed_parts,
    })
}

/// The hashes of the downloaded list, from what reading it gave. A system that has not downloaded
/// one yet distrusts nothing by it; a list that cannot be read or checked gives `None`.
#[cfg(windows)]
pub fn downloaded_hashes(
    list: io::Result<Option<Vec<u8>>>,
    signer: crate::distrust_list::Signer,
) -> Option<crate::distrust_list::Listed> {
    let problem = match list {
        Ok(None) => return Some(Default::default()),
        Ok(Some(list)) => match crate::distrust_list::listed_hashes(&list, signer) {
            Ok(listed) => return Some(listed),
            Err(problem) => problem.to_owned(),
        },
        Err(error) => error.to_string(),
    };
    warn!("Could not use the system's downloaded list of distrusted certificates: {problem}");
    None
}

/// Elsewhere none are read (see XP14 for macOS).
#[cfg(not(windows))]
pub fn local_distrusted() -> Option<Distrusted> {
    Some(Distrusted::default())
}

/// The first DER element of `der`, and its content. Certificates have one-byte tags and definite
/// lengths.
fn der_element(der: &[u8]) -> Option<(&[u8], &[u8])> {
    let first = *der.get(1)?;
    let (header, length) = match first {
        0..=0x7f => (2, usize::from(first)),
        0x81..=0x84 => {
            let bytes = der.get(2..2 + usize::from(first & 0x7f))?;
            let length = bytes
                .iter()
                .fold(0, |length, &byte| length << 8 | usize::from(byte));
            (2 + bytes.len(), length)
        },
        _ => return None,
    };
    let element = der.get(..header.checked_add(length)?)?;
    Some((element, &element[header..]))
}

/// The signed part of a certificate (TBSCertificate), or all of it if it cannot be taken apart.
fn signed_part(certificate: &[u8]) -> &[u8] {
    der_element(certificate)
        .and_then(|(_, content)| der_element(content))
        .map_or(certificate, |(signed, _)| signed)
}

/// Whether `certificate` is one of the `distrusted` ones, or its signed part has a listed hash.
/// Only the signed parts are compared: the rest can be changed without a key (an ECDSA signature
/// has a second valid form), and the certificate stays as good as before.
fn is_distrusted(certificate: &[u8], distrusted: &Distrusted) -> bool {
    let signed = signed_part(certificate);
    let hashes = &distrusted.signed_parts;
    distrusted
        .certificates
        .iter()
        .any(|other| signed_part(other) == signed) ||
        (!hashes.is_empty() &&
            (hashes.contains(&Sha1::digest(signed)[..]) ||
                hashes.contains(&Sha256::digest(signed)[..]) ||
                hashes.contains(&Sha384::digest(signed)[..]) ||
                hashes.contains(&Sha512::digest(signed)[..])))
}

/// The MD5 hash, by which the list of Windows names a key.
#[cfg(windows)]
fn key_hash(key: &[u8]) -> Option<[u8; 16]> {
    crate::distrust_list::md5(key)
}

#[cfg(not(windows))]
fn key_hash(_key: &[u8]) -> Option<[u8; 16]> {
    None
}

/// Whether the key in `spki`, the content of a `SubjectPublicKeyInfo`, is one of the `keys`.
fn is_listed_key(spki: &[u8], keys: &HashSet<[u8; 16]>) -> bool {
    // After the algorithm comes a BIT STRING; its first byte counts the unused bits.
    der_element(spki)
        .and_then(|(algorithm, _)| der_element(&spki[algorithm.len()..]))
        .and_then(|(_, bits)| bits.get(1..))
        .is_some_and(|key| {
            !keys.is_empty() && key_hash(key).is_none_or(|hash| keys.contains(&hash))
        })
}

/// Whether the key of `certificate`, one that a server sent, is one of the `keys`. What cannot be
/// taken apart here cannot be part of a path either.
fn has_listed_key(certificate: &CertificateDer<'_>, keys: &HashSet<[u8; 16]>) -> bool {
    webpki::EndEntityCert::try_from(certificate).is_ok_and(|parsed| {
        der_element(&parsed.subject_public_key_info())
            .is_some_and(|(_, content)| is_listed_key(content, keys))
    })
}

/// The names and keys of the `distrusted` certificates that name themselves as their issuer. Such
/// a certificate distrusts its key, wherever it is met. One that another authority issued (a
/// cross-certificate) distrusts only that path.
fn distrusted_keys(distrusted: &[CertificateDer<'static>]) -> rustls::RootCertStore {
    let mut keys = rustls::RootCertStore::empty();
    keys.add_parsable_certificates(
        distrusted
            .iter()
            .filter(|certificate| {
                webpki::EndEntityCert::try_from(*certificate)
                    .is_ok_and(|parsed| parsed.issuer() == parsed.subject())
            })
            .cloned(),
    );
    keys
}

/// Whether `anchor` has the name and key of one of the `keys`.
fn has_name_and_key(anchor: &TrustAnchor<'_>, keys: &rustls::RootCertStore) -> bool {
    keys.roots.iter().any(|distrusted| {
        distrusted.subject == anchor.subject &&
            distrusted.subject_public_key_info == anchor.subject_public_key_info
    })
}

/// The roots of the engine's own verifier: the built-in ones, the `local` ones of the system and
/// those `added` by the person, without the `distrusted` ones.
pub fn trusted_roots(
    local: Vec<CertificateDer<'static>>,
    added: Vec<CertificateDer<'static>>,
    distrusted: &Distrusted,
) -> rustls::RootCertStore {
    let listed = &distrusted.keys;
    let mut root_store =
        rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    // A system's store may hold certificates that cannot be a root here; they are left out.
    root_store.add_parsable_certificates(
        local
            .into_iter()
            .filter(|certificate| !is_distrusted(certificate, distrusted)),
    );
    for certificate in added {
        if !is_distrusted(&certificate, distrusted) && root_store.add(certificate).is_err() {
            log::error!("Could not add an override certificate.");
        }
    }
    // A built-in root is held as a name and a key, not as a certificate, so it is matched by
    // those.
    let keys = distrusted_keys(&distrusted.certificates);
    // A listed key is distrusted wherever it is met.
    root_store.roots.retain(|root| {
        !has_name_and_key(root, &keys) && !is_listed_key(&root.subject_public_key_info, listed)
    });
    root_store
}

/// Why [`roots_verifier`] refuses a certificate on account of the system's distrust. No
/// exception of the person lets such a certificate through, and the error page offers none. The
/// text is what that page says.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Distrust {
    /// The certificate, or one that it is under, is distrusted.
    Listed,
    /// What is distrusted cannot be read, so nothing is accepted.
    Unreadable,
}

impl fmt::Display for Distrust {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Listed => "Windows distrusts this certificate, so the page was not loaded.",
            Self::Unreadable => {
                "Windows' list of distrusted certificates could not be used, so nothing is \
                 accepted while a proxy is set, and the page was not loaded."
            },
        })
    }
}

impl Error for Distrust {}

impl From<Distrust> for rustls::Error {
    fn from(why: Distrust) -> Self {
        rustls::CertificateError::Other(rustls::OtherError(Arc::new(why))).into()
    }
}

impl Distrust {
    /// The reason in `error`, if the system's distrust is why the certificate was refused.
    fn of_tls_error(error: &rustls::Error) -> Option<Self> {
        match error {
            rustls::Error::InvalidCertificate(rustls::CertificateError::Other(other)) => {
                other.0.downcast_ref().copied()
            },
            _ => None,
        }
    }

    /// The same for a `cause` of a failed request. The TLS error is inside I/O errors, whose
    /// `source()` skips it.
    pub(crate) fn of_cause(mut cause: &(dyn Error + 'static)) -> Option<Self> {
        while let Some(error) = cause.downcast_ref::<io::Error>() {
            cause = error.get_ref()?;
        }
        cause.downcast_ref().and_then(Self::of_tls_error)
    }
}

/// The engine's own verifier. A chain that holds a distrusted certificate is not accepted.
#[derive(Debug)]
struct RootsVerifier {
    webpki: Arc<rustls::client::WebPkiServerVerifier>,
    /// `None` if it could not be read.
    distrusted: Option<Distrusted>,
    /// The names of the roots that are left out because they are distrusted.
    removed_roots: Vec<Vec<u8>>,
}

impl RootsVerifier {
    /// Whether `certificate` says that one of the roots that were left out issued it.
    fn is_under_a_removed_root(&self, certificate: &CertificateDer<'_>) -> bool {
        webpki::EndEntityCert::try_from(certificate).is_ok_and(|parsed| {
            self.removed_roots
                .iter()
                .any(|name| name == parsed.issuer())
        })
    }
}

impl ServerCertVerifier for RootsVerifier {
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        self.webpki.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        self.webpki.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.webpki.supported_verify_schemes()
    }

    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        // What cannot be read is refused (XP3).
        let Some(distrusted) = &self.distrusted else {
            return Err(Distrust::Unreadable.into());
        };
        let listed = &distrusted.keys;
        if is_distrusted(end_entity, distrusted) || has_listed_key(end_entity, listed) {
            return Err(Distrust::Listed.into());
        }
        // Without the distrusted ones, no path that is found can hold one. A distrusted key
        // that another authority has certified as well is left out too.
        let keys = distrusted_keys(&distrusted.certificates);
        let kept: Vec<_> = intermediates
            .iter()
            .filter(|certificate| {
                !is_distrusted(certificate, distrusted) &&
                    !has_listed_key(certificate, listed) &&
                    !webpki::anchor_from_trusted_cert(certificate)
                        .is_ok_and(|anchor| has_name_and_key(&anchor, &keys))
            })
            .cloned()
            .collect();
        self.webpki
            .verify_server_cert(end_entity, &kept, server_name, ocsp_response, now)
            .map_err(|error| {
                // Without what was left out it might have passed: then that is why it fails.
                if kept.len() < intermediates.len() ||
                    iter::once(end_entity)
                        .chain(intermediates)
                        .any(|certificate| self.is_under_a_removed_root(certificate))
                {
                    Distrust::Listed.into()
                } else {
                    error
                }
            })
    }
}

/// The engine's own verifier with the [`trusted_roots`]. It fetches nothing: no revocation
/// request, and no certificate that the server left out. With `distrusted` as `None`, the list
/// could not be read, and it accepts nothing.
pub fn roots_verifier(
    local: Vec<CertificateDer<'static>>,
    added: Vec<CertificateDer<'static>>,
    distrusted: Option<Distrusted>,
) -> Arc<dyn ServerCertVerifier> {
    let nothing = Distrusted::default();
    let all = trusted_roots(local.clone(), added.clone(), &nothing);
    let roots = trusted_roots(local, added, distrusted.as_ref().unwrap_or(&nothing));
    let removed_roots = all
        .roots
        .iter()
        .filter(|root| {
            !roots.roots.iter().any(|other| {
                other.subject == root.subject &&
                    other.subject_public_key_info == root.subject_public_key_info
            })
        })
        .map(|root| root.subject.to_vec())
        .collect();
    let webpki = rustls::client::WebPkiServerVerifier::builder_with_provider(
        roots.into(),
        CRYPTO_PROVIDER_CACHE.clone(),
    )
    .build()
    .expect("Could not initialize the certificate verifier.");
    Arc::new(RootsVerifier {
        webpki,
        distrusted,
        removed_roots,
    })
}

/// Reading the system's stores is not free, and a configuration is made for every WebSocket.
static LOCAL_ROOTS_VERIFIER_CACHE: LazyLock<Arc<dyn ServerCertVerifier>> =
    LazyLock::new(|| roots_verifier(local_roots(), Vec::new(), local_distrusted()));

/// The verifier of a [`VerifierChoice`].
pub fn verifier_of(
    choice: VerifierChoice,
    ca_certificates: CACertificates<'static>,
) -> Arc<dyn ServerCertVerifier> {
    match choice {
        VerifierChoice::Platform => match ca_certificates {
            CACertificates::Default => RUSTLS_PLATFORM_VERIFIER_CACHE.clone(),
            // Android doesn't support `Verifier::new_with_extra_roots`, but currently Android
            // never uses the platform verifier at all.
            CACertificates::Override(_certificates) => {
                #[cfg(target_os = "android")]
                unreachable!("Android should always use the WebPKI verifier.");
                #[cfg(not(target_os = "android"))]
                {
                    let verifier = rustls_platform_verifier::Verifier::new_with_extra_roots(
                        _certificates,
                        CRYPTO_PROVIDER_CACHE.clone(),
                    )
                    .expect("Could not initialize platform certificate verifier");
                    Arc::new(verifier)
                }
            },
        },
        VerifierChoice::BuiltInRoots => {
            let added = match ca_certificates {
                CACertificates::Default => Vec::new(),
                CACertificates::Override(added) => added,
            };
            roots_verifier(Vec::new(), added, Some(Distrusted::default()))
        },
        VerifierChoice::BuiltInAndLocalRoots => match ca_certificates {
            CACertificates::Default => LOCAL_ROOTS_VERIFIER_CACHE.clone(),
            CACertificates::Override(added) => {
                roots_verifier(local_roots(), added, local_distrusted())
            },
        },
    }
}

/// Create a [TlsConfig] to use for managing a HTTP connection. This currently creates
/// a rustls [ClientConfig].
///
/// FIXME: The `ignore_certificate_errors` argument ignores all certificate errors. This
/// is used when running the WPT tests, because rustls currently rejects the WPT certificiate.
/// See <https://github.com/servo/servo/issues/30080>
#[servo_tracing::instrument(skip_all)]
pub fn create_tls_config(
    ca_certificates: CACertificates<'static>,
    ignore_certificate_errors: bool,
    override_manager: CertificateErrorOverrideManager,
    proxy: &ProxyConfig,
) -> TlsConfig {
    tls_config_with(
        verifier_for(proxy),
        ca_certificates,
        ignore_certificate_errors,
        override_manager,
    )
}

/// [`create_tls_config`] with a verifier that is already chosen.
pub(crate) fn tls_config_with(
    choice: VerifierChoice,
    ca_certificates: CACertificates<'static>,
    ignore_certificate_errors: bool,
    override_manager: CertificateErrorOverrideManager,
) -> TlsConfig {
    // From <https://github.com/rustls/rustls-platform-verifier/blob/main/README.md>:
    // > Some manual setup is required, outside of cargo, to use this crate on
    // > Android. In order to use Android's certificate verifier, the crate needs to
    // > call into the JVM. A small Kotlin component must be included in your app's
    // > build to support rustls-platform-verifier.
    //
    // Since we cannot count on embedders to do this setup, just stick with webpki roots
    // on Android.
    tls_config_checked_by(with_exceptions(
        verifier_of(choice, ca_certificates),
        ignore_certificate_errors,
        override_manager,
    ))
}

/// `main_verifier` with the exceptions that the person has made, which `override_manager` holds.
pub fn with_exceptions(
    main_verifier: Arc<dyn ServerCertVerifier>,
    ignore_certificate_errors: bool,
    override_manager: CertificateErrorOverrideManager,
) -> Arc<dyn ServerCertVerifier> {
    Arc::new(CertificateVerificationOverrideVerifier {
        main_verifier,
        ignore_certificate_errors,
        override_manager,
    })
}

fn tls_config_checked_by(verifier: Arc<dyn ServerCertVerifier>) -> TlsConfig {
    // TODO: After <https://github.com/rustls/rustls-platform-verifier/pull/204> is merged,
    // `dangerous` can be removed.
    rustls::ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth()
}

#[derive(Clone)]
struct TokioExecutor {}

impl<F> Executor<F> for TokioExecutor
where
    F: Future<Output = ()> + 'static + std::marker::Send,
{
    fn execute(&self, fut: F) {
        spawn_task(fut);
    }
}

static CRYPTO_PROVIDER_CACHE: LazyLock<Arc<CryptoProvider>> = LazyLock::new(|| {
    CryptoProvider::get_default()
        .cloned()
        // The embedder should have initialized the default crypto provider before
        // initializing servo, so this should never fail.
        .unwrap_or_else(|| {
            #[cfg(feature = "aws-lc-rs")]
            {
                warn!("Default crypto provider not initialized before first access in connector.");
                Arc::new(rustls::crypto::aws_lc_rs::default_provider())
            }
            #[cfg(not(feature = "aws-lc-rs"))]
            {
                panic!("Default crypto provider not initialized before first access in connector.");
            }
        })
});

/// A cache for the default rustls platform verifier.
///
/// Instantiating a new verifier can be expensive, since it can read through all certificates:
/// <https://github.com/rustls/rustls-platform-verifier/blob/996b1c903491641b17b3c9afb65d1352f6fc6b76/rustls-platform-verifier/src/verification/others.rs#L92>
static RUSTLS_PLATFORM_VERIFIER_CACHE: LazyLock<Arc<rustls_platform_verifier::Verifier>> =
    LazyLock::new(|| {
        Arc::new(
            rustls_platform_verifier::Verifier::new(CRYPTO_PROVIDER_CACHE.clone())
                .expect("Could not initialize platform certificate verifier"),
        )
    });

/// Prewarm the TLS stack to speed up the first connection
///
/// Currently, this force-seeds the crypto provider (from aws_lc_rs),
/// which on my system takes around 30-50ms according to samply, spent in
/// `tree_jitter_initialize_once`. If we don't call this function, then
/// the initialization will happen much later, on a tokio runtime thread.
/// The returned handle must be joined when servo exits, since aws-lc will abort
/// if the seed happens after it's destructors ran, which can happen in fast runs.
#[inline]
pub fn prewarm_tls() -> Option<JoinHandle<()>> {
    #[servo_tracing::instrument]
    fn prewarm_tls_impl() {
        let mut sink = [0u8; 32];
        // The first access can be slow, if the provider needs to gather entropy.
        let _ = CRYPTO_PROVIDER_CACHE.secure_random.fill(&mut sink);
        // Note: We don't need to explicitly force initialize RUSTLS_PLATFORM_VERIFIER_CACHE,
        // since the resource manager thread will do that during startup.
    }

    match std::thread::Builder::new()
        .name("Net-TLS-prewarm".into())
        .spawn(prewarm_tls_impl)
    {
        Ok(handle) => Some(handle),
        Err(error) => {
            warn!("Failed to spawn thread to prewarm TLS: {error:?}");
            None
        },
    }
}

#[derive(Debug)]
struct CertificateVerificationOverrideVerifier {
    main_verifier: Arc<dyn ServerCertVerifier>,
    ignore_certificate_errors: bool,
    override_manager: CertificateErrorOverrideManager,
}

impl rustls::client::danger::ServerCertVerifier for CertificateVerificationOverrideVerifier {
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        self.main_verifier
            .verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        self.main_verifier
            .verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.main_verifier.supported_verify_schemes()
    }

    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        let error = match self.main_verifier.verify_server_cert(
            end_entity,
            intermediates,
            server_name,
            ocsp_response,
            now,
        ) {
            Ok(result) => return Ok(result),
            Err(error) => error,
        };

        if self.ignore_certificate_errors {
            warn!("Ignoring certficate error: {error:?}");
            return Ok(rustls::client::danger::ServerCertVerified::assertion());
        }

        // What the system distrusts is not let through, and not offered for an exception.
        if Distrust::of_tls_error(&error).is_some() {
            return Err(error);
        }

        // If there's an override for this certificate, just accept it.
        for cert_with_exception in &*self.override_manager.0.lock().overrides {
            if *end_entity == *cert_with_exception {
                return Ok(rustls::client::danger::ServerCertVerified::assertion());
            }
        }
        self.override_manager
            .0
            .lock()
            .certificates_failing_to_verify
            .insert(server_name.to_owned(), end_entity.clone().into_owned());
        Err(error)
    }
}

pub type BoxedBody = BoxBody<Bytes, hyper::Error>;
/// The body of a request. Its error is ours: hyper lets nobody else make one of its own, and a
/// request body that breaks off has to end in an error.
pub type RequestBoxedBody = BoxBody<Bytes, std::io::Error>;

#[derive(Debug)]
/// The error type of the door (`door.rs`).
pub enum ConnectionError {
    HttpError(BoxError),
    // It looks like currently the type is not exported.
    ProxyError(BoxError),
}

impl std::fmt::Display for ConnectionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for ConnectionError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            ConnectionError::HttpError(error) => error.source(),
            ConnectionError::ProxyError(error) => error.source(),
        }
    }
}

pub type ServoClient = Client<InstrumentedConnector<Door>, RequestBoxedBody>;

/// The most partitions whose clients a [`Road`] keeps.
const MOST_CLIENTS: usize = 64;

/// Who shares a client: the site in the address field, and whether the one that asks is embedded
/// in it (`docs/design/kept-apart.md`).
type ClientKey = (Site, bool);

/// The clients of one partition, over the same door and with one store of TLS sessions.
struct Clients {
    usual: ServoClient,
    /// Keeps no connection: what it sends goes over a new one. For the repeat of a request that a
    /// closed connection lost (issue #2786).
    fresh: ServoClient,
    /// The sites of the servers that they were used for, which may know them again by a
    /// connection or a TLS session.
    asked: HashSet<Site>,
}

/// What connects under one proxy configuration: the configuration, the HTTP clients that were made
/// for it and the connections that were opened with them. A change of the configuration closes all
/// of it and makes a new one (XP10), so that nothing of the old one is used again: not an idle
/// connection, and not the certificate verifier, which depends on the configuration (XP14).
pub struct Road {
    pub proxy: Arc<ProxyConfig>,
    /// What the certificates of the clients, and of WebSockets, are checked with.
    pub verifier: VerifierChoice,
    tls_config: TlsConfig,
    /// The clients of each partition, since the pool of `hyper-util` takes no key of ours. Those
    /// that were used last are at the end.
    clients: Mutex<Vec<(ClientKey, Clients)>>,
    pub(crate) gate: Gate,
    pub(crate) limits: Arc<ConnectionLimits>,
}

impl Road {
    pub fn new(
        proxy: Arc<ProxyConfig>,
        verifier: VerifierChoice,
        ca_certificates: CACertificates<'static>,
        ignore_certificate_errors: bool,
        override_manager: CertificateErrorOverrideManager,
    ) -> Self {
        Self::with_limits(
            proxy,
            verifier,
            ca_certificates,
            ignore_certificate_errors,
            override_manager,
            ConnectionLimits::of_the_process(),
        )
    }

    /// [`Road::new`] with bounds of its own on the open connections of its client, for tests.
    pub fn with_limits(
        proxy: Arc<ProxyConfig>,
        verifier: VerifierChoice,
        ca_certificates: CACertificates<'static>,
        ignore_certificate_errors: bool,
        override_manager: CertificateErrorOverrideManager,
        limits: Arc<ConnectionLimits>,
    ) -> Self {
        let tls_config = tls_config_with(
            verifier,
            ca_certificates,
            ignore_certificate_errors,
            override_manager,
        );
        Self::with_tls_config(proxy, verifier, tls_config, limits)
    }

    /// A road whose client checks certificates with `main_verifier`, for tests that need one that
    /// this system would not give.
    pub fn checked_by(
        proxy: Arc<ProxyConfig>,
        main_verifier: Arc<dyn ServerCertVerifier>,
        override_manager: CertificateErrorOverrideManager,
    ) -> Self {
        let verifier = verifier_for(&proxy);
        let checked = with_exceptions(main_verifier, false, override_manager);
        Self::with_tls_config(
            proxy,
            verifier,
            tls_config_checked_by(checked),
            ConnectionLimits::of_the_process(),
        )
    }

    fn with_tls_config(
        proxy: Arc<ProxyConfig>,
        verifier: VerifierChoice,
        tls_config: TlsConfig,
        limits: Arc<ConnectionLimits>,
    ) -> Self {
        Self {
            tls_config,
            clients: Default::default(),
            limits,
            proxy,
            verifier,
            gate: Gate::default(),
        }
    }

    /// The client for a request of `partition` to `url`, with connections and TLS sessions of its
    /// own; with `new_connection` the one that keeps no connection. Past [`MOST_CLIENTS`] the
    /// partition that was used longest ago goes, and its idle connections with it. A request that
    /// is under way holds its own client.
    pub(crate) fn client_for(
        &self,
        partition: &NetworkPartition,
        url: &ServoUrl,
        new_connection: bool,
    ) -> ServoClient {
        let choose = |clients: &Clients| {
            if new_connection {
                clients.fresh.clone()
            } else {
                clients.usual.clone()
            }
        };
        // Nothing comes back to such a client, and keeping it would push out another.
        if partition.is_of_nobody() {
            return self.client_of_its_own();
        }
        let key = (partition.top().clone(), partition.inner().is_some());
        // Dropped after the lock.
        let _gone;
        let mut clients = self.clients.lock();
        let mut found = match clients.iter().position(|(other, _)| *other == key) {
            Some(at) => clients.remove(at).1,
            None => {
                _gone = (clients.len() >= MOST_CLIENTS).then(|| clients.remove(0));
                self.new_clients()
            },
        };
        found.asked.insert(Site::from_origin(&url.origin()));
        let client = choose(&found);
        clients.push((key, found));
        client
    }

    /// A client that is not kept: its connections and TLS sessions go with the request.
    pub(crate) fn client_of_its_own(&self) -> ServoClient {
        self.new_clients().usual
    }

    fn new_clients(&self) -> Clients {
        let mut tls_config = self.tls_config.clone();
        // A clone alone shares the store of sessions.
        tls_config.resumption = Resumption::default();
        // hyper keeps up to so many idle connections to a host.
        let client = |idle| {
            create_http_client(
                tls_config.clone(),
                self.proxy.clone(),
                self.gate.clone(),
                self.limits.clone(),
                idle,
            )
        };
        Clients {
            // Other browsers control the maximum connections per host, tyipcally set to 6, but
            // hyper does not allow controlling this directly. Until we have code to manually do
            // that, this limit controls the maximum idle connections per host, which we still
            // don't want to grow without bound.
            usual: client(6),
            fresh: client(0),
            asked: HashSet::new(),
        }
    }

    /// Keep no client any more: their idle connections close, and their TLS sessions are not taken
    /// up again. A request that is under way holds its own client, which goes with it.
    pub(crate) fn forget_clients(&self) {
        // Dropped after the lock.
        let _gone = std::mem::take(&mut *self.clients.lock());
    }

    /// [`Self::forget_clients`], only for those with one of the sites that are named `names` in
    /// the address field, and those that were used for a server of such a site, whoever asked. The
    /// pool cannot drop one host, so the other servers of such a client see a new connection too.
    pub(crate) fn forget_clients_of_sites(&self, names: &[String]) {
        let gone: Vec<_> = self
            .clients
            .lock()
            .extract_if(.., |((top, _), clients)| {
                top.is_named(names) || clients.asked.iter().any(|site| site.is_named(names))
            })
            .collect();
        // Their connections close here, after the lock.
        drop(gone);
    }

    /// How many clients are kept.
    #[cfg(feature = "test-util")]
    pub fn clients(&self) -> usize {
        self.clients.lock().len()
    }
}

fn create_http_client(
    tls_config: TlsConfig,
    proxy: Arc<ProxyConfig>,
    gate: Gate,
    limits: Arc<ConnectionLimits>,
    idle_per_host: usize,
) -> ServoClient {
    let connector = hyper_rustls::HttpsConnectorBuilder::new()
        .with_tls_config(tls_config)
        .https_or_http()
        .enable_http1()
        .enable_http2()
        .wrap_connector(Door::with_limits(proxy.clone(), gate, limits));

    Client::builder(TokioExecutor {})
        .http1_title_case_headers(true)
        // The default 16 KiB size is insufficient for certain sites like YouTube
        .http2_max_header_list_size(HTTP2_MAX_HEADER_LIST_SIZE)
        // This is necessary to allow hyper to perform various background tasks for HTTP/2.
        .timer(TokioTimer::new())
        // This is necessary for hyper to reap unused idle keep-alive connections.
        .pool_timer(TokioTimer::new())
        .pool_max_idle_per_host(idle_per_host)
        .build(InstrumentedConnector::new(connector, proxy.setup_limit()))
}
