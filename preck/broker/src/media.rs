// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! **Check 19, the media process of a content process** (issue #460,
//! `docs/design/process-broker/454-media-process.md`, section 8.5).
//!
//! A content process has at most one media process at a time for each of its pages, and at most
//! [`MOST_MEDIA_PROCESSES`] in all. It is given a new one for a page only after the last one of
//! that page has ended, and not more than [`MOST_MEDIA_STARTS`] in [`MEDIA_START_WINDOW`], so
//! that it cannot have the first process start children without end. A report that a media
//! process is lost counts only for a page that has one. Whether the process holds the page that
//! it names is the constellation's to see.

use std::sync::Arc;
use std::time::Duration;

use preck_media::MediaProcessRequest;
use servo_base::generic_channel::GenericSender;

use crate::gate::gate_direct;
use crate::record::ProcessRecord;

pub const CHANNEL: &str = "media-process";

/// How many media processes a content process may have at once.
pub const MOST_MEDIA_PROCESSES: usize = 4;
/// How many media processes a content process may have started in [`MEDIA_START_WINDOW`].
pub const MOST_MEDIA_STARTS: usize = 6;
pub const MEDIA_START_WINDOW: Duration = Duration::from_secs(60);
/// How long each step of a media process's start may take, which is less than the launcher's
/// default: the three steps together must end within [`MEDIA_START_WINDOW`], so that a start
/// that is still pending never outlives the window that counts it.
pub const MEDIA_START_TIMEOUT: Duration = Duration::from_secs(15);

/// The process's own channel for what it says about its media process.
pub fn admit(
    record: &Arc<ProcessRecord>,
    target: GenericSender<MediaProcessRequest>,
) -> GenericSender<MediaProcessRequest> {
    gate_direct(record, CHANNEL, target, rule)
}

/// The rule of the channel. What passes names the sender's event loop and the number of the
/// media process, as the record knows them and not as the sender wrote them. A request to start
/// that is refused is answered at once, with no channel.
pub fn rule(
    record: &Arc<ProcessRecord>,
    message: MediaProcessRequest,
) -> Option<MediaProcessRequest> {
    let event_loop = record.event_loop();
    match message {
        MediaProcessRequest::Start { page, reply, .. } => match record.start_media(page) {
            Ok(number) => Some(MediaProcessRequest::Start {
                event_loop,
                page,
                number,
                reply,
            }),
            Err(reason) => {
                record.refuse_asked(CHANNEL, "Start", reason);
                let _ = reply.send(None);
                None
            },
        },
        MediaProcessRequest::Lost { page, .. } => match record.report_media_lost(page) {
            Ok(Some(number)) => Some(MediaProcessRequest::Lost {
                event_loop,
                page,
                number,
            }),
            // It ended by itself and the first process has collected it already.
            Ok(None) => None,
            Err(reason) => {
                record.refuse(CHANNEL, "Lost", reason);
                None
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A media process is always locked down, so its start has three steps. The second on top
    /// is for ending a child that was given up.
    #[test]
    fn a_pending_start_does_not_outlive_the_window_that_counts_it() {
        assert!(3 * MEDIA_START_TIMEOUT + Duration::from_secs(1) < MEDIA_START_WINDOW);
    }
}
