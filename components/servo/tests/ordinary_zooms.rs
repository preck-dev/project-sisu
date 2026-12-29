/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Tests that what a page zooms with ordinary transforms is drawn.
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use image::RgbaImage;
use servo::{Preferences, WebView, WebViewBuilder};
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl};

/// What is drawn, each in a box of its own size.
const CONTENTS: &[(&str, &str)] = &[
    (
        "wavy line",
        "<span style='text-decoration: underline wavy red'>text</span>",
    ),
    (
        "dotted line",
        "<span style='text-decoration: underline dotted red'>text</span>",
    ),
    (
        "dashed line",
        "<span style='text-decoration: underline dashed red'>text</span>",
    ),
    ("text", "text"),
    (
        "text shadow",
        "<span style='text-shadow: 2px 2px 3px red'>text</span>",
    ),
    (
        "box shadow",
        "<div style='width: 50px; height: 20px; box-shadow: 2px 2px 5px red'></div>",
    ),
    (
        "inset shadow",
        "<div style='width: 50px; height: 20px; border-radius: 5px; \
         box-shadow: inset 2px 2px 5px red'></div>",
    ),
    (
        "blur",
        "<div style='width: 50px; height: 20px; background: red; filter: blur(3px)'></div>",
    ),
    (
        "drop shadow",
        "<div style='width: 50px; height: 20px; background: red; \
         filter: drop-shadow(2px 2px 3px blue)'></div>",
    ),
    (
        "opacity",
        "<div style='opacity: 0.5'>text<div style='width: 50px; height: 20px; \
         border-radius: 5px; box-shadow: 2px 2px 5px red'></div></div>",
    ),
    (
        "blend mode",
        "<div style='width: 50px; height: 20px; background: red; mix-blend-mode: multiply'></div>",
    ),
    (
        "backdrop filter",
        "<div style='width: 50px; height: 20px; backdrop-filter: blur(3px)'></div>",
    ),
    (
        "solid border",
        "<div style='width: 50px; height: 20px; border: 3px solid red; border-radius: 5px'></div>",
    ),
    (
        "dashed border",
        "<div style='width: 50px; height: 20px; border: 3px dashed red; border-radius: 5px'></div>",
    ),
    (
        "dotted border",
        "<div style='width: 50px; height: 20px; border: 3px dotted red'></div>",
    ),
    (
        "double border",
        "<div style='width: 50px; height: 20px; border: 6px double red; border-radius: 9px'></div>",
    ),
    (
        "picture",
        "<img width='50' height='20' src='data:image/svg+xml,<svg xmlns=\"http://www.w3.org/2000/svg\" \
         width=\"50\" height=\"20\"><rect width=\"50\" height=\"20\" fill=\"red\"/></svg>'>",
    ),
    (
        "gradients",
        "<div style='width: 50px; height: 20px; background: linear-gradient(red, blue)'></div>\
         <div style='width: 50px; height: 20px; background: radial-gradient(red, blue) 0 0 / 7px 7px'></div>\
         <div style='width: 50px; height: 20px; border-radius: 5px; background: conic-gradient(red, blue)'></div>",
    ),
    (
        "round clip",
        "<div style='width: 50px; height: 20px; overflow: hidden; border-radius: 5px'>\
         <div style='width: 90px; height: 90px; background: red'>text</div></div>",
    ),
    (
        "mask",
        "<div style='width: 50px; height: 20px; background: red; \
         mask-image: linear-gradient(black, transparent)'></div>",
    ),
    (
        "clip path",
        "<div style='width: 50px; height: 20px; background: red; clip-path: circle(30%)'></div>",
    ),
    (
        "scroller",
        "<div style='width: 50px; height: 20px; overflow: scroll'>\
         <div style='width: 90px; height: 90px; background: red'>text</div></div>",
    ),
];

fn url(body: &str) -> Url {
    let page = format!("<!DOCTYPE html><body style='margin: 0; font-size: 20px'>{body}");
    let page = page.replace('%', "%25").replace('#', "%23");
    Url::parse(&format!("data:text/html,{page}")).unwrap()
}

fn servo_test() -> ServoTest {
    ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.layout_css_backdrop_filter_enabled = true;
        builder.preferences(preferences)
    })
}

fn webview(servo_test: &ServoTest) -> WebView {
    // The delegate paints each new frame: a picture is only taken when the page is painted.
    WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(url("before"))
        .build()
}

fn picture(servo_test: &ServoTest, webview: &WebView, what: &str) -> RgbaImage {
    let picture = Rc::new(RefCell::new(None));
    let callback_picture = picture.clone();
    webview.take_screenshot(None, move |result| {
        *callback_picture.borrow_mut() = Some(result);
    });
    servo_test.spin_for(
        || format!("the picture of {what}"),
        || picture.borrow().is_none(),
    );
    let picture = picture.take().unwrap();
    picture.unwrap_or_else(|error| panic!("{what} is not painted: {error:?}"))
}

#[test]
fn test_ordinary_zooms_are_drawn() {
    let servo_test = servo_test();
    let webview = webview(&servo_test);
    for (name, content) in CONTENTS {
        // It has nothing behind it that it could change.
        if *name == "backdrop filter" {
            continue;
        }
        for scale in ["scale(1)", "scale(20)", "rotate(20deg) scale(4)"] {
            servo_test.set_deadline(Duration::from_secs(15));
            webview.load(url(&format!(
                "<div style='transform: {scale}; transform-origin: 0 0'>{content}</div>"
            )));
            let picture = picture(&servo_test, &webview, name);
            assert!(
                picture.pixels().any(|pixel| pixel.0 != [255; 4]),
                "nothing is drawn: {name}, {scale}"
            );
        }
    }
}
