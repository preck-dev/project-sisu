// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of `--sandbox` on a system that offers neither a user namespace nor Landlock:
//! the test takes both away from itself with a system call filter, which the content processes
//! inherit, and starts the engine as `preck-shell --sandbox` does. No content process starts,
//! the site is asked for nothing, and the window has the page that says why. It needs no
//! display. Linux only: the filter and the two kernel rules are Linux's.
//!
//! One test only: the filter is set on the test's thread before the engine starts, so that the
//! engine's threads and the processes they start have it.

#![cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]

use std::collections::BTreeMap;
use std::net::TcpListener;
use std::thread;
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use preck_shell::engine::{Engine, lock_down_content_processes, run_pages_in_content_processes};
use preck_shell::notice::{self, Which};
use seccompiler::{BpfProgram, SeccompAction, SeccompFilter, apply_filter};
use url::Url;

/// Has the system call `call` fail with `error` from now on, for this thread and all that it
/// starts, as on a kernel or a system that does not offer it.
fn refuse(call: libc::c_long, error: libc::c_int) {
    let filter = SeccompFilter::new(
        BTreeMap::from([(call, Vec::new())]),
        SeccompAction::Allow,
        SeccompAction::Errno(error as u32),
        std::env::consts::ARCH.try_into().expect("a known system"),
    )
    .expect("a filter");
    let program: BpfProgram = filter.try_into().expect("a program of the filter");
    apply_filter(&program).expect("the filter is set");
}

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
fn without_a_user_namespace_and_landlock_no_page_is_shown_and_the_window_says_why() {
    // What a system says that has user namespaces turned off, and a kernel without Landlock.
    refuse(libc::SYS_unshare, libc::EPERM);
    refuse(libc::SYS_landlock_create_ruleset, libc::ENOSYS);

    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    listener.set_nonblocking(true).expect("no waiting");
    let address = |path: &str| {
        let port = listener.local_addr().expect("a port").port();
        Url::parse(&format!("http://127.0.0.1:{port}/{path}")).expect("an address")
    };

    run_pages_in_content_processes(Some(env!("CARGO_BIN_EXE_preck-shell").into()));
    lock_down_content_processes();
    let mut engine = Engine::new(|| {}, PhysicalSize::new(400, 300), 1.0, address("first"))
        .expect("the engine starts");

    let state = notice::State::default();
    let which = |engine: &Engine| state.screen(&engine.page()).map(|screen| screen.which);
    turn_until(&engine, "the first page", |engine| {
        which(engine) == Some(Which::NoLockdown)
    });

    // Another address and another tab get the same page, not an empty one.
    engine.load(address("second"));
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(2) {
        engine.spin();
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(which(&engine), Some(Which::NoLockdown));
    let tab = engine.open_tab(address("third"));
    engine.select_tab(tab);
    turn_until(&engine, "a new tab", |engine| {
        which(engine) == Some(Which::NoLockdown)
    });

    // Nothing was asked of the site: no process was there to show a page.
    assert_eq!(
        listener.accept().err().map(|error| error.kind()),
        Some(std::io::ErrorKind::WouldBlock),
        "the site was asked for a page"
    );
}
