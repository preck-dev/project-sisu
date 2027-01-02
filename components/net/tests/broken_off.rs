/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Issue #1359: an answer that breaks off is an error, not a shorter answer.

use std::convert::Infallible;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use http_body_util::StreamBody;
use hyper::body::{Bytes, Frame, Incoming};
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo};
use net_traits::NetworkError;
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{Referrer, RequestBuilder};
use net_traits::response::{Response, ResponseBody};
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer};
use servo_url::ServoUrl;

use crate::{fetch_with_context, new_fetch_context, noted_page};

fn request(url: &str) -> net_traits::request::Request {
    let url = ServoUrl::parse(url).unwrap();
    RequestBuilder::new(
        None,
        UrlWithBlobClaim::new(url.clone(), None),
        Referrer::NoReferrer,
    )
    .origin(url.origin())
    .pipeline_id(noted_page())
    .policy_container(Default::default())
    .build()
}

/// The answer of a server that sends `answer` and then closes the connection.
fn over_http1(answer: &'static [u8]) -> Response {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut head = Vec::new();
        let mut byte = [0];
        while !head.ends_with(b"\r\n\r\n") && stream.read_exact(&mut byte).is_ok() {
            head.push(byte[0]);
        }
        let _ = stream.write_all(answer);
    });
    fetch_with_context(
        request(&format!("http://{address}/")),
        &mut new_fetch_context(None, None, None),
    )
}

fn assert_broke_off(response: Response) {
    assert_eq!(response.get_network_error(), Some(&NetworkError::BrokenOff));
}

fn assert_whole(response: Response, body: &[u8]) {
    assert_eq!(response.get_network_error(), None);
    assert_eq!(
        *response.actual_response().body.lock(),
        ResponseBody::Done(body.to_vec())
    );
}

#[test]
fn test_a_length_that_is_not_reached_is_an_error() {
    assert_broke_off(over_http1(
        b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\n\r\nsome",
    ));
}

#[test]
fn test_chunks_without_the_last_one_are_an_error() {
    assert_broke_off(over_http1(
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nsome\r\n",
    ));
}

#[test]
fn test_a_chunk_that_is_cut_is_an_error() {
    assert_broke_off(over_http1(
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n8\r\nsome",
    ));
}

#[test]
fn test_a_compressed_body_that_breaks_off_is_an_error() {
    // The head of a gzip stream.
    assert_broke_off(over_http1(
        b"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: 40\r\n\r\n\
          \x1f\x8b\x08\x00\x00\x00\x00\x00\x00\x03",
    ));
}

#[test]
fn test_a_whole_length_and_whole_chunks_are_an_answer() {
    assert_whole(
        over_http1(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nsome"),
        b"some",
    );
    assert_whole(
        over_http1(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nsome\r\n0\r\n\r\n"),
        b"some",
    );
}

#[test]
fn test_a_body_that_the_closed_connection_ends_is_an_answer() {
    assert_whole(over_http1(b"HTTP/1.1 200 OK\r\n\r\nsome"), b"some");
}

/// The answer of a server that sends `answer` and then resets the connection.
fn over_reset_http1(answer: &'static [u8]) -> Response {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        // Closing with a part of the request still unread resets the connection.
        let mut byte = [0];
        let _ = stream.read_exact(&mut byte);
        let _ = stream.write_all(answer);
        // The answer is read before the reset throws it away.
        thread::sleep(Duration::from_millis(500));
    });
    fetch_with_context(
        request(&format!("http://{address}/")),
        &mut new_fetch_context(None, None, None),
    )
}

#[test]
fn test_a_reset_after_the_whole_answer_leaves_it_whole() {
    assert_whole(
        over_reset_http1(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nsome"),
        b"some",
    );
    assert_whole(over_reset_http1(b"HTTP/1.1 200 OK\r\n\r\nsome"), b"some");
}

/// The answer of an HTTP/2 server that sends "some" and then ends the stream, or resets it.
fn over_http2(reset: bool) -> Response {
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
    thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        runtime.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(listener).expect("a listener");
            let (stream, _) = listener.accept().await.expect("a connection");
            let stream = acceptor.accept(stream).await.expect("TLS");
            let service = service_fn(move |_: hyper::Request<Incoming>| async move {
                let frames = futures_util::stream::unfold(0, move |step| async move {
                    let frame = match step {
                        0 => Ok(Frame::data(Bytes::from_static(b"some"))),
                        1 if reset => {
                            // The head and the data are on their way by then.
                            tokio::time::sleep(Duration::from_millis(200)).await;
                            Err(std::io::Error::other("reset"))
                        },
                        _ => return None,
                    };
                    Some((frame, step + 1))
                });
                Ok::<_, Infallible>(hyper::Response::new(StreamBody::new(Box::pin(frames))))
            });
            let _ = hyper::server::conn::http2::Builder::new(TokioExecutor::new())
                .serve_connection(TokioIo::new(stream), service)
                .await;
        });
    });

    let mut context = new_fetch_context(None, None, None);
    context.state.override_manager.add_override(&certificate);
    fetch_with_context(request(&format!("https://localhost:{port}/")), &mut context)
}

#[test]
fn test_an_http2_stream_that_is_reset_is_an_error() {
    assert_broke_off(over_http2(true));
}

#[test]
fn test_an_http2_stream_that_ends_is_an_answer() {
    assert_whole(over_http2(false), b"some");
}
