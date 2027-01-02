/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What one `SourceBuffer` does with the bytes it is given: the segment reader, the list of
//! the frames, what a further initialization segment must repeat, and the limit on bytes.
//!
//! The bytes of the frames are not kept here. Those of sound are given out for a player, with
//! what the list did to them later ([`SegmentBuffer::take_updates`]). Pictures are not played
//! yet (issue #2699), so theirs are dropped.

use crate::{
    Change, Codec, Container, Error, FrameList, InitSegment, MAX_FRAMES, Segment, SegmentReader,
    Track, TrackKind,
};

/// What the holder of the frames' bytes has to follow, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Update {
    /// The sound track of an initialization segment.
    Sound(Track),
    /// A sound frame that was listed. Times are in seconds, with `timestampOffset`.
    Frame {
        number: u64,
        time: f64,
        duration: f64,
        key: bool,
        data: Vec<u8>,
    },
    /// What became of frames that were listed before.
    Change(Change),
}

/// The bytes that one buffer of sound may hold.
pub const MAX_SOUND_BYTES: usize = 12 * 1024 * 1024;
/// The bytes that one buffer with pictures may hold.
pub const MAX_PICTURE_BYTES: usize = 150 * 1024 * 1024;

/// The MIME type of a `SourceBuffer`.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaType {
    pub container: Container,
    /// A `video/` type, which may hold sound too.
    pub video: bool,
}

/// Reads a type such as `audio/webm; codecs="opus"`. `None` unless the container has a reader
/// and every codec goes in it and in that kind of type. The codecs must be named.
pub fn parse_type(media_type: &str) -> Option<MediaType> {
    let mut parts = media_type.split(';');
    let essence = parts.next()?.trim().to_ascii_lowercase();
    let (kind, subtype) = essence.split_once('/')?;
    let video = match kind {
        "audio" => false,
        "video" => true,
        _ => return None,
    };
    let container = match subtype {
        "mp4" => Container::Mp4,
        "webm" => Container::WebM,
        _ => return None,
    };
    let codecs = parts.find_map(|parameter| {
        let (name, value) = parameter.split_once('=')?;
        name.trim()
            .eq_ignore_ascii_case("codecs")
            .then(|| value.trim().trim_matches('"'))
    })?;
    let known = codecs.split(',').all(|codec| {
        let codec = codec.trim().to_ascii_lowercase();
        let family = codec.split('.').next().unwrap_or_default();
        let sound = match container {
            Container::Mp4 => matches!(family, "mp4a" | "mp3" | "opus" | "flac"),
            Container::WebM => matches!(family, "opus" | "vorbis"),
        };
        let picture = match container {
            Container::Mp4 => {
                matches!(family, "avc1" | "avc3" | "hev1" | "hvc1" | "vp09" | "av01")
            },
            Container::WebM => matches!(family, "vp8" | "vp9" | "vp09" | "av01"),
        };
        sound || (video && picture)
    });
    known.then_some(MediaType { container, video })
}

/// What an append told beside its frames.
#[derive(Debug, Default, PartialEq)]
pub struct Appended {
    /// The first initialization segment arrived, with this duration in seconds if it says one.
    pub first_init: Option<Option<f64>>,
}

pub struct SegmentBuffer {
    media_type: MediaType,
    reader: SegmentReader,
    /// The tracks of the first initialization segment, with the IDs of the last.
    tracks: Vec<Track>,
    list: FrameList,
    /// `timestampOffset`, in seconds.
    offset: f64,
    updates: Vec<Update>,
}

impl SegmentBuffer {
    pub fn new(media_type: MediaType) -> SegmentBuffer {
        SegmentBuffer {
            reader: SegmentReader::new(media_type.container),
            media_type,
            tracks: Vec::new(),
            list: FrameList::new(&[]),
            offset: 0.,
            updates: Vec::new(),
        }
    }

    /// What has happened to sound since the last call. Take it after each call that changes the
    /// buffer, also after an error.
    pub fn take_updates(&mut self) -> Vec<Update> {
        std::mem::take(&mut self.updates)
    }

    fn note_changes(&mut self) {
        let changes = self.list.take_changes();
        self.updates.extend(changes.into_iter().map(Update::Change));
    }

    /// The bytes that count against the limit: the frames listed, and what has not arrived
    /// whole.
    pub fn bytes(&self) -> usize {
        self.list.bytes() + self.reader.held()
    }

    pub fn limit(&self) -> usize {
        if self.media_type.video {
            MAX_PICTURE_BYTES
        } else {
            MAX_SOUND_BYTES
        }
    }

    pub fn in_media_segment(&self) -> bool {
        self.reader.in_media_segment()
    }

    pub fn frames(&self) -> &FrameList {
        &self.list
    }

    pub fn timestamp_offset(&self) -> f64 {
        self.offset
    }

    pub fn set_timestamp_offset(&mut self, offset: f64) {
        self.offset = offset;
        self.list.set_timestamp_offset(offset);
    }

    /// Before an append of `length` bytes: drops frames from before `position` (seconds) if
    /// the limits ask for it. `false` if there is no room even so.
    pub fn make_room(&mut self, position: f64, length: usize) -> bool {
        let over = self
            .bytes()
            .saturating_add(length)
            .saturating_sub(self.limit());
        if over > 0 {
            self.list.evict(position, over);
        }
        if self.list.len() >= MAX_FRAMES {
            self.list.evict(position, self.list.bytes() / 8 + 1);
        }
        self.note_changes();
        self.list.len() < MAX_FRAMES && self.bytes().saturating_add(length) <= self.limit()
    }

    /// Takes in the next piece of the byte stream. What was complete before an error is taken
    /// in, and `appended` says what it told.
    pub fn append(&mut self, bytes: &[u8], appended: &mut Appended) -> Result<(), Error> {
        let mut segments = Vec::new();
        let read = self.reader.append(bytes, &mut segments);
        self.take_in(segments, appended).and(read)
    }

    /// Lists the frame that waits for the next one to tell its duration (WebM).
    pub fn flush(&mut self) -> Result<(), Error> {
        let mut segments = Vec::new();
        self.reader.flush(&mut segments);
        self.take_in(segments, &mut Appended::default())
    }

    /// `abort()`: complete frames are kept, the rest of the segment is dropped, and each
    /// track goes on with a key frame.
    pub fn abort(&mut self) {
        // A full list takes no more: the frame is lost then, as `abort` may not fail.
        let _ = self.flush();
        self.reader.reset();
        self.list.reset();
    }

    /// `remove(start, end)`, in seconds.
    pub fn remove(&mut self, start: f64, end: f64) {
        self.list.remove(start, end);
        self.note_changes();
    }

    fn take_in(&mut self, segments: Vec<Segment>, appended: &mut Appended) -> Result<(), Error> {
        let mut result = Ok(());
        for segment in segments {
            result = match segment {
                Segment::Init(init) => self.init_segment(init, appended),
                Segment::Frame(frame) => {
                    let added = self.list.add(&frame);
                    // What the frame replaced comes before it.
                    self.note_changes();
                    added.map(|number| {
                        // Two tracks of sound would go to one decoder.
                        let sound = self.sound().is_some_and(|track| track.id == frame.track);
                        if let Some(number) = number.filter(|_| sound) {
                            let (time, duration) = self.list.last_added();
                            self.updates.push(Update::Frame {
                                number,
                                time,
                                duration,
                                key: frame.key,
                                data: frame.data,
                            });
                        }
                    })
                },
            };
            if result.is_err() {
                break;
            }
        }
        result
    }

    /// <https://w3c.github.io/media-source/#sourcebuffer-init-segment-received>
    fn init_segment(&mut self, init: InitSegment, appended: &mut Appended) -> Result<(), Error> {
        let mut new = init.tracks;
        let allowed = |track: &Track| {
            !matches!(track.codec, Codec::Other(_)) &&
                (self.media_type.video || track.kind == TrackKind::Audio)
        };
        if new.is_empty() || !new.iter().all(allowed) {
            return Err(Error::Unsupported("a track that the type does not allow"));
        }
        if self.tracks.is_empty() {
            self.list = FrameList::new(&ids(&new));
            self.list.set_timestamp_offset(self.offset);
            self.tracks = new;
            self.note_sound();
            appended.first_init = Some(init.duration);
            return Ok(());
        }
        // The same tracks again, in any order. A track that is alone of its kind may have
        // another ID; two of one kind are told apart by their IDs.
        let changed = Error::Broken("the tracks differ from the first initialization segment");
        if new.len() != self.tracks.len() {
            return Err(changed);
        }
        let mut matched = Vec::new();
        for old in &self.tracks {
            let fits = |track: &Track| track.kind == old.kind && track.codec == old.codec;
            let index = new
                .iter()
                .position(|track| fits(track) && track.id == old.id)
                .or_else(|| {
                    let of_its_kind = self.tracks.iter().filter(|track| track.kind == old.kind);
                    let alone = of_its_kind.count() == 1;
                    new.iter().position(fits).filter(|_| alone)
                })
                .ok_or(changed)?;
            matched.push(new.remove(index));
        }
        self.list.set_tracks(&ids(&matched));
        self.tracks = matched;
        self.note_sound();
        Ok(())
    }

    /// The first sound track: one is played.
    fn sound(&self) -> Option<&Track> {
        self.tracks
            .iter()
            .find(|track| track.kind == TrackKind::Audio)
    }

    fn note_sound(&mut self) {
        let sound = self.sound().cloned();
        self.updates.extend(sound.map(Update::Sound));
    }
}

fn ids(tracks: &[Track]) -> Vec<(u64, u32)> {
    tracks
        .iter()
        .map(|track| (track.id, track.timescale))
        .collect()
}

/// The element's `buffered`, from the ranges of each active buffer: where all of them have
/// something. Once the stream has `ended`, each one's last range goes on to the highest end of
/// all.
///
/// <https://w3c.github.io/media-source/#htmlmediaelement-extensions-buffered>
pub fn buffered_by_all(mut lists: Vec<Vec<(f64, f64)>>, ended: bool) -> Vec<(f64, f64)> {
    let highest = lists
        .iter()
        .filter_map(|list| list.last())
        .map(|range| range.1)
        .fold(0., f64::max);
    if highest <= 0. {
        return Vec::new();
    }
    let mut all = vec![(0., highest)];
    for list in &mut lists {
        if ended && let Some(last) = list.last_mut() {
            last.1 = highest;
        }
        all = intersect(&all, list);
    }
    all
}

/// Where both lists of ranges have something. Each is in order and does not overlap itself.
fn intersect(a: &[(f64, f64)], b: &[(f64, f64)]) -> Vec<(f64, f64)> {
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
