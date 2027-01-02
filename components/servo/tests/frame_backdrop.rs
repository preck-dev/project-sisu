/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Tests for `backdrop-filter` and frames: the document of a frame is a backdrop root, so a box in
//! it filters what its own page has drawn behind it, and nothing of the page around the frame.
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use servo::{Preferences, WebViewBuilder};
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl};

/// The background of the page around the frames, and that color inverted.
const AROUND: [u8; 3] = [200, 200, 0];
const AROUND_INVERTED: [u8; 3] = [55, 55, 255];

/// A box over the whole of its document, which inverts what is behind it.
const INVERTING: &str = "<div style='position: absolute; top: 0; left: 0; width: 100px; \
                         height: 100px; backdrop-filter: invert(1)'></div>";

/// The same box in a `<foreignObject>` of an inline SVG.
const INVERTING_IN_SVG: &str = "<svg style='position: absolute; top: 0; left: 0' width='100' \
                                height='100'><foreignObject width='100' height='100'>\
                                <div style='width: 100px; height: 100px; \
                                backdrop-filter: invert(1)'></div></foreignObject></svg>";

/// The colors at these points of a picture of the page.
#[track_caller]
fn check(body: &str, expected: &[((u32, u32), [u8; 3])]) {
    let [red, green, blue] = AROUND;
    let page = format!(
        "<!DOCTYPE html><body style='margin: 0; background: rgb({red}, {green}, {blue})'>{body}"
    );

    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.layout_css_backdrop_filter_enabled = true;
        builder.preferences(preferences)
    });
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

    for ((x, y), color) in expected {
        let [red, green, blue, _] = picture.get_pixel(*x, *y).0;
        let alike = [red, green, blue]
            .iter()
            .zip(color)
            .all(|(a, b)| a.abs_diff(*b) <= 2);
        assert!(
            alike,
            "At {x}, {y}: {:?} instead of {color:?}, in {body}",
            [red, green, blue]
        );
    }
}

/// A frame of 100 by 100 with the page in it, which must have no `"` and no `%`. `source` is
/// `srcdoc`, for a page of the same origin, or `data`, for one of an origin of its own.
fn frame(source: &str, left: u32, page: &str) -> String {
    let attribute = match source {
        "srcdoc" => "srcdoc=\"",
        "data" => "src=\"data:text/html,",
        _ => unreachable!(),
    };
    format!(
        "<iframe style='position: absolute; left: {left}px; top: 0; width: 100px; \
         height: 100px; border: 0' {attribute}<!DOCTYPE html>{page}\"></iframe>"
    )
}

#[test]
fn test_a_backdrop_filter_in_the_page_itself() {
    // The control: the filter is on and inverts what is behind the box.
    check(
        INVERTING,
        &[((50, 50), AROUND_INVERTED), ((150, 50), AROUND)],
    );
}

#[test]
fn test_a_backdrop_filter_in_a_frame_does_not_see_the_page_around() {
    let body = frame("srcdoc", 0, INVERTING) + &frame("data", 100, INVERTING);
    check(&body, &[((50, 50), AROUND), ((150, 50), AROUND)]);
}

#[test]
fn test_a_backdrop_filter_in_a_foreign_object_of_the_page_itself() {
    // The control for the frame below.
    check(
        INVERTING_IN_SVG,
        &[((50, 50), AROUND_INVERTED), ((150, 50), AROUND)],
    );
}

#[test]
fn test_a_backdrop_filter_in_a_foreign_object_in_a_frame_does_not_see_the_page_around() {
    check(&frame("data", 0, INVERTING_IN_SVG), &[((50, 50), AROUND)]);
}

#[test]
fn test_a_backdrop_filter_in_a_frame_sees_its_own_page() {
    // A box of the frame's page over the left half of the frame, behind the inverting box.
    let page = format!(
        "<body style='margin: 0'><div style='width: 50px; height: 100px; \
         background: rgb(200, 100, 50)'></div>{INVERTING}"
    );
    check(
        &frame("data", 0, &page),
        &[((25, 50), [55, 155, 205]), ((75, 50), AROUND)],
    );
}

#[test]
fn test_a_backdrop_filter_of_the_page_over_a_frame() {
    // The frame is drawn behind the box, so its pixels are filtered. No script gets them.
    let body = frame("data", 0, "<body style='background: rgb(100, 100, 200)'>") + INVERTING;
    check(&body, &[((50, 50), [155, 155, 55])]);
}
