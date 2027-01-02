// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Issue #2927, from a page: many requests with a body that are started and ended. With several
//! processes the first process counts what the way of a body's pieces holds of each process, so
//! that one that is not given back shows as a later request that is refused.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

use servo::{JSValue, Preferences, WebView, WebViewBuilder};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};
use crate::{page_limit, spin_for_at_most};

tests![
    test_ended_request_bodies_are_not_counted_in_one_process,
    test_ended_request_bodies_are_not_counted_in_several_processes,
];

/// More than one process has senders that the first process answers into, at any time.
const MANY: usize = 900;

const PAGE: &str = "<!doctype html><title>bodies</title>";

fn find(bytes: &[u8], part: &[u8]) -> Option<usize> {
    bytes.windows(part.len()).position(|window| window == part)
}

/// Serves [`PAGE`]. `/cut` closes the connection while the request's body is still to come,
/// `/moved` sends the request on to `/echo`, which answers with the body's bytes as it got them.
fn serve(mut connection: TcpStream) {
    let mut request = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        let Ok(length @ 1..) = connection.read(&mut buffer) else {
            return;
        };
        request.extend_from_slice(&buffer[..length]);
        let Some(head_end) = find(&request, b"\r\n\r\n") else {
            continue;
        };
        if request.starts_with(b"POST /cut") {
            return;
        }
        let head = String::from_utf8_lossy(&request[..head_end]).to_ascii_lowercase();
        let body = &request[head_end + 4..];
        let whole = match head
            .lines()
            .find_map(|line| line.strip_prefix("content-length:"))
        {
            Some(length) => body.len() >= length.trim().parse().unwrap_or(0),
            None if head.contains("chunked") => body.ends_with(b"0\r\n\r\n"),
            None => true,
        };
        if whole {
            break;
        }
    }
    let (status, headers, body) = if request.starts_with(b"POST /moved") {
        ("307 Temporary Redirect", "Location: /echo\r\n", Vec::new())
    } else if request.starts_with(b"POST /echo") {
        let head_end = find(&request, b"\r\n\r\n").unwrap();
        ("200 OK", "", request[head_end + 4..].to_vec())
    } else {
        (
            "200 OK",
            "Content-Type: text/html\r\n",
            PAGE.as_bytes().to_vec(),
        )
    };
    let head = format!(
        "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = connection.write_all(head.as_bytes());
    let _ = connection.write_all(&body);
}

fn server() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for connection in listener.incoming() {
            let Ok(connection) = connection else { return };
            thread::spawn(move || serve(connection));
        }
    });
    port
}

const SCRIPT: &str = r#"
// A stream that gives one piece and then nothing more, ever.
const unending = () => {
  let given = false;
  return new ReadableStream({
    pull(controller) {
      if (given) return new Promise(() => {});
      given = true;
      controller.enqueue(new Uint8Array(10));
    }
  });
};
const streamed = (text) => new ReadableStream({
  start(controller) {
    controller.enqueue(new TextEncoder().encode(text));
    controller.close();
  }
});
const post = (path, body, signal) =>
  fetch(path, { method: 'POST', body, signal, duplex: 'half' });
const ends = async (n) => {
  // Cut off by the server, while the page still waits for its own stream.
  await post('/cut', unending()).then(
    () => { throw `cut off, ${n}: answered`; }, () => {});
  if (n % 20) return;
  // Ended by the page.
  const abort = new AbortController();
  const aborted = post('/echo', unending(), abort.signal);
  setTimeout(() => abort.abort(), 20);
  await aborted.then(() => { throw `aborted, ${n}: answered`; }, () => {});
  // Answered: a streamed body, one with a source, and one that a redirect asks for again.
  for (const [path, body, sent] of [
    ['/echo', streamed('streamed'), 'streamed'],
    ['/echo', new Blob(['blob']), 'blob'],
    ['/moved', new Blob(['moved']), 'moved'],
  ]) {
    const answer = await post(path, body).then(
      response => response.text(), error => `${error}`);
    if (!answer.includes(sent)) throw `${path}, ${n}: ${answer}`;
  }
};
window.outcome = 'waiting';
(async () => {
  for (let n = 0; n < MANY; n += 10) {
    await Promise.all(Array.from({ length: 10 }, (_, i) => ends(n + i)));
  }
  await ends(0);
  return 'done';
})().then(said => outcome = said, error => outcome = `${error}`);
true
"#;

fn start_and_end_many(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview: WebView =
        WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(Url::parse(&format!("http://127.0.0.1:{}/", server())).unwrap())
            .build();
    servo_test.spin(move || !delegate.url_changed.get());
    let title = || evaluate_javascript(&servo_test, webview.clone(), "document.title");
    let limit = page_limit(Duration::from_secs(15));
    let start = Instant::now();
    while title() != Ok(JSValue::String("bodies".into())) && start.elapsed() < limit {
        spin_for_at_most(&servo_test, Duration::from_millis(50), || true);
    }

    let script = SCRIPT.replace("MANY", &MANY.to_string());
    assert_eq!(
        evaluate_javascript(&servo_test, webview.clone(), script),
        Ok(JSValue::Boolean(true))
    );
    let outcome = || evaluate_javascript(&servo_test, webview.clone(), "outcome");
    let waiting = Ok(JSValue::String("waiting".into()));
    let limit = Duration::from_secs(100);
    let start = Instant::now();
    while outcome() == waiting && start.elapsed() < limit {
        spin_for_at_most(&servo_test, Duration::from_millis(100), || true);
    }
    assert_eq!(outcome(), Ok(JSValue::String("done".into())));
}

fn test_ended_request_bodies_are_not_counted_in_one_process() {
    start_and_end_many(false);
}

fn test_ended_request_bodies_are_not_counted_in_several_processes() {
    start_and_end_many(true);
}
