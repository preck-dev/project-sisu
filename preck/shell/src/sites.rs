// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The tiles of the new tab page: what the page is given to draw. Which sites they are is not
//! decided here (issue #2662).

use crate::site_icon::SiteIcon;

/// One site on the new tab page.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Tile {
    /// The text under the tile.
    pub name: String,
    /// What a press opens.
    pub address: String,
    /// The pin mark. Otherwise the site is one that is visited often.
    pub pinned: bool,
    /// `None`: [`Tile::letter`] is drawn on [`Tile::colour`].
    pub icon: Option<SiteIcon>,
}

/// The colours of the letters. Each stands on the light square of a tile with a contrast of at
/// least 4.5 to 1.
const COLOURS: [[u8; 3]; 6] = [
    [0x24, 0x29, 0x2f],
    [0xb0, 0x28, 0x22],
    [0x9a, 0x4a, 0x2c],
    [0x25, 0x5c, 0xb0],
    [0x22, 0x6b, 0x4e],
    [0x68, 0x48, 0x9c],
];

impl Tile {
    /// The first letter or digit of the name, as a capital.
    pub fn letter(&self) -> char {
        self.name
            .chars()
            .find(|c| c.is_alphanumeric())
            .and_then(|c| c.to_uppercase().next())
            .unwrap_or('?')
    }

    /// The same for the same address, every time.
    pub fn colour(&self) -> [u8; 3] {
        let sum = self
            .address
            .bytes()
            .fold(0_usize, |sum, byte| sum + usize::from(byte));
        COLOURS[sum % COLOURS.len()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tile(name: &str, address: &str) -> Tile {
        Tile {
            name: name.to_owned(),
            address: address.to_owned(),
            pinned: true,
            icon: None,
        }
    }

    #[test]
    fn the_letter_is_the_first_letter_or_digit_as_a_capital() {
        assert_eq!(tile("github", "").letter(), 'G');
        assert_eq!(tile("(3) news", "").letter(), '3');
        assert_eq!(tile(" – ", "").letter(), '?');
    }

    #[test]
    fn every_colour_can_be_read_on_the_light_square() {
        let light = |channel: u8| {
            let value = f32::from(channel) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        let luminance =
            |[r, g, b]: [u8; 3]| 0.2126 * light(r) + 0.7152 * light(g) + 0.0722 * light(b);
        // The square is white at 91 % over the darkest of the page: at least this light.
        let square = luminance([0xe8, 0xe9, 0xeb]);
        for colour in COLOURS {
            assert!(
                (square + 0.05) / (luminance(colour) + 0.05) >= 4.5,
                "{colour:?}"
            );
        }
    }
}
