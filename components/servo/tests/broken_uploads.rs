/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Issue #920, from a page: an upload that is aborted, whose stream fails or whose tab is closed
//! ends without the last chunk, so that the server can tell that it did not get all of it.

use std::cell::Cell;
use std::future::Future;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use ipc_channel::ipc;
use net_traits::request::{BodyChunkRequest, BodyChunkResponse};
use servo::protocol_handler::{
    DoneChannel, FetchContext, ProtocolHandler, ProtocolRegistry, Request, Response,
};
use servo::{JSValue, WebViewBuilder};
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};

const WAIT: Duration = Duration::from_secs(20);
/// With the line end before it: a head that ends in a port such as 65270 is not a last chunk.
const LAST_CHUNK: &[u8] = b"\r\n0\r\n\r\n";

fn contains(bytes: &[u8], part: &[u8]) -> bool {
    bytes.windows(part.len()).any(|window| window == part)
}

/// Serves the page, and writes down what the upload brings until its connection ends.
fn server() -> (Url, Arc<Mutex<Vec<u8>>>, Receiver<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("an address").port();
    let upload = Arc::new(Mutex::new(Vec::new()));
    let written = upload.clone();
    let (end, ended) = channel();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.expect("a connection");
            let written = written.clone();
            let end = end.clone();
            thread::spawn(move || {
                let mut request = Vec::new();
                let mut buffer = [0; 4096];
                loop {
                    let length = match stream.read(&mut buffer) {
                        Ok(length) => length,
                        Err(_) => 0,
                    };
                    request.extend_from_slice(&buffer[..length]);
                    if request.starts_with(b"POST ") {
                        *written.lock().unwrap() = request.clone();
                        if length == 0 || request.ends_with(LAST_CHUNK) {
                            let _ = stream.write_all(
                                b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            );
                            let _ = end.send(());
                            return;
                        }
                    } else if length == 0 {
                        return;
                    } else if contains(&request, b"\r\n\r\n") {
                        let _ = stream.write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 15\r\n\
                              Connection: close\r\n\r\n<!DOCTYPE html>",
                        );
                        return;
                    }
                }
            });
        }
    });
    let url = Url::parse(&format!("http://127.0.0.1:{port}/")).expect("an address");
    (url, upload, ended)
}

#[derive(Clone, Copy, PartialEq)]
enum Then {
    Close,
    /// The stream is closed, but what the pending read says of it cannot be read.
    CloseUnread,
    Abort,
    Fail,
    CloseTab,
}

fn upload_then(then: Then) {
    let servo_test = ServoTest::new();
    let (url, upload, ended) = server();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url)
        .build();
    let delegate_clone = delegate.clone();
    servo_test.spin(move || !delegate_clone.url_changed.get());

    let script = r#"
        window.controller = new AbortController();
        window.outcome = "waiting";
        const body = new ReadableStream({
            start(stream) {
                window.stream = stream;
                stream.enqueue(new TextEncoder().encode("the first part"));
            },
        });
        fetch("/upload", { method: "POST", body, duplex: "half", signal: controller.signal })
            .then(() => { window.outcome = "answered"; }, error => { window.outcome = error.name; });
        true
    "#;
    let started = evaluate_javascript(&servo_test, webview.clone(), script);
    assert_eq!(started, Ok(JSValue::Boolean(true)));

    let start = Instant::now();
    servo_test
        .spin(|| !contains(&upload.lock().unwrap(), b"the first part") && start.elapsed() < WAIT);
    assert!(contains(&upload.lock().unwrap(), b"the first part"));

    // The page goes on, or breaks the upload off.
    // What the page does, and what it is told; a closed tab is told nothing.
    let action = match then {
        Then::Close => Some(("stream.close(); true", "answered")),
        // The read's result is looked at for a `then`, which gives the engine nothing in
        // place of the result, this once.
        Then::CloseUnread => Some((
            r#"
                Object.defineProperty(Object.prototype, "then", {
                    configurable: true,
                    get() {
                        if (!("done" in this)) return undefined;
                        delete Object.prototype.then;
                        return resolve => resolve(undefined);
                    },
                });
                stream.close();
                true
            "#,
            "TypeError",
        )),
        Then::Abort => Some(("controller.abort(); true", "AbortError")),
        Then::Fail => Some(("stream.error(new Error('no more')); true", "TypeError")),
        Then::CloseTab => None,
    };
    let page = match action {
        Some((script, outcome)) => {
            let done = evaluate_javascript(&servo_test, webview.clone(), script);
            assert_eq!(done, Ok(JSValue::Boolean(true)));
            Some((webview, outcome))
        },
        None => {
            drop(webview);
            None
        },
    };

    let start = Instant::now();
    let has_ended = Cell::new(false);
    servo_test.spin(|| {
        has_ended.set(has_ended.get() || ended.try_recv().is_ok());
        !has_ended.get() && start.elapsed() < WAIT
    });
    let got = String::from_utf8_lossy(&upload.lock().unwrap()).into_owned();
    assert!(has_ended.get(), "the connection stays open: {got:?}");
    assert_eq!(
        contains(got.as_bytes(), LAST_CHUNK),
        then == Then::Close,
        "the server got {got:?}"
    );

    if let Some((webview, outcome)) = page {
        let start = Instant::now();
        loop {
            let said = evaluate_javascript(&servo_test, webview.clone(), "window.outcome");
            if said != Ok(JSValue::String("waiting".into())) || start.elapsed() > WAIT {
                assert_eq!(said, Ok(JSValue::String(outcome.into())));
                break;
            }
        }
    }
}

#[test]
fn test_upload_that_is_closed_is_whole() {
    upload_then(Then::Close);
}

#[test]
fn test_upload_whose_read_cannot_be_taken_is_not_whole() {
    upload_then(Then::CloseUnread);
}

/// What the reader of a body is told.
#[derive(Debug, PartialEq)]
enum Told {
    Part,
    Done,
    Error,
}

/// Reads an upload's body as the network does and passes on what it is told. No answer ever
/// comes. A server cannot show this: the network is told of an abort on a road of its own too,
/// and may break the upload off before the body says anything.
struct BodyReader(Sender<Told>);

impl ProtocolHandler for BodyReader {
    fn load<'a>(
        &'a self,
        request: &'a mut Request,
        _done_chan: &mut DoneChannel,
        _context: &FetchContext,
    ) -> Pin<Box<dyn Future<Output = Response> + Send + 'a>> {
        let stream = request.body.as_ref().expect("a body").clone_stream();
        let told = self.0.clone();
        thread::spawn(move || {
            let (sender, receiver) = ipc::channel().expect("a channel");
            let ask = |message| {
                let mut stream = stream.lock();
                let requester = stream.as_mut().expect("an open stream");
                requester.send(message).expect("the body listens");
            };
            ask(BodyChunkRequest::Connect(sender));
            loop {
                ask(BodyChunkRequest::Chunk);
                let (word, more) = match receiver.try_recv_timeout(WAIT) {
                    Ok(BodyChunkResponse::Chunk(_)) => (Told::Part, true),
                    Ok(BodyChunkResponse::Done) => (Told::Done, false),
                    Ok(BodyChunkResponse::Error) => (Told::Error, false),
                    Err(_) => return,
                };
                if told.send(word).is_err() || !more {
                    return;
                }
            }
        });
        Box::pin(std::future::pending())
    }

    fn is_fetchable(&self) -> bool {
        true
    }

    fn is_secure(&self) -> bool {
        true
    }
}

/// An abort cancels the body's stream, and the pending read then says "done".
#[test]
fn test_upload_that_is_aborted_says_that_its_body_failed() {
    let (tell, told) = channel();
    let mut protocols = ProtocolRegistry::default();
    protocols
        .register("upload", BodyReader(tell))
        .expect("a new scheme");
    let servo_test = ServoTest::new_with_builder(|builder| builder.protocol_registry(protocols));
    let (url, _, _) = server();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url)
        .build();
    servo_test.spin(move || !delegate.url_changed.get());

    let script = r#"
        window.controller = new AbortController();
        const body = new ReadableStream({
            start(stream) {
                stream.enqueue(new TextEncoder().encode("the first part"));
            },
        });
        fetch("upload:body", { method: "POST", body, duplex: "half", signal: controller.signal })
            .catch(() => {});
        true
    "#;
    let started = evaluate_javascript(&servo_test, webview.clone(), script);
    assert_eq!(started, Ok(JSValue::Boolean(true)));

    let next = || {
        let start = Instant::now();
        let word = Cell::new(None);
        servo_test.spin(|| match told.try_recv() {
            Ok(said) => {
                word.set(Some(said));
                false
            },
            Err(_) => start.elapsed() < WAIT,
        });
        word.into_inner()
    };
    assert_eq!(next(), Some(Told::Part));
    let done = evaluate_javascript(&servo_test, webview, "controller.abort(); true");
    assert_eq!(done, Ok(JSValue::Boolean(true)));
    assert_eq!(next(), Some(Told::Error));
}

#[test]
fn test_upload_that_is_aborted_is_not_whole() {
    upload_then(Then::Abort);
}

#[test]
fn test_upload_whose_stream_fails_is_not_whole() {
    upload_then(Then::Fail);
}

#[test]
fn test_upload_whose_tab_is_closed_is_not_whole() {
    upload_then(Then::CloseTab);
}
