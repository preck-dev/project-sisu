// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Issue #719: the embedder gate measures what a content process sends, and that must not need
//! a descriptor. A file of its own, because it takes every descriptor of its process.

#![cfg(target_os = "linux")]

use std::fs::File;

use servo_base::generic_channel::{GenericSharedMemory, measure_answer};
use servo_config::opts::{self, Opts};

#[test]
fn measuring_shared_memory_takes_no_descriptor() {
    opts::initialize_options(Opts {
        multiprocess: true,
        ..Opts::default()
    });
    let region = GenericSharedMemory::from_byte(1, 1 << 20);
    let mut taken = Vec::new();
    while let Ok(file) = File::open("/dev/null") {
        taken.push(file);
    }
    let measured = measure_answer(&region);
    drop(taken);
    assert!(measured.bytes >= 1 << 20);
    assert_eq!(measured.regions, 1);
}
