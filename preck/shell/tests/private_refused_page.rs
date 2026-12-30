// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of a private window that is refused (issue #2444): with no file descriptor left
//! when the last private page goes, the engine cannot make the next private session, refuses the
//! private page that is opened then, and the window shows its page that says so. The test lowers
//! the limit of its own program, which is the first process, so it is one test.

#![cfg(target_os = "linux")]

#[path = "support/processes.rs"]
mod processes;

use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::os::fd::AsRawFd;
use std::thread;
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use preck_shell::engine::Engine;
use preck_shell::notice::{self, Which};
use preck_shell::window_kind::WindowKind;
use url::Url;

/// Takes no descriptor of its own: the table of this program may be full.
fn answer(stream: TcpStream) {
    let mut reader = BufReader::new(&stream);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
    }
    let body = "<!doctype html><title>ready</title>";
    let _ = write!(
        &stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
}

fn limit() -> libc::rlimit {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes a `rlimit` into the pointer, which is valid for the call.
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) },
        0
    );
    limit
}

fn set_soft_limit(soft: u64) {
    let new = libc::rlimit {
        rlim_cur: soft,
        ..limit()
    };
    // SAFETY: `setrlimit` reads a `rlimit` from the pointer, which is valid for the call.
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &new) }, 0);
}

/// The descriptor table of this program, full but for `room` numbers, until it is dropped.
struct FullTable {
    _held: Vec<File>,
    before: u64,
}

impl FullTable {
    fn but_for(room: u64) -> Self {
        let before = limit().rlim_cur;
        // Well above what is open (see the engine's `descriptor_table_full.rs`).
        let highest = 2000.min(before - 100);
        let mut held = Vec::new();
        loop {
            let file = File::open("/dev/null").expect("/dev/null");
            if file.as_raw_fd() as u64 > highest {
                break;
            }
            held.push(file);
        }
        set_soft_limit(highest + 1 + room);
        Self {
            _held: held,
            before,
        }
    }
}

impl Drop for FullTable {
    fn drop(&mut self) {
        set_soft_limit(self.before);
    }
}

fn spin(engine: &Engine, time: Duration) {
    let started = Instant::now();
    while started.elapsed() < time {
        engine.spin();
        thread::sleep(Duration::from_millis(5));
    }
}

fn wait_until_loaded(engine: &Engine, index: usize) {
    let started = Instant::now();
    while !engine
        .page_of(index)
        .is_some_and(|page| page.loaded && page.title.as_deref() == Some("ready"))
    {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "page {index} did not load: {:?}",
            engine.page_of(index)
        );
        engine.spin();
        thread::sleep(Duration::from_millis(5));
    }
}

/// Which page of its own the window shows in the place of the page with this number.
fn own_page(engine: &Engine, index: usize) -> Option<notice::Screen> {
    let page = engine.page_of(index).expect("the page is there");
    notice::State::default().screen(&page)
}

#[test]
fn a_refused_private_page_is_shown_as_the_page_that_says_so() {
    processes::as_asked();
    // In one process a private session needs no file descriptor and is never refused, so the
    // pages of this test are in content processes also when that is not asked for.
    if !processes::asked() {
        preck_shell::engine::run_pages_in_content_processes(Some(
            env!("CARGO_BIN_EXE_preck-shell").into(),
        ));
    }

    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
    let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            thread::spawn(move || answer(stream));
        }
    });
    let mut engine = Engine::new(|| {}, PhysicalSize::new(800, 600), 1.0, url.clone())
        .expect("the engine starts");
    wait_until_loaded(&engine, 0);
    engine.set_window_kind(WindowKind::Private);

    let mut refused = false;
    // Every room up to where the session has all its channels.
    for room in 0..=24 {
        let private = engine.open_tab(url.clone());
        wait_until_loaded(&engine, private);

        let full = FullTable::but_for(room);
        assert!(engine.close_tab(private, 0));
        spin(&engine, Duration::from_millis(100));
        // The closed page has given its descriptors back: fill the table again.
        drop(full);
        let full = FullTable::but_for(room);
        let next = engine.open_tab(url.clone());
        spin(&engine, Duration::from_millis(200));
        drop(full);
        spin(&engine, Duration::from_millis(100));

        if let Some(screen) = own_page(&engine, next) &&
            screen.which == Which::NoPrivateSession
        {
            assert_eq!(
                screen.title(),
                Some("The private window could not be opened")
            );
            assert!(screen.buttons.is_empty());
            refused = true;
        }
        assert!(engine.close_tab(next, 0));
        if refused {
            break;
        }
    }
    assert!(refused, "no private page was refused");

    // With room again the next private page tries again, and loads.
    let private = engine.open_tab(url);
    wait_until_loaded(&engine, private);
    assert!(own_page(&engine, private).is_none());
}
