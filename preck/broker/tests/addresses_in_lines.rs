// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The lines that a record writes to standard error name no address, unless a developer asks for
//! it (issue #2018). The records write in a program of their own, so that its standard error can
//! be read and its environment chosen.

use std::process::Command;

use preck_broker::{ADDRESSES_VARIABLE, ProcessRecord, worker_manager_label};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;

const CHILD_VARIABLE: &str = "PRECK_BROKER_TEST_WRITE_LINES";
const TEST: &str = "a_line_names_an_address_only_when_asked_to";

fn write_the_lines() {
    let origin = ServoUrl::parse("https://private.example/page")
        .expect("an address")
        .origin();
    let record = ProcessRecord::for_origin(
        worker_manager_label("SharedWorkerManager", &origin),
        &origin,
    );
    record.announce_passes();
    record.note_passed("namespace");
    record.refuse(
        "resource",
        "Fetch",
        "it asked for https://other.example/secret".to_owned(),
    );
}

/// What the child writes with `addresses` as the value of the switch.
fn written_with(addresses: Option<&str>) -> Vec<String> {
    let mut command = Command::new(std::env::current_exe().expect("the path of this program"));
    command
        .args(["--exact", TEST, "--nocapture"])
        .env(CHILD_VARIABLE, "1")
        .env_remove(ADDRESSES_VARIABLE);
    if let Some(value) = addresses {
        command.env(ADDRESSES_VARIABLE, value);
    }
    let output = command.output().expect("this program starts");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8_lossy(&output.stderr)
        .lines()
        .filter(|line| line.starts_with("preck-broker: "))
        .map(str::to_owned)
        .collect()
}

#[test]
fn a_line_names_an_address_only_when_asked_to() {
    if std::env::var_os(CHILD_VARIABLE).is_some() {
        return write_the_lines();
    }
    let without = [
        "preck-broker: content process SharedWorkerManager: first message passed on namespace",
        "preck-broker: content process SharedWorkerManager: refused resource::Fetch: \
         (set PRECK_BROKER_ADDRESSES=1 to see why)",
    ];
    assert_eq!(written_with(None), without);
    assert_eq!(written_with(Some("0")), without);
    assert_eq!(
        written_with(Some("1")),
        [
            "preck-broker: content process SharedWorkerManager(https://private.example): \
             first message passed on namespace",
            "preck-broker: content process SharedWorkerManager(https://private.example): \
             refused resource::Fetch: it asked for https://other.example/secret",
        ]
    );
}
