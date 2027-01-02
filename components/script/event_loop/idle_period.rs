/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! When the event loop is idle, and until when (issue #2760).
//! <https://w3c.github.io/requestidlecallback/#start-an-idle-period-algorithm>

use std::time::{Duration, Instant};

/// The longest idle period that the standard allows, so that input is answered soon.
pub const LONGEST_IDLE_PERIOD: Duration = Duration::from_millis(50);

/// One frame at 60 pictures a second.
pub const FRAME: Duration = Duration::from_micros(16_667);

/// How long after the last sign of a scroll there is no idle time.
pub const SCROLL_QUIET: Duration = Duration::from_millis(200);

/// The least time between two idle periods of a page that is not shown.
pub const HIDDEN_PERIOD_INTERVAL: Duration = Duration::from_secs(10);

/// What the event loop knows when no task and no message is waiting.
pub struct Conditions {
    pub now: Instant,
    /// Whether a picture or input is still to be handled.
    pub rendering_waits: bool,
    /// The last sign of somebody scrolling.
    pub last_scroll: Option<Instant>,
    /// The next timer of the event loop.
    pub next_timer: Option<Instant>,
    /// The last update of the rendering, only if animations are running.
    pub last_frame_while_animating: Option<Instant>,
}

/// The loop is not idle.
#[derive(Debug, PartialEq)]
pub struct Busy {
    /// When to look again, if nothing else wakes the loop: neither a message nor a timer.
    pub look_again: Option<Instant>,
}

/// The end of an idle period that begins now.
pub fn idle_deadline(conditions: &Conditions) -> Result<Instant, Busy> {
    let now = conditions.now;
    // A timer that is due is a waiting task. The rendering has a timer of its own.
    if conditions.rendering_waits || conditions.next_timer.is_some_and(|timer| timer <= now) {
        return Err(Busy { look_again: None });
    }
    if let Some(scroll) = conditions.last_scroll &&
        now.saturating_duration_since(scroll) < SCROLL_QUIET
    {
        return Err(Busy {
            look_again: Some(scroll + SCROLL_QUIET),
        });
    }

    Ok(end_of_period(
        now + LONGEST_IDLE_PERIOD,
        now,
        conditions.next_timer,
        conditions.last_frame_while_animating,
    ))
}

/// `end`, or sooner: at the next timer, and while animations run at the first frame after `from`.
/// A callback may ask for either, which ends the period that it runs in sooner.
pub fn end_of_period(
    end: Instant,
    from: Instant,
    next_timer: Option<Instant>,
    last_frame_while_animating: Option<Instant>,
) -> Instant {
    let mut deadline = end;
    if let Some(timer) = next_timer {
        deadline = deadline.min(timer);
    }
    if let Some(frame) = last_frame_while_animating {
        let into_frame = from.saturating_duration_since(frame).as_nanos() % FRAME.as_nanos();
        deadline = deadline.min(from + (FRAME - Duration::from_nanos(into_frame as u64)));
    }
    deadline
}

/// The earliest time at which a page may have its next idle period.
pub fn next_period_allowed(hidden: bool, last_period: Option<Instant>) -> Option<Instant> {
    last_period
        .filter(|_| hidden)
        .map(|last| last + HIDDEN_PERIOD_INTERVAL)
}
