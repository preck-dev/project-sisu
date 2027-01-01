// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The decoded pixels of the pictures of a hidden `WebView` are given back. A script that reads
//! them gets what it got before, and the page is shown with them again.

use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use servo::{
    DecodedRasterImage, ImageCodec, ImageFrame, ImageMetadata, JSValue, PixelFormat, Preferences,
    WebViewBuilder,
};
use url::Url;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};

/// Every picture is 256 pixels wide and high, in columns of one pixel, red and blue in turn. A
/// stand-in of it has neither color.
struct Stripes(Arc<AtomicUsize>);

impl ImageCodec for Stripes {
    fn decode_image(&self, _: &[u8]) -> Option<DecodedRasterImage> {
        self.0.fetch_add(1, Ordering::SeqCst);
        let bytes: Vec<u8> = (0..256 * 256)
            .flat_map(|pixel| {
                if pixel % 2 == 0 {
                    [255, 0, 0, 255]
                } else {
                    [0, 0, 255, 255]
                }
            })
            .collect();
        Some(DecodedRasterImage {
            metadata: ImageMetadata {
                width: 256,
                height: 256,
            },
            format: PixelFormat::RGBA8,
            frames: vec![ImageFrame {
                delay: None,
                byte_range: 0..bytes.len(),
                width: 256,
                height: 256,
            }],
            bytes,
            is_opaque: true,
            loop_count: None,
        })
    }
}

const PAGE: &str = "data:text/html,<!DOCTYPE html><style>body { margin: 0 }</style>\
    <img src=\"data:image/png;base64,iVBORw0KGgo=\">";

/// In a function of its own: it is run more than once in the same page.
const READ: &str = "(() => { const image = document.querySelector('img'); \
    const context = document.createElement('canvas').getContext('2d'); \
    context.drawImage(image, 0, 0); \
    return `${image.complete} ${image.naturalWidth} ${context.getImageData(0, 0, 1, 1).data}`; })()";

#[test]
fn test_pictures_of_a_hidden_webview_are_given_back() {
    let decodes = Arc::new(AtomicUsize::new(0));
    let codec = Arc::new(Stripes(decodes.clone()));
    let mut preferences = Preferences::default();
    preferences.network_proxy_mode = "none".into();
    preferences.image_hidden_release_delay_ms = 0;
    let servo_test = ServoTest::new_with_builder(|builder| {
        builder.image_decoder(codec).preferences(preferences)
    });
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(PAGE).unwrap())
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    let read = || evaluate_javascript(&servo_test, webview.clone(), READ);
    let expected = Ok(JSValue::String("true 256 255,0,0,255".into()));
    assert_eq!(read(), expected);
    assert_eq!(decodes.load(Ordering::SeqCst), 1);

    webview.hide();
    // A read only decodes again once the pixels were given back.
    let deadline = Instant::now() + Duration::from_secs(30);
    while decodes.load(Ordering::SeqCst) == 1 {
        assert!(Instant::now() < deadline, "the pixels were not given back");
        let pause = Instant::now() + Duration::from_millis(100);
        servo_test.spin(move || Instant::now() < pause);
        assert_eq!(read(), expected);
    }

    webview.show();
    let screenshot = Rc::new(std::cell::RefCell::new(None));
    let callback_screenshot = screenshot.clone();
    webview.take_screenshot(None, move |result| {
        *callback_screenshot.borrow_mut() = Some(result);
    });
    servo_test.spin(|| screenshot.borrow().is_none());
    let screenshot = screenshot
        .take()
        .expect("Waited for it")
        .expect("A screenshot");
    assert_eq!(screenshot.get_pixel(0, 0).0, [255, 0, 0, 255]);
    assert_eq!(screenshot.get_pixel(1, 0).0, [0, 0, 255, 255]);
}
