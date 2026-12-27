// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The first process refuses a request whose number was used (issue #1519). Every request of an
//! honest page has a new one.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

use preck_broker::trail;
use servo::WebViewBuilder;
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl};
use crate::wait_for_title;

tests![test_an_honest_page_uses_the_number_of_a_request_once];

/// Is reached over a redirect. It hears an event source that connects a second time, closes it,
/// sends one `Request` twice, and then asks whether the second connection was closed.
const PAGE: &str = r#"<!DOCTYPE html><title>loading</title><script>
(async () => {
    await new Promise(done => {
        const events = new EventSource('/events');
        let messages = 0;
        events.onmessage = () => {
            if (++messages === 2) {
                events.close();
                done();
            }
        };
    });
    const request = new Request('/text');
    const first = await (await fetch(request)).text();
    const second = await (await fetch(request)).text();
    const closed = await (await fetch('/closed')).text();
    document.title = `${first} ${second} ${closed}`;
})();
</script>"#;

#[derive(Default)]
struct Server {
    connections_for_events: AtomicUsize,
    second_is_closed: (Mutex<bool>, Condvar),
}

fn answer(mut stream: TcpStream, server: &Server) {
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        if stream.read_exact(&mut byte).is_err() {
            return;
        }
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head);
    let (status, kind, body) = match head.split(' ').nth(1) {
        Some("/start") => ("302 Found\r\nLocation: /page", "text/plain", ""),
        Some("/page") => ("200 OK", "text/html", PAGE),
        Some("/events") => {
            let again = server.connections_for_events.fetch_add(1, Ordering::SeqCst) > 0;
            // No length: the answer ends when the connection does.
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\
                 Connection: close\r\n\r\nretry: 10\ndata: one\n\n"
            );
            // The first ends here; the second stays until the browser closes it.
            if again && matches!(stream.read(&mut byte), Ok(0) | Err(_)) {
                *server.second_is_closed.0.lock().unwrap() = true;
                server.second_is_closed.1.notify_all();
            }
            return;
        },
        Some("/closed") => {
            let closed = server.second_is_closed.0.lock().unwrap();
            let (closed, _) = server
                .second_is_closed
                .1
                .wait_timeout_while(closed, Duration::from_secs(20), |closed| !*closed)
                .unwrap();
            let body = if *closed { "closed" } else { "open" };
            ("200 OK", "text/plain", body)
        },
        _ => ("200 OK", "text/plain", "some"),
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

fn serve() -> Url {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = listener.local_addr().expect("an address");
    let server = Arc::new(Server::default());
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let server = server.clone();
            thread::spawn(move || answer(stream, &server));
        }
    });
    Url::parse(&format!("http://{address}/start")).expect("a URL")
}

fn test_an_honest_page_uses_the_number_of_a_request_once() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        builder.opts(opts)
    });
    trail::keep();
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(serve())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .build();
    let told = wait_for_title(&servo_test, &webview, "some some closed");
    assert!(told, "title: {:?}", webview.page_title());
    assert_eq!(trail::refusals(), Vec::<String>::new());
}
