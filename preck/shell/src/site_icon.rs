// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A site's own icon, as it stands on the site's tab (issue #546).
//!
//! It is what the engine hands over for the page of a visit (`engine.rs`); nothing here asks for
//! anything. A page chooses the picture, so it is made small before it is kept: at most [`SIDE`]
//! pixels on a side. The tab has it in memory. For the tiles of the new tab page a copy of the
//! first icon of a visit is written to the profile folder (`sites/icons.rs`), never of a private
//! window and never while the history is off.

use std::sync::Arc;

/// The most pixels that a side of a kept icon has: twice the side it is drawn at
/// (`palette.toml`, `icon_tab`), so that it is sharp at 200%.
pub const SIDE: u32 = 28;

/// The picture, as RGBA pixels that are not multiplied by how opaque they are.
#[derive(Debug)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// What the window draws it from, made once, so that the same icon is the same picture to
    /// the renderer every time.
    #[cfg(feature = "window")]
    pub handle: std::sync::OnceLock<iced::widget::image::Handle>,
}

/// A site's icon. Cloning it shares the pixels.
#[derive(Clone, Debug)]
pub struct SiteIcon(pub Arc<Pixels>);

impl PartialEq for SiteIcon {
    fn eq(&self, other: &SiteIcon) -> bool {
        Arc::ptr_eq(&self.0, &other.0) ||
            (self.0.width == other.0.width &&
                self.0.height == other.0.height &&
                self.0.rgba == other.0.rgba)
    }
}

impl Eq for SiteIcon {}

impl SiteIcon {
    /// The icon from RGBA pixels, made smaller if a side is over [`SIDE`]. `None` if there are
    /// not as many bytes as the sides say, or a side is nothing.
    pub fn new(width: u32, height: u32, rgba: &[u8]) -> Option<SiteIcon> {
        let bytes = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        if width == 0 || height == 0 || rgba.len() != bytes {
            return None;
        }
        let longest = width.max(height);
        let (small_width, small_height, rgba) = if longest <= SIDE {
            (width, height, rgba.to_vec())
        } else {
            let scaled =
                |side: u32| (u64::from(side) * u64::from(SIDE) / u64::from(longest)) as u32;
            let (to_width, to_height) = (scaled(width).max(1), scaled(height).max(1));
            (
                to_width,
                to_height,
                shrink(rgba, width, height, to_width, to_height),
            )
        };
        Some(SiteIcon(Arc::new(Pixels {
            width: small_width,
            height: small_height,
            rgba,
            #[cfg(feature = "window")]
            handle: std::sync::OnceLock::new(),
        })))
    }
}

/// Each pixel of the small picture is the mean of those it covers. A colour counts as much as
/// its pixel is opaque, so that what cannot be seen does not tint the edge.
fn shrink(rgba: &[u8], width: u32, height: u32, to_width: u32, to_height: u32) -> Vec<u8> {
    let span = |at: u32, from: u32, to: u32| {
        let start = u64::from(at) * u64::from(from) / u64::from(to);
        let end = (u64::from(at) + 1) * u64::from(from) / u64::from(to);
        start as usize..(end as usize).max(start as usize + 1)
    };
    let mut small = Vec::with_capacity((to_width * to_height * 4) as usize);
    for row in 0..to_height {
        for column in 0..to_width {
            let mut sum = [0_u64; 4];
            let mut count = 0_u64;
            for y in span(row, height, to_height) {
                for x in span(column, width, to_width) {
                    let at = (y * width as usize + x) * 4;
                    let alpha = u64::from(rgba[at + 3]);
                    for channel in 0..3 {
                        sum[channel] += u64::from(rgba[at + channel]) * alpha;
                    }
                    sum[3] += alpha;
                    count += 1;
                }
            }
            for channel in 0..3 {
                small.push(sum[channel].checked_div(sum[3]).unwrap_or(0) as u8);
            }
            small.push((sum[3] / count) as u8);
        }
    }
    small
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_icon_is_kept_as_it_is() {
        let pixels: Vec<u8> = (0..16 * 16 * 4).map(|at| at as u8).collect();
        let icon = SiteIcon::new(16, 16, &pixels).expect("an icon");
        assert_eq!((icon.0.width, icon.0.height), (16, 16));
        assert_eq!(icon.0.rgba, pixels);
    }

    #[test]
    fn a_large_icon_is_made_small_and_keeps_its_shape() {
        let pixels = vec![200; 256 * 128 * 4];
        let icon = SiteIcon::new(256, 128, &pixels).expect("an icon");
        assert_eq!((icon.0.width, icon.0.height), (28, 14));
        assert!(icon.0.rgba.iter().all(|byte| *byte == 200));
        // A very thin one keeps a pixel.
        let thin = SiteIcon::new(1000, 1, &vec![0; 4000]).expect("an icon");
        assert_eq!((thin.0.width, thin.0.height), (28, 1));
    }

    #[test]
    fn what_cannot_be_seen_does_not_tint_the_mean() {
        // Half opaque red, half clear green, 56 wide so that each small pixel covers two.
        let pixels: Vec<u8> = [[255, 0, 0, 255], [0, 255, 0, 0]]
            .concat()
            .repeat(28 * 28 * 2);
        let icon = SiteIcon::new(56, 56, &pixels).expect("an icon");
        assert_eq!(&icon.0.rgba[..4], [255, 0, 0, 127]);
    }

    #[test]
    fn sides_and_bytes_that_disagree_are_refused() {
        assert!(SiteIcon::new(16, 16, &[0; 16]).is_none());
        assert!(SiteIcon::new(0, 16, &[]).is_none());
        assert!(SiteIcon::new(u32::MAX, u32::MAX, &[0; 4]).is_none());
    }
}
