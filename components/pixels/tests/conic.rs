/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::f32::consts::FRAC_PI_2;

use image::RgbaImage;
use pixels::{CONIC_GRADIENT_IMAGE_SIZE, ConicGradient};

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// A gradient around the middle of a square box.
fn gradient(stops: Vec<(Option<f32>, [u8; 4])>) -> ConicGradient {
    ConicGradient {
        box_size: (10., 10.),
        center: (5., 5.),
        angle: 0.,
        stops,
        repeating: false,
    }
}

fn draw(gradient: ConicGradient) -> RgbaImage {
    let png = gradient.to_png().expect("There are stops");
    let image = image::load_from_memory(&png).expect("A PNG").to_rgba8();
    assert_eq!(image.width(), CONIC_GRADIENT_IMAGE_SIZE);
    assert_eq!(image.height(), CONIC_GRADIENT_IMAGE_SIZE);
    image
}

/// The color that is `quarters` quarter turns round from the top, clockwise, near the edge.
fn at(image: &RgbaImage, quarters: f32) -> [u8; 4] {
    let angle = quarters * FRAC_PI_2;
    let half = CONIC_GRADIENT_IMAGE_SIZE as f32 / 2.;
    let x = half + angle.sin() * (half - 2.);
    let y = half - angle.cos() * (half - 2.);
    image.get_pixel(x as u32, y as u32).0
}

fn assert_near(color: [u8; 4], expected: [u8; 4]) {
    assert!(
        color.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 3),
        "{color:?} is not {expected:?}"
    );
}

#[test]
fn colors_go_round_clockwise_from_the_top() {
    let image = draw(gradient(vec![(None, RED), (None, BLUE)]));
    assert_near(at(&image, 1.), [191, 0, 64, 255]);
    assert_near(at(&image, 2.), [128, 0, 128, 255]);
    assert_near(at(&image, 3.), [64, 0, 191, 255]);
}

#[test]
fn the_start_angle_and_the_center_count() {
    let mut turned = gradient(vec![(None, RED), (None, BLUE)]);
    turned.angle = FRAC_PI_2;
    assert_near(at(&draw(turned), 2.), [191, 0, 64, 255]);

    let mut moved = gradient(vec![(Some(0.5), RED), (Some(0.5), BLUE)]);
    moved.center = (0., 5.);
    // All of the box is right of this center, which is the first half of the turn.
    assert!(draw(moved).pixels().all(|pixel| pixel.0 == RED));
}

/// A box that is twice as wide as high: the angles are those of the box, not of the image.
#[test]
fn angles_are_those_of_the_box() {
    let mut wide = gradient(vec![(Some(0.125), RED), (Some(0.125), BLUE)]);
    wide.box_size = (20., 10.);
    wide.center = (10., 5.);
    let image = draw(wide);
    // 45 degrees in the box leads to (15, 0), which is (192, 0) in the image, not to its corner.
    assert_eq!(image.get_pixel(180, 2).0, RED);
    assert_eq!(image.get_pixel(204, 2).0, BLUE);
}

#[test]
fn stops_without_a_place_are_spread_and_places_do_not_go_back() {
    const GREEN: [u8; 4] = [0, 255, 0, 255];
    let image = draw(gradient(vec![(None, RED), (None, GREEN), (None, BLUE)]));
    assert_near(at(&image, 2.), GREEN);

    // The second stop is at 0.5 and not at 0.25.
    let image = draw(gradient(vec![(Some(0.5), RED), (Some(0.25), BLUE)]));
    assert_eq!(at(&image, 1.5), RED);
    assert_eq!(at(&image, 2.5), BLUE);
}

#[test]
fn a_repeating_gradient_starts_again() {
    let mut repeating = gradient(vec![(Some(0.), RED), (Some(0.25), BLUE)]);
    repeating.repeating = true;
    let image = draw(repeating);
    for quarters in [0.5, 1.5, 2.5, 3.5] {
        assert_near(at(&image, quarters), [128, 0, 128, 255]);
    }
}

#[test]
fn a_transparent_stop_lends_no_color() {
    let image = draw(gradient(vec![(None, RED), (None, [0, 0, 255, 0])]));
    assert_near(at(&image, 2.), [255, 0, 0, 128]);

    let image = draw(gradient(vec![(None, [0, 0, 255, 0]), (None, RED)]));
    assert_near(at(&image, 2.), [255, 0, 0, 128]);
}

#[test]
fn no_stops_no_image() {
    assert_eq!(gradient(Vec::new()).to_png(), None);
}
