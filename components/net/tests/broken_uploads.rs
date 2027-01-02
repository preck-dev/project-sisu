/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Issue #920: an upload that breaks off must not reach the server as if it were whole.
//!
//! The test plays the content process, which writes the body, and the server, which writes
//! down every byte that it gets.

use std::convert::Infallible;
use std::io::{ErrorKind, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, unbounded};
use http::Method;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Empty, StreamBody};
use hyper::body::{Bytes, Frame, Incoming};
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo};
use ipc_channel::ipc::{self, IpcReceiver, IpcSender};
use net::fetch::methods::CancellationListener;
use net_traits::NetworkError;
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{
    BODY_PIECE_LIMIT, BodyChunkRequest, BodyChunkResponse, BodySource, Referrer, Request,
    RequestBody, RequestBuilder, RequestMode,
};
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer};
use servo_base::generic_channel::GenericSharedMemory;
use servo_base::id::TEST_WEBVIEW_ID;
use servo_config::prefs::Preferences;
use servo_url::ServoUrl;

use crate::{fetch_with_context, new_fetch_context};

const WAIT: Duration = Duration::from_secs(20);
/// Time for a request that must not be made.
const SETTLE: Duration = Duration::from_millis(500);
const FIRST: &[u8] = b"the first part";
const SECOND: &[u8] = b"the second part";
/// With the line end before it: a head that ends in a port such as 65270 is not a last chunk.
const LAST_CHUNK: &[u8] = b"\r\n0\r\n\r\n";

/// How the body breaks off, after its first chunk.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Break {
    /// The process says that the body failed.
    Error,
    /// The next chunk cannot be asked for: the process no longer listens.
    NobodyListens,
    /// The next chunk cannot be asked for: the network has closed the stream.
    StreamClosed,
    /// The fetch is cancelled, as by an abort or a closed tab.
    Cancel,
    /// The process is gone.
    Gone,
    /// The process is there, but says no more (#1423).
    Stall,
}

/// The time limit for a silent process, in the tests that wait for it. `nextest` runs each test
/// in a process of its own.
const STALL_LIMIT: Duration = Duration::from_secs(2);

fn limit_stalls() {
    servo_config::prefs::set(Preferences {
        network_request_body_timeout: STALL_LIMIT.as_secs(),
        ..Preferences::default()
    });
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Collected,
    Streamed,
}

/// What an HTTP/1.1 server got.
struct Server {
    url: ServoUrl,
    got: Arc<Mutex<Vec<u8>>>,
    /// One message for each connection that has ended: by the client, or with a whole request.
    ended: Receiver<()>,
}

fn find(bytes: &[u8], part: &[u8]) -> Option<usize> {
    bytes.windows(part.len()).position(|window| window == part)
}

/// Whether the server has all of a request, as far as HTTP/1.1 lets it know.
fn whole_request(bytes: &[u8]) -> bool {
    let Some(head) = find(bytes, b"\r\n\r\n") else {
        return false;
    };
    let (head, body) = bytes.split_at(head + 4);
    let head = String::from_utf8_lossy(head).to_ascii_lowercase();
    match head
        .lines()
        .find_map(|line| line.strip_prefix("content-length:"))
    {
        Some(length) => body.len() >= length.trim().parse::<usize>().expect("a length"),
        // All of the bytes: in an empty body, the line end before the last chunk is the head's.
        None => bytes.ends_with(LAST_CHUNK),
    }
}

/// With `answer_early`, the server sends the headers of its answer as soon as it has the first
/// chunk, says so there, and goes on reading. The body of that answer never comes.
fn reading_server(answer_early: Option<Sender<()>>) -> Server {
    reading_server_with(
        answer_early,
        b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n",
    )
}

/// [`reading_server`], with the head of the early answer.
fn reading_server_with(mut answer_early: Option<Sender<()>>, early_head: &'static [u8]) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("an address").port();
    let got = Arc::new(Mutex::new(Vec::new()));
    let written = got.clone();
    let (end, ended) = unbounded();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.expect("a connection");
            stream.set_read_timeout(Some(WAIT)).expect("a timeout");
            let mut buffer = [0; 65536];
            loop {
                match stream.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(length) => {
                        let mut written = written.lock().unwrap();
                        written.extend_from_slice(&buffer[..length]);
                        if whole_request(&written) {
                            let _ = stream.write_all(
                                b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            );
                            break;
                        }
                        if find(&written, FIRST).is_some() &&
                            let Some(answered) = answer_early.take()
                        {
                            stream.write_all(early_head).expect("the headers go out");
                            let _ = answered.send(());
                        }
                    },
                    // Only a connection that stays open runs into the timeout. A reset or
                    // aborted one has ended.
                    Err(error)
                        if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
                    {
                        return;
                    },
                    Err(_) => break,
                }
            }
            let _ = end.send(());
        }
    });
    Server {
        url: ServoUrl::parse(&format!("http://127.0.0.1:{port}/")).expect("an address"),
        got,
        ended,
    }
}

fn upload(url: &ServoUrl, kind: Kind) -> (Request, RequestBody, IpcReceiver<BodyChunkRequest>) {
    let (stream, asked) = ipc::channel::<BodyChunkRequest>().expect("a channel");
    let source = match kind {
        Kind::Collected => BodySource::Object,
        Kind::Streamed => BodySource::Null,
    };
    let body = RequestBody::new(stream, source, None);
    let request = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::new(url.clone(), None),
        Referrer::NoReferrer,
    )
    .origin(url.origin())
    .method(Method::POST)
    .mode(RequestMode::NoCors)
    .body(Some(body.clone()))
    .policy_container(Default::default())
    .build();
    (request, body, asked)
}

fn asks_for_a_chunk(asked: &IpcReceiver<BodyChunkRequest>) {
    match asked.try_recv_timeout(WAIT) {
        Ok(BodyChunkRequest::Chunk) => {},
        other => panic!("the network did not ask for a chunk: {other:?}"),
    }
}

/// The sender that the network connects to the body, which then asks for the first chunk.
fn connected(asked: &IpcReceiver<BodyChunkRequest>) -> IpcSender<BodyChunkResponse> {
    let sender = match asked.try_recv_timeout(WAIT) {
        Ok(BodyChunkRequest::Connect(sender)) => sender,
        other => panic!("the network did not connect to the body: {other:?}"),
    };
    asks_for_a_chunk(asked);
    sender
}

fn chunk(sender: &IpcSender<BodyChunkResponse>, bytes: &[u8]) {
    sender
        .send(BodyChunkResponse::Chunk(GenericSharedMemory::from_bytes(
            bytes,
        )))
        .expect("the network takes the chunk");
}

/// The fetch on a thread of its own, so that one that does not end fails the test.
fn start(request: Request) -> (Receiver<Option<NetworkError>>, Arc<CancellationListener>) {
    let mut context = new_fetch_context(None, None, None);
    let cancellation = context.cancellation_listener.clone();
    let (answer, answered) = unbounded();
    thread::spawn(move || {
        let response = fetch_with_context(request, &mut context);
        let _ = answer.send(response.get_network_error().cloned());
    });
    (answered, cancellation)
}

/// Waits until the server has these bytes: a streamed body goes out while it is written.
fn arrives(got: &Mutex<Vec<u8>>, part: &[u8]) {
    let start = Instant::now();
    while find(&got.lock().unwrap(), part).is_none() {
        assert!(
            start.elapsed() < WAIT,
            "the server did not get {:?}, but {:?}",
            String::from_utf8_lossy(part),
            String::from_utf8_lossy(&got.lock().unwrap())
        );
        thread::sleep(Duration::from_millis(5));
    }
}

fn breaks_off(kind: Kind, how: Break) {
    if how == Break::Stall {
        limit_stalls();
    }
    let server = reading_server(None);
    let (request, body, asked) = upload(&server.url, kind);
    let (answered, cancellation) = start(request);

    let sender = connected(&asked);
    chunk(&sender, FIRST);
    asks_for_a_chunk(&asked);
    if kind == Kind::Streamed {
        arrives(&server.got, FIRST);
    }
    // What is not given up here stays open until the end of the test.
    let mut sender = Some(sender);
    let mut asked = Some(asked);
    match how {
        Break::Error => sender
            .as_ref()
            .unwrap()
            .send(BodyChunkResponse::Error)
            .expect("sent"),
        Break::NobodyListens => {
            asked = None;
            chunk(sender.as_ref().unwrap(), SECOND);
        },
        Break::StreamClosed => {
            body.close_stream();
            chunk(sender.as_ref().unwrap(), SECOND);
        },
        Break::Cancel => cancellation.cancel(),
        Break::Gone => {
            sender = None;
            asked = None;
        },
        Break::Stall => {},
    }

    let answer = answered.recv_timeout(WAIT);
    if kind == Kind::Streamed {
        assert_eq!(
            server.ended.recv_timeout(WAIT),
            Ok(()),
            "the connection stays open"
        );
    } else {
        thread::sleep(SETTLE);
    }
    let got = String::from_utf8_lossy(&server.got.lock().unwrap()).into_owned();
    println!("{how:?}: the server got {got:?}");
    match kind {
        Kind::Collected => assert_eq!(got, "", "a body that is not whole was sent"),
        Kind::Streamed => {
            assert!(got.starts_with("POST / HTTP/1.1\r\n"), "{got:?}");
            assert!(
                find(got.as_bytes(), LAST_CHUNK).is_none(),
                "the server takes the body for a whole one: {got:?}"
            );
        },
    }
    let expected = if how == Break::Cancel {
        NetworkError::LoadCancelled
    } else {
        NetworkError::ConnectionFailure
    };
    assert_eq!(answer, Ok(Some(expected)), "the server got {got:?}");
    drop((sender, asked));
}

macro_rules! breaks_off_tests {
    ($($name:ident: $kind:ident, $how:ident;)*) => {
        $(
            #[test]
            fn $name() {
                breaks_off(Kind::$kind, Break::$how);
            }
        )*
    };
}

breaks_off_tests! {
    test_broken_upload_collected_error: Collected, Error;
    test_broken_upload_collected_nobody_listens: Collected, NobodyListens;
    test_broken_upload_collected_stream_closed: Collected, StreamClosed;
    test_broken_upload_collected_cancel: Collected, Cancel;
    test_broken_upload_collected_gone: Collected, Gone;
    test_broken_upload_streamed_error: Streamed, Error;
    test_broken_upload_streamed_nobody_listens: Streamed, NobodyListens;
    test_broken_upload_streamed_stream_closed: Streamed, StreamClosed;
    test_broken_upload_streamed_cancel: Streamed, Cancel;
    test_broken_upload_streamed_gone: Streamed, Gone;
    test_broken_upload_collected_stall: Collected, Stall;
    test_broken_upload_streamed_stall: Streamed, Stall;
}

/// A process that stalls after the answer has begun ends the fetch and the upload.
#[test]
fn test_broken_upload_streamed_stall_after_the_answer_began() {
    limit_stalls();
    let (answer_early, answer_began) = unbounded();
    let server = reading_server(Some(answer_early));
    let (request, _body, asked) = upload(&server.url, Kind::Streamed);
    let (answered, _cancellation) = start(request);

    let sender = connected(&asked);
    chunk(&sender, FIRST);
    asks_for_a_chunk(&asked);
    answer_began.recv_timeout(WAIT).expect("the headers");

    assert_eq!(
        answered.recv_timeout(WAIT),
        Ok(Some(NetworkError::ConnectionFailure))
    );
    assert_eq!(
        server.ended.recv_timeout(WAIT),
        Ok(()),
        "the connection stays open"
    );
    let got = server.got.lock().unwrap();
    assert!(
        find(&got, LAST_CHUNK).is_none(),
        "the server takes the body for a whole one: {:?}",
        String::from_utf8_lossy(&got)
    );
    drop((sender, asked));
}

/// Issue #2629: the process closes its channel and says neither that the body is whole nor that
/// it failed. The server's answer, which is whole and early, must not count.
#[test]
fn test_broken_upload_streamed_gone_after_a_whole_answer() {
    let (answer_early, answer_began) = unbounded();
    let server = reading_server_with(
        Some(answer_early),
        b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n",
    );
    let (request, _body, asked) = upload(&server.url, Kind::Streamed);
    let (answered, _cancellation) = start(request);

    let sender = connected(&asked);
    chunk(&sender, FIRST);
    asks_for_a_chunk(&asked);
    answer_began.recv_timeout(WAIT).expect("the headers");
    // Nothing tells when the client has read them.
    thread::sleep(SETTLE);
    drop(sender);

    assert_eq!(
        answered.recv_timeout(WAIT),
        Ok(Some(NetworkError::ConnectionFailure))
    );
    drop(asked);
}

/// A body that takes longer than the limit, but of which something comes all the time.
fn slow_is_whole(kind: Kind) {
    limit_stalls();
    let server = reading_server(None);
    let (request, _body, asked) = upload(&server.url, kind);
    let (answered, _) = start(request);

    let sender = connected(&asked);
    let start = Instant::now();
    while start.elapsed() < STALL_LIMIT * 2 {
        thread::sleep(STALL_LIMIT / 4);
        chunk(&sender, FIRST);
        asks_for_a_chunk(&asked);
    }
    sender.send(BodyChunkResponse::Done).expect("sent");

    assert_eq!(answered.recv_timeout(WAIT), Ok(None));
    let got = server.got.lock().unwrap();
    assert!(whole_request(&got), "{:?}", String::from_utf8_lossy(&got));
}

#[test]
fn test_broken_upload_not_collected_slow() {
    slow_is_whole(Kind::Collected);
}

#[test]
fn test_broken_upload_not_streamed_slow() {
    slow_is_whole(Kind::Streamed);
}

/// A cancel after the answer has begun ends the fetch and the upload.
#[test]
fn test_broken_upload_streamed_cancel_after_the_answer_began() {
    let (answer_early, answer_began) = unbounded();
    let server = reading_server(Some(answer_early));
    let (request, _body, asked) = upload(&server.url, Kind::Streamed);
    let (answered, cancellation) = start(request);

    let sender = connected(&asked);
    chunk(&sender, FIRST);
    asks_for_a_chunk(&asked);
    answer_began.recv_timeout(WAIT).expect("the headers");
    // Nothing tells when the client has read them.
    thread::sleep(SETTLE);
    cancellation.cancel();

    assert_eq!(
        answered.recv_timeout(WAIT),
        Ok(Some(NetworkError::LoadCancelled))
    );
    assert_eq!(
        server.ended.recv_timeout(WAIT),
        Ok(()),
        "the connection stays open"
    );
    let got = server.got.lock().unwrap();
    assert!(
        find(&got, LAST_CHUNK).is_none(),
        "the server takes the body for a whole one: {:?}",
        String::from_utf8_lossy(&got)
    );
    drop((sender, asked));
}

fn is_whole(kind: Kind) {
    let server = reading_server(None);
    let (request, _body, asked) = upload(&server.url, kind);
    let (answered, _) = start(request);

    let sender = connected(&asked);
    chunk(&sender, FIRST);
    asks_for_a_chunk(&asked);
    chunk(&sender, SECOND);
    asks_for_a_chunk(&asked);
    sender.send(BodyChunkResponse::Done).expect("sent");

    assert_eq!(answered.recv_timeout(WAIT), Ok(None));
    let got = server.got.lock().unwrap();
    assert!(whole_request(&got), "{:?}", String::from_utf8_lossy(&got));
    assert!(find(&got, FIRST).is_some() && find(&got, SECOND).is_some());
}

#[test]
fn test_broken_upload_not_collected_whole() {
    is_whole(Kind::Collected);
}

#[test]
fn test_broken_upload_not_streamed_whole() {
    is_whole(Kind::Streamed);
}

/// The chunks of a streamed body reach the server in the order in which they were written.
#[test]
fn test_broken_upload_not_streamed_out_of_order() {
    const PARTS: usize = 1000;
    let server = reading_server(None);
    let (request, _body, asked) = upload(&server.url, Kind::Streamed);
    let (answered, _) = start(request);

    let sender = connected(&asked);
    let parts: Vec<String> = (0..PARTS).map(|number| format!("<{number:04}>")).collect();
    for part in &parts {
        chunk(&sender, part.as_bytes());
        asks_for_a_chunk(&asked);
    }
    sender.send(BodyChunkResponse::Done).expect("sent");

    assert_eq!(answered.recv_timeout(WAIT), Ok(None));
    let got = String::from_utf8_lossy(&server.got.lock().unwrap()).into_owned();
    let arrived: Vec<&str> = got
        .split("\r\n")
        .filter(|line| line.starts_with('<'))
        .collect();
    assert_eq!(arrived, parts);
}

/// An HTTP/2 upload that is under way: the server has its first chunk.
struct Http2Upload {
    sender: IpcSender<BodyChunkResponse>,
    /// Kept, so that the process still listens.
    _asked: IpcReceiver<BodyChunkRequest>,
    /// How the body ended at the server: whether it took it for a whole one.
    ended: Receiver<bool>,
    answered: Receiver<Option<NetworkError>>,
    cancellation: Arc<CancellationListener>,
}

/// With `answer_at_once`, the server sends the headers of its answer before it reads the body,
/// and the body of that answer never ends.
fn http2_upload(answer_at_once: bool) -> Http2Upload {
    let certificate =
        CertificateDer::from_pem_slice(include_bytes!("self_signed_certificate_for_testing.crt"))
            .expect("a certificate");
    let key =
        PrivateKeyDer::from_pem_slice(include_bytes!("privatekey_for_testing.key")).expect("a key");
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let mut config = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(vec![certificate.clone()], key)
        .expect("a configuration");
    config.alpn_protocols = vec![b"h2".to_vec()];
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));

    let listener = TcpListener::bind("[::]:0").expect("a port");
    listener.set_nonblocking(true).expect("not blocking");
    let port = listener.local_addr().expect("an address").port();
    // The data of the body as it comes, then how it ended.
    let (data, received) = unbounded();
    let (end, ended) = unbounded();
    thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        runtime.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(listener).expect("a listener");
            let (stream, _) = listener.accept().await.expect("a connection");
            let stream = acceptor.accept(stream).await.expect("TLS");
            let service = service_fn(move |request: hyper::Request<Incoming>| {
                let data = data.clone();
                let end = end.clone();
                async move {
                    // In a task of its own: hyper drops this future when the stream is reset,
                    // which may be before the body has said so.
                    let reading = tokio::spawn(async move {
                        let mut body = request.into_body();
                        let whole = loop {
                            match body.frame().await {
                                Some(Ok(frame)) => {
                                    let _ = data.send(frame.into_data().unwrap_or_default());
                                },
                                Some(Err(_)) => break false,
                                None => break true,
                            }
                        };
                        let _ = end.send(whole);
                    });
                    let body: BoxBody<Bytes, Infallible> = if answer_at_once {
                        let never =
                            futures_util::stream::pending::<Result<Frame<Bytes>, Infallible>>();
                        BoxBody::new(StreamBody::new(never))
                    } else {
                        let _ = reading.await;
                        BoxBody::new(Empty::new())
                    };
                    Ok::<_, Infallible>(hyper::Response::new(body))
                }
            });
            let _ = hyper::server::conn::http2::Builder::new(TokioExecutor::new())
                .serve_connection(TokioIo::new(stream), service)
                .await;
            // The client may close the connection right away. Keep the runtime until the
            // task that reads the body has seen how the body ended.
            tokio::time::sleep(WAIT).await;
        });
    });

    let url = ServoUrl::parse(&format!("https://localhost:{port}/")).expect("an address");
    let (request, _body, asked) = upload(&url, Kind::Streamed);
    let mut context = new_fetch_context(None, None, None);
    context.state.override_manager.add_override(&certificate);
    let cancellation = context.cancellation_listener.clone();
    let (answer, answered) = unbounded();
    thread::spawn(move || {
        let response = fetch_with_context(request, &mut context);
        let _ = answer.send(response.get_network_error().cloned());
    });

    let sender = connected(&asked);
    chunk(&sender, FIRST);
    asks_for_a_chunk(&asked);
    assert_eq!(received.recv_timeout(WAIT).expect("data"), FIRST);
    Http2Upload {
        sender,
        _asked: asked,
        ended,
        answered,
        cancellation,
    }
}

/// HTTP/2: the stream of a body that fails is reset, so that the server can tell.
#[test]
fn test_broken_upload_resets_an_http2_stream() {
    let upload = http2_upload(false);
    upload.sender.send(BodyChunkResponse::Error).expect("sent");

    assert_eq!(
        upload.ended.recv_timeout(WAIT),
        Ok(false),
        "the stream was not reset"
    );
    assert_eq!(
        upload.answered.recv_timeout(WAIT),
        Ok(Some(NetworkError::ConnectionFailure))
    );
}

/// HTTP/2, after the answer has begun: hyper no longer hears of the cancel, and dropping the
/// answer does not reset the stream. The body has to end the upload itself.
#[test]
fn test_broken_upload_cancel_resets_an_http2_stream_that_is_answered() {
    let upload = http2_upload(true);
    // Nothing tells when the client has read the headers.
    thread::sleep(SETTLE);
    upload.cancellation.cancel();

    assert_eq!(
        upload.answered.recv_timeout(WAIT),
        Ok(Some(NetworkError::LoadCancelled))
    );
    assert_eq!(
        upload.ended.recv_timeout(WAIT),
        Ok(false),
        "the stream was not reset"
    );
}

/// HTTP/2, after the answer has begun: a stall does not reach hyper by the fetch's end either.
#[test]
fn test_broken_upload_stall_resets_an_http2_stream_that_is_answered() {
    limit_stalls();
    let upload = http2_upload(true);

    assert_eq!(
        upload.answered.recv_timeout(WAIT),
        Ok(Some(NetworkError::ConnectionFailure))
    );
    assert_eq!(
        upload.ended.recv_timeout(WAIT),
        Ok(false),
        "the stream was not reset"
    );
}

/// A process that writes a piece of the largest size each time that it is asked, for as long as
/// the network listens, `pieces` times at most. Each piece holds its number.
fn writes_pieces(asked: IpcReceiver<BodyChunkRequest>, pieces: usize) {
    thread::spawn(move || {
        let mut sender = None;
        let mut written = 0;
        while let Ok(request) = asked.recv() {
            match request {
                BodyChunkRequest::Connect(connected) => sender = Some(connected),
                BodyChunkRequest::Chunk => {
                    let Some(sender) = sender.as_ref() else {
                        return;
                    };
                    let message = if written < pieces {
                        let piece = vec![written as u8; BODY_PIECE_LIMIT];
                        written += 1;
                        BodyChunkResponse::Chunk(GenericSharedMemory::from_bytes(&piece))
                    } else {
                        BodyChunkResponse::Done
                    };
                    if sender.send(message).is_err() {
                        return;
                    }
                },
                BodyChunkRequest::Extract(_) => return,
                BodyChunkRequest::End => sender = None,
            }
        }
    });
}

/// Issue #2877: a server that answers before it has the body, and then neither reads nor closes.
/// The answer is kept, and the connection is closed after the time limit.
#[test]
fn test_upload_that_is_answered_and_not_read_ends() {
    limit_stalls();
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("an address").port();
    let (look, looking) = unbounded::<()>();
    let (closed, was_closed) = unbounded();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("a connection");
        stream.set_read_timeout(Some(WAIT)).expect("a timeout");
        let mut buffer = [0; 65536];
        let _ = stream.read(&mut buffer).expect("the head");
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
            .expect("an answer");
        // Reads nothing until the client has the answer, then what the sockets still hold.
        let _ = looking.recv();
        let end = loop {
            match stream.read(&mut buffer) {
                Ok(0) => break true,
                Ok(_) => {},
                Err(error) => break error.kind() == ErrorKind::ConnectionReset,
            }
        };
        let _ = closed.send(end);
    });

    let url = ServoUrl::parse(&format!("http://127.0.0.1:{port}/")).expect("an address");
    let (request, _body, asked) = upload(&url, Kind::Streamed);
    writes_pieces(asked, usize::MAX);
    let began = Instant::now();
    let (answered, _cancellation) = start(request);
    assert_eq!(answered.recv_timeout(WAIT), Ok(None));
    assert!(began.elapsed() >= STALL_LIMIT);
    // The connection is closed when the answer has come, or at the latest after the limit.
    thread::sleep(STALL_LIMIT + SETTLE);
    look.send(()).expect("the server waits");
    assert_eq!(
        was_closed.recv_timeout(WAIT),
        Ok(true),
        "the connection stays open"
    );
}

/// As [`test_upload_that_is_answered_and_not_read_ends`], over HTTP/2.
#[test]
fn test_upload_that_is_answered_and_not_read_ends_over_http2() {
    limit_stalls();
    let certificate =
        CertificateDer::from_pem_slice(include_bytes!("self_signed_certificate_for_testing.crt"))
            .expect("a certificate");
    let key =
        PrivateKeyDer::from_pem_slice(include_bytes!("privatekey_for_testing.key")).expect("a key");
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let mut config = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(vec![certificate.clone()], key)
        .expect("a configuration");
    config.alpn_protocols = vec![b"h2".to_vec()];
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("[::]:0").expect("a port");
    listener.set_nonblocking(true).expect("not blocking");
    let port = listener.local_addr().expect("an address").port();
    let (closed, was_closed) = unbounded();
    thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        runtime.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(listener).expect("a listener");
            let (stream, _) = listener.accept().await.expect("a connection");
            let stream = acceptor.accept(stream).await.expect("TLS");
            // The bodies are kept and never read, so the stream's window fills.
            let unread = Arc::new(Mutex::new(Vec::new()));
            let service = service_fn(move |request: hyper::Request<Incoming>| {
                unread.lock().unwrap().push(request.into_body());
                async {
                    let body: BoxBody<Bytes, Infallible> = BoxBody::new(Empty::new());
                    Ok::<_, Infallible>(hyper::Response::new(body))
                }
            });
            let _ = hyper::server::conn::http2::Builder::new(TokioExecutor::new())
                .serve_connection(TokioIo::new(stream), service)
                .await;
            let _ = closed.send(());
        });
    });

    let url = ServoUrl::parse(&format!("https://localhost:{port}/")).expect("an address");
    let (request, _body, asked) = upload(&url, Kind::Streamed);
    writes_pieces(asked, usize::MAX);
    let mut context = new_fetch_context(None, None, None);
    context.state.override_manager.add_override(&certificate);
    let (answer, answered) = unbounded();
    thread::spawn(move || {
        let response = fetch_with_context(request, &mut context);
        let _ = answer.send(response.get_network_error().cloned());
        // The client's connections are not closed by the end of the test's context.
        thread::sleep(WAIT * 2);
        drop(context);
    });
    assert_eq!(answered.recv_timeout(WAIT), Ok(None));
    assert_eq!(
        was_closed.recv_timeout(WAIT),
        Ok(()),
        "the connection stays open"
    );
}

/// A server that answers early and goes on reading, slowly, gets all of the body, however much
/// longer than the time limit that takes.
#[test]
fn test_upload_that_is_answered_and_read_slowly_is_whole() {
    limit_stalls();
    const PIECES: usize = 96;
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("an address").port();
    let (end, ended) = unbounded();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("a connection");
        stream.set_read_timeout(Some(WAIT)).expect("a timeout");
        let mut request = Vec::new();
        let mut buffer = vec![0; 1 << 20];
        let length = stream.read(&mut buffer).expect("the head");
        request.extend_from_slice(&buffer[..length]);
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
            .expect("an answer");
        let mut read = 0;
        loop {
            // A MiB, then a pause: about six seconds in all.
            let length = match stream.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(length) => length,
            };
            request.extend_from_slice(&buffer[..length]);
            if request.ends_with(LAST_CHUNK) {
                let _ = end.send(request.len());
                return;
            }
            if request.len() - read >= 1 << 20 {
                read = request.len();
                thread::sleep(Duration::from_millis(250));
            }
        }
    });

    let url = ServoUrl::parse(&format!("http://127.0.0.1:{port}/")).expect("an address");
    let (request, _body, asked) = upload(&url, Kind::Streamed);
    writes_pieces(asked, PIECES);
    let (answered, _cancellation) = start(request);
    let got = ended.recv_timeout(WAIT * 2).expect("the whole body");
    assert!(got > PIECES * BODY_PIECE_LIMIT);
    assert_eq!(answered.recv_timeout(WAIT), Ok(None));
}

/// Issue #2877: a body with a source that is too large to be collected goes out a piece at a
/// time with its declared length, and all of it arrives: here 2 GiB, as of a file.
#[test]
fn test_upload_of_a_large_file_is_whole() {
    const PIECES: usize = 8 * 1024;
    const LENGTH: usize = PIECES * BODY_PIECE_LIMIT;
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("an address").port();
    let (end, ended) = unbounded();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("a connection");
        stream.set_read_timeout(Some(WAIT)).expect("a timeout");
        let mut head = Vec::new();
        let mut buffer = vec![0; 1 << 16];
        let mut body = loop {
            let length = stream.read(&mut buffer).expect("the head");
            assert_ne!(length, 0, "no head");
            head.extend_from_slice(&buffer[..length]);
            if let Some(at) = find(&head, b"\r\n\r\n") {
                break head.split_off(at + 4);
            }
        };
        let head = String::from_utf8_lossy(&head).to_ascii_lowercase();
        assert!(
            head.contains(&format!("content-length: {LENGTH}\r\n")),
            "{head}"
        );
        assert!(!head.contains("transfer-encoding"), "{head}");
        // Each piece holds its number, so a piece that is lost or out of order shows.
        let mut got = 0;
        let mut expected = vec![0; BODY_PIECE_LIMIT];
        while got < LENGTH {
            while body.len() < BODY_PIECE_LIMIT {
                let length = stream.read(&mut buffer).expect("the body");
                assert_ne!(length, 0, "the body ends after {got} bytes");
                body.extend_from_slice(&buffer[..length]);
            }
            expected.fill((got / BODY_PIECE_LIMIT) as u8);
            assert!(body[..BODY_PIECE_LIMIT] == expected[..], "at {got}");
            body.drain(..BODY_PIECE_LIMIT);
            got += BODY_PIECE_LIMIT;
        }
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
            .expect("an answer");
        let _ = end.send(got);
        thread::sleep(WAIT);
    });

    let url = ServoUrl::parse(&format!("http://127.0.0.1:{port}/")).expect("an address");
    let (mut request, _, _) = upload(&url, Kind::Collected);
    let (stream, asked) = ipc::channel::<BodyChunkRequest>().expect("a channel");
    request.body = Some(RequestBody::new(stream, BodySource::Object, Some(LENGTH)));
    writes_pieces(asked, PIECES);
    let (answered, _cancellation) = start(request);
    assert_eq!(ended.recv_timeout(WAIT * 15), Ok(LENGTH));
    assert_eq!(answered.recv_timeout(WAIT), Ok(None));
}
