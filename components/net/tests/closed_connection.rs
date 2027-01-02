// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A request that was lost because the server had closed a used connection (issue #2786).

use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::Duration;

use http::Method;
use net::connector::{CACertificates, Road, verifier_for};
use net::door::ProxyConfig;
use net::fetch::methods::FetchContext;
use net_traits::NetworkError;
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{Referrer, RequestBuilder};
use net_traits::response::{Response, ResponseBody};
use parking_lot::{Mutex, RwLock};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use servo_url::ServoUrl;

use crate::{fetch_with_context, new_fetch_context, noted_page};

const ANSWER: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nsome";

/// What the server does with a request.
#[derive(Clone, Copy)]
enum Then {
    Answer,
    /// Send these bytes, if any, and close the connection.
    Close(&'static [u8]),
}

/// Every request that came: the number of its connection, and its head.
type Seen = Arc<Mutex<Vec<(usize, String)>>>;

/// A server over HTTP/1 that does with each request what `then` says for the number of its
/// connection and its number on that connection.
fn server(then: impl Fn(usize, usize) -> Then + Send + Sync + 'static) -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let seen = Seen::default();
    let (then, record) = (Arc::new(then), seen.clone());
    thread::spawn(move || {
        for (connection, stream) in listener.incoming().enumerate() {
            let (then, record) = (then.clone(), record.clone());
            let mut stream = stream.unwrap();
            thread::spawn(move || {
                for number in 0.. {
                    let Some(head) = read_head(&mut stream) else {
                        return;
                    };
                    // The answer to a HEAD has no body.
                    let answer = if head.starts_with("HEAD ") {
                        &ANSWER[..ANSWER.len() - 4]
                    } else {
                        ANSWER
                    };
                    record.lock().push((connection, head));
                    match then(connection, number) {
                        Then::Answer => stream.write_all(answer).unwrap(),
                        Then::Close(bytes) => {
                            let _ = stream.write_all(bytes);
                            return;
                        },
                    }
                }
            });
        }
    });
    (address, seen)
}

fn read_head(stream: &mut TcpStream) -> Option<String> {
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).ok()?;
        head.push(byte[0]);
    }
    Some(String::from_utf8(head).unwrap())
}

fn load(context: &mut FetchContext, method: Method, url: &str) -> Response {
    let url = ServoUrl::parse(url).unwrap();
    let request = RequestBuilder::new(
        None,
        UrlWithBlobClaim::new(url.clone(), None),
        Referrer::NoReferrer,
    )
    .method(method)
    .origin(url.origin())
    .pipeline_id(noted_page())
    .policy_container(Default::default())
    .build();
    let response = fetch_with_context(request, context);
    // The connection goes back to the pool just after the body was read.
    thread::sleep(Duration::from_millis(200));
    response
}

fn assert_loaded(response: &Response) {
    assert_eq!(response.get_network_error(), None);
    assert_eq!(
        *response.actual_response().body.lock(),
        ResponseBody::Done(b"some".to_vec())
    );
}

fn assert_lost(response: &Response) {
    let error = response.get_network_error();
    assert!(
        matches!(error, Some(NetworkError::HttpError(words))
            if words.starts_with("client error (SendRequest): ")),
        "{error:?}"
    );
}

fn connections(seen: &Seen) -> Vec<usize> {
    seen.lock()
        .iter()
        .map(|(connection, _)| *connection)
        .collect()
}

/// The first connection answers once and closes under the second request.
fn closes_the_used_one(bytes: &'static [u8]) -> (String, Seen) {
    server(move |connection, number| match (connection, number) {
        (0, 1) => Then::Close(bytes),
        _ => Then::Answer,
    })
}

#[test]
fn test_a_get_that_a_closed_connection_lost_is_sent_once_more() {
    let (address, seen) = closes_the_used_one(b"");
    let mut context = new_fetch_context(None, None, None);
    let url = format!("http://{address}/page");
    assert_loaded(&load(&mut context, Method::GET, &url));
    assert_loaded(&load(&mut context, Method::GET, &url));
    assert_eq!(connections(&seen), [0, 0, 1]);
    // The second time it is the same request.
    let seen = seen.lock();
    assert_eq!(seen[1].1, seen[2].1);
}

#[test]
fn test_a_head_that_a_closed_connection_lost_is_sent_once_more() {
    let (address, seen) = closes_the_used_one(b"");
    let mut context = new_fetch_context(None, None, None);
    let url = format!("http://{address}/page");
    assert_loaded(&load(&mut context, Method::GET, &url));
    let response = load(&mut context, Method::HEAD, &url);
    assert_eq!(response.get_network_error(), None);
    assert_eq!(connections(&seen), [0, 0, 1]);
}

#[test]
fn test_a_post_that_a_closed_connection_lost_is_not_sent_again() {
    let (address, seen) = closes_the_used_one(b"");
    let mut context = new_fetch_context(None, None, None);
    let url = format!("http://{address}/page");
    assert_loaded(&load(&mut context, Method::GET, &url));
    assert_lost(&load(&mut context, Method::POST, &url));
    assert_eq!(connections(&seen), [0, 0]);
}

#[test]
fn test_a_request_that_a_new_connection_lost_is_not_sent_again() {
    let (address, seen) = server(|connection, _| match connection {
        0 => Then::Close(b""),
        _ => Then::Answer,
    });
    let mut context = new_fetch_context(None, None, None);
    assert_lost(&load(
        &mut context,
        Method::GET,
        &format!("http://{address}/"),
    ));
    assert_eq!(connections(&seen), [0]);
}

#[test]
fn test_a_request_of_whose_answer_a_byte_came_is_not_sent_again() {
    let (address, seen) = closes_the_used_one(b"H");
    let mut context = new_fetch_context(None, None, None);
    let url = format!("http://{address}/page");
    assert_loaded(&load(&mut context, Method::GET, &url));
    assert_lost(&load(&mut context, Method::GET, &url));
    assert_eq!(connections(&seen), [0, 0]);
}

#[test]
fn test_a_lost_request_is_sent_again_only_once() {
    let (address, seen) = server(|connection, number| match (connection, number) {
        (0, 0) => Then::Answer,
        _ => Then::Close(b""),
    });
    let mut context = new_fetch_context(None, None, None);
    let url = format!("http://{address}/page");
    assert_loaded(&load(&mut context, Method::GET, &url));
    assert_lost(&load(&mut context, Method::GET, &url));
    assert_eq!(connections(&seen), [0, 0, 1]);
}

#[test]
fn test_the_repeat_goes_over_a_new_connection_and_not_another_kept_one() {
    // Two used connections that both close under their next request.
    let together = Arc::new(Barrier::new(2));
    let (address, seen) = server(move |connection, number| match (connection, number) {
        (0 | 1, 0) => {
            together.wait();
            Then::Answer
        },
        (0 | 1, _) => Then::Close(b""),
        _ => Then::Answer,
    });
    let url = format!("http://{address}/page");
    let context = new_fetch_context(None, None, None);
    let state = context.state.clone();
    let other_url = url.clone();
    let other = thread::spawn(move || {
        let mut context = new_fetch_context(None, None, None);
        context.state = state;
        assert_loaded(&load(&mut context, Method::GET, &other_url));
    });
    let mut context = context;
    assert_loaded(&load(&mut context, Method::GET, &url));
    other.join().unwrap();
    assert_loaded(&load(&mut context, Method::GET, &url));
    let last_two = connections(&seen).split_off(2);
    assert!(last_two[0] < 2 && last_two[1] == 2, "{last_two:?}");
}

/// A state whose requests go over the road that `proxy` gives, and take any certificate.
fn context_through(proxy: ProxyConfig) -> FetchContext {
    let mut context = new_fetch_context(None, None, None);
    let state = Arc::get_mut(&mut context.state).unwrap();
    let verifier = verifier_for(&proxy);
    state.road = RwLock::new(Arc::new(Road::new(
        Arc::new(proxy),
        verifier,
        CACertificates::Default,
        true, /* ignore_certificate_errors */
        state.override_manager.clone(),
    )));
    context
}

#[test]
fn test_the_repeat_goes_through_the_proxy_too() {
    let (address, seen) = closes_the_used_one(b"");
    let proxy = ProxyConfig::new("manual", &format!("http://{address}"), "", |_| None);
    let mut context = context_through(proxy);
    // No such name: only the proxy can answer for it.
    let url = "http://nowhere.invalid/page";
    assert_loaded(&load(&mut context, Method::GET, url));
    assert_loaded(&load(&mut context, Method::GET, url));
    assert_eq!(connections(&seen), [0, 0, 1]);
    assert!(
        seen.lock()[2]
            .1
            .starts_with("GET http://nowhere.invalid/page ")
    );
}

/// How the HTTP/2 server ends its first connection, under the second request on it.
#[derive(Clone, Copy, PartialEq)]
enum End {
    Close,
    GoAway,
    /// Not the connection: only that request is refused, as a fault of the request.
    Reset,
    /// The first connection goes away under its first request, with words of the server's own.
    GoAwayWithWords,
}

fn frame(stream: &mut impl Write, kind: u8, flags: u8, id: u32, payload: &[u8]) -> io::Result<()> {
    let mut frame = (payload.len() as u32).to_be_bytes()[1..].to_vec();
    frame.extend([kind, flags]);
    frame.extend(id.to_be_bytes());
    frame.extend(payload);
    stream.write_all(&frame)?;
    stream.flush()
}

/// Sends GOAWAY and reads until the client closes: a socket that is closed with bytes unread is
/// reset, and the client can lose the frame that it has not read yet.
fn go_away(stream: &mut (impl Read + Write), payload: &[u8]) -> io::Result<()> {
    frame(stream, 7, 0, 0, payload)?;
    io::copy(stream, &mut io::sink())?;
    Ok(())
}

fn serve_h2(
    stream: &mut (impl Read + Write),
    connection: usize,
    end: End,
    seen: &Seen,
) -> io::Result<()> {
    let mut preface = [0; 24];
    stream.read_exact(&mut preface)?;
    frame(stream, 4, 0, 0, &[])?;
    let mut number = 0;
    loop {
        let mut head = [0; 9];
        stream.read_exact(&mut head)?;
        let length = u32::from_be_bytes([0, head[0], head[1], head[2]]);
        let (kind, flags) = (head[3], head[4]);
        let id = u32::from_be_bytes([head[5], head[6], head[7], head[8]]);
        io::copy(
            &mut Read::by_ref(stream).take(length.into()),
            &mut io::sink(),
        )?;
        match kind {
            // SETTINGS that are no acknowledgement.
            4 if flags & 1 == 0 => frame(stream, 4, 1, 0, &[])?,
            // HEADERS: a request.
            1 => {
                seen.lock().push((connection, String::new()));
                if end == End::GoAwayWithWords && connection == 0 {
                    // No stream was worked on; ENHANCE_YOUR_CALM, then the debug data.
                    return go_away(stream, b"\0\0\0\0\0\0\0\x0b<b>x</b>");
                }
                if connection == 0 && number == 1 {
                    match end {
                        End::Close => return Ok(()),
                        End::GoAway => {
                            // The last stream that was worked on is the first.
                            return go_away(stream, &[0, 0, 0, 1, 0, 0, 0, 0]);
                        },
                        // RST_STREAM with PROTOCOL_ERROR.
                        End::Reset => frame(stream, 3, 0, id, &[0, 0, 0, 1])?,
                        End::GoAwayWithWords => unreachable!("gone at the first request"),
                    }
                } else {
                    // `:status: 200`, the end of the headers and of the stream.
                    frame(stream, 1, 5, id, &[0x88])?;
                }
                number += 1;
            },
            _ => {},
        }
    }
}

fn h2_server(end: End) -> (String, Seen) {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let certificate =
        CertificateDer::from_pem_slice(include_bytes!("self_signed_certificate_for_testing.crt"))
            .unwrap();
    let key = PrivateKeyDer::from_pem_slice(include_bytes!("privatekey_for_testing.key")).unwrap();
    let mut config = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(vec![certificate], key)
        .unwrap();
    config.alpn_protocols = vec![b"h2".to_vec()];
    let config = Arc::new(config);

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("https://{}/page", listener.local_addr().unwrap());
    let seen = Seen::default();
    let record = seen.clone();
    thread::spawn(move || {
        for (connection, socket) in listener.incoming().enumerate() {
            let (config, record) = (config.clone(), record.clone());
            thread::spawn(move || {
                let tls = rustls::ServerConnection::new(config).unwrap();
                let mut stream = rustls::StreamOwned::new(tls, socket.unwrap());
                let _ = serve_h2(&mut stream, connection, end, &record);
            });
        }
    });
    (url, seen)
}

fn over_h2(end: End) -> (Response, Vec<usize>) {
    let (url, seen) = h2_server(end);
    let mut context = context_through(ProxyConfig::direct());
    let first = load(&mut context, Method::GET, &url);
    assert_eq!(first.get_network_error(), None);
    let second = load(&mut context, Method::GET, &url);
    (second, connections(&seen))
}

#[test]
fn test_a_get_that_a_closed_h2_connection_lost_is_sent_once_more() {
    for end in [End::Close, End::GoAway] {
        let (response, connections) = over_h2(end);
        assert_eq!(response.get_network_error(), None);
        assert_eq!(connections, [0, 0, 1]);
    }
}

#[test]
fn test_a_request_that_an_h2_server_resets_is_not_sent_again() {
    let (response, connections) = over_h2(End::Reset);
    assert_lost(&response);
    assert_eq!(connections, [0, 0]);
}

#[test]
fn test_the_words_of_a_server_that_goes_away_are_not_part_of_the_error() {
    let (url, seen) = h2_server(End::GoAwayWithWords);
    let mut context = context_through(ProxyConfig::direct());
    let response = load(&mut context, Method::GET, &url);
    assert_eq!(
        response.get_network_error(),
        Some(&NetworkError::HttpError(format!(
            "client error (SendRequest): {}",
            h2::Reason::ENHANCE_YOUR_CALM
        )))
    );
    assert_eq!(connections(&seen), [0]);
}
