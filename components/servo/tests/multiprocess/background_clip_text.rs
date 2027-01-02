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
use hyper::{Request as HyperRequest, Response as HyperResponse, StatusCode};
use image::RgbaImage;
use net::test_util::{make_body, make_server};
use servo::{WebViewBuilder, opts};

use crate::common::{ServoTest, WebViewDelegateImpl};
use crate::{BUSY_MACHINE_LIMIT, spin_for_at_most};

tests![
    test_a_background_is_cut_to_the_text_in_one_process,
    // The broker's gate reads the display list only here.
    test_a_background_is_cut_to_the_text_in_several_processes,
];

/// The glyph `X` of Ahem is a square of the size of the font, and a space draws nothing. Every
/// box is 200 by 50 pixels for each line, on yellow, with lime behind the text. The yellow of
/// `<body>` is the canvas background, which `background-clip` must leave whole.
///
/// The column on the right has descendants with a transform, and clips of their own or
/// around them. The last box of the page, `deep`, has a hundred boxes in it, each with a
/// background of lime clipped to the text in the innermost one, which has a background of blue. The text is
/// an `X`, 1,200 transparent glyphs and 4,000 empty boxes. The masks of all of them go through
/// more glyphs and boxes than one display list may, but through less without the glyphs, so
/// the blue is left out only if both are counted. What is painted
/// after it has no mask any more, so no other box may follow it.
const PAGE: &str = "<!DOCTYPE html><title>loading</title><style>\
    @font-face { font-family: ahem; src: url(/ahem.ttf) } \
    body { margin: 0; background: yellow; background-clip: text } \
    p { margin: 0; height: 50px; background: linear-gradient(lime, lime); \
    -webkit-background-clip: text } \
    .turned { display: block; width: 50px; transform: translate(100px, 0) } \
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
    <div style='left: 250px; top: 0'><span class=turned style='overflow: clip'>X</span></div>\
    <div style='left: 250px; top: 60px'>\
    <span class=turned style='overflow: hidden'>X</span></div>\
    <div style='left: 250px; top: 120px'>\
    <span class=turned style='clip-path: inset(0)'>X</span></div>\
    <div style='left: 250px; top: 180px'>\
    <span style='display: block; width: 100px; overflow: hidden'>\
    <span class=turned style='transform: translate(75px, 0)'>X</span></span></div>\
    <div style='left: 250px; top: 320px'></div>\
    <div style='left: 250px; top: 390px; overflow: hidden; background: none'>\
    <div style='top: 0'></div></div>\
    <div style='left: 250px; top: 450px; height: 30px; text-indent: -9999px'>X</div>\
    <div style='left: 450px; top: 0; width: 50px; background-image: url(/missing.png)'>X</div>\
    <div id=deep style='left: 250px; top: 250px'></div>\
    <script>let box = document.getElementById('deep'); \
    for (let i = 0; i < 100; i++) box = box.appendChild(document.createElement('p')); \
    box.style.backgroundImage = 'linear-gradient(blue, blue)'; \
    box.innerHTML = 'X<span style=\"font-size: 1px\">' + 'X'.repeat(1200) + '</span>' \
    + '<b style=\"display: inline-block\"></b>'.repeat(4000); \
    document.fonts.ready.then(() => { \
    document.getElementById('scroller').scrollTop = 50; \
    requestAnimationFrame(() => requestAnimationFrame(() => document.title = 'done')); });\
    </script>";

/// Pages without a canvas background, on which the box is the first thing that is painted. The
/// picture that WebRender keeps of the page is then cut itself, and must not be taken as opaque:
/// what is cut away has to show the white of the window, not black.
const FIRST_BOX_PAGE: &str = "<!DOCTYPE html><title>loading</title><style>\
    @font-face { font-family: ahem; src: url(/ahem.ttf) } \
    body { margin: 0 } \
    div { width: 400px; height: 200px; font: 50px/50px ahem; \
    -webkit-background-clip: text; -webkit-text-fill-color: transparent }</style>";
const FIRST_BOX_SCRIPT: &str = "<script>document.fonts.ready.then(() => \
    requestAnimationFrame(() => requestAnimationFrame(() => document.title = 'done')))</script>";

/// The box of each such page, and what is at its points.
const FIRST_BOXES: &[(&str, &[Point])] = &[
    (
        "<div style='background-image: linear-gradient(lime, lime)'>X</div>",
        &[
            (25, 25, LIME, "a gradient fills the glyph of the first box"),
            (300, 25, WHITE, "beside the glyph of a gradient"),
            (25, 150, WHITE, "below the glyph of a gradient"),
        ],
    ),
    (
        "<div style='background-color: lime'>X</div>",
        &[
            (25, 25, LIME, "a colour fills the glyph of the first box"),
            (300, 25, WHITE, "beside the glyph of a colour"),
            (25, 150, WHITE, "below the glyph of a colour"),
        ],
    ),
    (
        "<div style='background-image: linear-gradient(lime, lime)'></div>",
        &[(25, 25, WHITE, "a first box without text")],
    ),
];

const WHITE: [u8; 3] = [255, 255, 255];
const YELLOW: [u8; 3] = [255, 255, 0];
const LIME: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];

/// Where, which colour, and why.
type Point = (u32, u32, [u8; 3], &'static str);

/// What is at some points of the page.
const POINTS: &[Point] = &[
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
    (375, 25, LIME, "a moved descendant with `overflow: clip`"),
    (275, 25, YELLOW, "where it was moved from"),
    (375, 85, LIME, "a moved descendant with `overflow: hidden`"),
    (275, 85, YELLOW, "where it was moved from"),
    (375, 145, LIME, "a moved descendant with `clip-path`"),
    (275, 145, YELLOW, "where it was moved from"),
    (335, 205, LIME, "a moved descendant inside a clip"),
    (365, 205, YELLOW, "the part of it that the clip cuts off"),
    (
        275,
        275,
        LIME,
        "the innermost of the boxes, whose mask is over the bound",
    ),
    (275, 345, YELLOW, "a box without text"),
    (
        275,
        415,
        YELLOW,
        "a box without text that fills a box that clips",
    ),
    (275, 465, YELLOW, "a box whose text is indented out of it"),
    (475, 25, YELLOW, "text whose background image is not there"),
];

/// The points whose colour is not the one that they are to have.
fn wrong_points(picture: &RgbaImage, points: &[Point]) -> Vec<String> {
    points
        .iter()
        .filter_map(|(x, y, color, what)| {
            let pixel = picture.get_pixel(*x, *y).0;
            (0..3)
                .any(|channel| pixel[channel].abs_diff(color[channel]) > 3)
                .then(|| format!("{what}: {:?} at {x}, {y}, not {color:?}", &pixel[..3]))
        })
        .collect()
}

/// What is wrong on the page at `url`. Pictures are taken until nothing is, or 20 times.
fn wrong_on_the_page(
    servo_test: &ServoTest,
    url: url::Url,
    check: impl Fn(&RgbaImage) -> Vec<String>,
) -> Vec<String> {
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .hidpi_scale_factor(Scale::new(1.))
        .url(url)
        .build();
    webview.show();
    spin_for_at_most(servo_test, BUSY_MACHINE_LIMIT, || {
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
        spin_for_at_most(servo_test, Duration::from_secs(5), || {
            result.borrow().is_none()
        });
        let picture = result
            .take()
            .expect("A picture should come")
            .expect("Should get a picture of the page");
        wrong = check(&picture);
        if wrong.is_empty() {
            break;
        }
        spin_for_at_most(servo_test, Duration::from_millis(100), || true);
    }
    wrong
}

fn test_a_background_is_cut_to_the_text_in_one_process() {
    a_background_is_cut_to_the_text(false);
}

fn test_a_background_is_cut_to_the_text_in_several_processes() {
    a_background_is_cut_to_the_text(true);
}

fn a_background_is_cut_to_the_text(multiprocess: bool) {
    let font = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/wpt/tests/fonts/Ahem.ttf"),
    )
    .expect("The font should be read");
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    let (_server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let (kind, body) = match request.uri().path() {
                "/ahem.ttf" => ("font/ttf", font.clone()),
                "/missing.png" => {
                    *response.status_mut() = StatusCode::NOT_FOUND;
                    ("text/plain", Vec::new())
                },
                path => {
                    let page = match path.strip_prefix("/first/") {
                        Some(index) => {
                            let (the_box, _) = FIRST_BOXES[index.parse::<usize>().unwrap()];
                            format!("{FIRST_BOX_PAGE}{the_box}{FIRST_BOX_SCRIPT}")
                        },
                        None => PAGE.to_string(),
                    };
                    ("text/html", page.into_bytes())
                },
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(kind));
            *response.body_mut() = make_body(body);
        },
    );
    servo_test.set_deadline(Duration::from_secs(60));
    let mut wrong = wrong_on_the_page(&servo_test, url.url().into_url(), |picture| {
        let mut wrong = wrong_points(picture, POINTS);
        // The underline goes on under the spaces, where there is no glyph.
        if !(170..240).any(|y| picture.get_pixel(125, y).0[..3] == LIME) {
            wrong.push("the background does not fill the underline".into());
        }
        wrong
    });
    for (index, (_, points)) in FIRST_BOXES.iter().enumerate() {
        let address = url
            .url()
            .join(&format!("/first/{index}"))
            .expect("An address");
        wrong.extend(wrong_on_the_page(
            &servo_test,
            address.into_url(),
            |picture| wrong_points(picture, points),
        ));
    }
    assert_eq!(wrong, Vec::<String>::new());
}
