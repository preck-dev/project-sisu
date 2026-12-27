// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What follows when the graphics device is lost (#1416): a new one is taken and the window
//! shows the same picture. After too many losses the embedder is told, and the screenshots
//! that wait end with an error.

mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use image::RgbaImage;
use paint_api::rendering_context::{RenderingContext, SoftwareRenderingContext};
use servo::{
    Preferences, ScreenshotCaptureError, ServoDelegate, ServoError, WebView, WebViewBuilder,
};
use url::Url;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};

const WITHIN: Duration = Duration::from_secs(30);

/// Text, an image, a canvas, a scrolled box and an embedded page, in the upper 300 pixels.
const PAGE: &str = "data:text/html,<body style='margin:0'>\
    <p style='margin:0;font-size:30px'>Text that stays</p>\
    <img width=50 height=50 src=\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' \
    width='50' height='50'><rect width='50' height='50' fill='blue'/></svg>\">\
    <canvas id=c width=50 height=50></canvas>\
    <div id=s style='width:100px;height:60px;overflow:scroll'>\
    <div style='height:60px;background:red'></div>\
    <div style='height:200px;background:lime'></div></div>\
    <iframe width=200 height=80 srcdoc='<body style=background:yellow>inside'></iframe>\
    <script>let g = c.getContext('2d'); g.fillStyle = 'purple'; g.fillRect(0, 0, 50, 50);\
    s.scrollTop = 30;</script>";

#[derive(Default)]
struct Told(Cell<usize>);

impl ServoDelegate for Told {
    fn notify_error(&self, error: ServoError) {
        if matches!(error, ServoError::DrawingStopped) {
            self.0.set(self.0.get() + 1);
        }
    }
}

type Screenshot = Result<RgbaImage, ScreenshotCaptureError>;

fn take(webview: &WebView) -> Rc<RefCell<Option<Screenshot>>> {
    let result = Rc::new(RefCell::new(None));
    let callback_result = result.clone();
    webview.take_screenshot(None, move |screenshot| {
        *callback_result.borrow_mut() = Some(screenshot);
    });
    result
}

fn wait(servo_test: &ServoTest, result: Rc<RefCell<Option<Screenshot>>>) -> Screenshot {
    let asked = Instant::now();
    servo_test.spin(|| result.borrow().is_none() && asked.elapsed() < WITHIN);
    result.take().expect("no answer to a screenshot")
}

fn show(
    servo_test: &ServoTest,
    context: &Rc<SoftwareRenderingContext>,
) -> (WebView, Rc<WebViewDelegateImpl>) {
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(PAGE).unwrap())
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(servo_test, &webview, &delegate);
    (webview, delegate)
}

fn context() -> Rc<SoftwareRenderingContext> {
    Rc::new(
        SoftwareRenderingContext::new(PhysicalSize::new(500, 500)).expect("a rendering context"),
    )
}

/// Takes the device away. On Windows ANGLE loses the context itself, so that it is noticed
/// as a driver's loss is; elsewhere the context only claims to be lost.
fn take_away(context: &SoftwareRenderingContext) {
    if cfg!(windows) {
        assert!(context.lose_by_driver_for_testing());
    } else {
        context.lose_for_testing();
    }
}

/// Takes the device away and lets the painter notice it.
fn lose(context: &SoftwareRenderingContext, webview: &WebView) {
    take_away(context);
    webview.paint();
}

#[test]
fn test_a_lost_graphics_device_is_replaced() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        // Every new canvas asks for a new image key.
        preferences.image_key_batch_size = 1;
        builder.preferences(preferences)
    });
    let told = Rc::new(Told::default());
    servo_test.servo().set_delegate(told.clone());
    // Two windows, with contexts of their own.
    let (first_context, second_context) = (context(), context());
    let (first, _first_delegate) = show(&servo_test, &first_context);
    let (second, _second_delegate) = show(&servo_test, &second_context);
    let first_before = wait(&servo_test, take(&first)).expect("a picture");
    let second_before = wait(&servo_test, take(&second)).expect("a picture");

    // The other window's context is current when the old WebRender is taken down.
    take_away(&first_context);
    let waiting = take(&first);
    assert!(second_context.make_current().is_ok());
    first.paint();
    let first_after = wait(&servo_test, waiting).expect("a picture from the new device");
    assert!(!first_context.is_device_lost());
    assert!(first_after == first_before, "the picture changed");
    let second_after = wait(&servo_test, take(&second)).expect("a picture");
    assert!(second_after == second_before, "the other window changed");

    // A canvas that is made now gets a key that no image of the page has.
    evaluate_javascript(
        &servo_test,
        first.clone(),
        "for (let i = 0; i < 8; i++) { \
           let n = document.createElement('canvas'); n.width = n.height = 20; \
           n.style = 'position:absolute;top:400px;left:' + 30 * i + 'px'; \
           document.body.append(n); \
           let g = n.getContext('2d'); g.fillStyle = 'aqua'; g.fillRect(0, 0, 20, 20); }",
    )
    .expect("the script");
    let with_more = wait(&servo_test, take(&first)).expect("a picture");
    assert_eq!(with_more.get_pixel(10, 410).0, [0, 255, 255, 255]);
    for (x, y, pixel) in first_before.enumerate_pixels().filter(|(_, y, _)| *y < 300) {
        assert_eq!(with_more.get_pixel(x, y), pixel, "at {x}, {y}");
    }
    assert_eq!(told.0.get(), 0);

    // Losses that keep coming end the drawing: five more are answered, the seventh is not.
    for _ in 0..5 {
        lose(&first_context, &first);
        wait(&servo_test, take(&first)).expect("a picture from the new device");
    }
    assert_eq!(told.0.get(), 0);
    lose(&first_context, &first);
    let lost = Instant::now();
    servo_test.spin(|| told.0.get() == 0 && lost.elapsed() < WITHIN);
    assert_eq!(told.0.get(), 1, "the embedder was not told");
    assert_eq!(
        wait(&servo_test, take(&first)),
        Err(ScreenshotCaptureError::DrawingStopped)
    );
}
