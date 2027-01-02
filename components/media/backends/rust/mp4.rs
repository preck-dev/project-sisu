// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The codec of the AV1 and VP9 tracks of an MP4 file. Symphonia lists such a track without one:
//! it names a video codec only from the boxes of H.264, HEVC and Dolby Vision. So the names of
//! the sample entries are read here, before Symphonia has the file.

use std::io::{self, Read, SeekFrom};

use symphonia::core::codecs::video::VideoCodecId;
use symphonia::core::codecs::video::well_known::{CODEC_ID_AV1, CODEC_ID_VP9};
use symphonia::core::io::MediaSource;

/// The longest `moov` box that is read.
const MOOV_LIMIT: u64 = 8 * 1024 * 1024;
/// How many boxes are passed on the way to `moov`.
const BOXES_BEFORE_MOOV: usize = 64;

/// The numbers of the AV1 and VP9 tracks. The source is left where it was. Nothing is found in a
/// file that is not MP4 or is broken (Symphonia says what is wrong with it), and nothing in one
/// that cannot be sought in and has its `moov` box after the data.
pub fn video_codecs(source: &mut dyn MediaSource) -> io::Result<Vec<(u32, VideoCodecId)>> {
    let start = source.stream_position()?;
    let moov = read_moov(source, start);
    source.seek(SeekFrom::Start(start))?;
    Ok(moov.map_or_else(|_| Vec::new(), |moov| tracks(&moov)))
}

fn read_moov(source: &mut dyn MediaSource, mut at: u64) -> io::Result<Vec<u8>> {
    for index in 0..BOXES_BEFORE_MOOV {
        source.seek(SeekFrom::Start(at))?;
        let mut header = [0; 8];
        source.read_exact(&mut header)?;
        let name = &header[4..];
        // Without ranges, to pass the data would be to drop it.
        if index == 0 && name != b"ftyp" || name == b"mdat" && !source.is_seekable() {
            break;
        }
        let mut header_size = 8;
        let mut size = u64::from(u32::from_be_bytes([
            header[0], header[1], header[2], header[3],
        ]));
        if size == 1 {
            let mut long = [0; 8];
            source.read_exact(&mut long)?;
            (size, header_size) = (u64::from_be_bytes(long), 16);
        }
        // A size of 0, for a box that goes to the end of the file, ends the search too.
        let Some(payload) = size.checked_sub(header_size) else {
            break;
        };
        if name == b"moov" {
            if payload > MOOV_LIMIT {
                break;
            }
            let mut moov = Vec::new();
            (&mut *source).take(payload).read_to_end(&mut moov)?;
            return Ok(moov);
        }
        let Some(next) = at.checked_add(size) else {
            break;
        };
        at = next;
    }
    Err(io::ErrorKind::NotFound.into())
}

/// The boxes that lie one after the other in `data`, as far as their sizes make sense.
fn boxes(mut data: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        let size = usize::try_from(number(data, 0)?).ok()?;
        let name = data.get(4..8)?;
        let payload = data.get(8..size)?;
        data = &data[size..];
        Some((name, payload))
    })
}

fn child<'a>(data: &'a [u8], wanted: &[u8]) -> Option<&'a [u8]> {
    boxes(data).find_map(|(name, payload)| (name == wanted).then_some(payload))
}

fn number(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..)?.first_chunk::<4>()?;
    Some(u32::from_be_bytes(*bytes))
}

fn tracks(moov: &[u8]) -> Vec<(u32, VideoCodecId)> {
    boxes(moov)
        .filter(|(name, _)| *name == b"trak")
        .filter_map(|(_, trak)| track(trak))
        .collect()
}

fn track(trak: &[u8]) -> Option<(u32, VideoCodecId)> {
    let header = child(trak, b"tkhd")?;
    // Version 1 has two times of 8 bytes before the number, version 0 two of 4.
    let id = number(header, if *header.first()? == 1 { 20 } else { 12 })?;
    let table = child(child(child(trak, b"mdia")?, b"minf")?, b"stbl")?;
    // The version and the number of entries come before the first entry.
    let (entry, _) = boxes(child(table, b"stsd")?.get(8..)?).next()?;
    let codec = match entry {
        b"av01" => CODEC_ID_AV1,
        b"vp09" => CODEC_ID_VP9,
        _ => return None,
    };
    Some((id, codec))
}
