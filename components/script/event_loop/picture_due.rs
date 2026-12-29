/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! When waiting tasks have to give way to the picture (issue #2246).

use std::time::Duration;

/// How long waiting tasks may hold back a picture that is to be drawn. A picture costs time, and
/// one at every frame would slow a page that loads.
pub const HELD_BACK_LIMIT: Duration = Duration::from_millis(100);

/// The least time between two pictures that waiting input asks for: one frame.
pub const INPUT_INTERVAL: Duration = Duration::from_millis(16);

/// Whether the rendering is to be updated before the next waiting task.
///
/// `since_picture` is the time since the last update of the rendering ended, `held` is how long
/// tasks have run one after another without one.
pub fn picture_is_due(input_waits: bool, since_picture: Duration, held: Duration) -> bool {
    if input_waits {
        since_picture >= INPUT_INTERVAL
    } else {
        since_picture.min(held) >= HELD_BACK_LIMIT
    }
}
