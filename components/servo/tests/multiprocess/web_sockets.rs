// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Issues #2924 and #2949, from a page: many WebSockets that are opened and ended, and that the page keeps,
//! and WebSockets of workers that are ended. With several processes the first process counts those
//! of each page's process, so that a count that is not given back shows as a WebSocket that is
//! refused.
//!
//! Also: a server that never answers the page's closing is left after a time, and a connection
//! whose task panics still gives the page its last event.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use net::test_util::WEBSOCKET_PANIC_WORDS;
use servo::{JSValue, Preferences, WebView, WebViewBuilder};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};
use crate::{page_limit, spin_for_at_most};

tests![
    test_ended_websockets_are_not_counted_in_one_process,
    test_ended_websockets_are_not_counted_in_several_processes,
    test_websockets_of_ended_workers_are_not_counted_in_one_process,
    test_websockets_of_ended_workers_are_not_counted_in_several_processes,
    test_unanswered_closing_of_a_page_ends_in_one_process,
    test_unanswered_closing_of_a_page_ends_in_several_processes,
    test_unanswered_closing_of_a_worker_ends_in_one_process,
    test_unanswered_closing_of_a_worker_ends_in_several_processes,
    test_unanswered_closing_of_a_left_document_ends_in_one_process,
    test_unanswered_closing_of_a_left_document_ends_in_several_processes,
    test_panicked_websockets_of_a_page_end_in_one_process,
    test_panicked_websockets_of_a_page_end_in_several_processes,
    test_panicked_websockets_of_a_worker_end_in_one_process,
    test_panicked_websockets_of_a_worker_end_in_several_processes,
];

/// How many WebSockets one process has at once (`MOST_WEBSOCKETS` of `preck-broker`).
const MOST: usize = 32;

/// A server that closes at once what asks for `/closes`, and holds every other WebSocket. Those
/// of `/silent` it never answers again, and those of `/deaf` it does not even read. It says when a
/// connection has gone.
fn server() -> (u16, Receiver<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (gone, went) = channel();
    thread::spawn(move || {
        for connection in listener.incoming() {
            let Ok(connection) = connection else { return };
            let gone = gone.clone();
            thread::spawn(move || {
                let mut path = String::new();
                let check = |request: &tungstenite::handshake::server::Request, response| {
                    path = request.uri().path().to_owned();
                    Ok(response)
                };
                let Ok(mut socket) = tungstenite::accept_hdr(connection, check) else {
                    return;
                };
                if path == "/closes" {
                    let _ = socket.close(None);
                }
                match path.as_str() {
                    "/deaf" => loop {
                        thread::park();
                    },
                    // Beside the WebSocket, which would answer what it reads.
                    "/silent" => {
                        let mut bytes = [0; 4096];
                        while matches!(socket.get_mut().read(&mut bytes), Ok(1..)) {}
                    },
                    _ => while socket.read().is_ok() {},
                }
                let _ = gone.send(());
            });
        }
    });
    (port, went)
}

/// The page keeps every WebSocket that it made, so that none is collected.
const SCRIPT: &str = "
window.kept = [];
window.socket = (path) => {
  const socket = new WebSocket(`ws://127.0.0.1:${PORT}/${path}`);
  kept.push(socket);
  return socket;
};
const closed = (socket) => new Promise(done => socket.onclose = done);
const opened = (socket) => new Promise(done => {
  socket.onopen = () => done(true);
  socket.onclose = () => done(false);
});
window.outcome = 'waiting';
(async () => {
  // Ended by the server, by the page, and by the page before the server has answered.
  for (let n = 0; n <= MOST; n++) {
    const by_server = socket('closes');
    if (!await opened(by_server)) return `server ends, ${n}: refused`;
    if (by_server.readyState !== WebSocket.CLOSED) await closed(by_server);

    const by_page = socket('stays');
    if (!await opened(by_page)) return `page ends, ${n}: refused`;
    by_page.close();
    await closed(by_page);

    const early = socket('stays');
    early.close();
    await closed(early);
  }
  // As many at once as a process may have, twice.
  for (const round of [1, 2]) {
    const all = [];
    while (all.length < MOST) {
      const one = socket('stays');
      // The first process may still be hearing that the last one of the round before has gone.
      if (await opened(one)) all.push(one);
      else await new Promise(done => setTimeout(done, 20));
    }
    const one_more = socket('stays');
    if (await opened(one_more) !== ONE_MORE) return `round ${round}: one more, not ${ONE_MORE}`;
    one_more.close();
    const ends = all.map(closed);
    all.forEach(each => each.close());
    await Promise.all(ends);
  }
  return 'done';
})().then(said => outcome = said);
true";

/// One worker after another opens a WebSocket and is ended while it is open, more of them than a
/// process may have at once.
const WORKERS_SCRIPT: &str = "
window.outcome = 'waiting';
(async () => {
  const code = `const socket = new WebSocket('ws://127.0.0.1:${PORT}/stays');
    socket.onopen = () => postMessage(true);
    socket.onclose = () => postMessage(false);`;
  for (let n = 0; n <= MOST; n++) {
    const worker = new Worker('data:text/javascript,' + encodeURIComponent(code));
    const opened = await new Promise(done => {
      worker.onmessage = event => done(event.data);
      worker.onerror = () => done(false);
    });
    worker.terminate();
    if (!opened) return `worker ${n}: refused`;
    // The first process hears a little later that the WebSocket has gone.
    await new Promise(done => setTimeout(done, 50));
  }
  return 'done';
})().then(said => outcome = said);
true";

/// Closes on a server that answers nothing, as many at once as a process may have, and one that
/// still has much to send to a server that reads nothing. Each must end as failed, and give its
/// place back.
const UNANSWERED: &str = "
  const all = [];
  while (all.length < MOST) {
    const one = socket(all.length ? 'silent' : 'deaf');
    if (!await opened(one)) return `refused at ${all.length}`;
    all.push(one);
  }
  // More than the buffers between the two ends take, so that the writing stops.
  all[0].send(new Uint8Array(32 * 1024 * 1024));
  const ends = all.map(ended);
  all.forEach(each => each.close());
  if (all.some(each => each.readyState !== WebSocket.CLOSING)) return 'not closing';
  for (const end of await Promise.all(ends)) {
    if (end !== 'error,close 1006 false') return `ended with ${end}`;
  }
  if (!await opened(socket('stays'))) return 'refused after the ends';
  return 'done';
";

/// More WebSockets than a process may have, each of whose tasks panics: half of them when the
/// connection is open, half before.
const PANICKED: &str = "
  for (let n = 0; n <= MOST; n++) {
    const open = socket('stays');
    if (!await opened(open)) return `open, ${n}: refused`;
    let end = ended(open);
    open.send('PANIC');
    if (await end !== 'error,close 1006 false') return `open, ${n}: ${await end}`;

    end = await ended(socket('stays', ['PANIC']));
    if (end !== 'error,close 1006 false') return `connecting, ${n}: ${end}`;
  }
  // A place that was not given back would show now.
  const all = [];
  while (all.length < MOST) {
    const one = socket('stays');
    if (await opened(one)) all.push(one);
    else await new Promise(done => setTimeout(done, 20));
  }
  return 'done';
";

/// What `UNANSWERED` and `PANICKED` use, in a page or a worker.
const HELPERS: &str = "
const kept = [];
const socket = (path, protocols = []) => {
  const one = new WebSocket(`ws://127.0.0.1:${PORT}/${path}`, protocols);
  kept.push(one);
  return one;
};
const opened = (one) => new Promise(done => {
  one.onopen = () => done(true);
  one.onclose = () => done(false);
});
const ended = (one) => new Promise(done => {
  const heard = [];
  one.onerror = () => heard.push('error');
  one.onclose = event => done([...heard, `close ${event.code} ${event.wasClean}`].join());
});
";

/// Runs `body`, the body of an async function that says how it went, in a page or in a worker of
/// the page.
fn run_ending(multiprocess: bool, in_worker: bool, body: &str) {
    let code = format!("{HELPERS}(async () => {{{body}}})()")
        .replace("${PORT}", &server().0.to_string())
        .replace("PANIC", WEBSOCKET_PANIC_WORDS)
        .replace("MOST", &MOST.to_string());
    let script = if in_worker {
        let code = format!("{code}.then(said => postMessage(said));");
        format!(
            "window.outcome = 'waiting';
             window.worker = new Worker('data:text/javascript,' + encodeURIComponent({code:?}));
             worker.onmessage = event => outcome = event.data;
             worker.onerror = () => outcome = 'the worker failed';
             true"
        )
    } else {
        format!("window.outcome = 'waiting';\n{code}.then(said => outcome = said);\ntrue")
    };
    run_page(multiprocess, data_page(), script);
}

fn data_page() -> Url {
    Url::parse("data:text/html,sockets").unwrap()
}

/// A frame whose document is left while its WebSocket is open: the closing that this starts is not
/// answered, and the connection goes all the same. It goes with the document, before the time
/// limit: this test holds also without one.
fn leave_a_document(multiprocess: bool) {
    let (port, went) = server();
    let script = "
        window.outcome = 'waiting';
        const frame = document.createElement('iframe');
        onmessage = () => {
          frame.onload = () => outcome = 'done';
          frame.srcdoc = '<p>left</p>';
        };
        frame.srcdoc = `<script>
          const socket = new WebSocket('ws://127.0.0.1:${PORT}/silent');
          socket.onopen = () => parent.postMessage('open', '*');
        </script>`;
        document.body.append(frame);
        true"
        .replace("${PORT}", &port.to_string());
    // A page with an origin, not a `data:` page: its frame shares its event loop, which stays when
    // the frame's document is left.
    let servo_test = run_page(multiprocess, http_page(), script);

    let limit = page_limit(Duration::from_secs(10));
    let start = Instant::now();
    let mut gone = false;
    while !gone && start.elapsed() < limit {
        spin_for_at_most(&servo_test, Duration::from_millis(100), || true);
        gone = went.try_recv().is_ok();
    }
    assert!(gone, "the connection of the left document has not gone");
}

/// A page from a server of its own. `net::test_util::make_server` would start the runtime of
/// `net` before Servo does, which Servo does not allow.
fn http_page() -> Url {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for connection in listener.incoming() {
            let Ok(mut connection) = connection else {
                return;
            };
            thread::spawn(move || {
                // All of the request is read, so that the end of the connection is no reset.
                let mut request = Vec::new();
                let mut bytes = [0; 4096];
                while !request.windows(4).any(|end| end == b"\r\n\r\n") {
                    match connection.read(&mut bytes) {
                        Ok(read @ 1..) => request.extend_from_slice(&bytes[..read]),
                        _ => return,
                    }
                }
                let _ = connection.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 7\r\n\
                      Connection: close\r\n\r\nsockets",
                );
            });
        }
    });
    Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap()
}

/// Runs `script` in the page at `page` until it has said how it went, which must be `done`.
fn run_page(multiprocess: bool, page: Url, script: String) -> ServoTest {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.network_websocket_closing_timeout = 2;
        builder.opts(opts).preferences(preferences)
    });
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview: WebView =
        WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(page)
            .build();
    servo_test.spin(move || !delegate.url_changed.get());

    assert_eq!(
        evaluate_javascript(&servo_test, webview.clone(), script),
        Ok(JSValue::Boolean(true))
    );
    let outcome = || evaluate_javascript(&servo_test, webview.clone(), "outcome");
    let waiting = Ok(JSValue::String("waiting".into()));
    let limit = page_limit(Duration::from_secs(15));
    let start = Instant::now();
    while outcome() == waiting && start.elapsed() < limit {
        spin_for_at_most(&servo_test, Duration::from_millis(100), || true);
    }
    assert_eq!(outcome(), Ok(JSValue::String("done".into())));
    servo_test
}

fn open_and_end_many(multiprocess: bool) {
    // One process has no such bound: there is no first process that counts for another.
    let script = SCRIPT
        .replace("${PORT}", &server().0.to_string())
        .replace("ONE_MORE", &(!multiprocess).to_string())
        .replace("MOST", &MOST.to_string());
    run_page(multiprocess, data_page(), script);
}

fn end_many_workers(multiprocess: bool) {
    let (port, went) = server();
    let script = WORKERS_SCRIPT
        .replace("${PORT}", &port.to_string())
        .replace("MOST", &MOST.to_string());
    let servo_test = run_page(multiprocess, data_page(), script);

    let limit = page_limit(Duration::from_secs(5));
    let start = Instant::now();
    let mut gone = 0;
    while gone <= MOST && start.elapsed() < limit {
        spin_for_at_most(&servo_test, Duration::from_millis(100), || true);
        gone += went.try_iter().count();
    }
    assert_eq!(gone, MOST + 1, "connections that have gone");
}

fn test_ended_websockets_are_not_counted_in_one_process() {
    open_and_end_many(false);
}

fn test_ended_websockets_are_not_counted_in_several_processes() {
    open_and_end_many(true);
}

fn test_websockets_of_ended_workers_are_not_counted_in_one_process() {
    end_many_workers(false);
}

fn test_websockets_of_ended_workers_are_not_counted_in_several_processes() {
    end_many_workers(true);
}

fn test_unanswered_closing_of_a_page_ends_in_one_process() {
    run_ending(false, false, UNANSWERED);
}

fn test_unanswered_closing_of_a_page_ends_in_several_processes() {
    run_ending(true, false, UNANSWERED);
}

fn test_unanswered_closing_of_a_worker_ends_in_one_process() {
    run_ending(false, true, UNANSWERED);
}

fn test_unanswered_closing_of_a_worker_ends_in_several_processes() {
    run_ending(true, true, UNANSWERED);
}

fn test_panicked_websockets_of_a_page_end_in_one_process() {
    run_ending(false, false, PANICKED);
}

fn test_panicked_websockets_of_a_page_end_in_several_processes() {
    run_ending(true, false, PANICKED);
}

fn test_panicked_websockets_of_a_worker_end_in_one_process() {
    run_ending(false, true, PANICKED);
}

fn test_panicked_websockets_of_a_worker_end_in_several_processes() {
    run_ending(true, true, PANICKED);
}

fn test_unanswered_closing_of_a_left_document_ends_in_one_process() {
    leave_a_document(false);
}

fn test_unanswered_closing_of_a_left_document_ends_in_several_processes() {
    leave_a_document(true);
}
