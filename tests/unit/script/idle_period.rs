/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::time::{Duration, Instant};

use script::test::idle_period::{
    Busy, Conditions, FRAME, HIDDEN_PERIOD_INTERVAL, LONGEST_IDLE_PERIOD, SCROLL_QUIET,
    end_of_period, idle_deadline, next_period_allowed,
};

const MS: Duration = Duration::from_millis(1);

fn quiet(now: Instant) -> Conditions {
    Conditions {
        now,
        rendering_waits: false,
        last_scroll: None,
        next_timer: None,
        last_frame_while_animating: None,
    }
}

#[test]
fn a_quiet_loop_is_idle_for_the_longest_period() {
    let now = Instant::now();
    assert_eq!(idle_deadline(&quiet(now)), Ok(now + LONGEST_IDLE_PERIOD));
}

#[test]
fn a_picture_that_is_to_be_drawn_goes_first() {
    let mut conditions = quiet(Instant::now());
    conditions.rendering_waits = true;
    assert_eq!(idle_deadline(&conditions), Err(Busy { look_again: None }));
}

#[test]
fn the_next_timer_ends_the_period() {
    let now = Instant::now();
    let mut conditions = quiet(now);
    conditions.next_timer = Some(now + 7 * MS);
    assert_eq!(idle_deadline(&conditions), Ok(now + 7 * MS));
    conditions.next_timer = Some(now);
    assert_eq!(idle_deadline(&conditions), Err(Busy { look_again: None }));
}

#[test]
fn there_is_no_idle_time_while_somebody_scrolls() {
    let scroll = Instant::now();
    let mut conditions = quiet(scroll + SCROLL_QUIET - MS);
    conditions.last_scroll = Some(scroll);
    assert_eq!(
        idle_deadline(&conditions),
        Err(Busy {
            look_again: Some(scroll + SCROLL_QUIET)
        })
    );
    conditions.now = scroll + SCROLL_QUIET;
    assert!(idle_deadline(&conditions).is_ok());
}

#[test]
fn animations_end_the_period_at_the_next_frame() {
    let frame = Instant::now();
    let mut conditions = quiet(frame + 10 * MS);
    conditions.last_frame_while_animating = Some(frame);
    assert_eq!(idle_deadline(&conditions), Ok(frame + FRAME));
    // A frame that was not drawn does not make the period longer.
    conditions.now = frame + FRAME + 10 * MS;
    assert_eq!(idle_deadline(&conditions), Ok(frame + 2 * FRAME));
}

#[test]
fn what_a_callback_asks_for_ends_its_period_sooner() {
    let began = Instant::now();
    let end = began + LONGEST_IDLE_PERIOD;
    assert_eq!(end_of_period(end, began, None, None), end);
    assert_eq!(
        end_of_period(end, began, Some(began + 10 * MS), None),
        began + 10 * MS
    );
    // The first frame after the callback began, also once that frame is past.
    assert_eq!(end_of_period(end, began, None, Some(began)), began + FRAME);
    // A later timer does not make the period longer.
    assert_eq!(
        end_of_period(began + MS, began, Some(end), None),
        began + MS
    );
}

#[test]
fn only_a_page_that_is_not_shown_waits_between_periods() {
    let last = Instant::now();
    assert_eq!(next_period_allowed(false, Some(last)), None);
    assert_eq!(next_period_allowed(true, None), None);
    assert_eq!(
        next_period_allowed(true, Some(last)),
        Some(last + HIDDEN_PERIOD_INTERVAL)
    );
}
