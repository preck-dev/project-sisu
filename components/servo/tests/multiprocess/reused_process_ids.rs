// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A test finds the process that it started also when that one has the id of an ended process
//! (issue #2816).

use std::time::Duration;

use crate::{content_processes, content_processes_since, write_down};

tests![test_a_process_with_the_id_of_an_ended_one_is_among_those_started_since];

fn test_a_process_with_the_id_of_an_ended_one_is_among_those_started_since() {
    let list = tempfile::tempdir().expect("A directory for the list");
    // The order of the list is that of the files' times, which are coarse.
    let start = |pid| {
        std::thread::sleep(Duration::from_millis(50));
        write_down(list.path(), pid);
    };
    start(1);
    start(2);
    let before = content_processes(list.path());
    assert!(content_processes_since(list.path(), &before).is_empty());

    // Process 1 has ended, and its id is given out again.
    start(3);
    start(1);
    assert_eq!(content_processes_since(list.path(), &before), [3, 1]);
}
