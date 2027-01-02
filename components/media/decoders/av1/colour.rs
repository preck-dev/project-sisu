// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! From the planes of a decoded picture to red, green and blue, 8 bits each.

use crate::decoder::Picture;

/// How the samples of a picture become red, green and blue, in 16.16 fixed point.
struct Colour {
    black: i32,
    luma: i32,
    red_v: i32,
    green_u: i32,
    green_v: i32,
    blue_u: i32,
}

impl Colour {
    /// `matrix` is the number of ITU-T H.273. A file that names none is taken for BT.709 from
    /// 720 rows on, and for BT.601 below.
    fn new(matrix: u32, full_range: bool, height: usize) -> Self {
        let (red, blue) = match matrix {
            1 => (0.2126, 0.0722),
            9 | 10 => (0.2627, 0.0593),
            4..=7 => (0.299, 0.114),
            _ if height >= 720 => (0.2126, 0.0722),
            _ => (0.299, 0.114),
        };
        let green = 1. - red - blue;
        let (black, luma, chroma) = if full_range {
            (0, 1., 1.)
        } else {
            (16, 255. / 219., 255. / 224.)
        };
        let fixed = |value: f64| (value * 65536.).round() as i32;
        Self {
            black,
            luma: fixed(luma),
            red_v: fixed(2. * (1. - red) * chroma),
            green_u: fixed(2. * blue * (1. - blue) / green * chroma),
            green_v: fixed(2. * red * (1. - red) / green * chroma),
            blue_u: fixed(2. * (1. - blue) * chroma),
        }
    }

    fn bgra(&self, y: u8, u: u8, v: u8) -> [u8; 4] {
        let y = (i32::from(y) - self.black) * self.luma + 32768;
        let (u, v) = (i32::from(u) - 128, i32::from(v) - 128);
        let byte = |value: i32| (value >> 16).clamp(0, 255) as u8;
        [
            byte(y + self.blue_u * u),
            byte(y - self.green_u * u - self.green_v * v),
            byte(y + self.red_v * v),
            255,
        ]
    }
}

/// The sample at `at` of a row, in 8 bits.
fn sample(row: &[u8], at: usize, depth: u8) -> u8 {
    if depth > 8 {
        let value = u16::from_ne_bytes([row[2 * at], row[2 * at + 1]]);
        (value >> (depth - 8)).min(255) as u8
    } else {
        row[at]
    }
}

impl Picture {
    /// The picture as paint takes a video, by the matrix and the range of its sequence header.
    pub fn to_bgra(&self) -> Option<Vec<u8>> {
        let (matrix, full_range) = self.colour();
        self.convert(matrix, full_range, |bgra| bgra)
    }

    /// The picture as red, green, blue and an alpha of 255.
    pub(crate) fn to_rgba(&self, matrix: u32, full_range: bool) -> Option<Vec<u8>> {
        self.convert(matrix, full_range, |[blue, green, red, alpha]| {
            [red, green, blue, alpha]
        })
    }

    fn convert(
        &self,
        matrix: u32,
        full_range: bool,
        order: impl Fn([u8; 4]) -> [u8; 4],
    ) -> Option<Vec<u8>> {
        let (width, height) = (self.width(), self.height());
        let depth = self.bit_depth();
        let colour = Colour::new(matrix, full_range, height);
        let chroma = self.plane_size(1);
        let mut out = Vec::with_capacity(width * height * 4);
        for row in 0..height {
            let luma = self.row(0, row)?;
            let planes = match chroma {
                Some((chroma_width, chroma_height)) => {
                    let at = row / height.div_ceil(chroma_height);
                    let halved = width.div_ceil(chroma_width);
                    Some((self.row(1, at)?, self.row(2, at)?, halved))
                },
                None => None,
            };
            for column in 0..width {
                let y = sample(luma, column, depth);
                let pixel = match planes {
                    Some((u, v, halved)) => {
                        let u = sample(u, column / halved, depth);
                        let v = sample(v, column / halved, depth);
                        // Matrix 0: the planes are green, blue and red.
                        if matrix == 0 {
                            [u, y, v, 255]
                        } else {
                            colour.bgra(y, u, v)
                        }
                    },
                    // A grey picture, whatever its matrix.
                    None => colour.bgra(y, 128, 128),
                };
                out.extend_from_slice(&order(pixel));
            }
        }
        Some(out)
    }

    /// Writes the luma of this picture, in the full range, into the alpha of `rgba`, which has
    /// as many pixels.
    pub(crate) fn write_alpha(&self, rgba: &mut [u8]) -> Option<()> {
        let (_, full_range) = self.colour();
        let grey = Colour::new(0, full_range, 0);
        let depth = self.bit_depth();
        for (row, pixels) in rgba.chunks_exact_mut(self.width() * 4).enumerate() {
            let luma = self.row(0, row)?;
            for (column, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                pixel[3] = grey.bgra(sample(luma, column, depth), 128, 128)[0];
            }
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::Colour;

    #[test]
    fn colours_of_the_limited_and_the_full_range() {
        let limited = Colour::new(6, false, 64);
        assert_eq!(limited.bgra(16, 128, 128), [0, 0, 0, 255]);
        assert_eq!(limited.bgra(235, 128, 128), [255, 255, 255, 255]);
        // Red in BT.601.
        assert_eq!(limited.bgra(81, 90, 240), [0, 0, 254, 255]);
        // Red in BT.709, which a file without a matrix is taken for from 720 rows on.
        assert_eq!(
            Colour::new(2, false, 720).bgra(63, 102, 240),
            [0, 1, 255, 255]
        );
        assert_eq!(Colour::new(1, true, 64).bgra(255, 128, 128), [255; 4]);
    }
}
