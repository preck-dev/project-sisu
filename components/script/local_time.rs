// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Local time for `document.lastModified` (issue #1976). The zone is the one that the first process
//! put in the options, and its rules are the ones built into the program: `jiff`'s own look for the
//! system's zone reads files on Linux and the registry on Windows, which a locked-down content
//! process is not to do.

use std::sync::LazyLock;

use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};

static ZONE: LazyLock<TimeZone> = LazyLock::new(|| {
    servo_config::opts::get()
        .time_zone
        .as_deref()
        .and_then(jiff_tzdb::get)
        .and_then(|(name, data)| TimeZone::tzif(name, data).ok())
        .unwrap_or(TimeZone::UTC)
});

/// `time` on the clock of the system's zone, or of UTC if the first process could not name it.
pub(crate) fn local(time: Timestamp) -> ZonedDateTime {
    time.to_zoned_datetime(ZONE.clone())
}
