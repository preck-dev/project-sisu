// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Issue #2927: the end of a request ends the way of its body's pieces too, by a message of its
//! own, and the request's stream is held for as long as the way is.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use http::Method;
use ipc_channel::ipc::{self, IpcReceiver, IpcSender};
use ipc_channel::{IpcError, TryRecvError};
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{
    BODY_PIECE_LIMIT, BodyChunkRequest, BodyChunkResponse, BodySource, Referrer, RequestBody,
    RequestBuilder, RequestMode,
};
use net_traits::response::ResponseBody;
use servo_base::generic_channel::GenericSharedMemory;
use servo_base::id::TEST_WEBVIEW_ID;
use servo_config::prefs::Preferences;
use servo_url::ServoUrl;

use crate::{fetch, fetch_with_context, new_fetch_context};

const WAIT: Duration = Duration::from_secs(10);
const SETTLE: Duration = Duration::from_millis(100);

/// A server that reads the start of a request and closes the connection, after an answer if
/// `answers`.
fn server(answers: bool) -> ServoUrl {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("an address").port();
    thread::spawn(move || {
        for connection in listener.incoming() {
            let Ok(mut connection) = connection else {
                return;
            };
            let mut request = Vec::new();
            let mut buffer = [0; 4096];
            // The last chunk ends the request; without an answer, any part of it does.
            while let Ok(length @ 1..) = connection.read(&mut buffer) {
                request.extend_from_slice(&buffer[..length]);
                if !answers || request.ends_with(b"0\r\n\r\n") || request.ends_with(b"a body") {
                    break;
                }
            }
            if answers {
                let _ = connection.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
        }
    });
    ServoUrl::parse(&format!("http://127.0.0.1:{port}/")).expect("an address")
}

/// The part of the process that writes the body: it gives one piece, then says that the body is
/// done. It returns the sender that it was given, which it still has.
fn write_body(asked: &IpcReceiver<BodyChunkRequest>) -> IpcSender<BodyChunkResponse> {
    let sender = match asked.try_recv_timeout(WAIT) {
        Ok(BodyChunkRequest::Connect(sender)) => sender,
        other => panic!("the network did not connect to the body: {other:?}"),
    };
    let mut pieces = 0;
    loop {
        match asked.try_recv_timeout(WAIT) {
            Ok(BodyChunkRequest::Chunk) => {
                let piece = if pieces == 0 {
                    BodyChunkResponse::Chunk(GenericSharedMemory::from_bytes(b"a body"))
                } else {
                    BodyChunkResponse::Done
                };
                pieces += 1;
                // The network may have given the body up.
                let _ = sender.send(piece);
            },
            Ok(BodyChunkRequest::End) => return sender,
            other => panic!("the network did not say that the request has ended: {other:?}"),
        }
    }
}

/// The next thing on the stream within `wait`, apart from requests for a piece: one that was on
/// its way when the request ended may come after its end.
fn after_the_end(
    asked: &IpcReceiver<BodyChunkRequest>,
    wait: Duration,
) -> Result<BodyChunkRequest, TryRecvError> {
    loop {
        match asked.try_recv_timeout(wait) {
            Ok(BodyChunkRequest::Chunk) => {},
            other => return other,
        }
    }
}

fn ends_and_is_held(source: BodySource, answers: bool) {
    let url = server(answers);
    for number in 0..20 {
        let (stream, asked) = ipc::channel::<BodyChunkRequest>().expect("a channel");
        let request = RequestBuilder::new(
            Some(TEST_WEBVIEW_ID),
            UrlWithBlobClaim::new(url.clone(), None),
            Referrer::NoReferrer,
        )
        .origin(url.origin())
        .method(Method::POST)
        .mode(RequestMode::NoCors)
        .body(Some(RequestBody::new(stream, source.clone(), None)))
        .policy_container(Default::default())
        .build();
        let fetched = thread::spawn(move || fetch(request, None).get_network_error().is_none());

        let sender = write_body(&asked);
        assert_eq!(
            fetched.join().expect("a fetch"),
            answers,
            "request {number}"
        );
        assert!(
            matches!(after_the_end(&asked, SETTLE), Err(TryRecvError::Empty)),
            "request {number}: the stream is let go of while its sender is held"
        );
        drop(sender);
        assert!(
            matches!(
                after_the_end(&asked, WAIT),
                Err(TryRecvError::IpcError(IpcError::Disconnected))
            ),
            "request {number}: the stream is kept after its sender is gone"
        );
    }
}

#[test]
fn test_an_answered_streamed_request_ends_its_body() {
    ends_and_is_held(BodySource::Null, true);
}

#[test]
fn test_an_answered_collected_request_ends_its_body() {
    ends_and_is_held(BodySource::Object, true);
}

#[test]
fn test_a_failed_streamed_request_ends_its_body() {
    ends_and_is_held(BodySource::Null, false);
}

/// A server may answer before it has the body, read no more of it for longer than the time limit,
/// and then read on while the rest of its answer comes. The request has not ended then.
#[test]
fn test_an_early_answer_is_whole_when_the_server_reads_on() {
    const LIMIT: u64 = 4;
    servo_config::prefs::set(Preferences {
        network_request_body_timeout: LIMIT,
        ..Preferences::default()
    });
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("an address").port();
    thread::spawn(move || {
        let (mut connection, _) = listener.accept().expect("a connection");
        let mut buffer = vec![0; 1 << 16];
        let _ = connection
            .read(&mut buffer)
            .expect("the start of a request");
        connection
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nab")
            .expect("half an answer");
        let mut reader = connection.try_clone().expect("a second handle");
        thread::sleep(Duration::from_millis(LIMIT * 1000 + 1500));
        thread::spawn(move || while let Ok(1..) = reader.read(&mut buffer) {});
        thread::sleep(Duration::from_secs(1));
        // A connection that was closed too early shows in the answer.
        let _ = connection.write_all(b"cd");
        thread::sleep(WAIT);
    });

    let url = ServoUrl::parse(&format!("http://127.0.0.1:{port}/")).expect("an address");
    let (stream, asked) = ipc::channel::<BodyChunkRequest>().expect("a channel");
    let request = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::new(url.clone(), None),
        Referrer::NoReferrer,
    )
    .origin(url.origin())
    .method(Method::POST)
    .mode(RequestMode::NoCors)
    .body(Some(RequestBody::new(stream, BodySource::Null, None)))
    .policy_container(Default::default())
    .build();
    let (ended_sender, ended) = mpsc::channel();
    // As the page: it writes a piece when asked, and lets go of its sender at the end.
    thread::spawn(move || {
        let mut sender = None;
        while let Ok(request) = asked.recv() {
            match request {
                BodyChunkRequest::Connect(connected) => sender = Some(connected),
                BodyChunkRequest::Chunk => {
                    if let Some(sender) = &sender {
                        let piece = GenericSharedMemory::from_bytes(&vec![1; BODY_PIECE_LIMIT]);
                        let _ = sender.send(BodyChunkResponse::Chunk(piece));
                    }
                },
                BodyChunkRequest::Extract(_) => return,
                BodyChunkRequest::End => {
                    sender = None;
                    let _ = ended_sender.send(());
                },
            }
        }
    });

    let mut context = new_fetch_context(None, None, None);
    let response = fetch_with_context(request, &mut context);
    assert!(response.get_network_error().is_none());
    assert_eq!(*response.body.lock(), ResponseBody::Done(b"abcd".to_vec()));
    assert!(!response.aborted.load(Ordering::SeqCst));
    assert!(ended.recv_timeout(WAIT).is_ok(), "the end of the request");
}
