/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A CSS conic gradient as a PNG image, for where SVG has nothing of the kind.

use std::f32::consts::TAU;

use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};
use malloc_size_of::{MallocShallowSizeOf, MallocSizeOf, MallocSizeOfOps};

/// The width and height of the image. It is stretched over the box.
pub const CONIC_GRADIENT_IMAGE_SIZE: u32 = 256;

/// <https://drafts.csswg.org/css-images-4/#conic-gradients>, with colors mixed in sRGB.
#[derive(Clone, Debug, PartialEq)]
pub struct ConicGradient {
    /// The size of the box that the gradient fills.
    pub box_size: (f32, f32),
    /// From the top left corner of the box.
    pub center: (f32, f32),
    /// The angle in radians at which the gradient starts, clockwise from the top.
    pub angle: f32,
    /// The color stops in order, each with its place in turns if it has one. The colors are red,
    /// green, blue and alpha, not premultiplied.
    pub stops: Vec<(Option<f32>, [u8; 4])>,
    pub repeating: bool,
}

impl MallocSizeOf for ConicGradient {
    fn size_of(&self, ops: &mut MallocSizeOfOps) -> usize {
        // The stops hold nothing on the heap.
        self.stops.shallow_size_of(ops)
    }
}

impl ConicGradient {
    /// The gradient as a PNG image of [`CONIC_GRADIENT_IMAGE_SIZE`] pixels each way, or `None`
    /// without a color stop.
    pub fn to_png(&self) -> Option<Vec<u8>> {
        let stops = fix_up(&self.stops)?;
        let size = CONIC_GRADIENT_IMAGE_SIZE;
        let mut pixels = Vec::with_capacity((size * size * 4) as usize);
        for row in 0..size {
            let y = (row as f32 + 0.5) / size as f32 * self.box_size.1 - self.center.1;
            for column in 0..size {
                let x = (column as f32 + 0.5) / size as f32 * self.box_size.0 - self.center.0;
                // `y` grows downwards, and the angle is clockwise from the top.
                let turns = ((x.atan2(-y) - self.angle) / TAU).rem_euclid(1.);
                pixels.extend_from_slice(&color_at(&stops, turns, self.repeating));
            }
        }
        let mut png = Vec::new();
        PngEncoder::new(&mut png)
            .write_image(&pixels, size, size, ExtendedColorType::Rgba8)
            .ok()?;
        Some(png)
    }
}

/// <https://drafts.csswg.org/css-images-4/#color-stop-fixup>
fn fix_up(stops: &[(Option<f32>, [u8; 4])]) -> Option<Vec<(f32, [u8; 4])>> {
    let last = stops.len().checked_sub(1)?;
    let mut positions: Vec<Option<f32>> = stops.iter().map(|stop| stop.0).collect();
    positions[0].get_or_insert(0.);
    positions[last].get_or_insert(1.);

    // No stop comes before one that is earlier in the list.
    let mut largest = f32::NEG_INFINITY;
    for position in positions.iter_mut().flatten() {
        largest = position.max(largest);
        *position = largest;
    }

    // Stops without a place are spread evenly between those around them.
    let mut result = Vec::with_capacity(stops.len());
    let mut before = (0, 0.);
    for (index, position) in positions.iter().enumerate() {
        let Some(position) = *position else {
            continue;
        };
        for (between, stop) in stops.iter().enumerate().take(index).skip(result.len()) {
            let share = (between - before.0) as f32 / (index - before.0) as f32;
            let place = before.1 + share * (position - before.1);
            result.push((place, stop.1));
        }
        result.push((position, stops[index].1));
        before = (index, position);
    }
    Some(result)
}

/// The color at `turns` of the way round. `stops` are fixed up and not empty.
fn color_at(stops: &[(f32, [u8; 4])], mut turns: f32, repeating: bool) -> [u8; 4] {
    let (first, last) = (stops[0], stops[stops.len() - 1]);
    if repeating {
        let length = last.0 - first.0;
        if length <= 0. {
            return last.1;
        }
        turns = first.0 + (turns - first.0).rem_euclid(length);
    }
    // The first stop after this place. Of several stops at one place, the last one counts from
    // there on.
    let next = stops.partition_point(|stop| stop.0 <= turns);
    if next == 0 {
        return first.1;
    }
    let Some(&(end, to)) = stops.get(next) else {
        return last.1;
    };
    let (start, from) = stops[next - 1];
    mix(from, to, (turns - start) / (end - start))
}

/// Mix two colors, premultiplied, so that a transparent one does not lend its color.
fn mix(from: [u8; 4], to: [u8; 4], share: f32) -> [u8; 4] {
    let from_alpha = f32::from(from[3]) * (1. - share);
    let to_alpha = f32::from(to[3]) * share;
    let alpha = from_alpha + to_alpha;
    if alpha <= 0. {
        return [0; 4];
    }
    let channel = |index: usize| {
        ((f32::from(from[index]) * from_alpha + f32::from(to[index]) * to_alpha) / alpha).round()
            as u8
    };
    [channel(0), channel(1), channel(2), alpha.round() as u8]
}
