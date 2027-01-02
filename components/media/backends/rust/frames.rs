// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The frames of a [`StreamType::Frames`](servo_media_player::StreamType::Frames) player, and
//! the thread that decodes them into the queue that the player plays from.
//!
//! Where frames are missing the decoder waits, and so does the sound.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use servo_media_player::metadata::Metadata;
use servo_media_player::{
    CodedFrame, FrameChange, FrameCodec, PlayerError, PlayerEvent, TrackConfig,
};
use symphonia::core::packet::Packet;
use symphonia::core::units::{Duration as Ticks, Timestamp};

use crate::player::{Chunk, Shared};
use crate::sound::{CHANNELS, RATE, SoundDecoder};

/// Decoded frames that are held ahead: 2 s.
const AHEAD: usize = 2 * RATE as usize;
/// Microseconds decoded before the place of a seek, and not played: Opus needs 80 ms to
/// settle.
const PRE_ROLL: i64 = 200_000;
/// Frames this close follow each other: containers round their times. In microseconds.
const GAP: i64 = 2_000;
/// No sound frame lasts longer, in microseconds.
const LONGEST: i64 = 1_000_000;

fn microseconds(seconds: f64) -> i64 {
    (seconds * 1_000_000.).round() as i64
}

fn seconds(microseconds: i64) -> f64 {
    microseconds as f64 / 1_000_000.
}

#[derive(Clone)]
struct Held {
    duration: i64,
    /// Its end was moved: what is decoded beyond it is not played.
    cut: bool,
    /// What it is decoded by. The frames that came under one share it.
    config: Arc<TrackConfig>,
    data: Arc<[u8]>,
}

#[derive(Default)]
pub(crate) struct Coded {
    track: Option<u32>,
    /// For the frames appended next. An old one goes with the last frame that holds it.
    config: Option<Arc<TrackConfig>>,
    /// By presentation time and number.
    frames: BTreeMap<(i64, u64), Held>,
    times: HashMap<u64, i64>,
    bytes: usize,
    /// No more frames come, unless the stream is opened again.
    pub ended: bool,
}

impl Coded {
    pub(crate) fn bytes(&self) -> usize {
        self.bytes
    }

    pub(crate) fn end(&mut self) {
        self.ended = true;
    }

    /// `false` if the frames are of a track that the player does not have.
    pub(crate) fn append(&mut self, track: u32, frames: Vec<CodedFrame>) -> bool {
        let Some(config) = self.config.clone().filter(|_| self.track == Some(track)) else {
            return false;
        };
        for frame in frames {
            let time = microseconds(frame.time);
            self.remove(frame.number);
            self.bytes += frame.data.len();
            self.times.insert(frame.number, time);
            self.frames.insert(
                (time, frame.number),
                Held {
                    duration: microseconds(frame.duration).max(0),
                    cut: false,
                    config: config.clone(),
                    data: frame.data.into(),
                },
            );
        }
        true
    }

    fn remove(&mut self, number: u64) {
        if let Some(time) = self.times.remove(&number) &&
            let Some(held) = self.frames.remove(&(time, number))
        {
            self.bytes -= held.data.len();
        }
    }

    /// Frees the track and its frames. `false` if the player does not have it.
    pub(crate) fn remove_track(&mut self, track: u32) -> bool {
        if self.track != Some(track) {
            return false;
        }
        *self = Self::default();
        true
    }

    /// `false` if the changes are of a track that the player does not have.
    pub(crate) fn change(&mut self, track: u32, changes: &[FrameChange]) -> bool {
        if self.track != Some(track) {
            return false;
        }
        for change in changes {
            match *change {
                FrameChange::Removed(number) => self.remove(number),
                FrameChange::Cut(number, duration) => {
                    if let Some(&time) = self.times.get(&number) &&
                        let Some(held) = self.frames.get_mut(&(time, number))
                    {
                        held.duration = microseconds(duration).max(0);
                        held.cut = true;
                    }
                },
            }
        }
        true
    }

    /// The frame to decode when what is before `at` is decoded. `None` if there is a hole at
    /// `at`. While a seek has not got to `target`, the hole may be in what is decoded before
    /// it.
    fn next(&self, at: i64, target: Option<i64>) -> Option<(i64, Held)> {
        let from = (at.saturating_sub(LONGEST), 0);
        let (&(time, _), held) = self.frames.range(from..).find(|((time, _), held)| {
            time.saturating_add(held.duration) > at.saturating_add(GAP / 2)
        })?;
        let reached = at.max(target.unwrap_or(at));
        (time <= reached.saturating_add(GAP)).then(|| (time, held.clone()))
    }

    /// Whether any frame ends after `at`.
    fn has_after(&self, at: i64) -> bool {
        let from = (at.saturating_sub(LONGEST), 0);
        self.frames.range(from..).any(|((time, _), held)| {
            time.saturating_add(held.duration) > at.saturating_add(GAP / 2)
        })
    }
}

fn decoder(config: &TrackConfig) -> Result<SoundDecoder, String> {
    match config.codec {
        FrameCodec::Opus => SoundDecoder::opus(&config.codec_data),
    }
}

/// See [`servo_media_player::Player::add_track`].
pub(crate) fn add_track(
    shared: &Shared,
    track: u32,
    config: TrackConfig,
) -> Result<(), PlayerError> {
    // Tried here, so that the caller hears of it. The decoding thread makes its own.
    match pixels::catch_decoder_panic(|| decoder(&config).map(|_| ())) {
        Some(Ok(())) => {},
        Some(Err(why)) => return Err(PlayerError::Backend(why)),
        None => return Err(PlayerError::Backend("the decoder panicked".to_owned())),
    }
    let (first, duration) = {
        let mut state = shared.lock();
        if state.coded.track.is_some_and(|held| held != track) {
            return Err(PlayerError::SetTrackFailed);
        }
        let first = state.coded.track.is_none();
        state.coded.track = Some(track);
        if state.coded.config.as_deref() != Some(&config) {
            state.coded.config = Some(Arc::new(config));
        }
        state.opened = true;
        shared.changed.notify_all();
        (first, state.duration)
    };
    if first {
        shared.send(PlayerEvent::MetadataUpdated(Metadata {
            duration: duration.map(Duration::from_secs_f64),
            width: 0,
            height: 0,
            format: String::new(),
            is_seekable: true,
            video_tracks: Vec::new(),
            audio_tracks: vec![String::new()],
            is_live: duration.is_none(),
            title: None,
        }));
    }
    Ok(())
}

enum Job {
    Closed,
    /// A frame and its presentation time.
    Decode(i64, Held),
    /// All that there is has been decoded, and no more comes.
    End,
}

/// Takes up a seek, and waits until there is something to do.
fn next_job(
    shared: &Shared,
    at: &mut i64,
    target: &mut Option<i64>,
    seeking: &mut bool,
    decoder_of: &mut Option<(Arc<TrackConfig>, SoundDecoder)>,
) -> Job {
    let mut state = shared.lock();
    loop {
        if state.closed {
            return Job::Closed;
        }
        if let Some(to) = state.seek.take() {
            let to = microseconds(to);
            *at = to.saturating_sub(PRE_ROLL).max(0);
            *target = Some(to);
            *seeking = true;
            *decoder_of = None;
        }
        if state.end.is_none() && state.queued < AHEAD {
            if let Some((time, held)) = state.coded.next(*at, *target) {
                return Job::Decode(time, held);
            }
            if state.coded.ended && !state.coded.has_after(*at) {
                return Job::End;
            }
        }
        state = shared.wait(state);
    }
}

pub(crate) fn decode_frames(shared: &Arc<Shared>) -> Result<(), String> {
    let mut decoder_of: Option<(Arc<TrackConfig>, SoundDecoder)> = None;
    // What is before this is decoded, in microseconds.
    let mut at = 0;
    // Where a seek goes, until the first sound from there is there. The start is such a place.
    let mut target = Some(0);
    let mut seeking = false;
    // The element hears that it can play once there is something to play.
    let mut told = false;
    let mut samples = Vec::new();
    loop {
        let job = next_job(shared, &mut at, &mut target, &mut seeking, &mut decoder_of);
        let (time, held) = match job {
            Job::Closed => return Ok(()),
            Job::Decode(time, held) => (time, held),
            Job::End => {
                let end = shared.lock().duration.unwrap_or_else(|| seconds(at));
                if let Some(to) = target.take() &&
                    seeking
                {
                    seeking = false;
                    shared.send(PlayerEvent::SeekDone(seconds(to)));
                }
                let mut state = shared.lock();
                // An append since the decision has opened the stream again, and its frames
                // are to be decoded first, also if it was ended once more.
                if state.seek.is_none() && state.coded.ended && !state.coded.has_after(at) {
                    state.end = Some(end);
                    shared.changed.notify_all();
                }
                continue;
            },
        };

        if decoder_of
            .as_ref()
            .is_none_or(|(config, _)| *config != held.config)
        {
            decoder_of = Some((held.config.clone(), decoder(&held.config)?));
        }
        let end = time.saturating_add(held.duration);
        samples.clear();
        if let Some((_, decoder)) = &mut decoder_of {
            let length = (held.duration as u64).saturating_mul(u64::from(RATE)) / 1_000_000;
            let packet = Packet::new(
                0,
                Timestamp::from(0u32),
                Ticks::from(length),
                held.data.to_vec(),
            );
            // A packet that is broken is a short silence.
            decoder.decode(&packet, &mut samples)?;
        }
        if held.cut {
            let length = (held.duration as u64).saturating_mul(u64::from(RATE)) / 1_000_000;
            samples.truncate((length as usize).saturating_mul(CHANNELS));
        }
        // What is before the place of a seek, or was played already, is left out.
        let from = match target {
            Some(to) => to.max(time),
            None if time < at - GAP => at,
            None => time,
        };
        let before = ((from - time) as u64).saturating_mul(u64::from(RATE)) / 1_000_000;
        samples.drain(
            ..samples
                .len()
                .min((before as usize).saturating_mul(CHANNELS)),
        );
        at = end.max(at);

        if samples.is_empty() {
            continue;
        }
        if let Some(to) = target.take() &&
            seeking
        {
            seeking = false;
            // Said before the sound is queued, so that no position comes before it.
            if shared.lock().seek.is_none() {
                shared.send(PlayerEvent::SeekDone(seconds(to)));
            }
        }
        let playing = {
            let mut state = shared.lock();
            // What was decoded before a seek is not played after it.
            if state.seek.is_some() {
                continue;
            }
            state.queued += samples.len() / CHANNELS;
            state.queue.push_back(Chunk {
                start: seconds(from),
                frames: std::mem::take(&mut samples),
            });
            shared.changed.notify_all();
            state.playing
        };
        if !told {
            told = true;
            shared.send(Shared::state_event(playing));
        }
    }
}

#[cfg(test)]
#[path = "frames_tests.rs"]
mod tests;
