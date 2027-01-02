/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Reads what a page appends to a `SourceBuffer`: fragmented MP4 and WebM, in pieces of any
//! size. Out come the initialization segments (the tracks) and the coded frames, each with its
//! times and whether it is a key frame. Nothing is decoded here.
//!
//! The bytes are hostile: every length is checked before it is used, and what is held for a
//! segment that has not arrived whole is limited.
//!
//! <https://w3c.github.io/mse-byte-stream-format-isobmff/>
//! <https://w3c.github.io/mse-byte-stream-format-webm/>

#![forbid(unsafe_code)]

mod buffer;
mod frames;
mod mp4;
mod webm;

pub use buffer::{
    Appended, MAX_PICTURE_BYTES, MAX_SOUND_BYTES, MediaType, SegmentBuffer, Update,
    buffered_by_all, parse_type,
};
pub use frames::{Change, FrameList};

/// The largest initialization segment.
pub const MAX_INIT_SEGMENT: usize = 1024 * 1024;
/// The largest media segment (MP4) or block (WebM): what one picture buffer may hold.
pub const MAX_MEDIA_SEGMENT: usize = 150 * 1024 * 1024;
/// The most frames in one MP4 media segment, and from one call of
/// [`SegmentReader::append`]: as many as one buffer may list.
pub const MAX_FRAMES: usize = 500_000;
/// The most sound and picture tracks in one stream.
pub const MAX_TRACKS: usize = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Container {
    Mp4,
    WebM,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TrackKind {
    Audio,
    Video,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Codec {
    Aac,
    Mp3,
    Opus,
    Vorbis,
    Flac,
    H264,
    H265,
    Vp8,
    Vp9,
    Av1,
    /// The sample entry (MP4) or codec ID (WebM) of a codec that is not named above.
    Other(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub id: u64,
    pub kind: TrackKind,
    pub codec: Codec,
    /// What the decoder needs first, as the container holds it: the `AudioSpecificConfig` of
    /// AAC, the payload of `avcC`, `hvcC`, `vpcC`, `av1C`, `dOps` or `dfLa`, or the
    /// `CodecPrivate` of WebM.
    pub codec_data: Vec<u8>,
    /// Ticks in a second, for the times of this track's frames.
    pub timescale: u32,
    /// Sound only; 0 for pictures.
    pub channels: u32,
    pub sample_rate: u32,
    /// Pictures only; 0 for sound.
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct InitSegment {
    pub tracks: Vec<Track>,
    /// In seconds, if the segment says one.
    pub duration: Option<f64>,
}

/// One coded frame. The times are in the ticks of its track.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Frame {
    pub track: u64,
    pub presentation_time: i64,
    pub decode_time: i64,
    pub duration: i64,
    pub key: bool,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Segment {
    Init(InitSegment),
    Frame(Frame),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// The bytes are not what the byte stream format says.
    Broken(&'static str),
    /// Valid, but something that is not read here, such as encrypted frames.
    Unsupported(&'static str),
    /// One of the limits above.
    TooLarge(&'static str),
}

/// The segment parser of one `SourceBuffer`.
pub struct SegmentReader {
    container: Container,
    /// Bytes that have arrived and are not read yet.
    held: Vec<u8>,
    /// Bytes still to come of a part that is skipped, and so never held.
    skip: u64,
    mp4: mp4::Parser,
    webm: webm::Parser,
    error: Option<Error>,
}

impl SegmentReader {
    pub fn new(container: Container) -> Self {
        SegmentReader {
            container,
            held: Vec::new(),
            skip: 0,
            mp4: Default::default(),
            webm: Default::default(),
            error: None,
        }
    }

    /// Takes the next piece of the byte stream and adds to `out` what is complete with it. What
    /// was read before an error is in `out` too. After an error nothing more is read until
    /// [`Self::reset`].
    pub fn append(&mut self, mut bytes: &[u8], out: &mut Vec<Segment>) -> Result<(), Error> {
        if let Some(error) = self.error {
            return Err(error);
        }
        let skipped = self.skip.min(bytes.len() as u64);
        self.skip -= skipped;
        bytes = &bytes[skipped as usize..];
        self.held.extend_from_slice(bytes);

        let before = out.len();
        let mut used = 0;
        let result = loop {
            let input = &self.held[used..];
            let step = match self.container {
                Container::Mp4 => self.mp4.step(input, out),
                Container::WebM => self.webm.step(input, out),
            };
            // A few bytes can name many frames, segment after segment.
            if out.len() - before > MAX_FRAMES {
                break Err(Error::TooLarge("the number of frames in one append"));
            }
            match step {
                Ok(Step::Used(length)) => used += length,
                Ok(Step::Skip(length)) => {
                    let here = length.min(input.len() as u64);
                    used += here as usize;
                    self.skip = length - here;
                },
                Ok(Step::NeedMore) => break Ok(()),
                Err(error) => break Err(error),
            }
        };
        self.held.drain(..used);
        // A large segment leaves no large buffer behind. While one is still arriving, the buffer
        // is left alone, or each piece would copy all of it.
        if used > 0 {
            self.held.shrink_to(MAX_INIT_SEGMENT);
        }
        if let Err(error) = result {
            self.error = Some(error);
            self.held = Vec::new();
        }
        result
    }

    /// Gives out the WebM frames that wait for the next one to tell their duration, for the end
    /// of the stream.
    pub fn flush(&mut self, out: &mut Vec<Segment>) {
        self.webm.flush(out);
    }

    /// Drops the segment that has not arrived whole, as `SourceBuffer.abort()` does. The tracks
    /// of the last initialization segment stay. A WebM frame that waits for its duration is
    /// dropped too, but `abort()` has to keep complete frames: call [`Self::flush`] first.
    pub fn reset(&mut self) {
        self.held = Vec::new();
        self.skip = 0;
        self.error = None;
        self.webm.reset();
    }

    /// A media segment has begun and not ended: an MP4 `moof` that waits for its media data,
    /// or a WebM cluster. One of unknown length ends only with what follows it.
    pub fn in_media_segment(&self) -> bool {
        match self.container {
            // A `moof` box is held until its `mdat` box has arrived.
            Container::Mp4 => self.held.get(4..8) == Some(b"moof"),
            Container::WebM => self.webm.in_cluster(),
        }
    }

    /// The bytes held for what has not arrived whole.
    pub fn held(&self) -> usize {
        self.held.len()
    }
}

/// What a parser did with the start of its input.
enum Step {
    /// It read this many bytes. Never 0.
    Used(usize),
    /// This many bytes are of no use, and may not all be there yet.
    Skip(u64),
    NeedMore,
}

/// A big-endian number of up to 8 bytes.
fn number(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(0, |number, byte| (number << 8) | u64::from(*byte))
}
