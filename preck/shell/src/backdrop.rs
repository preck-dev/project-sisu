// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The drawn background of the new tab page: gradients and waves of our own, made here, with no
//! picture file. The page's text, in the dark variant of every palette, reads on every point of
//! each with a contrast of at least 4.5 to 1. A little fixed noise keeps the wide gradients from
//! showing steps.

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

    /// As the setting `new_tab.background` keeps it.
    pub fn id(self) -> &'static str {
        match self {
            Backdrop::Night => "night",
            Backdrop::Dusk => "dusk",
            Backdrop::Forest => "forest",
        }
    }

    /// The one of this name; Night for any other.
    pub fn from_id(id: &str) -> Backdrop {
        Backdrop::ALL
            .into_iter()
            .find(|backdrop| backdrop.id() == id)
            .unwrap_or_default()
    }

    /// The four colours: the top, the bottom, the glow and the crest of the waves.
    fn colours(self) -> [&'static str; 4] {
        match self {
            Backdrop::Night => ["#0a1226", "#16335f", "#2e6f9e", "#58b6a8"],
            Backdrop::Dusk => ["#1a1030", "#46235a", "#9a4565", "#e29865"],
            Backdrop::Forest => ["#061516", "#0f3531", "#27654c", "#8aa45b"],
        }
    }

    /// The same four colours as numbers, for the swatch of the panel.
    pub fn swatch(self) -> [[u8; 3]; 4] {
        self.colours().map(|colour| {
            let value = u32::from_str_radix(&colour[1..], 16).expect("our own colours");
            let [_, red, green, blue] = value.to_be_bytes();
            [red, green, blue]
        })
    }

    /// The one colour in place of the picture where the processor draws: its bottom colour.
    pub fn plain(self) -> [u8; 3] {
        self.swatch()[1]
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
        let mut rgba = picture.take();
        dither(&mut rgba, width);
        Some((width, height, rgba))
    }
}

/// Moves each point one step up or down, or not at all, the same way every time.
fn dither(rgba: &mut [u8], width: u32) {
    for (index, pixel) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let index = index as u32;
        let (x, y) = (index % width, index / width);
        let mut hash = x
            .wrapping_mul(0x9e37_79b1)
            .wrapping_add(y.wrapping_mul(0x85eb_ca77));
        hash ^= hash >> 15;
        hash = hash.wrapping_mul(0x2c1b_3c6d);
        let step = ((hash >> 16) % 3) as i16 - 1;
        for channel in &mut pixel[..3] {
            *channel = (i16::from(*channel) + step).clamp(0, 255) as u8;
        }
    }
}

/// The size of the picture for a space: the same, or, over [`LARGEST`], smaller in the same
/// shape.
pub fn fitted(width: u32, height: u32) -> (u32, u32) {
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
    use crate::look;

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

    /// The page writes in the text colour of the dark variant of the chosen palette.
    #[test]
    fn the_text_of_every_palette_reads_on_every_point_of_every_background() {
        let system = look::System::default();
        let schemes = [
            look::Scheme::Fjord,
            look::Scheme::Birch,
            look::Scheme::Aurora,
            look::Scheme::Kaamos,
        ];
        // A wide, a tall and a small window.
        for size in [(1600, 900), (640, 1000), (320, 200)] {
            for backdrop in Backdrop::ALL {
                let (_, _, rgba) = backdrop.draw(size.0, size.1).expect("a picture");
                let lightest = rgba
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|pixel| luminance(pixel))
                    // And the plain colour that the processor draws in the picture's place.
                    .chain([luminance(&backdrop.plain())])
                    .fold(0.0_f32, f32::max);
                for scheme in schemes {
                    let colours = look::Colours::new(scheme, look::Variant::Dark, &system);
                    let text = luminance(&colours.get(look::Role::Text));
                    let contrast = (text + 0.05) / (lightest + 0.05);
                    assert!(
                        contrast >= 4.5,
                        "{scheme:?} on {backdrop:?} at {size:?}: {contrast}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_noise_is_one_step_and_the_same_each_time() {
        let mut points = [100_u8, 100, 100, 255].repeat(64);
        dither(&mut points, 8);
        let mut again = [100_u8, 100, 100, 255].repeat(64);
        dither(&mut again, 8);
        assert_eq!(points, again);
        let mut seen = std::collections::BTreeSet::new();
        for point in points.as_chunks::<4>().0 {
            assert_eq!((point[0], point[1], point[3]), (point[2], point[2], 255));
            seen.insert(point[0]);
        }
        assert_eq!(seen.into_iter().collect::<Vec<_>>(), [99, 100, 101]);
    }

    #[test]
    fn a_drawn_background_has_the_noise() {
        // A smooth gradient has runs of the same colour; with the noise, neighbours differ.
        let (_, _, rgba) = Backdrop::Night.draw(400, 200).expect("a picture");
        let points = rgba.as_chunks::<4>().0;
        let differ = points[..400]
            .windows(2)
            .filter(|pair| pair[0] != pair[1])
            .count();
        assert!(differ > 200, "{differ}");
    }

    #[test]
    fn a_background_is_kept_by_its_name() {
        for backdrop in Backdrop::ALL {
            assert_eq!(Backdrop::from_id(backdrop.id()), backdrop);
        }
        assert_eq!(Backdrop::from_id("no such one"), Backdrop::Night);
    }

    /// Not a test of anything: prints what drawing takes, for the pull request.
    #[test]
    #[ignore = "a measurement, run by hand"]
    fn time_of_drawing() {
        for (width, height) in [(1280, 710), (1920, 990), (2560, 1350)] {
            for backdrop in Backdrop::ALL {
                let mut times: Vec<u128> = (0..9)
                    .map(|_| {
                        let started = std::time::Instant::now();
                        std::hint::black_box(backdrop.draw(width, height));
                        started.elapsed().as_micros()
                    })
                    .collect();
                times.sort_unstable();
                println!(
                    "{backdrop:?} {width}x{height}: median {} us, most {} us",
                    times[4], times[8]
                );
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
        let plain = Backdrop::ALL.map(Backdrop::plain);
        assert_ne!(plain[0], plain[1]);
        assert_ne!(plain[1], plain[2]);
        assert_ne!(plain[0], plain[2]);
    }
}
