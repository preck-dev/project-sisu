// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Pictures in AVIF (`docs/design/media-rust.md`, "Still pictures in AVIF"). Of a moving one,
//! the first picture.

use std::time::{Duration, Instant};

pub use crate::container::is_avif;
use crate::container::{CleanAperture, File, Properties, Result, parse};
use crate::decoder::{Decoder, Picture};

/// Frames that one coded picture may be made of. A file that gets sharper while it loads has a
/// few, one on the other; each may cost as much as a whole picture.
const MAX_FRAMES: usize = 4;
/// After this time no further frame is begun. A frame that is begun is finished: its time is
/// bounded by the pixels that a picture may have.
const TIME_LIMIT: Duration = Duration::from_secs(10);
/// BT.601, for a file that names no matrix.
const DEFAULT_MATRIX: u32 = 6;
const UNSPECIFIED: u32 = 2;

/// A picture as it is shown: cropped, turned and mirrored.
pub struct StillPicture {
    pub width: u32,
    pub height: u32,
    /// Red, green, blue and alpha, 8 bits each.
    pub rgba: Vec<u8>,
    pub has_alpha: bool,
    /// The colours are already multiplied with the alpha.
    pub premultiplied: bool,
}

pub fn decode(input: &[u8]) -> Result<StillPicture> {
    decode_until(input, Instant::now() + TIME_LIMIT)
}

fn decode_until(input: &[u8], deadline: Instant) -> Result<StillPicture> {
    let File {
        colour,
        alpha,
        premultiplied,
        properties,
    } = parse(input)?;

    let picture = decode_picture(&colour, deadline)?;
    let (width, height) = (picture.width(), picture.height());
    let (mut matrix, full_range) = properties.colour.unwrap_or_else(|| picture.colour());
    if matrix == UNSPECIFIED {
        matrix = DEFAULT_MATRIX;
    }
    let mut rgba = picture
        .to_rgba(matrix, full_range)
        .ok_or("the picture has no planes")?;
    // Its memory goes before the transparency takes as much again.
    drop(picture);

    if let Some(alpha) = &alpha {
        let alpha = decode_picture(alpha, deadline)?;
        if (alpha.width(), alpha.height()) != (width, height) {
            return Err("the transparency has another size than the picture");
        }
        alpha
            .write_alpha(&mut rgba)
            .ok_or("the transparency has no plane")?;
    }
    if premultiplied {
        // More colour than alpha cannot be, and would shine.
        for [red, green, blue, alpha] in rgba.as_chunks_mut::<4>().0 {
            for colour in [red, green, blue] {
                *colour = (*colour).min(*alpha);
            }
        }
    }
    let (width, height, rgba) = transform(rgba, width, height, &properties);
    Ok(StillPicture {
        width: width as u32,
        height: height as u32,
        rgba,
        has_alpha: alpha.is_some(),
        premultiplied,
    })
}

/// The last picture in `data`, which is the sharpest if there are several.
fn decode_picture(data: &[u8], deadline: Instant) -> Result<Picture> {
    let units = units(data)?;
    let mut decoder = Decoder::new().map_err(|_| "there is no AV1 decoder")?;
    let mut pictures = Vec::new();
    for unit in units {
        if Instant::now() >= deadline {
            return Err("the picture takes too long");
        }
        // Waits until the frame is done, so that the time is looked at between two.
        decoder
            .decode(unit, 0, &mut pictures)
            .and_then(|()| decoder.finish(&mut pictures))
            .map_err(|_| "the AV1 picture is broken")?;
        // Only the last one is held.
        pictures.drain(..pictures.len().saturating_sub(1));
    }
    pictures.pop().ok_or("there is no picture in the AV1 data")
}

/// The units (OBU) that AV1 data is made of, if they hold no more frames than a picture may.
fn units(mut data: &[u8]) -> Result<Vec<&[u8]>> {
    const FRAME_HEADER: u8 = 3;
    const FRAME: u8 = 6;
    let mut units = Vec::new();
    let mut frames = 0;
    while let Some(header) = data.first() {
        if matches!((header >> 3) & 15, FRAME_HEADER | FRAME) {
            frames += 1;
            if frames > MAX_FRAMES {
                return Err("the picture has too many frames");
            }
        }
        // One byte more with an extension, and then the length, if it is there.
        let mut at = if header & 4 != 0 { 2 } else { 1 };
        let mut end = data.len();
        if header & 2 != 0 {
            let mut length = 0;
            for shift in (0..56).step_by(7) {
                let byte = *data.get(at).ok_or("the AV1 data ends too early")?;
                at += 1;
                length |= u64::from(byte & 0x7f) << shift;
                if byte & 0x80 == 0 {
                    break;
                }
            }
            end = usize::try_from(length)
                .ok()
                .and_then(|length| at.checked_add(length))
                .filter(|end| *end <= data.len())
                .ok_or("the AV1 data ends too early")?;
        }
        let (unit, rest) = data.split_at(end);
        units.push(unit);
        data = rest;
    }
    Ok(units)
}

/// The part of the picture that is shown: left, top, width and height. A crop that is not in
/// whole pixels, or not inside the picture, is left out.
fn crop(crop: &CleanAperture, width: usize, height: usize) -> Option<[usize; 4]> {
    let side = |[size, size_divisor, offset, offset_divisor]: [u32; 4], whole: usize| {
        let (divisor, offset_divisor) = (i64::from(size_divisor), i64::from(offset_divisor));
        if divisor == 0 || offset_divisor == 0 || i64::from(size) % divisor != 0 {
            return None;
        }
        let size = i64::from(size) / divisor;
        let whole = whole as i64;
        if size == 0 || size > whole {
            return None;
        }
        // The offset is that of the middle of the part from the middle of the picture.
        let twice = (whole - size) * offset_divisor + 2 * i64::from(offset as i32);
        if twice < 0 || twice % (2 * offset_divisor) != 0 {
            return None;
        }
        let start = twice / (2 * offset_divisor);
        (start + size <= whole).then_some((start as usize, size as usize))
    };
    let [a, b, c, d, e, f, g, h] = *crop;
    let (left, shown_width) = side([a, b, e, f], width)?;
    let (top, shown_height) = side([c, d, g, h], height)?;
    Some([left, top, shown_width, shown_height])
}

/// Crops, then turns, then mirrors: the one order that the format allows.
fn transform(
    rgba: Vec<u8>,
    width: usize,
    height: usize,
    properties: &Properties,
) -> (usize, usize, Vec<u8>) {
    let whole = [0, 0, width, height];
    let part = properties
        .crop
        .and_then(|fields| crop(&fields, width, height))
        .unwrap_or(whole);
    if part == whole && properties.turns == 0 && properties.mirror.is_none() {
        return (width, height, rgba);
    }
    let [left, top, part_width, part_height] = part;
    let (out_width, out_height) = if properties.turns.is_multiple_of(2) {
        (part_width, part_height)
    } else {
        (part_height, part_width)
    };
    let mut out = Vec::with_capacity(out_width * out_height * 4);
    for y in 0..out_height {
        for x in 0..out_width {
            let (x, y) = match properties.mirror {
                Some(0) => (x, out_height - 1 - y),
                Some(_) => (out_width - 1 - x, y),
                None => (x, y),
            };
            let (x, y) = match properties.turns {
                1 => (part_width - 1 - y, x),
                2 => (part_width - 1 - x, part_height - 1 - y),
                3 => (y, part_height - 1 - x),
                _ => (x, y),
            };
            let at = ((top + y) * width + left + x) * 4;
            out.extend_from_slice(&rgba[at..at + 4]);
        }
    }
    (out_width, out_height, out)
}

#[cfg(test)]
#[path = "avif_tests.rs"]
mod tests;
