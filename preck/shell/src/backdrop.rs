// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The drawn background of the new tab page: gradients and waves of our own, made here, with no
//! picture file. White text reads on every point of each with a contrast of at least 4.5 to 1.

use std::fmt::Write;

use resvg::{tiny_skia, usvg};

/// Which of the three is drawn.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Backdrop {
    #[default]
    Night,
    Dusk,
    Forest,
}

/// The largest side of a picture that is made. A larger window shows it stretched, which a
/// gradient bears.
const LARGEST: u32 = 2560;

impl Backdrop {
    pub const ALL: [Backdrop; 3] = [Backdrop::Night, Backdrop::Dusk, Backdrop::Forest];

    /// The four colours: the top, the bottom, the glow and the crest of the waves.
    fn colours(self) -> [&'static str; 4] {
        match self {
            Backdrop::Night => ["#0a1226", "#16335f", "#2e6f9e", "#58b6a8"],
            Backdrop::Dusk => ["#1a1030", "#4a2560", "#a34a6b", "#eda06a"],
            Backdrop::Forest => ["#07191a", "#12403c", "#2f7a5c", "#a9c86f"],
        }
    }

    /// The drawing, 1600 by 900, cut to fill the size that is asked for.
    fn svg(self, width: u32, height: u32) -> String {
        let [top, bottom, glow, crest] = self.colours();
        let mut svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" \
             viewBox=\"0 0 1600 900\" preserveAspectRatio=\"xMidYMid slice\">\
             <defs><linearGradient id=\"g\" x1=\"0\" y1=\"0\" x2=\".6\" y2=\"1\">\
             <stop stop-color=\"{top}\"/><stop offset=\"1\" stop-color=\"{bottom}\"/>\
             </linearGradient><radialGradient id=\"r\" cx=\".72\" cy=\".42\" r=\".6\">\
             <stop stop-color=\"{glow}\" stop-opacity=\".75\"/>\
             <stop offset=\"1\" stop-color=\"{glow}\" stop-opacity=\"0\"/>\
             </radialGradient></defs>\
             <rect width=\"1600\" height=\"900\" fill=\"url(#g)\"/>\
             <rect width=\"1600\" height=\"900\" fill=\"url(#r)\"/>"
        );
        for wave in 0..7_i32 {
            let y = 430 + wave * 68;
            let lift = 75 - wave * 6;
            let (fill, opacity) = match wave {
                0 | 1 => (crest, 0.10),
                2 | 3 => (glow, 0.2),
                _ => (top, 0.34),
            };
            // Writing to a string does not fail.
            let _ = write!(
                svg,
                "<path d=\"M0 {y} C 300 {} 520 {} 830 {} S 1330 {} 1600 {} V900 H0Z\" \
                 fill=\"{fill}\" opacity=\"{opacity}\"/>",
                y - lift,
                y + lift,
                y - 10,
                y - lift * 3 / 2,
                y - 20,
            );
        }
        svg.push_str("</svg>");
        svg
    }

    /// The picture for a space of this many physical pixels: opaque RGBA, with its size. `None`
    /// for a space with no room.
    pub fn draw(self, width: u32, height: u32) -> Option<(u32, u32, Vec<u8>)> {
        let (width, height) = fitted(width, height);
        let mut picture = tiny_skia::Pixmap::new(width, height)?;
        let tree = usvg::Tree::from_str(
            &self.svg(width, height),
            &usvg::Options::default(),
            &usvg::Resolvers::default(),
        )
        .expect("the drawing is our own and is valid");
        resvg::render(
            &tree,
            tiny_skia::Transform::identity(),
            &mut picture.as_mut(),
        );
        // Every point is opaque, so multiplied and plain colours are the same.
        Some((width, height, picture.take()))
    }
}

/// The size of the picture for a space: the same, or, over [`LARGEST`], smaller in the same
/// shape.
fn fitted(width: u32, height: u32) -> (u32, u32) {
    let longest = width.max(height);
    if longest <= LARGEST {
        return (width, height);
    }
    let scaled = |side: u32| (u64::from(side) * u64::from(LARGEST) / u64::from(longest)) as u32;
    (scaled(width), scaled(height))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(pixel: &[u8]) -> f32 {
        let light = |channel: u8| {
            let value = f32::from(channel) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * light(pixel[0]) + 0.7152 * light(pixel[1]) + 0.0722 * light(pixel[2])
    }

    #[test]
    fn white_text_reads_on_every_point_of_every_one() {
        // A wide, a tall and a small window.
        for size in [(1600, 900), (640, 1000), (320, 200)] {
            for backdrop in Backdrop::ALL {
                let (_, _, rgba) = backdrop.draw(size.0, size.1).expect("a picture");
                let lightest = rgba
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|pixel| luminance(pixel))
                    .fold(0.0_f32, f32::max);
                let contrast = 1.05 / (lightest + 0.05);
                assert!(contrast >= 4.5, "{backdrop:?} at {size:?}: {contrast}");
            }
        }
    }

    #[test]
    fn the_picture_is_opaque_and_as_large_as_asked() {
        let (width, height, rgba) = Backdrop::Night.draw(300, 200).expect("a picture");
        assert_eq!((width, height), (300, 200));
        assert_eq!(rgba.len(), 300 * 200 * 4);
        assert!(rgba.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 255));
    }

    #[test]
    fn a_very_large_window_is_given_a_smaller_picture_of_the_same_shape() {
        assert_eq!(fitted(5120, 2880), (2560, 1440));
        assert_eq!(Backdrop::Night.draw(0, 100), None);
    }

    #[test]
    fn the_three_differ() {
        let pictures = Backdrop::ALL.map(|backdrop| backdrop.draw(64, 36));
        assert_ne!(pictures[0], pictures[1]);
        assert_ne!(pictures[1], pictures[2]);
        assert_ne!(pictures[0], pictures[2]);
    }
}
