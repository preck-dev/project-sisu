// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Without a descriptor, the bytes of a player cannot be put in shared memory, or the message
//! that takes them cannot copy it. That player gets an error; the others and the media process
//! go on.
//!
//! In a file of its own, with one test: it changes the limit of the whole process.

#![cfg(target_os = "linux")]

mod common;

use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use common::*;
use servo_base::generic_channel::GenericCallback;
use servo_media::Backend;
use servo_media_player::{Player, PlayerEvent, StreamType};
use servo_media_traits::ClientContextId;

type Element = (Arc<Mutex<dyn Player>>, Receiver<PlayerEvent>);

/// An element without a screen: a frame would need descriptors too.
fn element(backend: &dyn Backend) -> Element {
    let (sender, events) = mpsc::channel();
    let callback = GenericCallback::new(move |event| {
        let _ = sender.send(event.unwrap());
    })
    .unwrap();
    let player = backend.create_player(
        &ClientContextId::build(1, 1),
        StreamType::Seekable,
        callback,
        None,
        None,
        Box::new(NoGl),
    );
    (player, events)
}

fn push(element: &Element, byte: u8) {
    element.0.lock().unwrap().push_data(vec![byte; 10]).unwrap();
}

fn wait_for_error(element: &Element) {
    loop {
        let event = element.1.recv_timeout(PATIENCE).expect("an error");
        if matches!(event, PlayerEvent::Error(_)) {
            return;
        }
    }
}

fn has_error(element: &Element) -> bool {
    element
        .1
        .try_iter()
        .any(|event| matches!(event, PlayerEvent::Error(_)))
}

fn limit() -> libc::rlimit {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: a valid place for the answer.
    #[allow(unsafe_code)]
    unsafe {
        assert_eq!(libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit), 0);
    }
    limit
}

fn set_limit(soft: libc::rlim_t) {
    let limit = libc::rlimit {
        rlim_cur: soft,
        ..limit()
    };
    // SAFETY: a valid limit.
    #[allow(unsafe_code)]
    unsafe {
        assert_eq!(libc::setrlimit(libc::RLIMIT_NOFILE, &limit), 0);
    }
}

/// Runs `body` while this process can open `room` more descriptors, and no more.
fn with_room_for(room: usize, body: impl FnOnce()) {
    let before = limit().rlim_cur;
    let highest: i32 = std::fs::read_dir("/proc/self/fd")
        .unwrap()
        .map(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_str()
                .unwrap()
                .parse()
                .unwrap()
        })
        .max()
        .unwrap();
    // The limit is on the numbers, so every gap below the highest one is filled.
    let mut held = Vec::new();
    loop {
        // SAFETY: a copy of standard input, closed below.
        #[allow(unsafe_code)]
        let fd = unsafe { libc::dup(0) };
        assert!(fd >= 0);
        held.push(fd);
        if fd > highest {
            break;
        }
    }
    // The last one is above all others: its number is the first of the room.
    let above = held.pop().unwrap();
    // SAFETY: opened above and used by nobody.
    #[allow(unsafe_code)]
    unsafe {
        libc::close(above);
    }
    set_limit(above as libc::rlim_t + room as libc::rlim_t);
    body();
    set_limit(before);
    for fd in held {
        // SAFETY: opened above and used by nobody.
        #[allow(unsafe_code)]
        unsafe {
            libc::close(fd);
        }
    }
}

#[test]
fn a_player_whose_bytes_cannot_be_shared_gets_an_error_and_the_others_go_on() {
    let (to_media, from_media, world, _refusals, _server) = server();
    let backend = remote(to_media, from_media, patient());
    let not_made = element(&backend);
    let not_made_there = world.player(0);
    let not_copied = element(&backend);
    let not_copied_there = world.player(1);
    let other = element(&backend);
    let other_there = world.player(2);
    for element in [&not_made, &not_copied, &other] {
        push(element, 1);
    }
    for there in [&not_made_there, &not_copied_there, &other_there] {
        until("the first bytes", || {
            there.received.lock().unwrap().len() == 10
        });
    }
    // The media process has answered, and let go of the descriptors of the blocks.
    thread::sleep(Duration::from_millis(500));

    // No room for the region. Nothing is in flight and no more bytes come.
    with_room_for(0, || {
        push(&not_made, 2);
        wait_for_error(&not_made);
    });
    // Room for the region, but none for the copy that the message takes.
    with_room_for(1, || {
        push(&not_copied, 2);
        wait_for_error(&not_copied);
    });

    for there in [&not_made_there, &not_copied_there] {
        until("the stop", || there.asked().contains(&"stop".to_owned()));
        assert_eq!(there.received.lock().unwrap().len(), 10);
    }
    push(&other, 3);
    until("the other player's bytes", || {
        other_there.received.lock().unwrap().len() == 20
    });
    assert!(!has_error(&other));
}
