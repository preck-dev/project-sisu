/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Tests for how gradients with many color stops are drawn.
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use euclid::Scale;
use image::RgbaImage;
use servo::WebViewBuilder;
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl};

/// The colors of the gradient.
const COLORS: usize = 20;

/// The width and height of the box of a gradient, in pixels.
const SIZE: u32 = 190;

/// How far the second box is from the left.
const SECOND_BOX: u32 = 200;

/// How far a channel of a pixel may be from the one that it is compared with, of 255.
const TOLERANCE: u8 = 6;

/// Neighbors are 100 degrees of hue apart.
fn color(index: usize) -> String {
    format!("oklch(0.7 0.1 {})", index * 100 % 360)
}

/// The picture of a page with `body`, at `scale` device pixels for each pixel of the page.
fn picture(body: &str, scale: f32) -> RgbaImage {
    let servo_test = ServoTest::new();
    servo_test.set_deadline(Duration::from_secs(15));
    let url = Url::parse(&format!("data:text/html,<!DOCTYPE html>{body}")).unwrap();
    // The delegate paints each new frame: a picture is only taken when the page is painted.
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .hidpi_scale_factor(Scale::new(scale))
        .url(url)
        .build();

    let screenshot = Rc::new(RefCell::new(None));
    let callback_screenshot = screenshot.clone();
    webview.take_screenshot(None, move |result| {
        *callback_screenshot.borrow_mut() = Some(result);
    });
    servo_test.spin_for(
        || "the picture of the page".to_owned(),
        || screenshot.borrow().is_none(),
    );
    screenshot
        .take()
        .unwrap()
        .expect("Should get a picture of the page")
}

/// Draws a gradient of 20 colors in `oklch`, for which layout makes about 1290 color stops, and
/// beside it the same one in three layers that have at most 550 each. Both have to look the same.
///
/// `function` is the CSS function, `shape` its first argument, and the last color is at `end`, a
/// number of `unit`.
fn check_gradient(function: &str, shape: &str, end: f32, unit: &str) {
    let position = |index: usize| format!("{}{unit}", end * index as f32 / (COLORS - 1) as f32);

    let all: Vec<_> = (0..COLORS).map(color).collect();
    let whole = format!("{function}({shape} in oklch, {})", all.join(", "));

    // Each layer is transparent after its last color, where the next layer goes on.
    let layers: Vec<_> = [(0, 10), (10, 15), (15, COLORS - 1)]
        .into_iter()
        .map(|(first, last)| {
            let mut stops: Vec<_> = (first..=last)
                .map(|index| format!("{} {}", color(index), position(index)))
                .collect();
            if last != COLORS - 1 {
                stops.push(format!("transparent {}", position(last)));
            }
            format!("{function}({shape} in oklch, {})", stops.join(", "))
        })
        .collect();
    let layers = layers.join(", ");

    let screenshot = picture(
        &format!(
            "<style>\
               div {{ position: absolute; top: 0; width: {SIZE}px; height: {SIZE}px }}\
             </style>\
             <div style='left: 0; background: {whole}'></div>\
             <div style='left: {SECOND_BOX}px; background: {layers}'></div>"
        ),
        1.,
    );

    let mut colors = HashSet::new();
    let mut worst: (u8, u32, u32) = (0, 0, 0);
    for (x, y) in (0..SIZE).flat_map(|x| (0..SIZE).map(move |y| (x, y))) {
        let one = screenshot.get_pixel(x, y).0;
        let other = screenshot.get_pixel(SECOND_BOX + x, y).0;
        colors.insert(other);
        for (one, other) in one.into_iter().zip(other) {
            worst = worst.max((one.abs_diff(other), x, y));
        }
    }
    assert!(
        colors.len() > 100,
        "The gradient in layers should be drawn, but has only {} colors",
        colors.len()
    );
    let (difference, x, y) = worst;
    assert!(
        difference <= TOLERANCE,
        "The gradients differ by {difference} at {x}, {y}"
    );
}

#[test]
fn test_linear_gradient_with_many_stops() {
    // Slanted, because WebRender may cut one along an axis into pieces of two color stops each.
    check_gradient("linear-gradient", "to bottom right", 100., "%");
}

#[test]
fn test_radial_gradient_with_many_stops() {
    check_gradient("radial-gradient", "circle 190px at 0 0", SIZE as f32, "px");
}

#[test]
fn test_conic_gradient_with_many_stops() {
    check_gradient("conic-gradient", "from 0deg", 360., "deg");
}

/// Draws boxes that are red under a gradient in `direction`, which is lime at all its stops. Red
/// in the picture is a gap between two stops.
///
/// WebRender draws one rectangle for each pair of stops and rounds its edges to device pixels.
/// The second stop of each box is on half a device pixel at one of the scales.
fn check_gaps(direction: &str, scale: f32) {
    const STOPS: [(f32, f32); 9] = [
        // At a scale of 1.
        (0.2, 26.5),
        (0.7, 29.5),
        (1.2, 58.5),
        // At a scale of 1.25.
        (0.2, 3.6),
        (0.2, 16.4),
        (0.2, 58.8),
        // At a scale of 1.5.
        (0.2, 59.),
        (0.7, 59.),
        (1.2, 59.),
    ];
    let boxes: String = STOPS
        .iter()
        .enumerate()
        .map(|(index, (first, second))| {
            let across = 8 + index * 20;
            let place = if direction == "to right" {
                format!("left: 8px; top: {across}px; width: 100px; height: 20px")
            } else {
                format!("left: {across}px; top: 8px; width: 20px; height: 100px")
            };
            format!(
                "<div style='position: absolute; {place}; \
                 background: red linear-gradient({direction}, lime {first}px, lime {second}px)'>\
                 </div>"
            )
        })
        .collect();
    let screenshot = picture(&boxes, scale);

    let lime = screenshot
        .pixels()
        .filter(|pixel| pixel.0[0] <= TOLERANCE && pixel.0[1] >= 255 - TOLERANCE)
        .count();
    let expected = 100. * 180. * scale * scale;
    assert!(
        lime as f32 > expected * 0.9,
        "The boxes should be drawn, but only {lime} pixels of about {expected} are lime"
    );
    // The page around the boxes is white, which has as much green as lime.
    let gap = screenshot
        .enumerate_pixels()
        .find(|(_, _, pixel)| pixel.0[1] < 255 - TOLERANCE);
    assert!(
        gap.is_none(),
        "Drawn {direction} at a scale of {scale}, a gradient has a gap: {gap:?}"
    );
}

// One test for each scale, because a process can start Servo only once.

#[test]
fn test_linear_gradient_to_the_right_has_no_gap_at_1() {
    check_gaps("to right", 1.);
}

#[test]
fn test_linear_gradient_to_the_right_has_no_gap_at_1_25() {
    check_gaps("to right", 1.25);
}

#[test]
fn test_linear_gradient_to_the_right_has_no_gap_at_1_5() {
    check_gaps("to right", 1.5);
}

#[test]
fn test_linear_gradient_to_the_bottom_has_no_gap_at_1() {
    check_gaps("to bottom", 1.);
}

#[test]
fn test_linear_gradient_to_the_bottom_has_no_gap_at_1_25() {
    check_gaps("to bottom", 1.25);
}

#[test]
fn test_linear_gradient_to_the_bottom_has_no_gap_at_1_5() {
    check_gaps("to bottom", 1.5);
}
