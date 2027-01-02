/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The ISO base media file format, fragmented (ISO/IEC 14496-12).

use crate::{
    Codec, Error, Frame, InitSegment, MAX_FRAMES, MAX_INIT_SEGMENT, MAX_MEDIA_SEGMENT, MAX_TRACKS,
    Segment, Step, Track, TrackKind, number,
};

const SHORT: Error = Error::Broken("an MP4 box is shorter than its fields");
const TIME: Error = Error::Broken("an MP4 time is out of range");

/// Times and durations stay far below where adding them could overflow.
const MAX_TIME: u64 = 1 << 60;

/// What the `trex` box of a track gives to its fragments.
#[derive(Clone, Copy, Default)]
struct Defaults {
    duration: u32,
    size: u32,
    flags: u32,
}

#[derive(Default)]
pub(crate) struct Parser {
    /// The tracks of the `moov` box that are read, with their defaults.
    tracks: Vec<(u32, Defaults)>,
    /// Tracks of other kinds, such as text: their fragments are passed over.
    others: Vec<u32>,
    seen_moov: bool,
}

/// The fields of a box, read from the front.
struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    fn bytes(&mut self, length: usize) -> Result<&'a [u8], Error> {
        let (head, rest) = self.0.split_at_checked(length).ok_or(SHORT)?;
        self.0 = rest;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.bytes(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, Error> {
        Ok(number(self.bytes(2)?) as u16)
    }

    fn u32(&mut self) -> Result<u32, Error> {
        Ok(number(self.bytes(4)?) as u32)
    }

    fn u64(&mut self) -> Result<u64, Error> {
        Ok(number(self.bytes(8)?))
    }

    /// The version and the flags of a full box.
    fn version(&mut self) -> Result<(u8, u32), Error> {
        let word = self.u32()?;
        Ok(((word >> 24) as u8, word & 0x00ff_ffff))
    }

    /// A field that has 64 bits in version 1 and 32 bits in version 0.
    fn long(&mut self, version: u8) -> Result<u64, Error> {
        if version == 1 {
            self.u64()
        } else {
            Ok(u64::from(self.u32()?))
        }
    }
}

/// The type, the header length and the whole length of the box at the front of `input`, if the
/// header is there.
fn header(input: &[u8]) -> Result<Option<([u8; 4], usize, u64)>, Error> {
    if input.len() < 8 {
        return Ok(None);
    }
    let kind: [u8; 4] = [input[4], input[5], input[6], input[7]];
    let (header, size) = match number(&input[..4]) {
        1 => {
            if input.len() < 16 {
                return Ok(None);
            }
            (16, number(&input[8..16]))
        },
        size => (8, size),
    };
    // A size of 0 means "to the end of the file", which a stream does not have.
    if size < header as u64 || size > MAX_TIME {
        return Err(Error::Broken("an MP4 box has a wrong size"));
    }
    Ok(Some((kind, header, size)))
}

/// The boxes inside a box that has arrived whole.
fn children(mut input: &[u8]) -> impl Iterator<Item = Result<([u8; 4], &[u8]), Error>> {
    std::iter::from_fn(move || {
        if input.is_empty() {
            return None;
        }
        let child = match header(input) {
            Ok(Some((kind, header, size))) if size <= input.len() as u64 => {
                let (whole, rest) = input.split_at(size as usize);
                input = rest;
                Ok((kind, &whole[header..]))
            },
            result => {
                input = &[];
                Err(result.err().unwrap_or(SHORT))
            },
        };
        Some(child)
    })
}

/// The first child of the given type.
fn child<'a>(input: &'a [u8], kind: &[u8; 4]) -> Result<Option<&'a [u8]>, Error> {
    for found in children(input) {
        let (found, body) = found?;
        if &found == kind {
            return Ok(Some(body));
        }
    }
    Ok(None)
}

fn required<'a>(input: &'a [u8], kind: &[u8; 4]) -> Result<&'a [u8], Error> {
    child(input, kind)?.ok_or(Error::Broken("an MP4 box that is needed is missing"))
}

impl Parser {
    /// `input` starts with a box at the top level. A `moof` box is left in place until the
    /// `mdat` box after it has arrived, because its offsets count from its own start.
    pub(crate) fn step(&mut self, input: &[u8], out: &mut Vec<Segment>) -> Result<Step, Error> {
        let Some((kind, header_length, size)) = header(input)? else {
            return Ok(Step::NeedMore);
        };
        match &kind {
            b"moov" => {
                if size > MAX_INIT_SEGMENT as u64 {
                    return Err(Error::TooLarge("the initialization segment"));
                }
                let Some(body) = input.get(header_length..size as usize) else {
                    return Ok(Step::NeedMore);
                };
                out.push(Segment::Init(self.moov(body)?));
                Ok(Step::Used(size as usize))
            },
            b"moof" => self.media_segment(input, header_length, size, out),
            b"mdat" | b"ftyp" | b"styp" | b"sidx" | b"ssix" | b"prft" | b"emsg" | b"free" |
            b"skip" | b"mfra" | b"pdin" | b"uuid" | b"meta" => Ok(Step::Skip(size)),
            _ => Err(Error::Broken("an unknown MP4 box at the top level")),
        }
    }

    fn media_segment(
        &mut self,
        input: &[u8],
        moof_header: usize,
        moof_size: u64,
        out: &mut Vec<Segment>,
    ) -> Result<Step, Error> {
        if !self.seen_moov {
            return Err(Error::Broken(
                "a media segment before the initialization segment",
            ));
        }
        let too_large = Error::TooLarge("a media segment");
        let mut end = moof_size;
        // Finds the `mdat` box; other boxes may stand before it.
        let (data_start, data_end) = loop {
            if end > MAX_MEDIA_SEGMENT as u64 {
                return Err(too_large);
            }
            let Some(rest) = input.get(end as usize..) else {
                return Ok(Step::NeedMore);
            };
            let Some((kind, header_length, size)) = header(rest)? else {
                return Ok(Step::NeedMore);
            };
            if matches!(&kind, b"moof" | b"moov") {
                return Err(Error::Broken("a movie fragment has no media data"));
            }
            let start = end;
            end += size;
            if &kind == b"mdat" {
                if end > MAX_MEDIA_SEGMENT as u64 {
                    return Err(too_large);
                }
                break (start as usize + header_length, end as usize);
            }
        };
        if input.len() < data_end {
            return Ok(Step::NeedMore);
        }
        self.fragment(
            &input[moof_header..moof_size as usize],
            &input[..data_end],
            data_start,
            out,
        )?;
        Ok(Step::Used(data_end))
    }

    fn moov(&mut self, moov: &[u8]) -> Result<InitSegment, Error> {
        let mut movie_timescale = 0;
        let mut movie_duration = 0;
        let mut tracks = Vec::new();
        let mut others = Vec::new();
        let mut extends = None;
        for found in children(moov) {
            let (kind, body) = found?;
            match &kind {
                b"mvhd" => {
                    let mut fields = Fields(body);
                    let (version, _) = fields.version()?;
                    fields.long(version)?;
                    fields.long(version)?;
                    movie_timescale = fields.u32()?;
                    movie_duration = fields.long(version)?;
                    // All ones: not known.
                    if version != 1 && movie_duration == u64::from(u32::MAX) {
                        movie_duration = 0;
                    }
                },
                b"trak" => match trak(body)? {
                    (_, Some(track)) => {
                        if tracks.len() == MAX_TRACKS {
                            return Err(Error::TooLarge("the number of tracks"));
                        }
                        tracks.push(track);
                    },
                    (id, None) => others.push(id),
                },
                b"mvex" => extends = Some(body),
                _ => {},
            }
        }
        if tracks.is_empty() {
            return Err(Error::Broken("no sound or picture track"));
        }
        let extends = extends.ok_or(Error::Broken("the MP4 file is not fragmented"))?;
        let mut defaults: Vec<(u32, Defaults)> = tracks
            .iter()
            .map(|track| (track.id as u32, Defaults::default()))
            .collect();
        for found in children(extends) {
            let (kind, body) = found?;
            let mut fields = Fields(body);
            match &kind {
                b"mehd" => {
                    let (version, _) = fields.version()?;
                    movie_duration = fields.long(version)?;
                },
                b"trex" => {
                    fields.version()?;
                    let id = fields.u32()?;
                    fields.u32()?;
                    let trex = Defaults {
                        duration: fields.u32()?,
                        size: fields.u32()?,
                        flags: fields.u32()?,
                    };
                    if let Some(entry) = defaults.iter_mut().find(|entry| entry.0 == id) {
                        entry.1 = trex;
                    }
                },
                _ => {},
            }
        }
        self.tracks = defaults;
        self.others = others;
        self.seen_moov = true;
        let duration = (movie_timescale != 0 && movie_duration != 0 && movie_duration <= MAX_TIME)
            .then(|| movie_duration as f64 / f64::from(movie_timescale));
        Ok(InitSegment { tracks, duration })
    }

    /// The frames of one `moof` box. `segment` starts where the `moof` box starts and ends where
    /// the `mdat` box ends, whose data starts at `data_start`.
    fn fragment(
        &self,
        moof: &[u8],
        segment: &[u8],
        data_start: usize,
        out: &mut Vec<Segment>,
    ) -> Result<(), Error> {
        let outside = Error::Broken("a frame lies outside its media data");
        let mut frames = 0;
        // Frames may not share bytes, or a small segment could ask for any amount of memory.
        let mut bytes_left = (segment.len() - data_start) as u64;
        let mut track_fragments = 0;
        for found in children(moof) {
            track_fragments += usize::from(&found?.0 == b"traf");
        }
        if track_fragments == 0 {
            return Err(Error::Broken("a movie fragment has no track fragment"));
        }
        for found in children(moof) {
            let (kind, traf) = found?;
            if &kind != b"traf" {
                continue;
            }

            let mut fields = Fields(required(traf, b"tfhd")?);
            let (_, flags) = fields.version()?;
            let id = fields.u32()?;
            if flags & 0x01 != 0 {
                return Err(Error::Broken(
                    "a fragment counts from the start of the file",
                ));
            }
            // "default-base-is-moof". Without it a second track would count from the end of the
            // first, which the byte stream format does not allow.
            if track_fragments > 1 && flags & 0x02_0000 == 0 {
                return Err(Error::Broken(
                    "a fragment counts from the fragment before it",
                ));
            }
            if flags & 0x02 != 0 {
                fields.u32()?;
            }
            let defaults = self.tracks.iter().find(|track| track.0 == id);
            let Some(&(_, mut defaults)) = defaults else {
                if self.others.contains(&id) {
                    continue;
                }
                return Err(Error::Broken("a fragment of a track that is not there"));
            };
            if flags & 0x08 != 0 {
                defaults.duration = fields.u32()?;
            }
            if flags & 0x10 != 0 {
                defaults.size = fields.u32()?;
            }
            if flags & 0x20 != 0 {
                defaults.flags = fields.u32()?;
            }
            let mut fields = Fields(required(traf, b"tfdt")?);
            let (version, _) = fields.version()?;
            let mut time = fields.long(version)?;

            // Offsets count from the start of the `moof` box.
            let mut offset = 0u64;
            for found in children(traf) {
                let (kind, trun) = found?;
                if &kind != b"trun" {
                    continue;
                }
                let mut fields = Fields(trun);
                let (version, flags) = fields.version()?;
                let count = fields.u32()? as usize;
                frames += count.min(MAX_FRAMES + 1);
                if frames > MAX_FRAMES {
                    return Err(Error::TooLarge("the number of frames in a segment"));
                }
                if flags & 0x01 != 0 {
                    offset = u64::try_from(fields.u32()? as i32).map_err(|_| outside)?;
                }
                let first_flags = if flags & 0x04 != 0 {
                    Some(fields.u32()?)
                } else {
                    None
                };
                for index in 0..count {
                    let duration = if flags & 0x100 != 0 {
                        fields.u32()?
                    } else {
                        defaults.duration
                    };
                    let size = if flags & 0x200 != 0 {
                        fields.u32()?
                    } else {
                        defaults.size
                    };
                    let mut sample_flags = if flags & 0x400 != 0 {
                        fields.u32()?
                    } else {
                        defaults.flags
                    };
                    if index == 0 {
                        sample_flags = first_flags.unwrap_or(sample_flags);
                    }
                    let composition = match (flags & 0x800 != 0, version) {
                        (false, _) => 0,
                        (true, 0) => i64::from(fields.u32()?),
                        (true, _) => i64::from(fields.u32()? as i32),
                    };

                    let end = offset.checked_add(u64::from(size)).ok_or(outside)?;
                    if offset < data_start as u64 || end > segment.len() as u64 {
                        return Err(outside);
                    }
                    bytes_left = bytes_left.checked_sub(u64::from(size)).ok_or(outside)?;
                    if time > MAX_TIME {
                        return Err(TIME);
                    }
                    out.push(Segment::Frame(Frame {
                        track: u64::from(id),
                        presentation_time: time as i64 + composition,
                        decode_time: time as i64,
                        duration: i64::from(duration),
                        // "sample_is_non_sync_sample"
                        key: sample_flags & 0x0001_0000 == 0,
                        data: segment[offset as usize..end as usize].to_vec(),
                    }));
                    time += u64::from(duration);
                    offset = end;
                }
            }
        }
        Ok(())
    }
}

/// The ID of a track, and the track if it is sound or pictures.
fn trak(trak: &[u8]) -> Result<(u32, Option<Track>), Error> {
    let mut fields = Fields(required(trak, b"tkhd")?);
    let (version, _) = fields.version()?;
    fields.long(version)?;
    fields.long(version)?;
    let id = fields.u32()?;

    let mdia = required(trak, b"mdia")?;
    let mut fields = Fields(required(mdia, b"hdlr")?);
    fields.version()?;
    fields.u32()?;
    let kind = match fields.bytes(4)? {
        b"soun" => TrackKind::Audio,
        b"vide" => TrackKind::Video,
        _ => return Ok((id, None)),
    };

    let mut fields = Fields(required(mdia, b"mdhd")?);
    let (version, _) = fields.version()?;
    fields.long(version)?;
    fields.long(version)?;
    let timescale = fields.u32()?;
    if timescale == 0 {
        return Err(TIME);
    }

    let stsd = required(required(required(mdia, b"minf")?, b"stbl")?, b"stsd")?;
    // The version, the flags and the number of entries; the first entry holds for all.
    let mut fields = Fields(stsd);
    fields.bytes(8)?;
    let (format, entry) = children(fields.0).next().ok_or(SHORT)??;

    let mut track = Track {
        id: u64::from(id),
        kind,
        codec: Codec::Other(String::from_utf8_lossy(&format).into_owned()),
        codec_data: Vec::new(),
        timescale,
        channels: 0,
        sample_rate: 0,
        width: 0,
        height: 0,
    };
    let mut fields = Fields(entry);
    let boxes = match kind {
        TrackKind::Audio => {
            fields.bytes(16)?;
            track.channels = u32::from(fields.u16()?);
            fields.bytes(6)?;
            track.sample_rate = fields.u32()? >> 16;
            fields.0
        },
        TrackKind::Video => {
            fields.bytes(24)?;
            track.width = u32::from(fields.u16()?);
            track.height = u32::from(fields.u16()?);
            fields.bytes(50)?;
            fields.0
        },
    };
    if matches!(&format, b"enca" | b"encv") {
        return Err(Error::Unsupported("encrypted frames"));
    }
    let (codec, config) = match &format {
        b"avc1" | b"avc3" => (Codec::H264, b"avcC"),
        b"hvc1" | b"hev1" => (Codec::H265, b"hvcC"),
        b"vp08" => (Codec::Vp8, b"vpcC"),
        b"vp09" => (Codec::Vp9, b"vpcC"),
        b"av01" => (Codec::Av1, b"av1C"),
        b"Opus" => (Codec::Opus, b"dOps"),
        b"fLaC" => (Codec::Flac, b"dfLa"),
        b".mp3" => {
            track.codec = Codec::Mp3;
            return Ok((id, Some(track)));
        },
        b"mp4a" => {
            if let Some((codec, data)) = esds(required(boxes, b"esds")?)? {
                track.codec = codec;
                track.codec_data = data;
            }
            return Ok((id, Some(track)));
        },
        _ => return Ok((id, Some(track))),
    };
    track.codec = codec;
    let data = child(boxes, config)?.unwrap_or_default();
    track.codec_data = match track.codec {
        Codec::Opus => opus_head(data).unwrap_or_default(),
        _ => data.to_vec(),
    };
    Ok((id, Some(track)))
}

/// The `OpusHead` of RFC 7845, which is what WebM holds, made of the body of a `dOps` box
/// ("Encapsulation of Opus in ISO Base Media File Format"). The box has its numbers big end
/// first.
fn opus_head(dops: &[u8]) -> Option<Vec<u8>> {
    let mut fields = Fields(dops);
    // The version of the box.
    if fields.u8().ok()? != 0 {
        return None;
    }
    let channels = fields.u8().ok()?;
    let pre_skip = fields.u16().ok()?;
    let rate = fields.u32().ok()?;
    let gain = fields.u16().ok()?;
    // The mapping family and its table are the same bytes in both.
    let mapping = fields.0;
    if mapping.is_empty() {
        return None;
    }
    let mut head = b"OpusHead\x01".to_vec();
    head.push(channels);
    head.extend(pre_skip.to_le_bytes());
    head.extend(rate.to_le_bytes());
    head.extend(gain.to_le_bytes());
    head.extend(mapping);
    Some(head)
}

/// One descriptor of ISO/IEC 14496-1: its tag and its payload.
fn descriptor<'a>(fields: &mut Fields<'a>) -> Result<(u8, &'a [u8]), Error> {
    let tag = fields.u8()?;
    let mut length = 0;
    for _ in 0..4 {
        let byte = fields.u8()?;
        length = (length << 7) | usize::from(byte & 0x7f);
        if byte & 0x80 == 0 {
            break;
        }
    }
    Ok((tag, fields.bytes(length)?))
}

/// The codec of an `mp4a` entry and its decoder's data.
fn esds(body: &[u8]) -> Result<Option<(Codec, Vec<u8>)>, Error> {
    let mut fields = Fields(body);
    fields.version()?;
    let (3, stream) = descriptor(&mut fields)? else {
        return Ok(None);
    };
    let mut fields = Fields(stream);
    fields.u16()?;
    let flags = fields.u8()?;
    if flags & 0x80 != 0 {
        fields.u16()?;
    }
    if flags & 0x40 != 0 {
        let length = fields.u8()?;
        fields.bytes(usize::from(length))?;
    }
    if flags & 0x20 != 0 {
        fields.u16()?;
    }
    let (4, config) = descriptor(&mut fields)? else {
        return Ok(None);
    };
    let mut fields = Fields(config);
    let codec = match fields.u8()? {
        0x40 | 0x66..=0x68 => Codec::Aac,
        0x69 | 0x6b => Codec::Mp3,
        _ => return Ok(None),
    };
    fields.bytes(12)?;
    let data = match descriptor(&mut fields) {
        Ok((5, data)) => data.to_vec(),
        _ => Vec::new(),
    };
    Ok(Some((codec, data)))
}
