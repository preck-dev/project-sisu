/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Issue #1812, from a page in one process: a request body larger than a pipe's buffer arrives
//! whole and in order, and holds up neither the other requests nor the end of the browser.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use servo::{JSValue, WebView, WebViewBuilder};
use url::Url;

use crate::common::slow_upload::{
    a_silent_tab_holds_up_no_other, upload_to_a_slow_server, uploads_to_a_server_that_reads_nothing,
};
use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};

const WAIT: Duration = Duration::from_secs(30);
/// The body is this many numbers of 8 bytes each: 4 MiB, more than any pipe or socket holds.
const NUMBERS: usize = 1 << 19;
/// The same body, as the page writes it.
const BODY: &str = "const body = Array.from({ length: 1 << 19 }, \
                    (_, i) => String(i).padStart(7, '0') + ';').join('');";

/// The head of a request, and what of its body came with it.
fn read_head(stream: &mut TcpStream) -> Option<(String, Vec<u8>)> {
    let mut request = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        if let Some(end) = request.windows(4).position(|window| window == b"\r\n\r\n") {
            let rest = request.split_off(end + 4);
            return Some((String::from_utf8_lossy(&request).to_lowercase(), rest));
        }
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => return None,
            Ok(length) => request.extend_from_slice(&buffer[..length]),
        }
    }
}

fn answer(stream: &mut TcpStream, head: &str, content: &str) {
    let _ = write!(
        stream,
        "HTTP/1.1 {head}\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{content}",
        content.len()
    );
}

fn serve(mut stream: TcpStream, uploads: Sender<Vec<u8>>) {
    let Some((head, mut body)) = read_head(&mut stream) else {
        return;
    };
    let path = head
        .split_whitespace()
        .nth(1)
        .unwrap_or_default()
        .to_owned();
    match path.as_str() {
        // Reads no more, and never answers.
        "/stops" => thread::sleep(WAIT * 4),
        // Reads no more, and closes the connection.
        "/goes" => (),
        "/upload" | "/redirect" => {
            let length: usize = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|length| length.trim().parse().ok())
                .expect("a length");
            let missing = (length - body.len()) as u64;
            let _ = (&mut stream).take(missing).read_to_end(&mut body);
            let _ = uploads.send(body);
            if path == "/redirect" {
                answer(
                    &mut stream,
                    "307 Temporary Redirect\r\nLocation: /upload",
                    "",
                );
            } else {
                answer(&mut stream, "200 OK", "");
            }
        },
        _ => answer(&mut stream, "200 OK", "<!DOCTYPE html>"),
    }
}

fn server() -> (Url, Receiver<Vec<u8>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("an address").port();
    let (uploads, uploaded) = channel();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let stream = stream.expect("a connection");
            let uploads = uploads.clone();
            thread::spawn(move || serve(stream, uploads));
        }
    });
    let url = Url::parse(&format!("http://127.0.0.1:{port}/")).expect("an address");
    (url, uploaded)
}

fn open(servo_test: &ServoTest, url: Url) -> WebView {
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url)
        .build();
    servo_test.spin(move || !delegate.url_changed.get());
    webview
}

/// Run `script`, which sets `window.outcome` in the end, and return that.
fn outcome_of(servo_test: &ServoTest, webview: &WebView, script: &str) -> JSValue {
    let script = format!("window.outcome = 'waiting'; {BODY} {script}; true");
    let started = evaluate_javascript(servo_test, webview.clone(), script);
    assert_eq!(started, Ok(JSValue::Boolean(true)));
    let start = Instant::now();
    loop {
        let said =
            evaluate_javascript(servo_test, webview.clone(), "window.outcome").expect("an outcome");
        if said != JSValue::String("waiting".into()) {
            return said;
        }
        assert!(start.elapsed() < WAIT, "the page is told nothing");
    }
}

fn upload_to(path: &str, times: usize) {
    let servo_test = ServoTest::new();
    let (url, uploaded) = server();
    let webview = open(&servo_test, url);
    let script = format!(
        "fetch('{path}', {{ method: 'POST', body }})\
         .then(answer => {{ window.outcome = answer.status; }}, \
               error => {{ window.outcome = error.name; }})"
    );
    assert_eq!(
        outcome_of(&servo_test, &webview, &script),
        JSValue::Number(200.)
    );
    let expected: String = (0..NUMBERS).map(|number| format!("{number:07};")).collect();
    for _ in 0..times {
        let got = uploaded.recv_timeout(WAIT).expect("an upload");
        assert_eq!(got.len(), expected.len());
        assert!(got == expected.as_bytes(), "the body is out of order");
    }
}

#[test]
fn test_a_large_body_arrives_whole() {
    upload_to("/upload", 1);
}

#[test]
fn test_a_large_body_is_sent_again_whole_after_a_redirect() {
    upload_to("/redirect", 2);
}

/// A `Blob` that is too large to be collected goes out a piece at a time, and again after a
/// redirect (issue #2877).
#[test]
fn test_a_blob_too_large_to_collect_is_sent_again_whole_after_a_redirect() {
    let servo_test = ServoTest::new();
    let (url, uploaded) = server();
    let webview = open(&servo_test, url);
    // Five times the body of the other tests: 20 MiB.
    let script = "fetch('/redirect', { method: 'POST', body: new Blob(Array(5).fill(body)) })\
         .then(answer => { window.outcome = answer.status; }, \
               error => { window.outcome = error.name; })";
    assert_eq!(
        outcome_of(&servo_test, &webview, script),
        JSValue::Number(200.)
    );
    let once: String = (0..NUMBERS).map(|number| format!("{number:07};")).collect();
    let expected = once.repeat(5);
    for _ in 0..2 {
        let got = uploaded.recv_timeout(WAIT).expect("an upload");
        assert_eq!(got.len(), expected.len());
        assert!(got == expected.as_bytes(), "the body is out of order");
    }
}

/// The server takes none of the body: the page's other requests are answered, and the browser
/// ends.
fn upload_that_is_not_read(path: &str) {
    let servo_test = ServoTest::new();
    let (url, _uploaded) = server();
    let webview = open(&servo_test, url);
    let script = format!(
        "fetch('{path}', {{ method: 'POST', body }}).catch(() => {{}});\
         fetch('/again', {{ method: 'POST', body: 'x' }})\
         .then(answer => {{ window.outcome = answer.status; }}, \
               error => {{ window.outcome = error.name; }})"
    );
    assert_eq!(
        outcome_of(&servo_test, &webview, &script),
        JSValue::Number(200.)
    );
    let start = Instant::now();
    drop(webview);
    drop(servo_test);
    assert!(start.elapsed() < Duration::from_secs(10));
}

#[test]
fn test_a_large_body_whose_server_stops_reading_holds_nothing_up() {
    upload_that_is_not_read("/stops");
}

#[test]
fn test_a_large_body_whose_server_goes_away_holds_nothing_up() {
    upload_that_is_not_read("/goes");
}

#[test]
fn test_a_streamed_body_waits_for_a_slow_server_over_http1() {
    upload_to_a_slow_server(false, false);
}

#[test]
fn test_a_streamed_body_waits_for_a_slow_server_over_http2() {
    upload_to_a_slow_server(false, true);
}

#[test]
fn test_what_the_connection_holds_of_streamed_bodies_counts() {
    uploads_to_a_server_that_reads_nothing();
}

#[test]
fn test_a_tab_with_silent_streamed_bodies_holds_up_no_other_tab() {
    a_silent_tab_holds_up_no_other();
}
