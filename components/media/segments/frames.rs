/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The list of the coded frames that one `SourceBuffer` holds: their times, sizes and key
//! flags, not their bytes. It decides which frames an append replaces, what `remove` and the
//! quota drop, and what `buffered` says.
//!
//! Times are kept in whole microseconds, so that they can be ordered and compared. There is
//! no append window and no `sequence` mode.
//!
//! <https://w3c.github.io/media-source/#sourcebuffer-coded-frame-processing>
//! <https://w3c.github.io/media-source/#sourcebuffer-coded-frame-removal>

use std::collections::{BTreeMap, BTreeSet};

use crate::{Error, Frame, MAX_FRAMES};

const MICROSECONDS: i64 = 1_000_000;
/// Two frames this close are one buffered range: containers round their times.
const LARGEST_GAP: i64 = 2_000;

/// The group of the track, the decode time, then the frame's number. Frames depend only on
/// frames of their own group, and two groups may mix in decode time.
type Id = (u64, i64, u64);

/// What the list did to a frame that it held, so that whoever has its bytes can do the same.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    /// The frame with this number is gone.
    Removed(u64),
    /// The frame with this number now ends sooner: it lasts this many seconds.
    Cut(u64, f64),
}

struct Entry {
    presentation: i64,
    duration: i64,
    size: usize,
    key: bool,
}

struct TrackList {
    id: u64,
    timescale: u32,
    /// By group, and in decode order within one.
    frames: BTreeMap<Id, Entry>,
    /// The same frames in presentation order.
    shown: BTreeSet<(i64, Id)>,
    /// The frame appended last, while the next one may depend on it.
    last: Option<Id>,
    last_duration: i64,
    highest_end: Option<i64>,
    need_key: bool,
    /// The number of the group that is being appended.
    group: u64,
}

impl TrackList {
    /// Unsets what ties the next frame to the one before.
    fn break_off(&mut self) {
        self.last = None;
        self.highest_end = None;
        self.need_key = true;
        self.group += 1;
    }

    /// Removes one frame, and returns its size.
    fn take(&mut self, id: Id, changes: &mut Vec<Change>) -> Option<usize> {
        let entry = self.frames.remove(&id)?;
        self.shown.remove(&(entry.presentation, id));
        changes.push(Change::Removed(id.2));
        Some(entry.size)
    }

    /// Removes the frames shown from `start` to before `end`, and those that depend on them:
    /// all that follow in their group, in decode order, up to its next key frame. A frame of
    /// no duration in the group `keep` stays. Returns how many frames and bytes went.
    fn remove(
        &mut self,
        start: i64,
        end: i64,
        keep: Option<u64>,
        changes: &mut Vec<Change>,
    ) -> (usize, usize) {
        let (mut count, mut bytes) = (0, 0);
        if start >= end {
            return (count, bytes);
        }
        let first = (0, i64::MIN, 0);
        let hit: Vec<Id> = self
            .shown
            .range((start, first)..(end, first))
            .map(|&(_, id)| id)
            .filter(|id| Some(id.0) != keep || self.frames[id].duration > 0)
            .collect();
        for id in hit {
            // It may have gone as a dependant of an earlier one.
            let Some(size) = self.take(id, changes) else {
                continue;
            };
            (count, bytes) = (count + 1, bytes + size);
            while let Some((&next, entry)) = self.frames.range(id..).next() {
                if next.0 != id.0 || entry.key {
                    break;
                }
                bytes += self.take(next, changes).unwrap_or(0);
                count += 1;
            }
        }
        (count, bytes)
    }

    /// The presentation time of the first key frame shown at `time` or later.
    fn next_key(&self, time: i64) -> Option<i64> {
        self.shown
            .range((time, (0, i64::MIN, 0))..)
            .find(|(_, id)| self.frames[id].key)
            .map(|&(presentation, _)| presentation)
    }

    fn ranges(&self) -> Vec<(i64, i64)> {
        let mut ranges: Vec<(i64, i64)> = Vec::new();
        for &(start, id) in &self.shown {
            let end = start.saturating_add(self.frames[&id].duration);
            match ranges.last_mut() {
                Some(range) if start <= range.1.saturating_add(LARGEST_GAP) => {
                    range.1 = range.1.max(end)
                },
                _ => ranges.push((start, end)),
            }
        }
        ranges
    }
}

pub struct FrameList {
    tracks: Vec<TrackList>,
    /// `timestampOffset`.
    offset: i64,
    count: usize,
    bytes: usize,
    arrived: u64,
    changes: Vec<Change>,
    last_added: (i64, i64),
}

impl FrameList {
    /// For the tracks of an initialization segment, each with its ID and timescale.
    pub fn new(tracks: &[(u64, u32)]) -> FrameList {
        FrameList {
            tracks: tracks
                .iter()
                .map(|&(id, timescale)| TrackList {
                    id,
                    timescale: timescale.max(1),
                    frames: BTreeMap::new(),
                    shown: BTreeSet::new(),
                    last: None,
                    last_duration: 0,
                    highest_end: None,
                    need_key: true,
                    group: 0,
                })
                .collect(),
            offset: 0,
            count: 0,
            bytes: 0,
            arrived: 0,
            changes: Vec::new(),
            last_added: (0, 0),
        }
    }

    /// The presentation time and the duration of the frame that `add` last listed, in seconds.
    pub fn last_added(&self) -> (f64, f64) {
        (seconds(self.last_added.0), seconds(self.last_added.1))
    }

    /// The tracks of a further initialization segment, in the order of the first: their IDs
    /// and timescales may be others. Each goes on with a key frame.
    pub fn set_tracks(&mut self, tracks: &[(u64, u32)]) {
        for (track, &(id, timescale)) in self.tracks.iter_mut().zip(tracks) {
            (track.id, track.timescale) = (id, timescale.max(1));
        }
        self.reset();
    }

    /// The latest time at which a frame is shown, in seconds: the duration may not be set
    /// below it.
    pub fn last_start(&self) -> f64 {
        let last = self
            .tracks
            .iter()
            .filter_map(|track| track.shown.last())
            .map(|&(presentation, _)| presentation)
            .max();
        seconds(last.unwrap_or(0))
    }

    /// In seconds.
    pub fn set_timestamp_offset(&mut self, offset: f64) {
        self.offset = microseconds(offset);
    }

    /// The number of frames held.
    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// The bytes of the frames held.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// What `add`, `remove` and `evict` did to frames since the last call, in order. Take it
    /// after each of them, also after an error.
    pub fn take_changes(&mut self) -> Vec<Change> {
        std::mem::take(&mut self.changes)
    }

    /// Takes in one appended frame, in place of what it overlaps, and returns the number that
    /// `Change` calls it by. A frame of a track that the list does not have is passed over
    /// (`None`), and so is one that needs a frame that is not there.
    pub fn add(&mut self, frame: &Frame) -> Result<Option<u64>, Error> {
        let Some(index) = self.tracks.iter().position(|track| track.id == frame.track) else {
            return Ok(None);
        };
        let timescale = self.tracks[index].timescale;
        let time = |ticks| scaled(ticks, timescale).saturating_add(self.offset);
        let presentation = time(frame.presentation_time);
        let decode = time(frame.decode_time);
        let duration = scaled(frame.duration, timescale).max(0);

        // A step back, or a hole, in decode time: nothing is tied to what was before.
        let track = &self.tracks[index];
        if let Some((_, last, _)) = track.last &&
            (decode < last ||
                decode.saturating_sub(last) > track.last_duration.saturating_mul(2))
        {
            self.reset();
        }

        let track = &mut self.tracks[index];
        if track.need_key && !frame.key {
            return Ok(None);
        }
        track.need_key = false;

        let end = presentation.saturating_add(duration);
        let mut gone = (0, 0);
        // A group that starts inside a frame that is there ends it at that point. Only if
        // both start together does the new frame take its place.
        if track.last.is_none() {
            let under = track
                .shown
                .range(..(presentation, (0, i64::MIN, 0)))
                .next_back()
                .copied();
            if let Some((start, id)) = under &&
                let Some(entry) = track.frames.get_mut(&id) &&
                presentation < start.saturating_add(entry.duration)
            {
                // Containers round their times, so a microsecond counts as together.
                if presentation.saturating_sub(start) <= 1 {
                    gone = track.remove(start, start.saturating_add(1), None, &mut self.changes);
                } else {
                    entry.duration = presentation.saturating_sub(start);
                    self.changes
                        .push(Change::Cut(id.2, seconds(entry.duration)));
                }
            }
        }
        let from = match track.highest_end {
            None => Some(presentation),
            Some(highest) => (highest <= presentation).then_some(highest),
        };
        if let Some(from) = from {
            // A frame of no duration covers no time, so the next of its group does not
            // take its place, and what depends on it stays.
            let group = Some(track.group);
            let (count, bytes) = track.remove(from, end, group, &mut self.changes);
            gone = (gone.0 + count, gone.1 + bytes);
        }
        self.count -= gone.0;
        self.bytes -= gone.1;

        if self.count >= MAX_FRAMES {
            return Err(Error::TooLarge("the number of frames in one buffer"));
        }
        let number = self.arrived;
        let id = (track.group, decode, number);
        self.arrived += 1;
        track.frames.insert(
            id,
            Entry {
                presentation,
                duration,
                size: frame.data.len(),
                key: frame.key,
            },
        );
        track.shown.insert((presentation, id));
        self.last_added = (presentation, duration);
        track.last = Some(id);
        track.last_duration = duration;
        track.highest_end = Some(track.highest_end.map_or(end, |highest| highest.max(end)));
        self.count += 1;
        self.bytes += frame.data.len();
        Ok(Some(number))
    }

    /// What `abort()` and a new initialization segment do: the next frame of each track must
    /// be a key frame.
    pub fn reset(&mut self) {
        self.tracks.iter_mut().for_each(TrackList::break_off);
    }

    /// `remove(start, end)`, in seconds; `end` may be infinite. Each track loses what it
    /// shows from `start` up to its first key frame at `end` or later.
    pub fn remove(&mut self, start: f64, end: f64) {
        self.remove_microseconds(microseconds(start), microseconds(end));
    }

    fn remove_microseconds(&mut self, start: i64, end: i64) {
        for track in &mut self.tracks {
            let until = track.next_key(end).unwrap_or(i64::MAX);
            let (count, bytes) = track.remove(start, until, None, &mut self.changes);
            self.count -= count;
            self.bytes -= bytes;
            // Frames that would follow one that is gone cannot be decoded.
            if track.last.is_some_and(|id| !track.frames.contains_key(&id)) {
                track.break_off();
            }
        }
    }

    /// Makes room for the quota: drops the oldest frames, up to a key frame, until `wanted`
    /// bytes are free. The group at `position` (seconds) and all after it stay. Returns the
    /// bytes freed, which may be fewer than wanted.
    pub fn evict(&mut self, position: f64, wanted: usize) -> usize {
        let position = microseconds(position);
        // No track may lose the key frame that its frame at the position depends on.
        let limit = self
            .tracks
            .iter()
            .filter(|track| !track.frames.is_empty())
            .map(|track| {
                track
                    .shown
                    .range(..=(position, (u64::MAX, i64::MAX, u64::MAX)))
                    .rev()
                    .find(|(_, id)| track.frames[id].key)
                    .map_or(i64::MIN, |&(presentation, _)| presentation)
            })
            .min()
            .unwrap_or(i64::MIN);
        let before = self.bytes;
        while before - self.bytes < wanted {
            let oldest = self
                .tracks
                .iter()
                .filter_map(|track| track.shown.first())
                .map(|&(presentation, _)| presentation)
                .min();
            match oldest {
                Some(oldest) if oldest < limit => {
                    self.remove_microseconds(oldest, oldest.saturating_add(1))
                },
                _ => break,
            }
        }
        before - self.bytes
    }

    /// The highest end time of a frame, in seconds: the duration after `endOfStream`.
    pub fn highest_end(&self) -> f64 {
        let highest = self.tracks.iter().filter_map(|track| {
            let ranges = track.ranges();
            ranges.last().map(|range| range.1)
        });
        seconds(highest.max().unwrap_or(0))
    }

    /// <https://w3c.github.io/media-source/#dom-sourcebuffer-buffered>
    ///
    /// Where every track has frames, in seconds. Once the stream has `ended`, a track that
    /// stops early counts as lasting as long as the longest.
    pub fn buffered(&self, ended: bool) -> Vec<(f64, f64)> {
        let highest = microseconds(self.highest_end());
        let mut all: Option<Vec<(i64, i64)>> = None;
        for track in &self.tracks {
            let mut ranges = track.ranges();
            if ended && let Some(last) = ranges.last_mut() {
                last.1 = highest;
            }
            all = Some(match all {
                None => ranges,
                Some(before) => intersection(&before, &ranges),
            });
        }
        all.unwrap_or_default()
            .into_iter()
            .map(|(start, end)| (seconds(start), seconds(end)))
            .collect()
    }
}

/// Both lists are in order, and their ranges do not overlap each other.
fn intersection(a: &[(i64, i64)], b: &[(i64, i64)]) -> Vec<(i64, i64)> {
    let (mut i, mut j) = (0, 0);
    let mut both = Vec::new();
    while i < a.len() && j < b.len() {
        let start = a[i].0.max(b[j].0);
        let end = a[i].1.min(b[j].1);
        if start < end {
            both.push((start, end));
        }
        if a[i].1 < b[j].1 {
            i += 1;
        } else {
            j += 1;
        }
    }
    both
}

fn scaled(ticks: i64, timescale: u32) -> i64 {
    let time = i128::from(ticks) * i128::from(MICROSECONDS) / i128::from(timescale);
    time.clamp(i64::MIN.into(), i64::MAX.into()) as i64
}

/// A float that is out of range, infinity included, becomes the largest or smallest time.
fn microseconds(seconds: f64) -> i64 {
    (seconds * MICROSECONDS as f64).round() as i64
}

fn seconds(microseconds: i64) -> f64 {
    microseconds as f64 / MICROSECONDS as f64
}
