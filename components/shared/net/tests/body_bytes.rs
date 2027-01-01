// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A large body that was sent from memory is not held twice (#2604).
//! Its own program: it puts the whole process into multiprocess mode.

use std::sync::Arc;

use net_traits::request::{BodyBytes, SHARED_BODY_FROM};
use servo_config::opts::{Opts, initialize_options};

#[test]
fn in_several_processes_a_large_body_stays_only_in_the_shared_memory() {
    initialize_options(Opts {
        multiprocess: true,
        ..Default::default()
    });
    for (length, stays) in [(SHARED_BODY_FROM - 1, true), (SHARED_BODY_FROM, false)] {
        let mut body = BodyBytes::new(vec![7; length]);
        let BodyBytes::Plain(bytes) = &body else {
            panic!("a body that was not sent is in plain bytes");
        };
        let bytes = Arc::downgrade(bytes);
        for _ in 0..2 {
            let sent = body.share();
            assert_eq!(sent.len(), length);
            assert!(sent.iter().all(|byte| *byte == 7));
        }
        assert_eq!(bytes.upgrade().is_some(), stays, "{length} bytes");
    }
}
