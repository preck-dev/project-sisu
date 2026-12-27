// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The record of a worker's manager can be labelled with the origin that the manager was started
//! for (`PRECK_BROKER_ADDRESSES`, issue #2018), and a panic writes the name of its thread to
//! standard error (issue #2009).

use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use preck_broker::ProcessRecord;
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;

#[test]
fn the_thread_that_answers_a_process_does_not_name_its_address() {
    let record = ProcessRecord::quiet("SharedWorkerManager(https://private.example)");
    let (name, named) = mpsc::channel();
    assert!(record.answers().submit(
        Box::new(move || {
            let _ = name.send(thread::current().name().map(str::to_owned));
        }),
        1,
    ));
    let name = named
        .recv_timeout(Duration::from_secs(30))
        .expect("the job ran");
    assert_eq!(name.as_deref(), Some("Gate:answers"));
}
