// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Reading a container: bytes in, tracks and packets out. It knows nothing of the player, so
//! that a video decoder and Media Source Extensions can take packets from it too.

use std::io::{self, Read, Seek, SeekFrom};

use symphonia::core::codecs::CodecParameters;
use symphonia::core::common::Limit;
use symphonia::core::formats::probe::{Hint, Probe};
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, Track};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::packet::Packet;
use symphonia::core::units::Time;

use crate::keyframe::is_key_frame;
use crate::mp4;

/// What a tag or a picture inside a file may take, where Symphonia looks at a limit.
const TAG_LIMIT: usize = 1024 * 1024;

pub struct Reader {
    format: Box<dyn FormatReader>,
    /// The tracks with the codecs that Symphonia leaves out, if it left any out.
    named_tracks: Option<Vec<Track>>,
}

/// One packet of one track, with its times in seconds.
pub struct TimedPacket {
    pub packet: Packet,
    /// Its time, if the track says how long its ticks are. From WebM it is when the packet is
    /// presented. From MP4 it is when the packet is decoded: Symphonia applies neither `ctts` nor
    /// edit lists, so with B-frames or an edit list the packet is presented at another time.
    pub time: Option<f64>,
    pub duration: Option<f64>,
    /// Decoding can start here. True for every packet that is not a picture.
    pub key: bool,
}

/// A source that says that it cannot be sought in, for the WebM reader. Else that reader goes to
/// the end of the file for the cues as it opens, and fails on a file that breaks off before them.
/// The cues are not used: see [`Reader::is_webm`].
struct Forward(Box<dyn MediaSource>);

impl Read for Forward {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.read(buffer)
    }
}

impl Seek for Forward {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.0.seek(to)
    }
}

impl MediaSource for Forward {
    fn is_seekable(&self) -> bool {
        false
    }

    fn byte_len(&self) -> Option<u64> {
        self.0.byte_len()
    }
}

/// Whether the file begins as a WebM or Matroska file does. The source is left where it was.
fn begins_as_webm(source: &mut dyn MediaSource) -> io::Result<bool> {
    if !source.is_seekable() {
        return Ok(false);
    }
    let start = source.stream_position()?;
    let mut magic = [0; 4];
    let found = source.read_exact(&mut magic).is_ok() && magic == [0x1a, 0x45, 0xdf, 0xa3];
    source.seek(SeekFrom::Start(start))?;
    Ok(found)
}

fn probe() -> Probe {
    let mut probe = Probe::new();
    symphonia::default::register_enabled_formats(&mut probe);
    probe
}

impl Reader {
    pub fn open(mut source: Box<dyn MediaSource>) -> symphonia::core::errors::Result<Self> {
        let codecs = mp4::video_codecs(source.as_mut())?;
        if begins_as_webm(source.as_mut())? {
            source = Box::new(Forward(source));
        }
        let stream = MediaSourceStream::new(source, Default::default());
        let format = probe().probe(
            &Hint::new(),
            stream,
            FormatOptions::default(),
            MetadataOptions::default()
                .limit_tag_bytes(Limit::Maximum(TAG_LIMIT))
                .limit_visual_bytes(Limit::Maximum(TAG_LIMIT)),
        )?;
        let named_tracks = (!codecs.is_empty()).then(|| {
            let mut tracks = format.tracks().to_vec();
            for track in &mut tracks {
                let Some(CodecParameters::Video(video)) = &mut track.codec_params else {
                    continue;
                };
                if let Some(&(_, codec)) = codecs.iter().find(|(id, _)| *id == track.id) {
                    video.codec = codec;
                }
            }
            tracks
        });
        Ok(Self {
            format,
            named_tracks,
        })
    }

    /// Whether a seek has to start from a reader that was opened anew. The FLAC reader keeps
    /// what it had read before, and loses sound by it. The MP4 reader cannot go back after it
    /// has reached the end. The WebM reader keeps laced frames, and without cues it searches
    /// forward only, but says that it went back.
    pub fn seeks_only_when_new(&self) -> bool {
        matches!(self.format.format_info().short_name, "flac" | "isomp4") || self.is_webm()
    }

    /// Whether the file is WebM or Matroska. Such a reader is not asked to seek: Symphonia's
    /// seek by cues gives packets the wrong times when a cue points into the middle of a
    /// cluster, as FFmpeg writes them. What comes before the place is read and passed over.
    pub fn is_webm(&self) -> bool {
        self.format.format_info().short_name == "matroska"
    }

    /// The length that the file gives for all of it, in seconds. A WebM file gives no track a
    /// length of its own.
    pub fn length(&self) -> Option<f64> {
        let info = self.format.media_info();
        info.time_base
            .zip(info.duration)
            .and_then(|(base, duration)| base.calc_duration(duration))
            .map(|time| time.as_secs_f64())
            .filter(|length| *length > 0.)
    }

    pub fn tracks(&self) -> &[Track] {
        self.named_tracks
            .as_deref()
            .unwrap_or_else(|| self.format.tracks())
    }

    pub fn track(&self, id: u32) -> Option<&Track> {
        self.tracks().iter().find(|track| track.id == id)
    }

    /// The next packet of any track. `None` at the end.
    pub fn next_packet(&mut self) -> symphonia::core::errors::Result<Option<TimedPacket>> {
        let Some(packet) = self.format.next_packet()? else {
            return Ok(None);
        };
        // A chain of streams adds to the log of tags with each link: keep the latest only.
        self.format.metadata().skip_to_latest();
        let track = self.track(packet.track_id);
        let base = track.and_then(|track| track.time_base);
        let key = match track.and_then(|track| track.codec_params.as_ref()) {
            Some(CodecParameters::Video(video)) => is_key_frame(video, &packet.data),
            _ => true,
        };
        let time = base
            .and_then(|base| base.calc_time(packet.pts))
            .map(|time| time.as_secs_f64());
        let duration = base
            .and_then(|base| base.calc_duration(packet.dur))
            .map(|time| time.as_secs_f64());
        Ok(Some(TimedPacket {
            packet,
            time,
            duration,
            key,
        }))
    }

    /// Goes to a packet of `track` at or before `seconds`.
    pub fn seek(&mut self, track: u32, seconds: f64) -> symphonia::core::errors::Result<()> {
        let time = Time::try_from_secs_f64(seconds).unwrap_or(Time::ZERO);
        self.format.seek(
            SeekMode::Accurate,
            SeekTo::Time {
                time,
                track_id: Some(track),
            },
        )?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "reader_tests.rs"]
mod tests;
