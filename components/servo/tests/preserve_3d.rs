/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Tests for how the properties that make a box flat are drawn inside of a box with
//! `transform-style: preserve-3d`: like in a box without it.
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use image::RgbaImage;
use servo::{Preferences, WebViewBuilder};
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl};

/// The width and height of the boxes that are compared.
const SIZE: u32 = 100;

/// Where the content is in the outer box: what is before it, and what is after it.
type Place = (&'static str, &'static str);

const DIRECTLY: Place = ("", "");
/// The element in between has no stacking context of its own.
const IN_A_PLAIN_BOX: Place = ("<div>", "</div>");
const IN_A_FRAME: Place = (
    "<iframe style='position: absolute; top: 0; left: 0; width: 100px; height: 100px; border: 0' \
     srcdoc=\"",
    "\"></iframe>",
);
/// A frame that is directly in the box with `preserve-3d` is made flat like each child of it. This
/// one is not.
const IN_A_FRAME_IN_A_PLAIN_BOX: Place = (
    "<div><iframe style='position: absolute; top: 0; left: 0; width: 100px; height: 100px; \
     border: 0' srcdoc=\"",
    "\"></iframe></div>",
);

const NOT_TURNED: &str = "";
/// Not in the coordinate system of the page any more, for which WebRender has another way.
const TURNED: &str = "transform: rotate(90deg);";

const MASK: &str = "mask-image: linear-gradient(black 50%, transparent 50%);";

/// A box over the whole of the outer box. `EFFECT` is where the tested property goes.
const BOX: &str = "<div style='position: absolute; top: 0; left: 0; width: 100px; height: 100px; \
                   background: rgb(0, 128, 0); EFFECT'></div>";

/// Two boxes, of which the second is over the first and over a part where nothing is below it.
const TWO_BOXES: &str = "<div style='position: absolute; top: 0; left: 0; width: 50px; \
                         height: 100px; background: rgb(200, 100, 50)'></div>\
                         <div style='position: absolute; top: 0; left: 0; width: 100px; \
                         height: 100px; background: rgb(100, 200, 200); EFFECT'></div>";

fn new_servo_test() -> ServoTest {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.layout_css_backdrop_filter_enabled = true;
        builder.preferences(preferences)
    });
    servo_test.set_deadline(Duration::from_secs(15));
    servo_test
}

/// The picture of a page, drawn in a view of its own.
#[track_caller]
fn picture_of(servo_test: &ServoTest, page: &str) -> RgbaImage {
    let url = Url::parse(&format!("data:text/html,{}", page.replace('%', "%25"))).unwrap();
    // The delegate paints each new frame: a picture is only taken when the page is painted.
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(url)
        .build();
    let picture = Rc::new(RefCell::new(None));
    let callback_picture = picture.clone();
    webview.take_screenshot(None, move |result| {
        *callback_picture.borrow_mut() = Some(result);
    });
    servo_test.spin_for(
        || "the picture of the page".to_owned(),
        || picture.borrow().is_none(),
    );
    picture
        .take()
        .unwrap()
        .expect("Should get a picture of the page")
}

/// The colors at points of the box at this place that are not at an edge of anything.
fn colors(picture: &RgbaImage, left: u32, top: u32) -> Vec<[u8; 4]> {
    let points = [6, 18, 31, 43, 56, 68, 81, 93];
    points
        .iter()
        .flat_map(|y| points.iter().map(move |x| (x, y)))
        .map(|(x, y)| picture.get_pixel(left + x, top + y).0)
        .collect()
}

/// A color may be rounded once more on a surface of its own.
fn alike(a: &[[u8; 4]], b: &[[u8; 4]]) -> bool {
    a.iter()
        .flatten()
        .zip(b.iter().flatten())
        .all(|(a, b)| a.abs_diff(*b) <= 2)
}

/// Draws the content three times for each place, one beside the other: without the effect, with
/// it, and with it in a box with `preserve-3d`. The last two must look the same.
#[track_caller]
fn check(content: &str, effect: &str, places: &[(&str, Place)]) {
    let mut body = String::new();
    for (row, (turn, (before, after))) in places.iter().enumerate() {
        // `isolation` gives the outer box a stacking context, as `preserve-3d` does.
        for (column, (style, effect)) in [
            ("isolation: isolate", ""),
            ("isolation: isolate", effect),
            ("transform-style: preserve-3d", effect),
        ]
        .iter()
        .enumerate()
        {
            let (left, top) = (column as u32 * SIZE, row as u32 * SIZE);
            let content = content.replace("EFFECT", effect);
            body.push_str(&format!(
                "<div style='position: absolute; left: {left}px; top: {top}px; width: {SIZE}px; \
                 height: {SIZE}px; {turn} {style}'>{before}{content}{after}</div>"
            ));
        }
    }
    let page = format!("<!DOCTYPE html><body style='background: rgb(200, 200, 0)'>{body}");

    let picture = picture_of(&new_servo_test(), &page);

    let colors = |row: usize, column: u32| colors(&picture, column * SIZE, row as u32 * SIZE);
    for (row, place) in places.iter().enumerate() {
        let (without_effect, flat, in_3d) = (colors(row, 0), colors(row, 1), colors(row, 2));
        assert!(
            !alike(&without_effect, &flat),
            "`{effect}` does nothing in {place:?}"
        );
        assert!(
            alike(&flat, &in_3d),
            "`{effect}` is drawn differently with `preserve-3d` in {place:?}:\n{flat:?}\n{in_3d:?}"
        );
    }
}

const IN_THE_PAGE: &[(&str, Place)] = &[
    (NOT_TURNED, DIRECTLY),
    (NOT_TURNED, IN_A_PLAIN_BOX),
    (TURNED, DIRECTLY),
    (TURNED, IN_A_PLAIN_BOX),
];
const IN_FRAMES: &[(&str, Place)] = &[
    (NOT_TURNED, IN_A_FRAME),
    (NOT_TURNED, IN_A_FRAME_IN_A_PLAIN_BOX),
    (TURNED, IN_A_FRAME),
    (TURNED, IN_A_FRAME_IN_A_PLAIN_BOX),
];

#[test]
fn test_mask() {
    check(BOX, MASK, IN_THE_PAGE);
}

#[test]
fn test_mask_in_a_frame() {
    check(BOX, MASK, IN_FRAMES);
}

#[test]
fn test_mask_after_another_stacking_context() {
    // The first box has a stacking context, which has ended when the masked box is drawn.
    let content = format!(
        "<div style='position: absolute; top: 0; left: 0; width: 50px; height: 100px; \
         background: rgb(200, 100, 50); opacity: 0.5'></div>{BOX}"
    );
    check(&content, MASK, IN_THE_PAGE);
}

#[test]
fn test_mask_with_other_effects() {
    check(BOX, &format!("{MASK} opacity: 0.5"), IN_THE_PAGE);
}

#[test]
fn test_mask_with_backdrop_filter() {
    // In a turned box, what is behind the 3D rendering context is not part of the backdrop.
    check(
        BOX,
        &format!("{MASK} background: none; backdrop-filter: invert(1)"),
        &[(NOT_TURNED, DIRECTLY), (NOT_TURNED, IN_A_PLAIN_BOX)],
    );
}

#[test]
fn test_opacity() {
    check(BOX, "opacity: 0.5", IN_THE_PAGE);
}

#[test]
fn test_filter() {
    check(BOX, "filter: invert(1)", IN_THE_PAGE);
}

#[test]
fn test_clip_path() {
    check(BOX, "clip-path: circle(30%)", IN_THE_PAGE);
}

#[test]
fn test_effects_in_a_frame() {
    check(
        BOX,
        "opacity: 0.5; filter: invert(1); clip-path: circle(30%)",
        IN_FRAMES,
    );
}

#[test]
fn test_mix_blend_mode() {
    check(TWO_BOXES, "mix-blend-mode: multiply", IN_THE_PAGE);
}

#[test]
fn test_mix_blend_mode_in_a_frame() {
    check(TWO_BOXES, "mix-blend-mode: multiply", IN_FRAMES);
}

#[test]
fn test_mix_blend_mode_in_an_isolated_box() {
    let content = format!("<div style='isolation: isolate'>{TWO_BOXES}</div>");
    check(&content, "mix-blend-mode: multiply", IN_THE_PAGE);
}

#[test]
fn test_background_blend_mode() {
    let content = "<div style='position: absolute; top: 0; left: 0; width: 100px; height: 100px; \
                   background-image: linear-gradient(rgb(100, 200, 200), rgb(100, 200, 200)), \
                   linear-gradient(to right, rgb(200, 100, 50) 50%, transparent 50%); \
                   EFFECT'></div>";
    check(content, "background-blend-mode: multiply", IN_THE_PAGE);
}

/// Draws two boxes directly in the root element, of which the second blends: without blending, with
/// it, and with it in a root element with `preserve-3d`. The last two must look the same.
#[track_caller]
fn check_blending_in_the_root_element(root_style: &str, body_style: &str) {
    let servo_test = new_servo_test();
    let blend = "mix-blend-mode: multiply";
    let [without_effect, flat, in_3d] = [
        ("", ""),
        ("", blend),
        ("transform-style: preserve-3d;", blend),
    ]
    .map(|(style, effect)| {
        let content = TWO_BOXES.replace("EFFECT", effect);
        let page = format!(
            "<!DOCTYPE html><html style='{style} {root_style}'><body style='{body_style}'>{content}"
        );
        colors(&picture_of(&servo_test, &page), 0, 0)
    });
    assert!(!alike(&without_effect, &flat), "nothing blends");
    assert!(
        alike(&flat, &in_3d),
        "drawn differently with `preserve-3d`:\n{flat:?}\n{in_3d:?}"
    );
}

const PAGE_BACKGROUND: &str = "background: rgb(200, 200, 0);";

#[test]
fn test_mix_blend_mode_in_the_root_element() {
    check_blending_in_the_root_element("", PAGE_BACKGROUND);
}

#[test]
fn test_mix_blend_mode_in_the_root_element_with_a_background() {
    check_blending_in_the_root_element(PAGE_BACKGROUND, "");
}

#[test]
fn test_mix_blend_mode_in_a_turned_root_element() {
    // In the turned page the boxes stay in the corner where the colors are read.
    let turned = "transform: rotate(90deg); transform-origin: 50px 50px;";
    check_blending_in_the_root_element(turned, PAGE_BACKGROUND);
}

#[test]
fn test_root_element_without_blending_is_a_3d_rendering_context() {
    // Two boxes that cross in the middle. Only in a 3D rendering context is each in front in one
    // half; otherwise the second covers the first.
    let boxes = "<div style='position: absolute; top: 0; left: 0; width: 100px; height: 100px; \
                 background: rgb(200, 100, 50); transform: rotateY(30deg)'></div>\
                 <div style='position: absolute; top: 0; left: 0; width: 100px; height: 100px; \
                 background: rgb(100, 200, 200); transform: rotateY(-30deg)'></div>";
    let servo_test = new_servo_test();
    let [flat, in_3d] = ["", "transform-style: preserve-3d"].map(|style| {
        let page = format!("<!DOCTYPE html><html style='{style}'><body>{boxes}");
        let picture = picture_of(&servo_test, &page);
        [30, 70].map(|x| picture.get_pixel(x, 50).0)
    });
    assert_eq!(flat[0], flat[1], "the second box covers the first");
    assert_ne!(in_3d[0], in_3d[1], "the boxes cross");
}
