// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The files are FFmpeg's: 64 by 48, red and green above, blue and white below. In `alpha.avif`
//! the right half has an alpha of 128. `moving.avif` has three pictures, the later ones with the
//! opposite colours. Files with other properties are put together here from their AV1 data.

use std::time::{Duration, Instant};

use super::{MAX_FRAMES, StillPicture, TIME_LIMIT, crop, decode, decode_until, is_avif, units};
use crate::container::parse;

const STILL: &[u8] = include_bytes!("testdata/still.avif");
const TEN_BIT: &[u8] = include_bytes!("testdata/ten-bit.avif");
const ALPHA: &[u8] = include_bytes!("testdata/alpha.avif");
const MOVING: &[u8] = include_bytes!("testdata/moving.avif");
/// Grey, 32 by 24.
const SMALL: &[u8] = include_bytes!("testdata/small.avif");

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];

const ALPHA_NAME: &[u8] = b"urn:mpeg:mpegB:cicp:systems:auxiliary:alpha\0";

/// The colours in the middle of the quarters: above left and right, below left and right.
#[track_caller]
fn assert_quarters(picture: &StillPicture, size: (u32, u32), quarters: [[u8; 4]; 4]) {
    assert_eq!((picture.width, picture.height), size);
    assert_eq!(picture.rgba.len() as u32, size.0 * size.1 * 4);
    for (quarter, expected) in quarters.iter().enumerate() {
        let x = size.0 as usize * (1 + 2 * (quarter % 2)) / 4;
        let y = size.1 as usize * (1 + 2 * (quarter / 2)) / 4;
        let at = (y * size.0 as usize + x) * 4;
        let found = &picture.rgba[at..at + 4];
        assert!(
            found.iter().zip(expected).all(|(a, b)| a.abs_diff(*b) <= 6),
            "quarter {quarter} is {found:?}, not {expected:?}"
        );
    }
}

fn a_box(kind: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let body = parts.concat();
    let mut out = (body.len() as u32 + 8).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend(body);
    out
}

fn numbers(numbers: &[u32]) -> Vec<u8> {
    numbers.iter().flat_map(|n| n.to_be_bytes()).collect()
}

/// A file whose data is in an `idat` box: item 1 is the picture, item 2 its transparency.
#[derive(Default)]
struct Maker<'a> {
    colour: &'a [u8],
    alpha: Option<&'a [u8]>,
    premultiplied: bool,
    properties: Vec<Vec<u8>>,
    /// The kind of item 1, if it is not `av01`.
    kind: Option<&'a [u8; 4]>,
    /// The times that the place of item 1 is named.
    extents: u16,
}

impl Maker<'_> {
    fn make(&self) -> Vec<u8> {
        let alpha = self.alpha.unwrap_or_default();
        let entry =
            |id: u8, kind: &[u8; 4]| a_box(b"infe", &[&[2, 0, 0, 0, 0, id, 0, 0], kind, b"\0"]);
        let place = |id: u8, extents: u16, offset: usize, length: usize| {
            // The id, a place in `idat`, this file, and the extents.
            let mut out = vec![0, id, 0, 1, 0, 0];
            out.extend(extents.to_be_bytes());
            for _ in 0..extents {
                out.extend(numbers(&[offset as u32, length as u32]));
            }
            out
        };
        let mut properties = self.properties.clone();
        // All of them are essential.
        let mut of_colour = vec![0, 1, properties.len() as u8];
        of_colour.extend((1..=properties.len() as u8).map(|index| 0x80 | index));
        properties.push(a_box(b"auxC", &[&[0; 4], ALPHA_NAME]));
        let of_alpha = [0, 2, 1, properties.len() as u8];

        let mut references = vec![0; 4];
        if self.alpha.is_some() {
            references.extend(a_box(b"auxl", &[&[0, 2, 0, 1, 0, 1]]));
        }
        if self.premultiplied {
            references.extend(a_box(b"prem", &[&[0, 1, 0, 1, 0, 2]]));
        }
        let meta = a_box(
            b"meta",
            &[
                &[0; 4],
                &a_box(b"pitm", &[&[0, 0, 0, 0, 0, 1]]),
                &a_box(
                    b"iinf",
                    &[
                        &[0, 0, 0, 0, 0, 2],
                        &entry(1, self.kind.unwrap_or(b"av01")),
                        &entry(2, b"av01"),
                    ],
                ),
                &a_box(
                    b"iloc",
                    &[
                        &[1, 0, 0, 0, 0x44, 0, 0, 2],
                        &place(1, self.extents.max(1), 0, self.colour.len()),
                        &place(2, 1, self.colour.len(), alpha.len()),
                    ],
                ),
                &a_box(b"iref", &[&references]),
                &a_box(
                    b"iprp",
                    &[
                        &a_box(b"ipco", &[&properties.concat()]),
                        &a_box(b"ipma", &[&numbers(&[0, 2]), &of_colour, &of_alpha]),
                    ],
                ),
                &a_box(b"idat", &[self.colour, alpha]),
            ],
        );
        [a_box(b"ftyp", &[b"avif\0\0\0\0mif1"]), meta].concat()
    }
}

/// The picture of `still.avif` with these properties.
fn with(properties: Vec<Vec<u8>>) -> Vec<u8> {
    Maker {
        colour: &parse(STILL).expect("not read").colour,
        properties,
        ..Default::default()
    }
    .make()
}

fn clap(fields: [i32; 8]) -> Vec<u8> {
    a_box(b"clap", &[&numbers(&fields.map(|field| field as u32))])
}

#[test]
fn test_a_still_picture_of_8_and_of_10_bits() {
    for file in [STILL, TEN_BIT] {
        assert!(is_avif(file));
        let picture = decode(file).expect("not decoded");
        assert_quarters(&picture, (64, 48), [RED, GREEN, BLUE, WHITE]);
        assert!(!picture.has_alpha);
    }
    // A grey one has no chroma planes.
    let picture = decode(SMALL).expect("not decoded");
    assert_quarters(&picture, (32, 24), [[128, 128, 128, 255]; 4]);
}

#[test]
fn test_transparency() {
    let picture = decode(ALPHA).expect("not decoded");
    assert!(picture.has_alpha && !picture.premultiplied);
    let half = [RED, [0, 255, 0, 128], BLUE, [255, 255, 255, 128]];
    assert_quarters(&picture, (64, 48), half);
}

#[test]
fn test_transparency_that_is_multiplied_already() {
    let file = parse(ALPHA).expect("not read");
    let made = Maker {
        colour: &file.colour,
        alpha: file.alpha.as_deref(),
        premultiplied: true,
        ..Default::default()
    };
    let picture = decode(&made.make()).expect("not decoded");
    assert!(picture.has_alpha && picture.premultiplied);
    // No colour is more than the alpha.
    let half = [RED, [0, 128, 0, 128], BLUE, [128, 128, 128, 128]];
    assert_quarters(&picture, (64, 48), half);
}

#[test]
fn test_an_auxiliary_picture_that_is_not_transparency_is_passed_over() {
    let mut file = ALPHA.to_vec();
    let name = b"auxiliary:alpha";
    let at = file
        .windows(name.len())
        .position(|bytes| bytes == name)
        .expect("no name");
    file[at + 10..at + 15].copy_from_slice(b"depth");
    let picture = decode(&file).expect("not decoded");
    assert!(!picture.has_alpha);
}

#[test]
fn test_the_first_picture_of_a_moving_one() {
    assert!(is_avif(MOVING));
    let picture = decode(MOVING).expect("not decoded");
    assert_quarters(&picture, (64, 48), [RED, GREEN, BLUE, WHITE]);

    // The same without the picture that stands beside the film.
    let mut film = MOVING.to_vec();
    let at = film
        .windows(4)
        .position(|bytes| bytes == b"meta")
        .expect("no meta box");
    film[at..at + 4].copy_from_slice(b"free");
    let picture = decode(&film).expect("not decoded");
    assert_quarters(&picture, (64, 48), [RED, GREEN, BLUE, WHITE]);
}

#[test]
fn test_turned_and_mirrored() {
    let turn = |turns: u8| a_box(b"irot", &[&[turns]]);
    let mirror = |mode: u8| a_box(b"imir", &[&[mode]]);
    for (properties, size, quarters) in [
        (vec![], (64, 48), [RED, GREEN, BLUE, WHITE]),
        // Against the clock.
        (vec![turn(1)], (48, 64), [GREEN, WHITE, RED, BLUE]),
        (vec![turn(2)], (64, 48), [WHITE, BLUE, GREEN, RED]),
        (vec![turn(3)], (48, 64), [BLUE, RED, WHITE, GREEN]),
        // Top and bottom change places, left and right.
        (vec![mirror(0)], (64, 48), [BLUE, WHITE, RED, GREEN]),
        (vec![mirror(1)], (64, 48), [GREEN, RED, WHITE, BLUE]),
        // Turned first, in whatever order the file has them.
        (
            vec![mirror(0), turn(1)],
            (48, 64),
            [RED, BLUE, GREEN, WHITE],
        ),
    ] {
        let picture = decode(&with(properties)).expect("not decoded");
        assert_quarters(&picture, size, quarters);
    }
}

#[test]
fn test_cropped() {
    // The right half, and of it the upper part: 32 by 24, 16 right of the middle, 12 above it.
    let corner = [32, 1, 24, 1, 16, 1, -12, 1];
    let picture = decode(&with(vec![clap(corner)])).expect("not decoded");
    assert_quarters(&picture, (32, 24), [GREEN; 4]);
    // Cropped before it is turned.
    let right = [32, 1, 48, 1, 32, 2, 0, 1];
    let turned = vec![a_box(b"irot", &[&[1]]), clap(right)];
    let picture = decode(&with(turned)).expect("not decoded");
    assert_quarters(&picture, (48, 32), [GREEN, WHITE, GREEN, WHITE]);

    let fields = |crop: [i32; 8]| crop.map(|field| field as u32);
    assert_eq!(crop(&fields(corner), 64, 48), Some([32, 0, 32, 24]));
    for wrong in [
        [0, 1, 48, 1, 0, 1, 0, 1],
        [64, 0, 48, 1, 0, 1, 0, 1],
        [64, 1, 48, 1, 0, 0, 0, 1],
        // Half pixels.
        [63, 2, 48, 1, 0, 1, 0, 1],
        [63, 1, 48, 1, 0, 1, 0, 1],
        // Not inside.
        [65, 1, 48, 1, 0, 1, 0, 1],
        [32, 1, 48, 1, 17, 1, 0, 1],
        [32, 1, 48, 1, -17, 1, 0, 1],
        [-1, 1, 48, 1, i32::MIN, -1, 0, 1],
        [1, 1, 1, 1, i32::MAX, 1, i32::MIN, 1],
    ] {
        assert_eq!(crop(&fields(wrong), 64, 48), None, "{wrong:?}");
        let picture = decode(&with(vec![clap(wrong)])).expect("not decoded");
        assert_eq!((picture.width, picture.height), (64, 48));
    }
}

#[test]
fn test_the_colours_that_the_container_names_come_first() {
    // The planes of the file are of BT.709. With matrix 0 they would be green, blue and red.
    let colr = a_box(b"colr", &[b"nclx", &[0, 1, 0, 13, 0, 0, 0x80]]);
    let picture = decode(&with(vec![colr])).expect("not decoded");
    let red = &picture.rgba[..3];
    assert!(red[0] > 200 && red[1] < 100 && red[2] > 60, "{red:?}");

    // A grey picture with matrix 0 stays grey: white on the left, half as bright on the right.
    let grey = parse(ALPHA).expect("not read").alpha.expect("no alpha");
    let made = Maker {
        colour: &grey,
        ..Default::default()
    };
    let picture = decode(&made.make()).expect("not decoded");
    let half = [128, 128, 128, 255];
    assert_quarters(&picture, (64, 48), [WHITE, half, WHITE, half]);
}

#[test]
fn test_what_is_not_shown() {
    let file = parse(STILL).expect("not read");
    let refused = |maker: Maker| decode(&maker.make()).err().expect("decoded");
    let maker = || Maker {
        colour: &file.colour,
        ..Default::default()
    };
    assert_eq!(
        refused(Maker {
            kind: Some(b"grid"),
            ..maker()
        }),
        "the picture is not one AV1 picture"
    );
    assert_eq!(
        refused(Maker {
            properties: vec![a_box(b"new!", &[])],
            ..maker()
        }),
        "the picture needs a property that is not known"
    );
    // A small file that names its bytes many times.
    assert_eq!(
        refused(Maker {
            extents: 60_000,
            ..maker()
        }),
        "the picture is longer than the file"
    );
    // Half of the transparency.
    let alpha = parse(ALPHA).expect("not read").alpha.expect("no alpha");
    assert_eq!(
        refused(Maker {
            alpha: Some(&alpha[..alpha.len() / 2]),
            ..maker()
        }),
        "the AV1 data ends too early"
    );
    let small = parse(SMALL).expect("not read").colour;
    assert_eq!(
        refused(Maker {
            alpha: Some(&small),
            ..maker()
        }),
        "the transparency has another size than the picture"
    );
    assert!(!is_avif(b"\0\0\0\x10ftypmp42avif"));
    assert!(!is_avif(b"\0\0\0\x14ftypisom\0\0\0\0mp42"));
    assert!(is_avif(b"\0\0\0\x14ftypmif1\0\0\0\0avif"));
}

#[test]
fn test_the_limits_of_frames_and_time() {
    let file = parse(STILL).expect("not read");
    let times = |count: usize| file.colour.repeat(count);
    assert!(units(&times(MAX_FRAMES)).is_ok());
    let many = times(MAX_FRAMES + 1);
    let many = Maker {
        colour: &many,
        ..Default::default()
    };
    assert_eq!(
        decode(&many.make()).err(),
        Some("the picture has too many frames")
    );

    assert!(TIME_LIMIT >= Duration::from_secs(5));
    assert_eq!(
        decode_until(STILL, Instant::now()).err(),
        Some("the picture takes too long")
    );
}

/// The fuzz target (`fuzz`) goes further. Here every byte of each file is changed, and each
/// file is cut at every place.
#[test]
fn test_damaged_files_end_in_an_error_or_a_picture() {
    for file in [STILL, TEN_BIT, ALPHA, MOVING] {
        for at in 0..file.len() {
            let _ = decode(&file[..at]);
            for value in [0xff, file[at] ^ 1] {
                let mut damaged = file.to_vec();
                damaged[at] = value;
                if let Ok(picture) = decode(&damaged) {
                    assert_eq!(
                        picture.rgba.len() as u64,
                        u64::from(picture.width) * u64::from(picture.height) * 4
                    );
                }
            }
        }
    }
}
