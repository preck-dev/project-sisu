/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::time::Duration;

use script::test::picture_due::{HELD_BACK_LIMIT, INPUT_INTERVAL, picture_is_due};

const LONG: Duration = Duration::from_secs(10);

#[test]
fn waiting_input_asks_for_a_picture_after_one_frame() {
    assert!(picture_is_due(true, INPUT_INTERVAL, Duration::ZERO));
    assert!(!picture_is_due(true, INPUT_INTERVAL / 2, LONG));
}

#[test]
fn without_input_tasks_hold_a_picture_back_for_the_limit() {
    assert!(picture_is_due(false, LONG, HELD_BACK_LIMIT));
    assert!(!picture_is_due(false, LONG, HELD_BACK_LIMIT / 2));
    // A picture was drawn a moment ago.
    assert!(!picture_is_due(false, HELD_BACK_LIMIT / 2, LONG));
}
