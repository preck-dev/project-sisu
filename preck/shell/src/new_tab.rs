// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! When a page may open a tab (issue #2490, `docs/design/ux/new-tabs.md`). The window keeps the
//! record of the person's clicks and keys, so that a page's own process has no say in it.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// How long a click or a key press lets the page open one tab (rule NT5).
pub const LEAVE_LASTS: Duration = Duration::from_secs(5);
/// How many tabs an allowed site may open without a leave within [`UNASKED_WITHIN`] (rule NT8).
pub const UNASKED_AT_ONCE: usize = 3;
pub const UNASKED_WITHIN: Duration = Duration::from_secs(10);
/// How many tabs that were opened without a leave a window holds (rule NT8).
pub const UNASKED_IN_A_WINDOW: usize = 20;

/// What the person last did to the page of a tab.
#[derive(Clone, Copy, Debug, Default)]
pub enum Leave {
    #[default]
    None,
    /// A click or a key press: one tab, `behind` the page if Ctrl was held.
    Given {
        at: Instant,
        behind: bool,
        /// The number of that input. Only a request that the engine says came of it counts.
        input: u64,
    },
    /// A press of the middle button. The window opens a link that it lands on by itself, so the
    /// engine's request that comes with it is not answered, and nothing is said of it.
    Middle { at: Instant, input: u64 },
}

/// What becomes of a page's request for a tab.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Answer {
    /// The tab is opened. `front`: it is shown. `unasked`: there was no click or key for it.
    Open { front: bool, unasked: bool },
    /// Refused, and said at the site button (rule NT6).
    Blocked,
    /// Not answered, and nothing is said: a middle click (rule NT2).
    Ignored,
}

/// The tabs that were opened without a leave, by their times.
#[derive(Debug, Default)]
pub struct Unasked(VecDeque<Instant>);

/// Whether a script may close its tab in a window of `tabs` tabs (rule NT10): the only tab of a
/// window, and with it the window, only if a page opened it.
pub fn script_may_close(tabs: usize, by_page: bool) -> bool {
    tabs > 1 || by_page
}

/// Answers a request made at `now` by a page whose tab holds `leave`, which is used up if it
/// counts for that page. `click`: the number of the last input that the engine says reaches the
/// page (none if the click was merely around a frame of another site that asks). The leave
/// counts only if it is of that very input: a request made before it is not its own. `allowed`:
/// the person allows the site to open tabs. `open_unasked`: how many tabs of the window were
/// opened without a leave and are still open.
pub fn answer(
    leave: &mut Leave,
    click: Option<u64>,
    now: Instant,
    allowed: bool,
    unasked: &mut Unasked,
    open_unasked: usize,
) -> Answer {
    // Left for the page that the click was on.
    let held = match *leave {
        Leave::Given { input, .. } | Leave::Middle { input, .. } if click == Some(input) => {
            std::mem::take(leave)
        },
        _ => Leave::None,
    };
    match held {
        Leave::Given { at, behind, .. } if now.saturating_duration_since(at) < LEAVE_LASTS => {
            return Answer::Open {
                front: !behind,
                unasked: false,
            };
        },
        Leave::Middle { at, .. } if now.saturating_duration_since(at) < LEAVE_LASTS => {
            return Answer::Ignored;
        },
        _ => {},
    }
    while unasked
        .0
        .front()
        .is_some_and(|at| now.saturating_duration_since(*at) >= UNASKED_WITHIN)
    {
        unasked.0.pop_front();
    }
    if !allowed || unasked.0.len() >= UNASKED_AT_ONCE || open_unasked >= UNASKED_IN_A_WINDOW {
        return Answer::Blocked;
    }
    unasked.0.push_back(now);
    Answer::Open {
        front: false,
        unasked: true,
    }
}

/// Takes `leave` for a file dialog, if it is of the input `click`, as [`answer`] takes it for a
/// tab: a click or a key press is one of the two, not both (rule FF1). `click` as there. The
/// caller has seen to it that the press is not older than [`LEAVE_LASTS`].
pub fn take_for_dialog(leave: &mut Leave, click: Option<u64>) -> bool {
    match *leave {
        Leave::Given { input, .. } if click == Some(input) => {
            *leave = Leave::None;
            true
        },
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRONT: Answer = Answer::Open {
        front: true,
        unasked: false,
    };
    const UNASKED: Answer = Answer::Open {
        front: false,
        unasked: true,
    };

    fn ask(leave: &mut Leave, now: Instant, allowed: bool) -> Answer {
        answer(leave, Some(1), now, allowed, &mut Unasked::default(), 0)
    }

    #[test]
    fn a_script_does_not_close_a_window_that_the_person_opened() {
        assert!(!script_may_close(1, false));
        assert!(script_may_close(1, true));
        assert!(script_may_close(2, false));
    }

    #[test]
    fn a_click_is_one_tab_and_it_ends() {
        let now = Instant::now();
        let mut leave = Leave::Given {
            at: now,
            behind: false,
            input: 1,
        };
        assert_eq!(ask(&mut leave, now, false), FRONT);
        assert_eq!(ask(&mut leave, now, false), Answer::Blocked);
        let mut old = Leave::Given {
            at: now,
            behind: false,
            input: 1,
        };
        assert_eq!(ask(&mut old, now + LEAVE_LASTS, false), Answer::Blocked);
    }

    #[test]
    fn a_click_that_does_not_reach_the_asker_is_left_for_another() {
        let now = Instant::now();
        let mut leave = Leave::Given {
            at: now,
            behind: false,
            input: 1,
        };
        assert_eq!(
            answer(&mut leave, None, now, false, &mut Unasked::default(), 0),
            Answer::Blocked
        );
        // Nor does a request that came of an earlier input.
        assert_eq!(
            answer(&mut leave, Some(0), now, false, &mut Unasked::default(), 0),
            Answer::Blocked
        );
        assert_eq!(ask(&mut leave, now, false), FRONT);
    }

    #[test]
    fn a_click_is_a_file_dialog_or_a_tab_and_not_both() {
        let now = Instant::now();
        let click = || Leave::Given {
            at: now,
            behind: false,
            input: 1,
        };
        let mut leave = click();
        assert!(take_for_dialog(&mut leave, Some(1)));
        assert_eq!(ask(&mut leave, now, false), Answer::Blocked);
        assert!(!take_for_dialog(&mut leave, Some(1)), "one dialog");

        let mut leave = click();
        assert_eq!(ask(&mut leave, now, false), FRONT);
        assert!(!take_for_dialog(&mut leave, Some(1)));

        // A request that the click does not reach leaves it.
        let mut leave = click();
        assert!(!take_for_dialog(&mut leave, None));
        assert!(!take_for_dialog(&mut leave, Some(0)));
        assert!(take_for_dialog(&mut leave, Some(1)));
        assert!(!take_for_dialog(
            &mut Leave::Middle { at: now, input: 1 },
            Some(1)
        ));
    }

    #[test]
    fn ctrl_opens_behind_and_the_middle_button_is_not_answered() {
        let now = Instant::now();
        let mut ctrl = Leave::Given {
            at: now,
            behind: true,
            input: 1,
        };
        assert_eq!(
            ask(&mut ctrl, now, false),
            Answer::Open {
                front: false,
                unasked: false
            }
        );
        assert_eq!(
            ask(&mut Leave::Middle { at: now, input: 1 }, now, true),
            Answer::Ignored
        );
    }

    #[test]
    fn an_allowed_site_opens_behind_and_not_without_end() {
        let now = Instant::now();
        let mut unasked = Unasked::default();
        let mut none = Leave::None;
        for _ in 0..UNASKED_AT_ONCE {
            assert_eq!(
                answer(&mut none, Some(1), now, true, &mut unasked, 0),
                UNASKED
            );
        }
        assert_eq!(
            answer(&mut none, Some(1), now, true, &mut unasked, 0),
            Answer::Blocked
        );
        let later = now + UNASKED_WITHIN;
        assert_eq!(
            answer(&mut none, Some(1), later, true, &mut unasked, 0),
            UNASKED
        );
        assert_eq!(
            answer(
                &mut none,
                Some(1),
                later,
                true,
                &mut unasked,
                UNASKED_IN_A_WINDOW
            ),
            Answer::Blocked
        );
    }
}
