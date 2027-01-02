// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Text that is filled with its background: `background-clip: text` and
//! `-webkit-text-fill-color` (issue #2756).
//! <https://drafts.csswg.org/css-backgrounds-4/#background-clip>

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use euclid::Scale;
use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use image::RgbaImage;
use net::test_util::{make_body, make_server};
use servo::WebViewBuilder;

use crate::common::{ServoTest, WebViewDelegateImpl};
use crate::{BUSY_MACHINE_LIMIT, spin_for_at_most};

tests![test_a_background_is_cut_to_the_text];

/// The glyph `X` of Ahem is a square of the size of the font, and a space draws nothing. Every
/// box is 200 by 50 pixels for each line, on yellow, with lime behind the text. The yellow of
/// `<body>` is the canvas background, which `background-clip` must leave whole.
const PAGE: &str = "<!DOCTYPE html><title>loading</title><style>\
    @font-face { font-family: ahem; src: url(/ahem.ttf) } \
    body { margin: 0; background: yellow; background-clip: text } \
    div { position: absolute; left: 0; width: 200px; height: 50px; \
    font: 50px/50px ahem; white-space: pre; \
    background: linear-gradient(lime, lime); -webkit-background-clip: text; \
    -webkit-text-fill-color: transparent }</style>\
    <div style='top: 0'>X X</div>\
    <div style='top: 60px; height: 100px'>X\n  X</div>\
    <div style='top: 170px; text-decoration: underline transparent 10px; \
    text-underline-offset: 0'>X   </div>\
    <div style='top: 240px; height: 100px; text-shadow: 100px 50px rgba(0, 0, 0, 0.5)'>X</div>\
    <div id=scroller style='top: 350px; overflow: hidden'>X\n  X</div>\
    <div style='top: 410px; background: linear-gradient(lime, lime) text, \
    linear-gradient(blue, blue) border-box'>X X</div>\
    <div style='top: 470px; height: 30px; font-size: 30px; line-height: 30px; \
    background: lime; background-clip: text'><span style='position: relative'>X</span> \
    <span style='display: inline-block'>X</span></div>\
    <script>document.fonts.ready.then(() => { \
    document.getElementById('scroller').scrollTop = 50; \
    requestAnimationFrame(() => requestAnimationFrame(() => document.title = 'done')); });\
    </script>";

const YELLOW: [u8; 3] = [255, 255, 0];
const LIME: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];

/// What is at some points of the page, and why.
const POINTS: &[(u32, u32, [u8; 3], &str)] = &[
    (25, 25, LIME, "the background fills the first glyph"),
    (
        125,
        25,
        LIME,
        "the background fills the glyph after the space",
    ),
    (75, 25, YELLOW, "nothing is painted between the glyphs"),
    (180, 25, YELLOW, "nothing is painted after the text"),
    (25, 85, LIME, "the first of two lines"),
    (125, 135, LIME, "the second of two lines"),
    (25, 135, YELLOW, "nothing before the second line's glyph"),
    (25, 195, LIME, "an underlined glyph"),
    (25, 265, LIME, "a glyph with a shadow"),
    (
        125,
        315,
        [127, 127, 0],
        "the shadow, which is no part of the mask",
    ),
    (75, 315, YELLOW, "beside the shadow"),
    (125, 375, LIME, "the line that was scrolled into view"),
    (25, 375, YELLOW, "the line that was scrolled away"),
    (25, 435, LIME, "the layer that is cut to the text"),
    (75, 435, BLUE, "the layer below it that is not"),
    (180, 435, BLUE, "the layer that is not cut, after the text"),
    (15, 485, LIME, "a positioned descendant"),
    (75, 485, LIME, "an atomic inline descendant"),
    (45, 485, YELLOW, "between the descendants"),
];

/// The points whose colour is not the one that they are to have.
fn wrong_points(picture: &RgbaImage) -> Vec<String> {
    let mut wrong: Vec<String> = POINTS
        .iter()
        .filter_map(|(x, y, color, what)| {
            let pixel = picture.get_pixel(*x, *y).0;
            (0..3)
                .any(|channel| pixel[channel].abs_diff(color[channel]) > 3)
                .then(|| format!("{what}: {:?} at {x}, {y}, not {color:?}", &pixel[..3]))
        })
        .collect();
    // The underline goes on under the spaces, where there is no glyph.
    if !(170..240).any(|y| picture.get_pixel(125, y).0[..3] == LIME) {
        wrong.push("the background does not fill the underline".into());
    }
    wrong
}

fn test_a_background_is_cut_to_the_text() {
    let font = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/wpt/tests/fonts/Ahem.ttf"),
    )
    .expect("The font should be read");
    let servo_test = ServoTest::new();
    let (_server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let (kind, body) = match request.uri().path() {
                "/ahem.ttf" => ("font/ttf", font.clone()),
                _ => ("text/html", PAGE.as_bytes().to_vec()),
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(kind));
            *response.body_mut() = make_body(body);
        },
    );
    servo_test.set_deadline(Duration::from_secs(60));
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .hidpi_scale_factor(Scale::new(1.))
        .url(url.url().into_url())
        .build();
    webview.show();
    spin_for_at_most(&servo_test, BUSY_MACHINE_LIMIT, || {
        webview.page_title().as_deref() != Some("done")
    });
    assert_eq!(webview.page_title().as_deref(), Some("done"));

    let mut wrong = Vec::new();
    for _ in 0..20 {
        let result = Rc::new(RefCell::new(None));
        let taken = result.clone();
        webview.take_screenshot(None, move |screenshot| {
            *taken.borrow_mut() = Some(screenshot);
        });
        spin_for_at_most(&servo_test, Duration::from_secs(5), || {
            result.borrow().is_none()
        });
        let picture = result
            .take()
            .expect("A picture should come")
            .expect("Should get a picture of the page");
        wrong = wrong_points(&picture);
        if wrong.is_empty() {
            break;
        }
        spin_for_at_most(&servo_test, Duration::from_millis(100), || true);
    }
    assert_eq!(wrong, Vec::<String>::new());
}
