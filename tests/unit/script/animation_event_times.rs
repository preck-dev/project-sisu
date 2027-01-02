/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use script::test::animation_event_times::microseconds;

/// A time of an event is often worked out as a time of the clock less a delay or a duration,
/// plus the same again. The result may be a hair below the time of the clock, and has to count
/// as that time, also where it lies on the edge between two microseconds (#2926).
#[test]
fn a_time_worked_out_again_is_the_same_time() {
    for (now, duration) in [
        (0.3000005, 100.),
        (1.2345675, 100.),
        (1.2345675, 200.),
        (2.7182815, 500.),
        (12.3456785, 1000.),
    ] {
        let again = (now - duration) + duration;
        assert!(again < now, "{now} {duration}: not a case of rounding");
        assert_eq!(microseconds(again), microseconds(now), "{now} {duration}");
    }
}

#[test]
fn times_are_rounded_to_the_nearest_microsecond() {
    assert_eq!(microseconds(1.2345674), 1_234_567);
    assert_eq!(microseconds(1.2345675), 1_234_568);
    assert_eq!(microseconds(1.2345676), 1_234_568);
    assert_eq!(microseconds(-500.), -500_000_000);
    assert_eq!(microseconds(-0.0000006), -1);
}
