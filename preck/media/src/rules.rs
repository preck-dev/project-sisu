// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What each end checks of what it receives. The two tables, [`to_media`] and [`from_media`], have
//! no wildcard arm: a new message does not compile until it has a rule.
//!
//! Whether the player of a message from the media process still exists is not here: the content
//! process drops what is for a player that is gone, which is not a fault of the sender's.
//!
//! The size of a whole message is not bounded here: `ipc-channel` has read it before it can be
//! looked at, as on every channel of the engine.

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::protocol::{Event, FromMedia, TimeRanges, ToMedia};
use crate::{
    MAX_FRAME_BYTES, MAX_PLAYERS, MAX_PUSH, MAX_PUSHES_IN_FLIGHT, MAX_RANGES, MAX_TEXT, MAX_TRACKS,
    POOL_BLOCKS,
};

/// Why a message is refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reason {
    /// No player has this number.
    UnknownPlayer,
    /// A new player has the number of a live one.
    NumberTaken,
    TooManyPlayers,
    PushTooLarge,
    /// More `PushData` than may be unanswered.
    TooManyPushes,
    /// A size, a time, a rate, a volume or an index that nothing can mean.
    OutOfRange,
    /// `FrameDone` for a slot whose block the content process does not hold.
    SlotNotInFlight,
    /// A `SeekAck` that no seek waits for, or a second seek before the first was answered.
    NoSuchSeek,
    FrameTooLarge,
    /// A block whose size is not what the frame's dimensions say.
    BlockSize,
    /// A slot that the pool does not have.
    BadSlot,
}

/// The most refusals that are written to the log. The count goes on.
const MOST_LOGGED: usize = 100;

/// The count of the messages that one end has refused.
#[derive(Debug, Default)]
pub struct Refusals(AtomicUsize);

impl Refusals {
    pub fn count(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }

    pub(crate) fn refuse(&self, player: Option<u32>, reason: impl std::fmt::Debug) {
        if self.0.fetch_add(1, Ordering::SeqCst) < MOST_LOGGED {
            log::warn!("preck-media: refused a message (player {player:?}): {reason:?}");
        }
    }
}

/// What the media process knows of one of its players.
#[derive(Clone, Copy, Debug, Default)]
pub struct Held {
    pub pushes: usize,
    pub slots_in_flight: [bool; POOL_BLOCKS],
    pub seek_waiting: bool,
}

/// The rules of the media process. `held` is the player that the message names, if it is live, and
/// `live` is how many are.
pub fn to_media(message: &ToMedia, held: Option<Held>, live: usize) -> Result<(), Reason> {
    let known = || held.ok_or(Reason::UnknownPlayer);
    let within = |fine: bool| fine.then_some(()).ok_or(Reason::OutOfRange);
    match message {
        ToMedia::Create { .. } => {
            if held.is_some() {
                Err(Reason::NumberTaken)
            } else if live >= MAX_PLAYERS {
                Err(Reason::TooManyPlayers)
            } else {
                Ok(())
            }
        },
        ToMedia::Play { .. } => known().map(drop),
        ToMedia::Pause { .. } => known().map(drop),
        ToMedia::Stop { .. } => known().map(drop),
        ToMedia::Seek { time, .. } => {
            known()?;
            within(time.is_finite() && *time >= 0.)
        },
        ToMedia::SetMute { .. } => known().map(drop),
        ToMedia::SetVolume { volume, .. } => {
            known()?;
            within((0. ..=1.).contains(volume))
        },
        ToMedia::SetPlaybackRate { rate, .. } => {
            known()?;
            within(rate.is_finite())
        },
        ToMedia::SetInputSize { size, .. } => {
            known()?;
            // The player hands the size on as a signed number.
            within(i64::try_from(*size).is_ok())
        },
        ToMedia::SetSeekable { .. } => known().map(drop),
        ToMedia::SetDownloadBuffering { .. } => known().map(drop),
        ToMedia::SetAudioTrack { index, .. } => {
            known()?;
            within(*index >= 0)
        },
        ToMedia::SetVideoTrack { index, .. } => {
            known()?;
            within(*index >= 0)
        },
        ToMedia::PushData { data, .. } => {
            let held = known()?;
            if data.len() > MAX_PUSH {
                Err(Reason::PushTooLarge)
            } else if held.pushes >= MAX_PUSHES_IN_FLIGHT {
                Err(Reason::TooManyPushes)
            } else {
                Ok(())
            }
        },
        ToMedia::EndOfStream { .. } => known().map(drop),
        ToMedia::SeekAck { .. } => known()?
            .seek_waiting
            .then_some(())
            .ok_or(Reason::NoSuchSeek),
        ToMedia::FrameDone { slot, .. } => {
            let held = known()?;
            match held.slots_in_flight.get(usize::from(*slot)) {
                Some(true) => Ok(()),
                Some(false) | None => Err(Reason::SlotNotInFlight),
            }
        },
        ToMedia::Destroy { .. } => known().map(drop),
        ToMedia::Ping => Ok(()),
    }
}

/// The rules of the content process.
pub fn from_media(message: &FromMedia) -> Result<(), Reason> {
    match message {
        FromMedia::Event { event, .. } => event_is_within_limits(event),
        FromMedia::FrameReady {
            slot,
            width,
            height,
            block,
            ..
        } => {
            if usize::from(*slot) >= POOL_BLOCKS {
                return Err(Reason::BadSlot);
            }
            let bytes = frame_bytes(*width, *height).ok_or(Reason::FrameTooLarge)?;
            (block.len() as u64 == bytes)
                .then_some(())
                .ok_or(Reason::BlockSize)
        },
        FromMedia::Buffered {
            buffered, seekable, ..
        } => {
            ranges_are_within_limits(buffered, false)?;
            ranges_are_within_limits(seekable, true)
        },
        FromMedia::Taken { .. } => Ok(()),
        FromMedia::Pong => Ok(()),
    }
}

/// The bytes of a frame of these dimensions, if it is one that may be sent.
pub(crate) fn frame_bytes(width: u32, height: u32) -> Option<u64> {
    let bytes = u64::from(width)
        .checked_mul(u64::from(height))?
        .checked_mul(4)?;
    (bytes > 0 && bytes <= MAX_FRAME_BYTES).then_some(bytes)
}

fn event_is_within_limits(event: &Event) -> Result<(), Reason> {
    let fine = match event {
        Event::EndOfStream => true,
        Event::EnoughData => true,
        Event::Error(text) => text.len() <= MAX_TEXT,
        Event::MetadataUpdated(metadata) => {
            metadata.format.len() <= MAX_TEXT &&
                metadata
                    .title
                    .as_ref()
                    .is_none_or(|title| title.len() <= MAX_TEXT) &&
                [&metadata.video_tracks, &metadata.audio_tracks]
                    .iter()
                    .all(|tracks| {
                        tracks.len() <= MAX_TRACKS &&
                            tracks.iter().all(|track| track.len() <= MAX_TEXT)
                    })
        },
        Event::DurationChanged(_) => true,
        Event::NeedData => true,
        Event::PositionChanged(position) => position.is_finite(),
        Event::SeekData(_) => true,
        Event::SeekDone(position) => position.is_finite(),
        Event::StateChanged(_) => true,
    };
    fine.then_some(()).ok_or(Reason::OutOfRange)
}

/// A start is a number; so is an end, unless `endless` allows Infinity.
pub(crate) fn range_is_within_limits((start, end): (f64, f64), endless: bool) -> bool {
    start.is_finite() && (end.is_finite() || endless && end == f64::INFINITY)
}

fn ranges_are_within_limits(ranges: &TimeRanges, endless: bool) -> Result<(), Reason> {
    (ranges.len() <= MAX_RANGES &&
        ranges
            .iter()
            .all(|&range| range_is_within_limits(range, endless)))
    .then_some(())
    .ok_or(Reason::OutOfRange)
}
