// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Emoji of Segoe UI Emoji are drawn in colour on Windows (issue #1273). The page is drawn as a
//! person's is: the system's fonts, fallback and WebRender's DirectWrite rasteriser. The picture
//! is written to `emoji-colour.png` in Cargo's folder for the files of tests.

#![cfg(target_os = "windows")]

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use servo::WebViewBuilder;
use url::Url;

use crate::common::{
    ServoTest, WebViewDelegateImpl, show_webview_and_wait_for_rendering_to_be_ready,
};

/// Each sign has a box of 160 by 160 pixels, three boxes to a row.
const BOX: u32 = 160;

/// The pixels of a box whose channels are far apart. Black text on white has a few, at the
/// coloured edges of subpixel smoothing; a colour emoji of 96 pixels has thousands.
const COLOURED: usize = 1500;

#[test]
fn emoji_are_drawn_in_colour() {
    // What each box holds, and whether it is to be coloured. Windows has no flags in its emoji
    // font, so nothing is said about the second.
    let signs = [
        ("a face", "\u{1F600}", "", Some(true)),
        ("a flag", "\u{1F1E9}\u{1F1EA}", "", None),
        ("a joiner", "\u{1F469}\u{200D}\u{1F4BB}", "", Some(true)),
        ("a skin tone", "\u{1F44D}\u{1F3FD}", "", Some(true)),
        ("a text sign as emoji", "\u{2764}\u{FE0F}", "", Some(true)),
        ("a text sign", "\u{2764}", "", Some(false)),
        // A rotation is left to the shader, which the font's flags must say.
        (
            "a rotated face",
            "\u{1F600}",
            "transform: rotate(30deg)",
            Some(true),
        ),
    ];
    // The background is the root's: the helper below colours the body's, which has no height
    // here and, beside a root's background, does not paint the whole picture.
    let mut page = String::from(
        "<!DOCTYPE html><meta charset=\"utf-8\"><style>html { background: white; } body { margin: 0; \
         color: black; font-size: 96px; } div { position: absolute; width: 160px; height: 160px; \
         line-height: 160px; text-align: center; white-space: nowrap; }</style>",
    );
    for (index, (_, text, style, _)) in signs.iter().enumerate() {
        let (column, row) = (index as u32 % 3, index as u32 / 3);
        page.push_str(&format!(
            "<div style=\"left: {}px; top: {}px; {style}\">{text}</div>",
            column * BOX,
            row * BOX
        ));
    }
    // No `#` in the page: it would end the address.
    let url = Url::parse(&format!("data:text/html;charset=utf-8,{page}")).expect("a data address");

    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url)
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    let screenshot = Rc::new(RefCell::new(None));
    let result = screenshot.clone();
    webview.take_screenshot(None, move |image| *result.borrow_mut() = Some(image));
    servo_test.spin(|| screenshot.borrow().is_none());
    let image = screenshot
        .take()
        .expect("spun until there is one")
        .expect("No screenshot");
    image
        .save(Path::new(env!("CARGO_TARGET_TMPDIR")).join("emoji-colour.png"))
        .expect("the picture should be written");

    let mut wrong = Vec::new();
    for (index, (what, _, _, coloured)) in signs.iter().enumerate() {
        let (column, row) = (index as u32 % 3, index as u32 / 3);
        let count = (0..BOX * BOX)
            .filter(|pixel| {
                let [red, green, blue, _] = image
                    .get_pixel(column * BOX + pixel % BOX, row * BOX + pixel / BOX)
                    .0;
                red.max(green).max(blue) - red.min(green).min(blue) > 80
            })
            .count();
        println!("{what}: {count} coloured pixels");
        if coloured.is_some_and(|coloured| coloured != (count > COLOURED)) {
            wrong.push(format!("{what}: {count} coloured pixels"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}
