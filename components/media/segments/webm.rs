/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! WebM: the part of Matroska (RFC 9559) that a byte stream has, in EBML (RFC 8794).
//!
//! The segment and its clusters are entered and their children read one by one, so that a
//! cluster of unknown length, as in a live stream, needs no case of its own.

use crate::{
    Codec, Error, Frame, InitSegment, MAX_INIT_SEGMENT, MAX_MEDIA_SEGMENT, MAX_TRACKS, Segment,
    Step, Track, TrackKind, number,
};

const EBML: u32 = 0x1A45_DFA3;
const SEGMENT: u32 = 0x1853_8067;
const SEEK_HEAD: u32 = 0x114D_9B74;
const INFO: u32 = 0x1549_A966;
const TRACKS: u32 = 0x1654_AE6B;
const CLUSTER: u32 = 0x1F43_B675;
const CUES: u32 = 0x1C53_BB6B;
const CHAPTERS: u32 = 0x1043_A770;
const ATTACHMENTS: u32 = 0x1941_A469;
const TAGS: u32 = 0x1254_C367;
const VOID: u32 = 0xEC;
const CRC: u32 = 0xBF;
const TIMESTAMP: u32 = 0xE7;
const POSITION: u32 = 0xA7;
const PREVIOUS_SIZE: u32 = 0xAB;
const SIMPLE_BLOCK: u32 = 0xA3;
const BLOCK_GROUP: u32 = 0xA0;
const BLOCK: u32 = 0xA1;
const BLOCK_DURATION: u32 = 0x9B;
const REFERENCE_BLOCK: u32 = 0xFB;

/// The times of WebM frames are given in nanoseconds.
const NANOSECONDS: u32 = 1_000_000_000;
/// The duration of a frame of which nothing says how long it is.
const GUESSED_DURATION: i64 = 63_000_000;
const MAX_TIME: i64 = 1 << 60;

const SHORT: Error = Error::Broken("a WebM element is shorter than its fields");
const TIME: Error = Error::Broken("a WebM time is out of range");

struct TrackState {
    number: u64,
    /// In nanoseconds, from `DefaultDuration`.
    default_duration: Option<i64>,
    last_duration: Option<i64>,
    /// A frame that waits for the next one, whose time tells its duration.
    waiting: Option<Frame>,
}

#[derive(Default)]
pub(crate) struct Parser {
    /// Nanoseconds in a tick of the cluster and block times.
    scale: Option<i64>,
    duration: Option<f64>,
    tracks: Vec<TrackState>,
    /// Bytes of the initialization segment so far.
    init_length: u64,
    /// Inside a cluster: its time, if it has come, and the bytes left, if its length is known.
    in_cluster: bool,
    cluster_time: Option<i64>,
    cluster_left: Option<u64>,
}

/// A number of variable length (RFC 8794, section 4): its value with the marker bit taken off,
/// its length, and whether all its value bits are ones.
fn variable(input: &[u8], longest: usize) -> Result<Option<(u64, usize, bool)>, Error> {
    let Some(&first) = input.first() else {
        return Ok(None);
    };
    let length = first.leading_zeros() as usize + 1;
    if length > longest {
        return Err(Error::Broken("a WebM number is too long"));
    }
    let Some(bytes) = input.get(..length) else {
        return Ok(None);
    };
    let marker = 1u64 << (7 * length);
    let value = number(bytes) & (marker - 1);
    Ok(Some((value, length, value == marker - 1)))
}

/// The ID, the header length and the body length (`None`: not known) of the element at the
/// front of `input`, if the header is there.
fn header(input: &[u8]) -> Result<Option<(u32, usize, Option<u64>)>, Error> {
    let Some((_, id_length, _)) = variable(input, 4)? else {
        return Ok(None);
    };
    let id = number(&input[..id_length]) as u32;
    let Some((size, size_length, unknown)) = variable(&input[id_length..], 8)? else {
        return Ok(None);
    };
    Ok(Some((
        id,
        id_length + size_length,
        (!unknown).then_some(size),
    )))
}

/// The elements inside an element that has arrived whole.
fn children(mut input: &[u8]) -> impl Iterator<Item = Result<(u32, &[u8]), Error>> {
    std::iter::from_fn(move || {
        if input.is_empty() {
            return None;
        }
        let child = match header(input) {
            Ok(Some((id, start, Some(size)))) if size <= (input.len() - start) as u64 => {
                let (whole, rest) = input.split_at(start + size as usize);
                input = rest;
                Ok((id, &whole[start..]))
            },
            result => {
                input = &[];
                Err(result.err().unwrap_or(SHORT))
            },
        };
        Some(child)
    })
}

fn unsigned(body: &[u8]) -> Result<u64, Error> {
    if body.len() > 8 {
        return Err(Error::Broken("a WebM integer is too long"));
    }
    Ok(number(body))
}

fn float(body: &[u8]) -> Result<f64, Error> {
    match body.len() {
        0 => Ok(0.0),
        4 => Ok(f64::from(f32::from_bits(number(body) as u32))),
        8 => Ok(f64::from_bits(number(body))),
        _ => Err(Error::Broken("a WebM float has a wrong length")),
    }
}

fn small(value: u64) -> Result<u32, Error> {
    u32::try_from(value).map_err(|_| Error::Broken("a WebM value is out of range"))
}

impl Parser {
    pub(crate) fn step(&mut self, input: &[u8], out: &mut Vec<Segment>) -> Result<Step, Error> {
        if self.in_cluster && self.cluster_left == Some(0) {
            self.end_cluster(out);
        }
        let Some((id, header_length, size)) = header(input)? else {
            return Ok(Step::NeedMore);
        };
        // These cannot be inside a cluster, so they end one of unknown length.
        let top = matches!(
            id,
            EBML | SEGMENT |
                SEEK_HEAD |
                INFO |
                TRACKS |
                CLUSTER |
                CUES |
                CHAPTERS |
                ATTACHMENTS |
                TAGS
        );
        if top && self.in_cluster {
            if self.cluster_left.is_some() {
                return Err(Error::Broken("a WebM cluster ends early"));
            }
            self.end_cluster(out);
        }

        match id {
            SEGMENT => {
                self.init_length += header_length as u64;
                return Ok(Step::Used(header_length));
            },
            CLUSTER => {
                if self.tracks.is_empty() {
                    return Err(Error::Broken("a WebM cluster before the tracks"));
                }
                self.in_cluster = true;
                self.cluster_time = None;
                self.cluster_left = size;
                return Ok(Step::Used(header_length));
            },
            _ => {},
        }

        let size = size.ok_or(Error::Broken("a WebM element of unknown length"))?;
        let whole = size.saturating_add(header_length as u64);
        if let Some(left) = self.cluster_left.filter(|_| self.in_cluster) {
            let left = left
                .checked_sub(whole)
                .ok_or(Error::Broken("a WebM element is longer than its cluster"))?;
            // Counted only when the element is read, below.
            let step = self.element(id, input, header_length, whole, out)?;
            if !matches!(step, Step::NeedMore) {
                self.cluster_left = Some(left);
            }
            return Ok(step);
        }
        self.element(id, input, header_length, whole, out)
    }

    /// An element that has a length and is not entered.
    fn element(
        &mut self,
        id: u32,
        input: &[u8],
        header_length: usize,
        whole: u64,
        out: &mut Vec<Segment>,
    ) -> Result<Step, Error> {
        let limit = match id {
            EBML | INFO | TRACKS => MAX_INIT_SEGMENT,
            TIMESTAMP | SIMPLE_BLOCK | BLOCK_GROUP => MAX_MEDIA_SEGMENT,
            SEEK_HEAD | CUES | CHAPTERS | ATTACHMENTS | TAGS | VOID | CRC | POSITION |
            PREVIOUS_SIZE => return Ok(Step::Skip(whole)),
            // Once the stream has begun, what is not known is passed over, as the byte stream
            // format asks.
            _ if self.init_length > 0 => return Ok(Step::Skip(whole)),
            _ => return Err(Error::Broken("an unknown WebM element")),
        };
        if whole > limit as u64 {
            return Err(Error::TooLarge("a WebM element"));
        }
        let Some(body) = input.get(header_length..whole as usize) else {
            return Ok(Step::NeedMore);
        };
        match id {
            EBML => {
                // A new initialization segment.
                self.flush(out);
                self.tracks.clear();
                self.scale = None;
                self.duration = None;
                self.init_length = whole;
            },
            INFO => self.info(body, whole)?,
            TRACKS => {
                let init = self.tracks(body, whole)?;
                out.push(Segment::Init(init));
            },
            _ if !self.in_cluster => {
                return Err(Error::Broken("a WebM block outside a cluster"));
            },
            TIMESTAMP => {
                let time = i64::try_from(unsigned(body)?)
                    .ok()
                    .and_then(|time| time.checked_mul(self.scale?))
                    .filter(|time| *time <= MAX_TIME)
                    .ok_or(TIME)?;
                self.cluster_time = Some(time);
            },
            SIMPLE_BLOCK => self.block(body, None, None, out)?,
            BLOCK_GROUP => {
                let mut block = None;
                let mut duration = None;
                let mut key = true;
                for found in children(body) {
                    match found? {
                        (BLOCK, body) => block = Some(body),
                        (BLOCK_DURATION, body) => duration = Some(unsigned(body)?),
                        (REFERENCE_BLOCK, _) => key = false,
                        _ => {},
                    }
                }
                let block = block.ok_or(Error::Broken("a WebM block group without a block"))?;
                self.block(block, Some(key), duration, out)?;
            },
            _ => {},
        }
        Ok(Step::Used(whole as usize))
    }

    fn count_init(&mut self, length: u64) -> Result<(), Error> {
        self.init_length += length;
        if self.init_length > MAX_INIT_SEGMENT as u64 {
            return Err(Error::TooLarge("the initialization segment"));
        }
        Ok(())
    }

    fn info(&mut self, body: &[u8], whole: u64) -> Result<(), Error> {
        self.count_init(whole)?;
        let mut scale = 1_000_000;
        let mut duration = None;
        for found in children(body) {
            match found? {
                (0x2AD7B1, body) => scale = unsigned(body)?,
                (0x4489, body) => duration = Some(float(body)?),
                _ => {},
            }
        }
        if scale == 0 || scale > u64::from(NANOSECONDS) {
            return Err(TIME);
        }
        self.scale = Some(scale as i64);
        self.duration = duration
            .map(|ticks| ticks * scale as f64 / f64::from(NANOSECONDS))
            .filter(|seconds| seconds.is_finite() && *seconds > 0.0);
        Ok(())
    }

    fn tracks(&mut self, body: &[u8], whole: u64) -> Result<InitSegment, Error> {
        self.count_init(whole)?;
        if self.scale.is_none() {
            return Err(Error::Broken("WebM tracks before the segment information"));
        }
        self.tracks.clear();
        let mut tracks = Vec::new();
        for found in children(body) {
            // TrackEntry
            let (0xAE, entry) = found? else {
                continue;
            };
            let Some((track, default_duration)) = track_entry(entry)? else {
                continue;
            };
            if tracks.len() == MAX_TRACKS {
                return Err(Error::TooLarge("the number of tracks"));
            }
            self.tracks.push(TrackState {
                number: track.id,
                default_duration,
                last_duration: None,
                waiting: None,
            });
            tracks.push(track);
        }
        if tracks.is_empty() {
            return Err(Error::Broken("no sound or picture track"));
        }
        Ok(InitSegment {
            tracks,
            duration: self.duration,
        })
    }

    /// A `SimpleBlock` (`key` is `None`) or the `Block` of a group, with their frames.
    fn block(
        &mut self,
        body: &[u8],
        key: Option<bool>,
        duration: Option<u64>,
        out: &mut Vec<Segment>,
    ) -> Result<(), Error> {
        let (number, length, _) = variable(body, 8)?.ok_or(SHORT)?;
        let [high, low, flags, data @ ..] = &body[length..] else {
            return Err(SHORT);
        };
        let scale = self.scale.ok_or(TIME)?;
        let time = i64::from(i16::from_be_bytes([*high, *low])) * scale +
            self.cluster_time
                .ok_or(Error::Broken("a WebM block before its cluster's time"))?;
        let frames = unlace(data, (flags >> 1) & 3)?;
        let key = key.unwrap_or(flags & 0x80 != 0);
        // A track of another kind, such as text.
        let Some(track) = self.tracks.iter_mut().find(|track| track.number == number) else {
            return Ok(());
        };

        let count = frames.len() as i64;
        let duration = match duration {
            Some(ticks) => Some(
                i64::try_from(ticks)
                    .ok()
                    .and_then(|ticks| ticks.checked_mul(scale))
                    .filter(|duration| *duration <= MAX_TIME)
                    .ok_or(TIME)? /
                    count,
            ),
            None => track.default_duration,
        };
        if let Some(mut waiting) = track.waiting.take() {
            let passed = time - waiting.presentation_time;
            waiting.duration = if passed > 0 {
                passed
            } else {
                track.last_duration.unwrap_or(GUESSED_DURATION)
            };
            track.last_duration = Some(waiting.duration);
            out.push(Segment::Frame(waiting));
        }
        for (index, data) in frames.into_iter().enumerate() {
            // The frames of one block follow each other.
            let each = duration.or(track.last_duration).unwrap_or(GUESSED_DURATION);
            let start = time + index as i64 * each.min(MAX_TIME / count);
            let frame = Frame {
                track: number,
                presentation_time: start,
                decode_time: start,
                duration: each,
                key,
                data: data.to_vec(),
            };
            if duration.is_none() && index as i64 == count - 1 {
                track.waiting = Some(frame);
            } else {
                out.push(Segment::Frame(frame));
            }
        }
        Ok(())
    }

    fn end_cluster(&mut self, out: &mut Vec<Segment>) {
        self.in_cluster = false;
        self.flush(out);
    }

    /// Gives out the frames that wait, with a duration taken from the frames before.
    pub(crate) fn flush(&mut self, out: &mut Vec<Segment>) {
        for track in &mut self.tracks {
            if let Some(mut waiting) = track.waiting.take() {
                waiting.duration = track.last_duration.unwrap_or(GUESSED_DURATION);
                out.push(Segment::Frame(waiting));
            }
        }
    }

    pub(crate) fn in_cluster(&self) -> bool {
        self.in_cluster
    }

    pub(crate) fn reset(&mut self) {
        self.in_cluster = false;
        for track in &mut self.tracks {
            track.waiting = None;
            track.last_duration = None;
        }
    }
}

/// A `TrackEntry` that is sound or pictures, with its default duration.
fn track_entry(entry: &[u8]) -> Result<Option<(Track, Option<i64>)>, Error> {
    let mut track = Track {
        id: 0,
        kind: TrackKind::Audio,
        codec: Codec::Other(String::new()),
        codec_data: Vec::new(),
        timescale: NANOSECONDS,
        channels: 0,
        sample_rate: 0,
        width: 0,
        height: 0,
    };
    let mut kind = 0;
    let mut encoded = false;
    let mut default_duration = None;
    let (mut channels, mut sample_rate) = (1, 8000.0);
    for found in children(entry) {
        let (id, body) = found?;
        match id {
            0xD7 => track.id = unsigned(body)?,
            0x83 => kind = unsigned(body)?,
            // CodecID
            0x86 => {
                let name = String::from_utf8_lossy(body);
                track.codec = match name.trim_end_matches('\0') {
                    "A_OPUS" => Codec::Opus,
                    "A_VORBIS" => Codec::Vorbis,
                    "V_VP8" => Codec::Vp8,
                    "V_VP9" => Codec::Vp9,
                    "V_AV1" => Codec::Av1,
                    other => Codec::Other(other.into()),
                };
            },
            0x63A2 => track.codec_data = body.to_vec(),
            // DefaultDuration
            0x23E383 => {
                default_duration = i64::try_from(unsigned(body)?)
                    .ok()
                    .filter(|duration| *duration > 0 && *duration <= MAX_TIME);
            },
            // ContentEncodings: compression or encryption.
            0x6D80 => encoded = true,
            // Video
            0xE0 => {
                for found in children(body) {
                    match found? {
                        (0xB0, body) => track.width = small(unsigned(body)?)?,
                        (0xBA, body) => track.height = small(unsigned(body)?)?,
                        _ => {},
                    }
                }
            },
            // Audio
            0xE1 => {
                for found in children(body) {
                    match found? {
                        (0xB5, body) => sample_rate = float(body)?,
                        (0x9F, body) => channels = small(unsigned(body)?)?,
                        _ => {},
                    }
                }
            },
            _ => {},
        }
    }
    track.kind = match kind {
        1 => TrackKind::Video,
        2 => TrackKind::Audio,
        _ => return Ok(None),
    };
    if encoded {
        return Err(Error::Unsupported("compressed or encrypted frames"));
    }
    if track.kind == TrackKind::Audio {
        track.channels = channels;
        track.sample_rate = sample_rate as u32;
    }
    Ok(Some((track, default_duration)))
}

/// The frames of a block (RFC 9559, section 10.3).
fn unlace(data: &[u8], lacing: u8) -> Result<Vec<&[u8]>, Error> {
    const WRONG: Error = Error::Broken("the lacing of a WebM block is wrong");
    if lacing == 0 {
        return Ok(vec![data]);
    }
    let (&more, mut data) = data.split_first().ok_or(WRONG)?;
    let count = usize::from(more) + 1;
    let mut sizes = Vec::with_capacity(count);
    match lacing {
        // Xiph: each size is a sum of bytes, ended by one below 255.
        1 => {
            for _ in 1..count {
                let mut size = 0;
                loop {
                    let (&byte, rest) = data.split_first().ok_or(WRONG)?;
                    data = rest;
                    size += usize::from(byte);
                    if byte != 255 {
                        break;
                    }
                }
                sizes.push(size);
            }
        },
        // EBML: the first size, then the difference of each to the one before.
        3 => {
            let mut size = 0i64;
            for index in 1..count {
                let (value, length, _) = variable(data, 8)?.ok_or(WRONG)?;
                data = &data[length..];
                let value = value as i64;
                size = if index == 1 {
                    value
                } else {
                    size + value - ((1i64 << (7 * length - 1)) - 1)
                };
                if size < 0 || size > data.len() as i64 {
                    return Err(WRONG);
                }
                sizes.push(size as usize);
            }
        },
        // Fixed: all frames are as long.
        _ => {
            if !data.len().is_multiple_of(count) {
                return Err(WRONG);
            }
            sizes.resize(count - 1, data.len() / count);
        },
    }
    let mut frames = Vec::with_capacity(count);
    for size in sizes {
        let (frame, rest) = data.split_at_checked(size).ok_or(WRONG)?;
        frames.push(frame);
        data = rest;
    }
    frames.push(data);
    Ok(frames)
}
