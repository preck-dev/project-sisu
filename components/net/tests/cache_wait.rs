// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A request that finds in the HTTP cache an answer whose body is still arriving waits for it.
//! However the load that brings the body ends, the waiting request goes on or fails: at the
//! latest [`WAIT`] after the end. One test for each way of ending.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use content_security_policy as csp;
use net::async_runtime::{spawn_blocking_task, spawn_task};
use net::fetch::methods::{self, FetchContext};
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{
    BackpressureMode, CacheMode, Destination, RedirectMode, Referrer, Request, RequestBuilder,
    RequestMode, TraversableForUserPrompts,
};
use net_traits::response::{Response, ResponseBody};
use net_traits::{FetchTaskTarget, NetworkError};
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer};
use servo_base::id::TEST_PIPELINE_ID;
use servo_url::ServoUrl;

use crate::new_fetch_context;

/// The written time, from the end of the first load: long enough for a loaded machine.
const WAIT: Duration = Duration::from_secs(10);

/// The answer to the first request. Its head and `first` are sent at once, `rest` when the test
/// says so, and then the connection is closed. A later request with a validator gets a 304 when
/// the test says so, and any other a whole answer, "again". `/never` is never answered.
struct Answer {
    head: &'static str,
    first: &'static [u8],
    rest: &'static [u8],
}

const PLAIN: Answer = Answer {
    head: "HTTP/1.1 200 OK\r\nContent-Length: 8\r\n",
    first: b"some",
    rest: b"body",
};

struct Server {
    url: ServoUrl,
    release: Sender<()>,
    /// Lets one 304 be sent.
    not_modified: Sender<()>,
    /// How often the path of the first request was asked for.
    asked: Arc<AtomicUsize>,
}

fn read_head(stream: &mut TcpStream) -> Option<String> {
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).ok()?;
        head.push(byte[0]);
    }
    String::from_utf8(head).ok()
}

fn server(answer: Answer) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (release, released) = channel::<()>();
    let released = Arc::new(std::sync::Mutex::new(released));
    let (not_modified, validated) = channel::<()>();
    let validated = Arc::new(std::sync::Mutex::new(validated));
    let answer = Arc::new(answer);
    let asked = Arc::new(AtomicUsize::new(0));
    let asked_in_server = asked.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let (released, answer, asked) =
                (released.clone(), answer.clone(), asked_in_server.clone());
            let validated = validated.clone();
            std::thread::spawn(move || {
                let Some(head) = read_head(&mut stream) else {
                    return;
                };
                if head.starts_with("GET /end ") {
                    let _ = stream.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nend",
                    );
                } else if head.starts_with("GET /never ") {
                    loop {
                        std::thread::park();
                    }
                } else if asked.fetch_add(1, Ordering::SeqCst) == 0 {
                    let _ = write!(
                        stream,
                        "{}Cache-Control: max-age=1000\r\nConnection: close\r\n\r\n",
                        answer.head
                    );
                    let _ = stream.write_all(answer.first);
                    let _ = released.lock().unwrap().recv();
                    let _ = stream.write_all(answer.rest);
                } else if ["\r\nif-none-match:", "\r\nif-modified-since:"]
                    .iter()
                    .any(|validator| head.to_ascii_lowercase().contains(validator))
                {
                    let _ = validated.lock().unwrap().recv();
                    let _ =
                        stream.write_all(b"HTTP/1.1 304 Not Modified\r\nConnection: close\r\n\r\n");
                } else {
                    let _ = stream.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nagain",
                    );
                }
            });
        }
    });
    Server {
        url: ServoUrl::parse(&format!("http://{address}/start")).unwrap(),
        release,
        not_modified,
        asked,
    }
}

fn request(url: &ServoUrl) -> RequestBuilder {
    RequestBuilder::new(
        None,
        UrlWithBlobClaim::new(url.clone(), None),
        Referrer::NoReferrer,
    )
    .origin(url.origin())
    .pipeline_id(Some(TEST_PIPELINE_ID))
    .mode(RequestMode::SameOrigin)
    .policy_container(Default::default())
}

/// The response, and the body as it was handed over in chunks.
type Ended = (Response, Vec<u8>);

/// The last field, if set, hears when the first chunk is handed over.
struct Target(Sender<Ended>, Vec<u8>, Option<Sender<()>>);

impl FetchTaskTarget for Target {
    fn process_request_body(&mut self, _: &Request) {}
    fn process_response(&mut self, _: &Request, _: &Response) {}
    fn process_response_chunk(&mut self, _: &Request, chunk: bytes::Bytes) {
        self.1.extend_from_slice(&chunk);
        if let Some(arrived) = self.2.take() {
            let _ = arrived.send(());
        }
    }
    fn process_response_eof(&mut self, _: &Request, response: &Response) {
        let _ = self.0.send((response.clone(), std::mem::take(&mut self.1)));
    }
    fn process_csp_violations(&mut self, _: &Request, _: Vec<csp::Violation>) {}
    fn process_response_length_hint(&mut self, _: &Request, _: usize) {}
    /// Only asked for a request with [`BackpressureMode::Controlled`].
    fn accept_backpressure(&mut self) -> bool {
        true
    }
}

fn start(request: Request, context: &FetchContext) -> Receiver<Ended> {
    start_reporting(request, context, None)
}

/// Like [`start`], and `arrived` hears when the first chunk is handed over.
fn start_reporting(
    request: Request,
    context: &FetchContext,
    arrived: Option<Sender<()>>,
) -> Receiver<Ended> {
    let (sender, receiver) = channel();
    let context = context.clone();
    spawn_task(async move {
        let mut target = Target(sender, Vec::new(), arrived);
        methods::fetch(request, &mut target, &context).await;
    });
    receiver
}

/// The body of a successful answer, or the error.
fn end(load: &Receiver<Ended>) -> Result<Vec<u8>, NetworkError> {
    let (response, chunks) = load.recv_timeout(WAIT).expect("the request was not woken");
    if let Some(error) = response.get_network_error() {
        return Err(error.clone());
    }
    match *response.actual_response().body.lock() {
        ResponseBody::Done(ref body) => {
            assert_eq!(&chunks, body, "what was handed over is not the body");
            Ok(body.clone())
        },
        ref body => panic!("the body is not complete: {body:?}"),
    }
}

/// Until `count` requests wait in the cache for the body of the answer to `url`.
fn wait_for_waiting(context: &FetchContext, url: &ServoUrl, count: usize) {
    let request = request(url).build();
    let deadline = Instant::now() + WAIT;
    loop {
        let cache = context.state.clone();
        let request = request.clone();
        let waiting =
            spawn_blocking_task(async move { cache.http_cache.waiting_consumers(&request).await });
        if waiting == count {
            return;
        }
        assert!(Instant::now() < deadline, "{waiting} requests wait");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Start `first` and wait until its answer is in the cache.
fn start_stored(server: &Server, first: Request, context: &FetchContext) -> Receiver<Ended> {
    let first = start(first, context);
    wait_until_stored(server, context);
    first
}

/// The answer to the first request is in the cache once its head has arrived.
fn wait_until_stored(server: &Server, context: &FetchContext) {
    let deadline = Instant::now() + WAIT;
    while server.asked.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    let cached = request(&server.url).build();
    loop {
        let state = context.state.clone();
        let cached = cached.clone();
        if spawn_blocking_task(async move { state.http_cache.holds(&cached).await }) {
            break;
        }
        assert!(Instant::now() < deadline, "the answer was not stored");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Start `first`, then a second request for the same address that waits for its body.
fn first_and_waiting(
    server: &Server,
    first: Request,
    context: &FetchContext,
) -> (Receiver<Ended>, Receiver<Ended>) {
    let first = start_stored(server, first, context);
    let waiting = start(request(&server.url).build(), context);
    wait_for_waiting(context, &server.url, 1);
    (first, waiting)
}

/// A context whose loads can be cancelled without the others.
fn cancellable(context: &FetchContext) -> FetchContext {
    let mut cancellable = context.clone();
    cancellable.cancellation_listener = Arc::new(Default::default());
    cancellable
}

/// A request that asks the server whether the stored answer is still good.
fn revalidating(url: &ServoUrl) -> Request {
    request(url).cache_mode(CacheMode::NoCache).build()
}

/// Until the server has been asked `count` times.
fn wait_for_asked(server: &Server, count: usize) {
    let deadline = Instant::now() + WAIT;
    while server.asked.load(Ordering::SeqCst) < count {
        assert!(Instant::now() < deadline, "the server was not asked");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn test_a_load_that_is_done_wakes_who_waits_for_it() {
    let server = server(PLAIN);
    let context = new_fetch_context(None, None, None);
    let (first, waiting) = first_and_waiting(&server, request(&server.url).build(), &context);
    server.release.send(()).unwrap();
    assert_eq!(end(&first), Ok(b"somebody".to_vec()));
    assert_eq!(end(&waiting), Ok(b"somebody".to_vec()));
}

#[test]
fn test_a_synchronous_load_wakes_who_waits_for_it() {
    let server = server(PLAIN);
    let context = new_fetch_context(None, None, None);
    let synchronous = request(&server.url).synchronous(true).build();
    let (first, waiting) = first_and_waiting(&server, synchronous, &context);
    server.release.send(()).unwrap();
    assert_eq!(end(&first), Ok(b"somebody".to_vec()));
    assert_eq!(end(&waiting), Ok(b"somebody".to_vec()));
}

/// The integrity metadata is the first request's own: the other one gets the answer.
#[test]
fn test_a_load_refused_by_its_integrity_check_wakes_who_waits_for_it() {
    let server = server(PLAIN);
    let context = new_fetch_context(None, None, None);
    let checked = request(&server.url)
        .integrity_metadata("sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into())
        .build();
    let (first, waiting) = first_and_waiting(&server, checked, &context);
    server.release.send(()).unwrap();
    assert_eq!(end(&first), Err(NetworkError::SubresourceIntegrity));
    assert_eq!(end(&waiting), Ok(b"somebody".to_vec()));
}

/// `nosniff` refuses a text as a script, and takes it for anything else.
#[test]
fn test_a_load_whose_answer_is_refused_wakes_who_waits_for_it() {
    let server = server(Answer {
        head: "HTTP/1.1 200 OK\r\nContent-Length: 8\r\nContent-Type: text/plain\r\n\
               X-Content-Type-Options: nosniff\r\n",
        ..PLAIN
    });
    let context = new_fetch_context(None, None, None);
    let script = request(&server.url)
        .destination(Destination::Script)
        .build();
    let (first, waiting) = first_and_waiting(&server, script, &context);
    server.release.send(()).unwrap();
    assert_eq!(end(&first), Err(NetworkError::Nosniff));
    assert_eq!(end(&waiting), Ok(b"somebody".to_vec()));
}

/// The redirect has a body of its own, which is still arriving when the first load is already
/// done with the address it leads to.
#[test]
fn test_a_load_that_was_redirected_wakes_who_waits_for_the_redirect() {
    let server = server(Answer {
        head: "HTTP/1.1 301 Moved Permanently\r\nLocation: /end\r\nContent-Length: 8\r\n",
        ..PLAIN
    });
    let context = new_fetch_context(None, None, None);
    let (first, waiting) = first_and_waiting(&server, request(&server.url).build(), &context);
    assert_eq!(end(&first), Ok(b"end".to_vec()));
    server.release.send(()).unwrap();
    assert_eq!(end(&waiting), Ok(b"end".to_vec()));
    assert_eq!(server.asked.load(Ordering::SeqCst), 1);
}

/// What was cancelled is not the whole answer: who waited for it asks the server itself.
#[test]
fn test_a_cancelled_load_makes_who_waits_for_it_ask_again() {
    let server = server(PLAIN);
    let context = new_fetch_context(None, None, None);
    let cancelled = cancellable(&context);
    let first = start_stored(&server, request(&server.url).build(), &cancelled);
    let waiting = start(request(&server.url).build(), &context);
    wait_for_waiting(&context, &server.url, 1);

    // Seen at once, while the rest of the body is still held back.
    cancelled.cancellation_listener.cancel();
    let _ = first
        .recv_timeout(WAIT)
        .expect("the first load did not end");
    assert_eq!(end(&waiting), Ok(b"again".to_vec()));
}

/// Nobody but the task that reads the body of a redirect sees that it was cancelled: the first
/// load is done with that answer and asks for the address it leads to.
#[test]
fn test_a_cancelled_redirect_makes_who_waits_for_it_ask_again() {
    let server = server(Answer {
        head: "HTTP/1.1 301 Moved Permanently\r\nLocation: /never\r\nContent-Length: 8\r\n",
        ..PLAIN
    });
    let context = new_fetch_context(None, None, None);
    let cancelled = cancellable(&context);
    let first = start_stored(&server, request(&server.url).build(), &cancelled);
    let waiting = start(request(&server.url).build(), &context);
    wait_for_waiting(&context, &server.url, 1);

    cancelled.cancellation_listener.cancel();
    assert_eq!(end(&first), Err(NetworkError::LoadCancelled));
    assert_eq!(end(&waiting), Ok(b"again".to_vec()));
    assert_eq!(server.asked.load(Ordering::SeqCst), 2);
}

/// An answer that the server can be asked about again, with both kinds of validator.
const TAGGED: Answer = Answer {
    head: "HTTP/1.1 200 OK\r\nContent-Length: 8\r\nETag: \"a\"\r\n\
           Last-Modified: Thu, 01 Jan 2015 00:00:00 GMT\r\n",
    ..PLAIN
};

/// A 304 for an answer whose body is still arriving: the request waits for the body, and gets it.
#[test]
fn test_a_304_for_an_answer_that_is_still_arriving_waits_for_the_body() {
    let server = server(TAGGED);
    let context = new_fetch_context(None, None, None);
    let first = start_stored(&server, request(&server.url).build(), &context);
    server.not_modified.send(()).unwrap();
    let revalidated = start(revalidating(&server.url), &context);
    // Twice: when the stored answer was found, and when the 304 renewed it.
    wait_for_waiting(&context, &server.url, 2);
    server.release.send(()).unwrap();
    assert_eq!(end(&first), Ok(b"somebody".to_vec()));
    assert_eq!(end(&revalidated), Ok(b"somebody".to_vec()));
    assert_eq!(server.asked.load(Ordering::SeqCst), 2);
}

#[test]
fn test_a_304_for_an_answer_that_is_then_cancelled_asks_again() {
    let server = server(TAGGED);
    let context = new_fetch_context(None, None, None);
    let cancelled = cancellable(&context);
    let first = start_stored(&server, request(&server.url).build(), &cancelled);
    server.not_modified.send(()).unwrap();
    let revalidated = start(revalidating(&server.url), &context);
    wait_for_waiting(&context, &server.url, 2);

    cancelled.cancellation_listener.cancel();
    let _ = first
        .recv_timeout(WAIT)
        .expect("the first load did not end");
    assert_eq!(end(&revalidated), Ok(b"again".to_vec()));
    assert_eq!(server.asked.load(Ordering::SeqCst), 3);
}

/// The load is cancelled while the server is still being asked: the 304 then has nothing to renew.
#[test]
fn test_a_304_for_an_answer_that_was_cancelled_meanwhile_asks_again() {
    let server = server(TAGGED);
    let context = new_fetch_context(None, None, None);
    let cancelled = cancellable(&context);
    let first = start_stored(&server, request(&server.url).build(), &cancelled);
    let revalidated = start(revalidating(&server.url), &context);
    wait_for_asked(&server, 2);

    cancelled.cancellation_listener.cancel();
    let _ = first
        .recv_timeout(WAIT)
        .expect("the first load did not end");
    server.not_modified.send(()).unwrap();
    assert_eq!(end(&revalidated), Ok(b"again".to_vec()));
    assert_eq!(server.asked.load(Ordering::SeqCst), 3);
}

/// Such a request is not copied before the validators are added to it (step 8.1 of
/// HTTP-network-or-cache fetch): they must not go with it when it asks again.
#[test]
fn test_a_request_that_asks_again_leaves_the_validators_behind() {
    let server = server(TAGGED);
    let context = new_fetch_context(None, None, None);
    let cancelled = cancellable(&context);
    let first = start_stored(&server, request(&server.url).build(), &cancelled);
    let mut uncopied = revalidating(&server.url);
    uncopied.traversable_for_user_prompts = TraversableForUserPrompts::NoTraversable;
    uncopied.redirect_mode = RedirectMode::Error;
    let revalidated = start(uncopied, &context);
    wait_for_asked(&server, 2);

    cancelled.cancellation_listener.cancel();
    let _ = first
        .recv_timeout(WAIT)
        .expect("the first load did not end");
    server.not_modified.send(()).unwrap();
    // For a request that still had them.
    server.not_modified.send(()).unwrap();
    assert_eq!(end(&revalidated), Ok(b"again".to_vec()));
}

/// The stored answer matches the request only until a validator is added to it, so the 304
/// renews nothing while the answer stays stored. The server is then asked for the whole answer.
#[test]
fn test_a_304_for_an_answer_that_varies_on_a_validator_ends() {
    let server = server(Answer {
        head: "HTTP/1.1 200 OK\r\nContent-Length: 8\r\nETag: \"a\"\r\nVary: If-None-Match\r\n",
        ..PLAIN
    });
    let context = new_fetch_context(None, None, None);
    let first = start_stored(&server, request(&server.url).build(), &context);
    server.release.send(()).unwrap();
    assert_eq!(end(&first), Ok(b"somebody".to_vec()));

    // More than one, for a fetch that revalidates again.
    for _ in 0..100 {
        server.not_modified.send(()).unwrap();
    }
    let revalidated = start(revalidating(&server.url), &context);
    assert_eq!(end(&revalidated), Ok(b"again".to_vec()));
    assert_eq!(server.asked.load(Ordering::SeqCst), 3);
}

/// An answer that failed to decompress is not kept as an empty one.
#[test]
fn test_a_load_that_fails_to_decompress_fails_who_waits_for_it() {
    let server = server(Answer {
        head: "HTTP/1.1 200 OK\r\nContent-Length: 8\r\nContent-Encoding: gzip\r\n",
        first: b"",
        rest: b"not gzip",
    });
    let context = new_fetch_context(None, None, None);
    let (first, waiting) = first_and_waiting(&server, request(&server.url).build(), &context);
    server.release.send(()).unwrap();
    assert_eq!(end(&first), Err(NetworkError::DecompressionError));
    assert_eq!(end(&waiting), Err(NetworkError::DecompressionError));

    let later = start(request(&server.url).build(), &context);
    assert_eq!(end(&later), Ok(b"again".to_vec()));
}

/// The server closes the connection before the length it gave. The first request fails. What
/// arrived is not the answer: who waits for it, and who comes later, asks the server.
#[test]
fn test_a_load_whose_connection_is_cut_is_not_kept() {
    let server = server(Answer { rest: b"", ..PLAIN });
    let context = new_fetch_context(None, None, None);
    let (first, waiting) = first_and_waiting(&server, request(&server.url).build(), &context);
    server.release.send(()).unwrap();
    assert_eq!(end(&first), Err(NetworkError::BrokenOff));
    assert_eq!(end(&waiting), Ok(b"again".to_vec()));
}

#[test]
fn test_a_request_after_a_cut_connection_asks_the_server() {
    let server = server(Answer { rest: b"", ..PLAIN });
    let context = new_fetch_context(None, None, None);
    let first = start_stored(&server, request(&server.url).build(), &context);
    server.release.send(()).unwrap();
    assert_eq!(end(&first), Err(NetworkError::BrokenOff));

    let later = start(request(&server.url).build(), &context);
    assert_eq!(end(&later), Ok(b"again".to_vec()));
    assert_eq!(server.asked.load(Ordering::SeqCst), 2);
}

/// An HTTPS server that closes each connection without `close_notify`. It sends `head` and
/// `body` to the first request, and "again" with its length to each later one. The first answer
/// is held back after its body until the test says so.
fn unclosed_server(head: &'static str, body: &'static str) -> (Server, FetchContext) {
    let certificates: Vec<CertificateDer<'static>> = CertificateDer::pem_file_iter(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/self_signed_certificate_for_testing.crt"
    ))
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap();
    let key = PrivateKeyDer::from_pem_file(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/privatekey_for_testing.key"
    ))
    .unwrap();
    let context = new_fetch_context(None, None, None);
    context
        .state
        .override_manager
        .add_override(&certificates[0]);
    let config = Arc::new(
        rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(certificates, key)
            .unwrap(),
    );

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (release, released) = channel::<()>();
    let (not_modified, _) = channel::<()>();
    let asked = Arc::new(AtomicUsize::new(0));
    let asked_in_server = asked.clone();
    std::thread::spawn(move || {
        // One connection at a time: none is used twice.
        for mut tcp in listener.incoming().flatten() {
            let mut tls = rustls::ServerConnection::new(config.clone()).unwrap();
            let mut stream = rustls::Stream::new(&mut tls, &mut tcp);
            let mut request = Vec::new();
            let mut byte = [0];
            while !request.ends_with(b"\r\n\r\n") && stream.read_exact(&mut byte).is_ok() {
                request.push(byte[0]);
            }
            if request.is_empty() {
                continue;
            }
            let first = asked_in_server.fetch_add(1, Ordering::SeqCst) == 0;
            let answer = if first {
                format!("{head}Cache-Control: max-age=1000\r\nConnection: close\r\n\r\n{body}")
            } else {
                "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nagain".to_owned()
            };
            let _ = stream.write_all(answer.as_bytes());
            let _ = stream.flush();
            if first {
                let _ = released.recv();
            }
            let _ = tcp.shutdown(std::net::Shutdown::Write);
            let mut rest = [0; 1024];
            while matches!(tcp.read(&mut rest), Ok(read) if read > 0) {}
        }
    });
    let server = Server {
        url: ServoUrl::parse(&format!("https://localhost:{port}/start")).unwrap(),
        release,
        not_modified,
        asked,
    };
    (server, context)
}

/// Neither a length nor chunks, and no `close_notify`: the person gets the answer, but it may
/// have been cut off, so who waits for it in the cache asks the server.
#[test]
fn test_an_answer_that_only_an_unclosed_connection_ends_is_used() {
    let (server, context) = unclosed_server("HTTP/1.1 200 OK\r\n", "somebody");
    let (first, waiting) = first_and_waiting(&server, request(&server.url).build(), &context);
    server.release.send(()).unwrap();
    let (response, chunks) = first.recv_timeout(WAIT).expect("the load did not end");
    assert_eq!(response.get_network_error(), None);
    // What a download looks at.
    assert!(!response.actual_response().aborted.load(Ordering::Acquire));
    assert_eq!(chunks, b"somebody");
    assert_eq!(end(&waiting), Ok(b"again".to_vec()));
}

#[test]
fn test_a_request_after_an_unclosed_connection_without_a_length_asks_the_server() {
    let (server, context) = unclosed_server("HTTP/1.1 200 OK\r\n", "somebody");
    let first = start_stored(&server, request(&server.url).build(), &context);
    server.release.send(()).unwrap();
    assert_eq!(end(&first), Ok(b"somebody".to_vec()));

    let later = start(request(&server.url).build(), &context);
    assert_eq!(end(&later), Ok(b"again".to_vec()));
    assert_eq!(server.asked.load(Ordering::SeqCst), 2);
}

/// With a length that was reached, the answer is whole and is kept, `close_notify` or not.
#[test]
fn test_an_answer_with_its_whole_length_is_kept_without_close_notify() {
    let (server, context) = unclosed_server("HTTP/1.1 200 OK\r\nContent-Length: 8\r\n", "somebody");
    let first = start_stored(&server, request(&server.url).build(), &context);
    server.release.send(()).unwrap();
    assert_eq!(end(&first), Ok(b"somebody".to_vec()));

    let later = start(request(&server.url).build(), &context);
    let (response, _) = later.recv_timeout(WAIT).expect("the load did not end");
    assert_eq!(
        *response.actual_response().body.lock(),
        ResponseBody::Done(b"somebody".to_vec())
    );
    assert_eq!(server.asked.load(Ordering::SeqCst), 1);
}

/// So are chunks that reached their last one.
#[test]
fn test_an_answer_with_its_last_chunk_is_whole_without_close_notify() {
    let (server, context) = unclosed_server(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n",
        "4\r\nsome\r\n0\r\n\r\n",
    );
    let first = start_stored(&server, request(&server.url).build(), &context);
    server.release.send(()).unwrap();
    assert_eq!(end(&first), Ok(b"some".to_vec()));
}

/// Chunks that end too early are a failure, not an answer of unknown end.
#[test]
fn test_chunks_that_break_off_over_tls_are_a_failure() {
    let (server, context) = unclosed_server(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n",
        "4\r\nsome\r\n",
    );
    let first = start_stored(&server, request(&server.url).build(), &context);
    server.release.send(()).unwrap();
    let (response, _) = first.recv_timeout(WAIT).expect("the load did not end");
    assert!(response.actual_response().aborted.load(Ordering::Acquire));
}

/// So is a length that was not reached.
#[test]
fn test_a_length_that_is_not_reached_over_tls_is_a_failure() {
    let (server, context) = unclosed_server("HTTP/1.1 200 OK\r\nContent-Length: 8\r\n", "some");
    let first = start_stored(&server, request(&server.url).build(), &context);
    server.release.send(()).unwrap();
    let (response, _) = first.recv_timeout(WAIT).expect("the load did not end");
    assert!(response.actual_response().aborted.load(Ordering::Acquire));
}

/// Cancel `first`, hold it right after it has thrown its body away, and ask for the same
/// address in that moment.
fn ask_while_the_cancelled_load_is_held(
    server: &Server,
    first: Request,
    context: &FetchContext,
    arrive: impl FnOnce(Receiver<()>),
) {
    let cancellable = cancellable(context);
    let (reached, is_held) = channel();
    let (go_on, may_go_on) = channel();
    *cancellable.cancellation_listener.hold.lock().unwrap() = Some((reached, may_go_on));

    let (arrived, has_arrived) = channel();
    let first = start_reporting(first, &cancellable, Some(arrived));
    wait_until_stored(server, &cancellable);
    arrive(has_arrived);
    cancellable.cancellation_listener.cancel();
    is_held
        .recv_timeout(WAIT)
        .expect("the load did not throw its body away");

    let between = start(request(&server.url).build(), context);
    assert_eq!(end(&between), Ok(b"again".to_vec()));
    assert_eq!(server.asked.load(Ordering::SeqCst), 2);

    go_on.send(()).unwrap();
    let _ = first
        .recv_timeout(WAIT)
        .expect("the first load did not end");
}

/// The load is cancelled while it waits for the server.
#[test]
fn test_a_request_during_a_cancel_does_not_get_an_empty_body() {
    let server = server(PLAIN);
    let context = new_fetch_context(None, None, None);
    let first = request(&server.url).build();
    ask_while_the_cancelled_load_is_held(&server, first, &context, |_| {});
}

/// The load is cancelled while it waits for its reader to ask for more.
#[test]
fn test_a_request_during_a_cancel_under_backpressure_does_not_get_an_empty_body() {
    let server = server(PLAIN);
    let (_limit, listener) = tokio::sync::watch::channel(1);
    let context = new_fetch_context(None, None, Some(listener));
    let first = request(&server.url)
        .backpressure_mode(BackpressureMode::Controlled { initial_bytes: 1 })
        .build();
    // The first four bytes are over the limit: the load stops reading and waits.
    ask_while_the_cancelled_load_is_held(&server, first, &context, |has_arrived| {
        has_arrived
            .recv_timeout(WAIT)
            .expect("the first bytes did not arrive");
    });
}

/// The loader trims the cache when a body ends. Who waits for that body still gets it.
#[test]
fn test_a_body_too_large_for_the_cache_leaves_it_when_it_has_arrived() {
    let server = server(PLAIN);
    let context = new_fetch_context(None, None, None);
    // The body has 8 bytes: more than an eighth of this.
    context.state.http_cache.set_max_bytes(32);
    let (first, waiting) = first_and_waiting(&server, request(&server.url).build(), &context);

    server.release.send(()).unwrap();
    assert_eq!(end(&first).unwrap(), b"somebody");
    assert_eq!(end(&waiting).unwrap(), b"somebody");

    let cached = request(&server.url).build();
    let deadline = Instant::now() + WAIT;
    loop {
        let state = context.state.clone();
        let cached = cached.clone();
        if !spawn_blocking_task(async move { state.http_cache.holds(&cached).await }) {
            break;
        }
        assert!(Instant::now() < deadline, "the answer is still stored");
        std::thread::sleep(Duration::from_millis(10));
    }
}
