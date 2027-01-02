// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Whether a coded picture can be decoded without the ones before it. Symphonia's packets do
//! not say, so the first bytes of the picture are read. A codec that is not known here, and a
//! packet that is cut short, is no key frame.

use symphonia::core::codecs::video::VideoCodecParameters;
use symphonia::core::codecs::video::well_known::extra_data::VIDEO_EXTRA_DATA_ID_AVC_DECODER_CONFIG;
use symphonia::core::codecs::video::well_known::{
    CODEC_ID_AV1, CODEC_ID_H264, CODEC_ID_VP8, CODEC_ID_VP9,
};

pub fn is_key_frame(parameters: &VideoCodecParameters, data: &[u8]) -> bool {
    match parameters.codec {
        CODEC_ID_AV1 => av1(data),
        CODEC_ID_VP9 => vp9(data),
        // The lowest bit of the frame tag is 0 for a key frame (RFC 6386, 9.1).
        CODEC_ID_VP8 => data.first().is_some_and(|byte| byte & 0x01 == 0),
        CODEC_ID_H264 => parameters
            .extra_data
            .iter()
            .find(|extra| extra.id == VIDEO_EXTRA_DATA_ID_AVC_DECODER_CONFIG)
            // The byte that says how long the length before each unit is.
            .and_then(|extra| extra.data.get(4))
            .is_some_and(|byte| h264(data, usize::from(byte & 0x03) + 1)),
        _ => false,
    }
}

/// A number in the form of AV1's `leb128`, and what comes after it.
fn leb128(mut data: &[u8]) -> Option<(usize, &[u8])> {
    let mut value = 0u64;
    for index in 0..8 {
        let (&byte, rest) = data.split_first()?;
        data = rest;
        value |= u64::from(byte & 0x7f) << (7 * index);
        if byte & 0x80 == 0 {
            return Some((usize::try_from(value).ok()?, data));
        }
    }
    None
}

/// Goes through the units of one temporal unit to the first frame header.
fn av1(mut data: &[u8]) -> bool {
    const SEQUENCE_HEADER: u8 = 1;
    const FRAME_HEADER: u8 = 3;
    const FRAME: u8 = 6;

    while let Some((&header, mut rest)) = data.split_first() {
        let kind = (header >> 3) & 0x0f;
        if header & 0x04 != 0 {
            let Some((_, after)) = rest.split_first() else {
                return false;
            };
            rest = after;
        }
        let mut size = rest.len();
        if header & 0x02 != 0 {
            let Some((written, after)) = leb128(rest) else {
                return false;
            };
            (size, rest) = (written, after);
        }
        let Some((payload, after)) = rest.split_at_checked(size) else {
            return false;
        };
        let Some(&first) = payload.first() else {
            data = after;
            continue;
        };
        match kind {
            // `reduced_still_picture_header`: every frame of such a stream is a key frame.
            SEQUENCE_HEADER if first & 0x08 != 0 => return true,
            // `show_existing_frame` is 0, and `frame_type` is KEY_FRAME.
            FRAME_HEADER | FRAME => return first & 0xe0 == 0,
            _ => {},
        }
        data = after;
    }
    false
}

/// The uncompressed header: the marker, the profile, `show_existing_frame`, `frame_type`.
fn vp9(data: &[u8]) -> bool {
    let Some(&first) = data.first() else {
        return false;
    };
    if first & 0xc0 != 0x80 {
        return false;
    }
    // Profile 3 has one bit more before the two that are asked for.
    let mask = if first & 0x30 == 0x30 { 0x06 } else { 0x0c };
    first & mask == 0
}

/// Looks for a slice of an IDR picture among the units, each with its length before it.
fn h264(mut data: &[u8], length_size: usize) -> bool {
    const IDR_SLICE: u8 = 5;

    while let Some((length, rest)) = data.split_at_checked(length_size) {
        let length = length
            .iter()
            .fold(0usize, |sum, byte| sum << 8 | usize::from(*byte));
        let Some((unit, after)) = rest.split_at_checked(length) else {
            return false;
        };
        if unit.first().is_some_and(|byte| byte & 0x1f == IDR_SLICE) {
            return true;
        }
        data = after;
    }
    false
}
