// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Links whose address a new tab cannot have (issue #1344), with one process. The same with
//! several is in `multiprocess/unopenable_link.rs`.

mod common;
#[path = "unopenable_link/scenario.rs"]
mod scenario;

#[test]
fn test_links_that_a_new_tab_cannot_have() {
    scenario::links_that_a_new_tab_cannot_have(
        common::ServoTest::new(),
        std::time::Duration::from_secs(16),
    );
}
