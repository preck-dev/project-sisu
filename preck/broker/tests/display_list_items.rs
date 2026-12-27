// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How much of a display list's items the first process takes from shared memory (issue #1285).

use paint_api::{MOST_SHARED_ITEMS_BYTES, SerializableDisplayListPayload};
use servo_base::generic_channel;
use servo_config::opts::{self, Opts};

/// The length of the items that arrive when `length` bytes are sent, or `None` if the message
/// cannot be read.
fn arriving(length: usize) -> Option<usize> {
    let (sender, receiver) = generic_channel::channel().expect("a channel");
    sender
        .send(SerializableDisplayListPayload {
            items_data: vec![0; length],
            spatial_tree: Vec::new(),
        })
        .expect("sending");
    let received: Result<SerializableDisplayListPayload, _> = receiver.recv();
    received.ok().map(|payload| payload.items_data.len())
}

#[test]
fn items_beyond_the_bound_are_not_taken_from_shared_memory() {
    // Only between processes are the items in shared memory.
    opts::initialize_options(Opts {
        multiprocess: true,
        ..Opts::default()
    });
    assert_eq!(
        arriving(MOST_SHARED_ITEMS_BYTES),
        Some(MOST_SHARED_ITEMS_BYTES)
    );
    assert_eq!(arriving(MOST_SHARED_ITEMS_BYTES + 1), None);
}
