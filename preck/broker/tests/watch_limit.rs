// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A channel that the router of the first process cannot watch, because the kernel has no watch
//! left, is an error for its owner, and the router goes on (issue #1143).
//!
//! A test program of its own with one test, because the limit is put on the whole process and
//! cannot be taken off again. The kernel's own limit (`fs.epoll.max_user_watches`) belongs to
//! the user and only root can lower it, so a `seccomp` filter gives this process the answer that
//! the kernel gives there: `epoll_ctl` cannot add, `ENOSPC`.

#![cfg(target_os = "linux")]

use std::io;
use std::mem::offset_of;
use std::time::Duration;

use crossbeam_channel::{RecvTimeoutError, unbounded};
use preck_broker::{ProcessRecord, admit_callback};
use servo_config::opts::{self, Opts};

/// Far more than the test needs on a slow machine.
const WAIT: Duration = Duration::from_secs(60);

/// From here on every thread of this process gets `ENOSPC` when it asks to add to an `epoll`.
fn no_more_watches() {
    let load = |offset: usize| libc::sock_filter {
        code: (libc::BPF_LD | libc::BPF_W | libc::BPF_ABS) as u16,
        jt: 0,
        jf: 0,
        k: offset as u32,
    };
    // Go on if the loaded value is `value`, and past `otherwise` instructions if not.
    let only = |value: u32, otherwise: u8| libc::sock_filter {
        code: (libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K) as u16,
        jt: 0,
        jf: otherwise,
        k: value,
    };
    let answer = |value: u32| libc::sock_filter {
        code: (libc::BPF_RET | libc::BPF_K) as u16,
        jt: 0,
        jf: 0,
        k: value,
    };
    // The second argument, the operation: its low half, on a little-endian machine.
    let operation = offset_of!(libc::seccomp_data, args) + size_of::<u64>();
    let mut filter = [
        load(offset_of!(libc::seccomp_data, nr)),
        only(libc::SYS_epoll_ctl as u32, 3),
        load(operation),
        only(libc::EPOLL_CTL_ADD as u32, 1),
        answer(libc::SECCOMP_RET_ERRNO | libc::ENOSPC as u32),
        answer(libc::SECCOMP_RET_ALLOW),
    ];
    let program = libc::sock_fprog {
        len: filter.len() as u16,
        filter: filter.as_mut_ptr(),
    };
    // SAFETY: `program` points at `filter`, which the kernel copies before the call returns.
    unsafe {
        assert_eq!(libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0), 0);
        let installed = libc::syscall(
            libc::SYS_seccomp,
            libc::SECCOMP_SET_MODE_FILTER,
            libc::SECCOMP_FILTER_FLAG_TSYNC,
            &program,
        );
        assert_eq!(installed, 0, "{}", io::Error::last_os_error());
    }
}

#[test]
fn a_channel_that_the_router_cannot_watch_is_an_error_for_its_owner_and_the_router_goes_on() {
    opts::initialize_options(Opts {
        multiprocess: true,
        ..Default::default()
    });
    let record = ProcessRecord::quiet("honest");
    let owner = || {
        let (heard, received) = unbounded();
        let callback = admit_callback(&record, move |message: Result<u32, _>| {
            let _ = heard.send(message.expect("a number"));
        })
        .expect("a callback");
        (callback, received)
    };
    let (kept, kept_received) = owner();
    kept.send(1).expect("sent");
    // The route is in the router's set.
    assert_eq!(kept_received.recv_timeout(WAIT), Ok(1));

    no_more_watches();

    let (refused, refused_received) = owner();
    // The router drops the callback, and with it what the callback holds.
    assert_eq!(
        refused_received.recv_timeout(WAIT),
        Err(RecvTimeoutError::Disconnected)
    );
    assert!(refused.send(2).is_err(), "nobody reads this channel");

    kept.send(3).expect("sent");
    assert_eq!(kept_received.recv_timeout(WAIT), Ok(3));
}
