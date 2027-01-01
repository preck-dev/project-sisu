// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of a content process that cannot be started (issue #2584): the engine is given
//! a program for its content processes that is not there. The site is asked for nothing, and the
//! window has the page that says why and what can be done. It needs no display.
//!
//! One test only: the engine is told its program once in a process.

#![cfg(any(target_os = "linux", target_os = "windows"))]

use std::net::TcpListener;
use std::thread;
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use preck_shell::engine::{Engine, run_pages_in_content_processes};
use preck_shell::notice::{self, Which};
use url::Url;

/// Turns the engine until `done`, for at most a minute.
fn turn_until(engine: &Engine, what: &str, done: impl Fn(&Engine) -> bool) {
    let start = Instant::now();
    while !done(engine) {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "{what}: {:?}",
            engine.page()
        );
        engine.spin();
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn where_no_content_process_can_be_started_the_window_says_so_and_what_to_do() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    listener.set_nonblocking(true).expect("no waiting");
    let address = |path: &str| {
        let port = listener.local_addr().expect("a port").port();
        Url::parse(&format!("http://127.0.0.1:{port}/{path}")).expect("an address")
    };

    let folder = tempfile::tempdir().expect("a temporary folder");
    run_pages_in_content_processes(Some(folder.path().join("no-such-program")));
    let mut engine = Engine::new(|| {}, PhysicalSize::new(400, 300), 1.0, address("first"))
        .expect("the engine starts");

    let state = notice::State::default();
    let which = |engine: &Engine| state.screen(&engine.page()).map(|screen| screen.which);
    turn_until(&engine, "the first page", |engine| which(engine).is_some());
    assert_eq!(which(&engine), Some(Which::NoProcess));

    // A new tab gets the same page.
    let tab = engine.open_tab(address("second"));
    engine.select_tab(tab);
    turn_until(&engine, "a new tab", |engine| which(engine).is_some());
    assert_eq!(which(&engine), Some(Which::NoProcess));

    // No page was run in this process instead: the site was asked for nothing.
    assert_eq!(
        listener.accept().err().map(|error| error.kind()),
        Some(std::io::ErrorKind::WouldBlock),
        "the site was asked for a page"
    );
}
