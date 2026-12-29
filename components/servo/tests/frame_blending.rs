/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Tests for `mix-blend-mode` directly in the root element of a page: it blends with what is below
//! it in the same page, and not with the page around the frame that the page is in.
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use servo::WebViewBuilder;
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl};

/// The width and height of a frame.
const SIZE: u32 = 100;

/// The background of the page around the frames.
const AROUND: [u8; 3] = [200, 200, 0];

/// A box over the left half, and one over the upper half that is multiplied with what is below it.
/// Nothing is over the lower right quarter.
const TWO_BOXES: &str = "<div style='position: absolute; top: 0; left: 0; width: 50px; \
                         height: 100px; background: rgb(200, 100, 50)'></div>\
                         <div style='position: absolute; top: 0; left: 0; width: 100px; \
                         height: 50px; background: rgb(100, 200, 200); \
                         mix-blend-mode: multiply'></div>";

/// The colors in the middle of the quarters: upper left, upper right, lower left, lower right.
type Quarters = [[u8; 3]; 4];

/// The colors of `TWO_BOXES` in a page without a background. The second box is multiplied with the
/// first one, and has its own color where nothing of its page is below it.
const ISOLATED: Quarters = [[78, 78, 39], [100, 200, 200], [200, 100, 50], AROUND];

/// Draws a page and checks the colors at the places given by their left and top.
#[track_caller]
fn check(body: &str, expected: &[(u32, u32, Quarters)]) {
    let [red, green, blue] = AROUND;
    let page =
        format!("<!DOCTYPE html><body style='background: rgb({red}, {green}, {blue})'>{body}");

    let servo_test = ServoTest::new();
    servo_test.set_deadline(Duration::from_secs(15));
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
    let picture = picture
        .take()
        .unwrap()
        .expect("Should get a picture of the page");

    for (left, top, quarters) in expected {
        let drawn = [(25, 25), (75, 25), (25, 75), (75, 75)].map(|(x, y)| {
            let [red, green, blue, _] = picture.get_pixel(left + x, top + y).0;
            [red, green, blue]
        });
        // A color may be rounded once more on a surface of its own.
        let alike = drawn
            .iter()
            .flatten()
            .zip(quarters.iter().flatten())
            .all(|(a, b)| a.abs_diff(*b) <= 2);
        assert!(
            alike,
            "At {left}, {top}: {drawn:?} instead of {quarters:?}, in {body}"
        );
    }
}

/// A frame with the page in it, which must have no `"` and no `%`. `source` is `srcdoc`, for a page
/// of the same origin, or `data`, for one of an origin of its own, which is of another site.
fn frame(source: &str, left: u32, top: u32, page: &str) -> String {
    let attribute = match source {
        "srcdoc" => "srcdoc=\"",
        "data" => "src=\"data:text/html,",
        _ => unreachable!(),
    };
    format!(
        "<iframe style='position: absolute; left: {left}px; top: {top}px; width: {SIZE}px; \
         height: {SIZE}px; border: 0' {attribute}<!DOCTYPE html>{page}\"></iframe>"
    )
}

/// Draws the page in a frame of the same site and in one of another site, side by side.
#[track_caller]
fn check_in_frames(page: &str, expected: Quarters) {
    let body = frame("srcdoc", 0, 0, page) + &frame("data", SIZE, 0, page);
    check(&body, &[(0, 0, expected), (SIZE, 0, expected)]);
}

#[test]
fn test_a_transparent_frame() {
    check_in_frames(TWO_BOXES, ISOLATED);
}

#[test]
fn test_with_the_background_of_the_page_in_the_frame() {
    // rgb(100, 100, 200), which the body gives to the canvas, multiplied with the second box.
    let page = format!("<body style='background: rgb(100, 100, 200)'>{TWO_BOXES}");
    let expected = [[78, 78, 39], [39, 78, 157], [200, 100, 50], [100, 100, 200]];
    check_in_frames(&page, expected);
}

#[test]
fn test_in_a_plain_box() {
    // Neither element in between has a stacking context of its own.
    let page = format!(
        "<body style='margin: 0'><div style='position: relative'><div>{TWO_BOXES}</div></div>"
    );
    check_in_frames(&page, ISOLATED);
}

#[test]
fn test_in_a_turned_root_element() {
    // Turned by half around the middle of the frame, so the quarters change places.
    let page = format!(
        "<html style='height: 100px; transform: rotate(180deg)'><body style='margin: 0'>{TWO_BOXES}"
    );
    let [upper_left, upper_right, lower_left, lower_right] = ISOLATED;
    check_in_frames(&page, [lower_right, lower_left, upper_right, upper_left]);
}

#[test]
fn test_in_a_frame_in_a_frame() {
    // The inner page is in an attribute in an attribute, so its quotes are escaped twice.
    let inner = TWO_BOXES.replace('\'', "&amp;quot;");
    let page = format!(
        "<iframe style='position: absolute; left: 0; top: 0; width: 100px; height: 100px; \
         border: 0' srcdoc='<!DOCTYPE html>{inner}'></iframe>"
    );
    check(&frame("srcdoc", 0, 0, &page), &[(0, 0, ISOLATED)]);
}

#[test]
fn test_in_the_page_itself() {
    // Without a frame, both boxes are on the background of the page.
    let expected = [[78, 78, 39], [78, 157, 0], [200, 100, 50], AROUND];
    check(TWO_BOXES, &[(0, 0, expected)]);
}
