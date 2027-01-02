// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The pictures of Windows' H.264 decoder: a plane of luma, then one of chroma with the two
//! colours in turns (NV12), in rows that may be longer than the picture and in a frame that may
//! be larger than it.

/// The most pixels that a picture may have: 8192 by 4320.
pub const PIXEL_LIMIT: u64 = 8192 * 4320;

/// Where the picture lies in the memory of the decoder.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    /// The bytes from one row to the next.
    pub stride: usize,
    /// The rows of the luma plane; the chroma follows them.
    pub rows: usize,
    /// The part that is shown. Both corners are even, as the chroma has one sample for two.
    pub left: usize,
    pub top: usize,
    pub width: usize,
    pub height: usize,
}

/// A decoded picture: 8 bits a sample, the chroma halved in both directions, rows without gaps.
#[derive(Debug, PartialEq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    /// When it is to be shown, in units of 100 ns, as its packet said.
    pub time: i64,
    /// Luma, blue difference, red difference.
    pub planes: [Vec<u8>; 3],
}

impl Layout {
    /// The picture out of `data`, or `None` if `data` does not hold what the layout says.
    pub fn picture(&self, data: &[u8], time: i64) -> Option<Picture> {
        let Layout {
            stride,
            rows,
            left,
            top,
            width,
            height,
        } = *self;
        let pixels = (width as u64).checked_mul(height as u64)?;
        if pixels == 0 || pixels > PIXEL_LIMIT || left % 2 != 0 || top % 2 != 0 {
            return None;
        }
        let (chroma_width, chroma_height) = (width.div_ceil(2), height.div_ceil(2));
        if left.checked_add(chroma_width * 2)? > stride || top.checked_add(height)? > rows {
            return None;
        }
        let chroma_start = stride.checked_mul(rows)?;
        let mut luma = Vec::with_capacity(width * height);
        for row in 0..height {
            let start = (top + row).checked_mul(stride)?.checked_add(left)?;
            luma.extend_from_slice(data.get(start..start.checked_add(width)?)?);
        }
        let mut blue = Vec::with_capacity(chroma_width * chroma_height);
        let mut red = Vec::with_capacity(chroma_width * chroma_height);
        for row in 0..chroma_height {
            let start = (top / 2 + row)
                .checked_mul(stride)?
                .checked_add(chroma_start)?
                .checked_add(left)?;
            let pairs = data.get(start..start.checked_add(chroma_width * 2)?)?;
            for &[first, second] in pairs.as_chunks::<2>().0 {
                blue.push(first);
                red.push(second);
            }
        }
        Some(Picture {
            width,
            height,
            time,
            planes: [luma, blue, red],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Layout, PIXEL_LIMIT, Picture};

    const LAYOUT: Layout = Layout {
        stride: 6,
        rows: 6,
        left: 2,
        top: 2,
        width: 3,
        height: 2,
    };

    /// Each byte says where it is.
    fn data() -> Vec<u8> {
        (0..6 * 9).collect()
    }

    #[test]
    fn the_shown_part_is_cut_out_and_the_colours_are_parted() {
        assert_eq!(
            LAYOUT.picture(&data(), 7),
            Some(Picture {
                width: 3,
                height: 2,
                time: 7,
                // Chroma begins at byte 36; the second of its rows holds the shown one.
                planes: [vec![14, 15, 16, 20, 21, 22], vec![44, 46], vec![45, 47]],
            })
        );
    }

    #[test]
    fn a_layout_that_the_data_does_not_hold_is_refused() {
        let data = data();
        assert_eq!(LAYOUT.picture(&data[..47], 0), None);
        for wrong in [
            Layout { width: 5, ..LAYOUT },
            Layout {
                height: 5,
                ..LAYOUT
            },
            Layout { left: 1, ..LAYOUT },
            Layout { width: 0, ..LAYOUT },
            Layout {
                stride: usize::MAX,
                rows: usize::MAX,
                ..LAYOUT
            },
            Layout {
                stride: 1 << 20,
                rows: 1 << 20,
                width: PIXEL_LIMIT as usize,
                height: 2,
                ..LAYOUT
            },
        ] {
            assert_eq!(wrong.picture(&data, 0), None, "{wrong:?}");
        }
    }
}
