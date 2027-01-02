// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Issue #2924, from a page: many WebSockets that are opened and ended, and that the page keeps,
//! and WebSockets of workers that are ended. With several processes the first process counts those
//! of each page's process, so that a count that is not given back shows as a WebSocket that is
//! refused.

use std::net::TcpListener;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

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
];

/// How many WebSockets one process has at once (`MOST_WEBSOCKETS` of `preck-broker`).
const MOST: usize = 32;

/// A server that closes at once what asks for `/closes`, and holds every other WebSocket. It
/// says when a connection has gone.
fn server() -> (u16, Receiver<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (gone, went) = channel();
    thread::spawn(move || {
        for connection in listener.incoming() {
            let Ok(connection) = connection else { return };
            let gone = gone.clone();
            thread::spawn(move || {
                let mut closes = false;
                let check = |request: &tungstenite::handshake::server::Request, response| {
                    closes = request.uri().path() == "/closes";
                    Ok(response)
                };
                let Ok(mut socket) = tungstenite::accept_hdr(connection, check) else {
                    return;
                };
                if closes {
                    let _ = socket.close(None);
                }
                while socket.read().is_ok() {}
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

/// Runs `script` in a page until it has said how it went, which must be `done`.
fn run_page(multiprocess: bool, script: String) -> ServoTest {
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
            .url(Url::parse("data:text/html,sockets").unwrap())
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
    run_page(multiprocess, script);
}

fn end_many_workers(multiprocess: bool) {
    let (port, went) = server();
    let script = WORKERS_SCRIPT
        .replace("${PORT}", &port.to_string())
        .replace("MOST", &MOST.to_string());
    let servo_test = run_page(multiprocess, script);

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
