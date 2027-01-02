/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use core::convert::Infallible;
use std::io::{self, Cursor};
use std::net::TcpListener as StdTcpListener;
use std::sync::{Arc, LazyLock, Mutex};

use crossbeam_channel::unbounded;
use embedder_traits::{EmbedderMsg, EmbedderProxy, EventLoopWaker, GenericEmbedderProxy};
use futures::future::ready;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Empty, Full, StreamBody};
use hyper::body::{Bytes, Frame, Incoming};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request as HyperRequest, Response as HyperResponse};
use hyper_util::rt::tokio::TokioIo;
use net_traits::AsyncRuntime;
use net_traits::blob_url_store::UrlWithBlobClaim;
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use servo_default_resources as _;
use servo_url::ServoUrl;
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::{self, TlsAcceptor};

use crate::async_runtime::{
    async_runtime_initialized, init_async_runtime, spawn_blocking_task, spawn_task,
};
pub use crate::hosts::replace_host_table;

static CRT_FILE: &[u8] = include_bytes!("tests/self_signed_certificate_for_testing.crt");
static PEM_FILE: &[u8] = include_bytes!("tests/privatekey_for_testing.key");

static ASYNC_RUNTIME: LazyLock<Arc<Mutex<Box<dyn AsyncRuntime>>>> =
    LazyLock::new(|| Arc::new(Mutex::new(init_async_runtime())));

pub fn create_embedder_proxy() -> EmbedderProxy {
    create_generic_embedder_proxy::<EmbedderMsg>()
}

pub fn create_generic_embedder_proxy<T>() -> GenericEmbedderProxy<T> {
    if !async_runtime_initialized() {
        let _init = ASYNC_RUNTIME.clone();
    }
    let (sender, _) = unbounded();
    let event_loop_waker = || {
        struct DummyEventLoopWaker {}
        impl DummyEventLoopWaker {
            fn new() -> DummyEventLoopWaker {
                DummyEventLoopWaker {}
            }
        }
        impl EventLoopWaker for DummyEventLoopWaker {
            fn wake(&self) {}
            fn clone_box(&self) -> Box<dyn EventLoopWaker> {
                Box::new(DummyEventLoopWaker {})
            }
        }

        Box::new(DummyEventLoopWaker::new())
    };

    GenericEmbedderProxy {
        sender: sender,
        event_loop_waker: event_loop_waker(),
    }
}

#[derive(Debug)]
pub struct Server {
    pub close_channel: tokio::sync::oneshot::Sender<()>,
    pub certificates: Option<Vec<CertificateDer<'static>>>,
}

impl Server {
    pub fn close(self) {
        self.close_channel.send(()).expect("err closing server:");
    }
}

pub fn make_server<H>(handler: H) -> (Server, UrlWithBlobClaim)
where
    H: Fn(HyperRequest<Incoming>, &mut HyperResponse<BoxBody<Bytes, hyper::Error>>)
        + Send
        + Sync
        + 'static,
{
    serve(handler, false)
}

/// Like [`make_server`], but reads the whole request body before the handler answers. A server
/// that answers and leaves a body unread closes the connection. A client that still writes the
/// body then gets a reset, on Windows instead of the answer (issue #2937).
pub fn make_server_that_reads_bodies<H>(handler: H) -> (Server, UrlWithBlobClaim)
where
    H: Fn(HyperRequest<Incoming>, &mut HyperResponse<BoxBody<Bytes, hyper::Error>>)
        + Send
        + Sync
        + 'static,
{
    serve(handler, true)
}

fn serve<H>(handler: H, reads_bodies: bool) -> (Server, UrlWithBlobClaim)
where
    H: Fn(HyperRequest<Incoming>, &mut HyperResponse<BoxBody<Bytes, hyper::Error>>)
        + Send
        + Sync
        + 'static,
{
    if !async_runtime_initialized() {
        let _ = &*ASYNC_RUNTIME;
    }
    let handler = Arc::new(handler);

    let listener = StdTcpListener::bind("0.0.0.0:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let listener = spawn_blocking_task(async move { TcpListener::from_std(listener).unwrap() });

    let url_string = format!("http://localhost:{}", listener.local_addr().unwrap().port());
    let url = UrlWithBlobClaim::new(ServoUrl::parse(&url_string).unwrap(), None);

    let graceful = hyper_util::server::graceful::GracefulShutdown::new();

    let (tx, mut rx) = tokio::sync::oneshot::channel::<()>();
    let server = async move {
        loop {
            let stream = tokio::select! {
                stream = listener.accept() => stream.unwrap().0,
                _val = &mut rx => {
                    let _ = graceful.shutdown();
                    break;
                }
            };

            let handler = handler.clone();

            let stream = stream.into_std().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::new(5, 0)))
                .unwrap();
            let stream = TcpStream::from_std(stream).unwrap();
            let http = http1::Builder::new();
            let conn = http.serve_connection(
                TokioIo::new(stream),
                service_fn(move |mut req: HyperRequest<Incoming>| {
                    let handler = handler.clone();
                    async move {
                        if reads_bodies {
                            let _ = req.body_mut().collect().await;
                        }
                        let mut response =
                            HyperResponse::new(Empty::new().map_err(|_| unreachable!()).boxed());
                        handler(req, &mut response);
                        Ok::<_, Infallible>(response)
                    }
                }),
            );
            let conn = graceful.watch(conn);
            spawn_task(async move {
                let _ = conn.await;
            });
        }
    };

    let _ = spawn_task(server);
    (
        Server {
            close_channel: tx,
            certificates: None,
        },
        url,
    )
}

/// Of particular relevance to backpressure tests.
pub fn make_frame_body(frames: Vec<Bytes>) -> BoxBody<Bytes, hyper::Error> {
    let iter = frames.into_iter().map(|b| Ok(Frame::data(b)));
    let stream_body = StreamBody::new(tokio_stream::iter(iter));
    stream_body.boxed()
}

/// Given a path to a file containing PEM certificates, load and parse them into
/// a vector of RusTLS [Certificate]s.
fn load_certificates_from_pem() -> Result<Vec<CertificateDer<'static>>, Box<dyn std::error::Error>>
{
    let mut cursor = Cursor::new(CRT_FILE);
    Ok(CertificateDer::pem_reader_iter(&mut cursor).collect::<Result<Vec<_>, _>>()?)
}

/// Given a path to a file containing PEM keys, load and parse them into
/// a vector of RusTLS [PrivateKey]s.
fn load_private_key_from_file() -> Result<PrivateKeyDer<'static>, Box<dyn std::error::Error>> {
    let mut cursor = Cursor::new(PEM_FILE);
    let mut keys =
        PrivatePkcs8KeyDer::pem_reader_iter(&mut cursor).collect::<Result<Vec<_>, _>>()?;

    match keys.len() {
        0 => Err(format!("No PKCS8-encoded private key found").into()),
        1 => Ok(PrivateKeyDer::try_from(keys.remove(0))?),
        _ => Err(format!("More than one PKCS8-encoded private key found").into()),
    }
}

pub fn make_ssl_server<H>(handler: H) -> (Server, UrlWithBlobClaim)
where
    H: Fn(HyperRequest<Incoming>, &mut HyperResponse<BoxBody<Bytes, hyper::Error>>)
        + Send
        + Sync
        + 'static,
{
    if !async_runtime_initialized() {
        let _ = &*ASYNC_RUNTIME;
    }
    let handler = Arc::new(handler);
    let listener = StdTcpListener::bind("0.0.0.0:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let listener = spawn_blocking_task(async move { TcpListener::from_std(listener).unwrap() });

    let url_string = format!("http://localhost:{}", listener.local_addr().unwrap().port());
    let url = UrlWithBlobClaim::new(ServoUrl::parse(&url_string).unwrap(), None);

    let certificates = load_certificates_from_pem().expect("Invalid certificate");
    let key = load_private_key_from_file().expect("Invalid key");

    let config = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certificates.clone(), key)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidInput, err))
        .expect("Could not create rustls ServerConfig");
    let acceptor = TlsAcceptor::from(Arc::new(config));

    let (tx, mut rx) = tokio::sync::oneshot::channel::<()>();
    let server = async move {
        loop {
            let stream = tokio::select! {
                stream = listener.accept() => stream.unwrap().0,
                _ = &mut rx => break
            };

            let stream = stream.into_std().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::new(5, 0)))
                .unwrap();
            let stream = TcpStream::from_std(stream).unwrap();

            let handler = handler.clone();
            let acceptor = acceptor.clone();

            let stream = match acceptor.accept(stream).await {
                Ok(stream) => stream,
                Err(_) => {
                    eprintln!("Error handling TLS stream.");
                    continue;
                },
            };

            let _ = http1::Builder::new()
                .serve_connection(
                    TokioIo::new(stream),
                    service_fn(move |req: HyperRequest<Incoming>| {
                        let mut response =
                            HyperResponse::new(Empty::new().map_err(|_| unreachable!()).boxed());
                        handler(req, &mut response);
                        ready(Ok::<_, Infallible>(response))
                    }),
                )
                .await;
        }
    };

    spawn_task(server);

    (
        Server {
            close_channel: tx,
            certificates: Some(certificates),
        },
        url,
    )
}

pub fn make_body(bytes: Vec<u8>) -> BoxBody<Bytes, hyper::Error> {
    Full::new(Bytes::from(bytes))
        .map_err(|_| unreachable!())
        .boxed()
}

/// Create a [`BoxBody`] that is a stream response that never terminates.
pub fn make_never_ending_body() -> BoxBody<Bytes, hyper::Error> {
    StreamBody::new(futures::stream::pending()).boxed()
}

/// What a [`SlowUploadServer`] got of the body of one upload.
#[derive(Debug, PartialEq)]
pub struct Upload {
    pub bytes: u64,
    /// Each byte is the number of its MiB, modulo 251.
    pub in_order: bool,
    pub http2: bool,
}

/// A server of one page, which takes the head of a `POST` and reads none of its body until
/// [`release`](Self::release). It runs on a thread and a runtime of its own.
pub struct SlowUploadServer {
    pub url: ServoUrl,
    pub uploads: crossbeam_channel::Receiver<Upload>,
    released: tokio::sync::watch::Sender<bool>,
    deaf: tokio::sync::watch::Sender<bool>,
}

impl SlowUploadServer {
    pub fn release(&self) {
        let _ = self.deaf.send(false);
        let _ = self.released.send(true);
    }

    /// Read nothing more from any connection, until [`release`](Self::release).
    pub fn stop_reading(&self) {
        let _ = self.deaf.send(true);
    }

    /// HTTP/2 over TLS with the certificate of the tests, or HTTP/1.1 without TLS.
    pub fn new(http2: bool) -> SlowUploadServer {
        Self::start(http2, None)
    }

    /// HTTP/2 with windows so large that only a connection that is not read holds its client up.
    pub fn with_wide_windows() -> SlowUploadServer {
        Self::start(true, Some((1 << 31) - 1))
    }

    fn start(http2: bool, window: Option<u32>) -> SlowUploadServer {
        let acceptor = http2.then(|| {
            #[cfg(feature = "aws-lc-rs")]
            let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
            let certificates = load_certificates_from_pem().expect("Invalid certificate");
            let key = load_private_key_from_file().expect("Invalid key");
            let mut config = rustls::ServerConfig::builder()
                .with_no_client_auth()
                .with_single_cert(certificates, key)
                .expect("Could not create rustls ServerConfig");
            config.alpn_protocols = vec![b"h2".to_vec()];
            TlsAcceptor::from(Arc::new(config))
        });
        let listener = StdTcpListener::bind("127.0.0.1:0").expect("a port");
        listener.set_nonblocking(true).expect("not blocking");
        let port = listener.local_addr().expect("an address").port();
        let scheme = if http2 { "https" } else { "http" };
        let (released, release) = tokio::sync::watch::channel(false);
        let (got, uploads) = unbounded();
        let (deaf, hearing) = tokio::sync::watch::channel(false);
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("a runtime");
            runtime.block_on(async move {
                let listener = TcpListener::from_std(listener).expect("a listener");
                while let Ok((stream, _)) = listener.accept().await {
                    let service = slow_upload_service(release.clone(), got.clone());
                    let acceptor = acceptor.clone();
                    let stream = Deafened::new(stream, hearing.clone());
                    tokio::spawn(async move {
                        let Some(acceptor) = acceptor else {
                            let _ = http1::Builder::new()
                                .serve_connection(TokioIo::new(stream), service)
                                .await;
                            return;
                        };
                        let Ok(stream) = acceptor.accept(stream).await else {
                            return;
                        };
                        let mut server = hyper::server::conn::http2::Builder::new(
                            hyper_util::rt::TokioExecutor::new(),
                        );
                        if let Some(window) = window {
                            server
                                .initial_stream_window_size(window)
                                .initial_connection_window_size(window)
                                .max_concurrent_streams(1000);
                        }
                        let _ = server.serve_connection(TokioIo::new(stream), service).await;
                    });
                }
            });
        });
        SlowUploadServer {
            url: ServoUrl::parse(&format!("{scheme}://localhost:{port}/")).expect("an address"),
            uploads,
            released,
            deaf,
        }
    }
}

/// A connection that is not read while its server is deaf.
struct Deafened {
    stream: tokio::net::TcpStream,
    deaf: tokio::sync::watch::Receiver<bool>,
    hears: std::pin::Pin<Box<dyn Future<Output = ()> + Send>>,
}

impl Deafened {
    fn new(stream: tokio::net::TcpStream, deaf: tokio::sync::watch::Receiver<bool>) -> Deafened {
        let hears = Box::pin(hearing_again(deaf.clone()));
        Deafened {
            stream,
            deaf,
            hears,
        }
    }
}

async fn hearing_again(mut deaf: tokio::sync::watch::Receiver<bool>) {
    let _ = deaf.wait_for(|deaf| !*deaf).await;
}

impl tokio::io::AsyncRead for Deafened {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
        buffer: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        while *self.deaf.borrow() {
            std::task::ready!(self.hears.as_mut().poll(context));
            self.hears = Box::pin(hearing_again(self.deaf.clone()));
        }
        std::pin::Pin::new(&mut self.stream).poll_read(context, buffer)
    }
}

impl tokio::io::AsyncWrite for Deafened {
    fn poll_write(
        mut self: std::pin::Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
        buffer: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        std::pin::Pin::new(&mut self.stream).poll_write(context, buffer)
    }

    fn poll_flush(
        mut self: std::pin::Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.stream).poll_flush(context)
    }

    fn poll_shutdown(
        mut self: std::pin::Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.stream).poll_shutdown(context)
    }
}

fn slow_upload_service(
    release: tokio::sync::watch::Receiver<bool>,
    got: crossbeam_channel::Sender<Upload>,
) -> impl hyper::service::Service<
    HyperRequest<Incoming>,
    Response = HyperResponse<Full<Bytes>>,
    Error = Infallible,
    Future = impl Future<Output = Result<HyperResponse<Full<Bytes>>, Infallible>> + Send,
> {
    service_fn(move |request: HyperRequest<Incoming>| {
        let mut release = release.clone();
        let got = got.clone();
        async move {
            if request.method() != hyper::Method::POST {
                let mut page = HyperResponse::new(Full::new(Bytes::from("<!DOCTYPE html>")));
                page.headers_mut().insert(
                    hyper::header::CONTENT_TYPE,
                    hyper::header::HeaderValue::from_static("text/html"),
                );
                return Ok(page);
            }
            let mut upload = Upload {
                bytes: 0,
                in_order: true,
                http2: request.version() == hyper::Version::HTTP_2,
            };
            if release.wait_for(|released| *released).await.is_ok() {
                let mut body = request.into_body();
                while let Some(Ok(frame)) = body.frame().await {
                    for byte in frame.data_ref().into_iter().flatten() {
                        upload.in_order &= u64::from(*byte) == (upload.bytes >> 20) % 251;
                        upload.bytes += 1;
                    }
                }
            }
            let _ = got.send(upload);
            Ok(HyperResponse::new(Full::new(Bytes::from("taken"))))
        }
    })
}

/// A WebSocket that sends this as text, or asks for it as its first protocol, makes the task that
/// serves it panic. Nothing else makes that task end unexpectedly, and tests need it to.
pub const WEBSOCKET_PANIC_WORDS: &str = "servo-test-websocket-panic";

pub(crate) fn panic_if_asked(words: Option<&str>) {
    if words == Some(WEBSOCKET_PANIC_WORDS) {
        panic!("a test asked this WebSocket's task to panic");
    }
}
