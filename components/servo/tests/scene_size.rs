/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Tests for what is left out of a page whose scene would be too large.
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use paint_api::scene_work::MOST_SHADOWS_TOGETHER;
use servo::WebViewBuilder;
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl};

/// The width of each of the places that a shadow may be at, in pixels.
const PLACE: u32 = 60;

/// One text with one shadow more than there is room for. The last one that there is room for has a
/// place of its own, and so has the one after it; the others are all at the first place. The text
/// after it is drawn as ever.
#[test]
fn test_shadows_without_room_are_left_out() {
    let mut shadows = vec![format!("{PLACE}px 0 red"); MOST_SHADOWS_TOGETHER - 1];
    shadows.push(format!("{}px 0 red", 2 * PLACE));
    shadows.push(format!("{}px 0 red", 3 * PLACE));
    let servo_test = ServoTest::new();
    servo_test.set_deadline(Duration::from_secs(30));
    let url = Url::parse(&format!(
        "data:text/html,<!DOCTYPE html>\
         <style>\
           body {{ margin: 0 }}\
           div {{ position: absolute; left: 0; font-size: 30px; line-height: 50px }}\
         </style>\
         <div style='top: 0; text-shadow: {}'>M</div>\
         <div style='top: 50px; text-shadow: {}px 0 red'>M</div>",
        shadows.join(", "),
        3 * PLACE
    ))
    .unwrap();
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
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
    let screenshot = screenshot
        .take()
        .unwrap()
        .expect("Should get a picture of the page");

    // Which places of a line have something in them: the text, then the shadows.
    let drawn = |line: u32| {
        [0, 1, 2, 3].map(|place| {
            (place * PLACE..(place + 1) * PLACE)
                .flat_map(|x| (line * 50..(line + 1) * 50).map(move |y| (x, y)))
                .any(|(x, y)| screenshot.get_pixel(x, y).0 != [255; 4])
        })
    };
    assert_eq!(drawn(0), [true, true, true, false]);
    assert_eq!(drawn(1), [true, false, false, true]);
}
