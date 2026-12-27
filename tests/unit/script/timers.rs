// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use script::test::timers::take_due_timers;

/// The event for a timer arrives after the list was cleared.
#[test]
fn an_event_without_a_timer_is_passed_over() {
    let (mut timers, mut due) = (VecDeque::new(), VecDeque::new());
    assert!(!take_due_timers(&mut timers, &mut due, Instant::now()));
    assert!(due.is_empty());
}

#[test]
fn what_is_due_is_taken_soonest_first() {
    let now = Instant::now();
    let later = now + Duration::from_secs(1);
    let earlier = now - Duration::from_secs(1);
    let mut timers = VecDeque::from([later, now, earlier]);
    let mut due = VecDeque::new();
    assert!(take_due_timers(&mut timers, &mut due, now));
    assert_eq!(due, VecDeque::from([earlier, now]));
    assert_eq!(timers, VecDeque::from([later]));
    assert!(!take_due_timers(&mut timers, &mut due, now));
    assert_eq!(timers, VecDeque::from([later]));
}
