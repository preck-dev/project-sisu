// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `sendBeacon` and the beacons that wait for a turn (issue #1684): their bodies count towards
//! the 64 KiB as those under way do, and the room comes back when they have ended.

use std::cell::{Cell, RefCell};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use servo::{JSValue, Preferences, WebViewBuilder};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};

tests![test_beacons_that_wait_for_a_turn_count_towards_the_limit];

const WAIT: Duration = Duration::from_secs(20);

/// Answers one request. One for `/held` gets no answer. The length of a beacon's body is told
/// to `beacons` when all of it has come.
fn serve(mut stream: TcpStream, beacons: Sender<usize>) {
    let mut request = Vec::new();
    let mut buffer = [0; 4096];
    let head = loop {
        if let Some(end) = request.windows(4).position(|part| part == b"\r\n\r\n") {
            break end + 4;
        }
        match stream.read(&mut buffer) {
            Ok(read) if read > 0 => request.extend_from_slice(&buffer[..read]),
            _ => return,
        }
    };
    let head_text = String::from_utf8_lossy(&request[..head]).to_ascii_lowercase();
    if head_text.starts_with("get /held ") {
        while matches!(stream.read(&mut buffer), Ok(read) if read > 0) {}
        return;
    }
    if head_text.starts_with("post ") {
        let length: usize = head_text
            .lines()
            .find_map(|line| line.strip_prefix("content-length:"))
            .and_then(|length| length.trim().parse().ok())
            .unwrap_or_default();
        while request.len() < head + length {
            match stream.read(&mut buffer) {
                Ok(read) if read > 0 => request.extend_from_slice(&buffer[..read]),
                _ => return,
            }
        }
        let _ = beacons.send(length);
    }
    let _ = stream.write_all(
        b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 15\r\n\
          Connection: close\r\n\r\n<!DOCTYPE html>",
    );
}

fn server() -> (Url, Receiver<usize>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("an address").port();
    let (beacons, arrived) = channel();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let beacons = beacons.clone();
            thread::spawn(move || serve(stream, beacons));
        }
    });
    let url = Url::parse(&format!("http://127.0.0.1:{port}/")).expect("an address");
    (url, arrived)
}

fn test_beacons_that_wait_for_a_turn_count_towards_the_limit() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        opts.hard_fail = false;
        let mut preferences = Preferences::default();
        // As `ServoTest` sets it: everything here is on this machine.
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    let (url, arrived) = server();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url)
        .build();
    servo_test.spin(move || !delegate.url_changed.get());

    // More requests without an answer than a content process has under way at once, so that
    // the beacons wait. 40 KiB, then as much again, then up to 64 KiB, then one byte more.
    let script = r#"
        window.held = new AbortController();
        for (let i = 0; i < 101; i++) {
            fetch("/held", { signal: held.signal }).catch(() => {});
        }
        [40960, 40960, 24576, 1]
            .map(length => navigator.sendBeacon("/beacon", "x".repeat(length)))
            .join()
    "#;
    let said = evaluate_javascript(&servo_test, webview.clone(), script);
    assert_eq!(said, Ok(JSValue::String("true,false,true,false".into())));

    // The held requests go, so the two beacons that were taken get their turns.
    let done = evaluate_javascript(&servo_test, webview.clone(), "held.abort(); true");
    assert_eq!(done, Ok(JSValue::Boolean(true)));
    let lengths = RefCell::new(Vec::new());
    let start = Instant::now();
    servo_test.spin(|| {
        lengths.borrow_mut().extend(arrived.try_iter());
        lengths.borrow().len() < 2 && start.elapsed() < WAIT
    });
    let mut lengths = lengths.into_inner();
    lengths.sort();
    assert_eq!(lengths, [24576, 40960]);

    // When they have ended, all the room is there again.
    let start = Instant::now();
    loop {
        let said = evaluate_javascript(
            &servo_test,
            webview.clone(),
            r#"navigator.sendBeacon("/beacon", "x".repeat(65536))"#,
        );
        if said == Ok(JSValue::Boolean(true)) {
            break;
        }
        assert!(
            start.elapsed() < WAIT,
            "the room did not come back: {said:?}"
        );
        thread::sleep(Duration::from_millis(50));
    }
    let start = Instant::now();
    let last = Cell::new(None);
    servo_test.spin(|| {
        last.set(last.get().or_else(|| arrived.try_recv().ok()));
        last.get().is_none() && start.elapsed() < WAIT
    });
    assert_eq!(last.get(), Some(65536));
}
