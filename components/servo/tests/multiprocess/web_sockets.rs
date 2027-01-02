// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Issue #2924, from a page: many WebSockets that are opened and ended, and that the page keeps.
//! With several processes the first process counts those of each page's process, so that a count
//! that is not given back shows as a WebSocket that is refused.

use std::net::TcpListener;
use std::rc::Rc;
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
];

/// How many WebSockets one process has at once (`MOST_WEBSOCKETS` of `preck-broker`).
const MOST: usize = 32;

/// A server that closes at once what asks for `/closes`, and holds every other WebSocket.
fn server() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for connection in listener.incoming() {
            let Ok(connection) = connection else { return };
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
            });
        }
    });
    port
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

fn open_and_end_many(multiprocess: bool) {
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

    // One process has no such bound: there is no first process that counts for another.
    let script = SCRIPT
        .replace("${PORT}", &server().to_string())
        .replace("ONE_MORE", &(!multiprocess).to_string())
        .replace("MOST", &MOST.to_string());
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
}

fn test_ended_websockets_are_not_counted_in_one_process() {
    open_and_end_many(false);
}

fn test_ended_websockets_are_not_counted_in_several_processes() {
    open_and_end_many(true);
}
