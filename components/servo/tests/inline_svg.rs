/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Tests for what an inline SVG shows from one frame to the next.
use std::cell::RefCell;
use std::io::Cursor;
use std::rc::Rc;
use std::time::{Duration, Instant};

use embedder_traits::WebResourceResponse;
use image::{ImageFormat, Rgba, RgbaImage};
use servo::{DeviceIntRect, WebResourceLoad, WebView, WebViewBuilder, WebViewDelegate};
use url::Url;
use webrender_api::units::{DeviceIntPoint, DeviceIntSize};

use crate::common::{ServoTest, evaluate_javascript};

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// Keeps the color of one pixel of the SVG in each frame: 50 pixels from the left and from the top.
#[derive(Default)]
struct FrameColors(RefCell<Vec<[u8; 4]>>);

impl WebViewDelegate for FrameColors {
    fn notify_new_frame_ready(&self, webview: WebView) {
        webview.paint();
        let size = webview.rendering_context().size();
        let pixel = DeviceIntRect::from_origin_and_size(
            // `read_to_image` counts from the bottom, as OpenGL does.
            DeviceIntPoint::new(50, size.height as i32 - 50),
            DeviceIntSize::new(1, 1),
        );
        let image = webview
            .rendering_context()
            .read_to_image(pixel)
            .expect("Should be able to read image");
        self.0.borrow_mut().push(image.get_pixel(0, 0).0);
    }
}

/// Holds back an image from the network, so that a test decides when it comes.
#[derive(Default)]
struct LateImage {
    colors: FrameColors,
    load: RefCell<Option<WebResourceLoad>>,
}

impl WebViewDelegate for LateImage {
    fn notify_new_frame_ready(&self, webview: WebView) {
        self.colors.notify_new_frame_ready(webview);
    }

    fn load_web_resource(&self, _webview: WebView, load: WebResourceLoad) {
        if load.request().url.path() == "/late.png" {
            *self.load.borrow_mut() = Some(load);
        }
    }
}

/// Only the style of what a `<use>` shows changes, and not that of the SVG with the `<use>`.
#[test]
fn test_old_picture_stays_until_the_new_one_is_ready() {
    check_old_picture_stays(".mark { fill: red }", ADD_BLUE_RULE);
}

/// The SVG that uses the symbol inherits the color that changes, as with a dark theme.
#[test]
fn test_old_picture_stays_when_an_inherited_color_changes() {
    check_old_picture_stays(
        "html { color: red } .mark { fill: currentColor } .changed { color: blue }",
        CHANGE_CLASS,
    );
}

/// The style of what a `<use>` shows changes, and with it another one of the SVG that uses it.
#[test]
fn test_old_picture_stays_when_the_svg_is_styled_anew_with_its_symbol() {
    check_old_picture_stays(
        ".mark { fill: red } .changed svg { stroke-width: 2 }",
        &format!("{ADD_BLUE_RULE}; {CHANGE_CLASS}"),
    );
}

/// The symbol has an animation. The SVG that uses it has none, and layout does not look at it.
#[test]
fn test_animation_of_a_symbol_shows_where_it_is_used() {
    check_old_picture_stays(
        "@keyframes turn { to { fill: blue } } .mark { fill: red }",
        "document.styleSheets[0].insertRule(\
         '.mark { animation: turn 10ms step-end forwards }', document.styleSheets[0].cssRules.length)",
    );
}

/// The color of the symbol where it is written changes slowly, and to another one than what the
/// `<use>` shows gets. So that does not take the same way.
#[test]
fn test_transition_of_a_symbol_to_another_color_does_not_show_where_it_is_used() {
    check_old_picture_stays(
        "html { --color: red } .mark { fill: var(--color); transition: fill 1000s } \
         .changed { --color: blue } \
         svg[width='0'] { --color: black } .changed svg[width='0'] { --color: white }",
        CHANGE_CLASS,
    );
}

/// What is drawn above a `<foreignObject>` is a picture of its own. A change there keeps the old
/// one until the new one is ready, too.
#[test]
fn test_old_picture_above_a_foreign_object_stays_until_the_new_one_is_ready() {
    check_old_picture_stays_in(
        "<svg width='300' height='300'>\
           <foreignObject x='200' y='250' width='10' height='10'><div></div></foreignObject>\
           <rect class='mark' width='100' height='300'/>\
           <filter id='noise' x='0' y='0' width='1' height='1'>\
             <feTurbulence baseFrequency='0.05' numOctaves='10'/>\
           </filter>\
           <rect x='100' width='200' height='200' filter='url(%23noise)'/>\
         </svg>",
        ".mark { fill: red }",
        ADD_BLUE_RULE,
    );
}

/// Turns what has the class `mark` blue, after rules that make it red.
const ADD_BLUE_RULE: &str = "document.styleSheets[0].insertRule('.mark { fill: blue }', document.styleSheets[0].cssRules.length)";

const CHANGE_CLASS: &str = "document.documentElement.className = 'changed'";

/// With these styles, a symbol is shown in red, and the script turns it blue. The SVG that uses it
/// shows its old picture until the new one is ready, which takes many frames here because of the
/// noise, and never nothing.
fn check_old_picture_stays(styles: &str, script: &str) {
    check_old_picture_stays_in(
        "<svg width='0' height='0' style='position: absolute'><symbol id='mark'>\
           <rect class='mark' width='100' height='300'/>\
           <filter id='noise' x='0' y='0' width='1' height='1'>\
             <feTurbulence baseFrequency='0.05' numOctaves='10'/>\
           </filter>\
           <rect x='100' width='200' height='200' filter='url(%23noise)'/>\
         </symbol></svg>\
         <svg width='300' height='300'><use href='%23mark'/></svg>",
        styles,
        script,
    );
}

/// The same with `svgs` as the SVGs of the page, which draw in red at the place that is looked at.
fn check_old_picture_stays_in(svgs: &str, styles: &str, script: &str) {
    let servo_test = ServoTest::new();
    // The box that moves makes a new frame each time.
    let url = Url::parse(&format!(
        "data:text/html,<!DOCTYPE html>\
         <style>\
           body {{ margin: 0 }} {styles}\
           div {{ position: absolute; top: 400px; height: 10px; background: green }}\
         </style>\
         {svgs}\
         <div></div>\
         <script>\
           let frames = 0;\
           (function move() {{\
             document.querySelector('div').style.width = (++frames & 63) + 'px';\
             requestAnimationFrame(move);\
           }})();\
         </script>"
    ))
    .unwrap();
    let colors = Rc::new(FrameColors::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(colors.clone())
        .url(url)
        .build();
    servo_test.spin(|| colors.0.borrow().last() != Some(&RED));

    colors.0.borrow_mut().clear();
    let result = evaluate_javascript(&servo_test, webview.clone(), script);
    assert!(result.is_ok());
    let frames_before = colors.0.borrow().len();
    servo_test.spin(|| colors.0.borrow().last() != Some(&BLUE));

    let colors = colors.0.borrow();
    let (_, old_colors) = colors.split_last().unwrap();
    assert!(
        old_colors.iter().all(|color| *color == RED),
        "Only the old picture is there before the new one: {old_colors:?}"
    );
    assert!(
        old_colors.len() > frames_before + 2,
        "The new picture should take longer than a few frames"
    );
}

/// Only styles change, while the SVG waits for its background image. That image needs no new
/// layout, and nothing in the page changes once it is there. The SVG has to get its new picture all
/// the same. A reference test cannot show this: the change that ends it brings the picture as well.
#[test]
fn test_change_during_the_wait_for_an_image_shows_without_another_change() {
    let servo_test = ServoTest::new();
    let url = Url::parse(
        "data:text/html,<!DOCTYPE html>\
         <style>\
           body { margin: 0 } html { color: red } .changed { color: blue }\
           .mark { fill: currentColor }\
           .changed .icon { background-image: url(http://late.test/late.png) }\
         </style>\
         <svg width='0' height='0' style='position: absolute'><symbol id='mark'>\
           <rect class='mark' width='300' height='300'/>\
         </symbol></svg>\
         <svg class='icon' width='300' height='300'><use href='%23mark'/></svg>",
    )
    .unwrap();
    let delegate = Rc::new(LateImage::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url)
        .build();
    let last_color = || delegate.colors.0.borrow().last().copied();
    servo_test.spin(|| last_color() != Some(RED));

    let result = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "document.documentElement.className = 'changed'",
    );
    assert!(result.is_ok());
    servo_test.spin(|| delegate.load.borrow().is_none());
    // Time for the frames of the change itself.
    let start = Instant::now();
    servo_test.spin(|| start.elapsed() < Duration::from_millis(500));
    assert_eq!(
        last_color(),
        Some(RED),
        "The SVG should wait for its background image"
    );

    let mut png = Cursor::new(Vec::new());
    RgbaImage::from_pixel(1, 1, Rgba([0, 255, 0, 255]))
        .write_to(&mut png, ImageFormat::Png)
        .expect("Should be able to write the image");
    let load = delegate.load.borrow_mut().take().unwrap();
    let response = WebResourceResponse::new(load.request().url.clone().into_url());
    let mut load = load.intercept(response);
    load.send_body_data(png.into_inner());
    load.finish();

    let start = Instant::now();
    servo_test.spin(|| last_color() != Some(BLUE) && start.elapsed() < Duration::from_secs(15));
    assert_eq!(
        last_color(),
        Some(BLUE),
        "The new style should show once the background image is there"
    );
}
