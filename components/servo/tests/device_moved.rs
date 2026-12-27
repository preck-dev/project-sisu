// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What follows when the window goes to another graphics adapter (#1763): the pages' context
//! is renewed and the page is drawn as before. Only Windows names adapters.

#![cfg(windows)]

mod common;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use embedder_traits::RefreshDriver;
use image::RgbaImage;
use paint_api::rendering_context::{RenderingContext, SoftwareRenderingContext};
use servo::{Preferences, WebView, WebViewBuilder};
use url::Url;

use crate::common::{
    ServoTest, WebViewDelegateImpl, show_webview_and_wait_for_rendering_to_be_ready,
};

const PAGE: &str = "data:text/html,<body style='margin:0;background:lime'>\
    <p style='font-size:30px'>Text that stays</p>";

/// Pictures at once: nothing here waits for a screen.
struct AtOnce;

impl RefreshDriver for AtOnce {
    fn observe_next_frame(&self, start_frame: Box<dyn Fn() + Send + 'static>) {
        start_frame();
    }
}

fn picture(servo_test: &ServoTest, webview: &WebView) -> RgbaImage {
    let result = Rc::new(RefCell::new(None));
    let callback_result = result.clone();
    webview.take_screenshot(None, move |screenshot| {
        *callback_result.borrow_mut() = Some(screenshot);
    });
    let asked = Instant::now();
    servo_test.spin(|| result.borrow().is_none() && asked.elapsed() < Duration::from_secs(30));
    result
        .take()
        .expect("no answer to a screenshot")
        .expect("a picture")
}

#[test]
fn test_the_pages_follow_the_window_to_another_adapter() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.preferences(preferences)
    });
    let context = Rc::new(
        SoftwareRenderingContext::new_on_system_adapter(
            PhysicalSize::new(200, 200),
            false,
            Rc::new(AtOnce),
        )
        .expect("a rendering context"),
    );
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(PAGE).unwrap())
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    let before = picture(&servo_test, &webview);

    // No adapter has this name, so the same one is taken again: a new context all the same.
    let old_gl = context.gleam_gl_api();
    SoftwareRenderingContext::draw_beside(Some((u32::MAX, -1)));
    assert!(context.adapter_changed());
    let asked = Instant::now();
    servo_test.spin(|| context.adapter_changed() && asked.elapsed() < Duration::from_secs(30));
    assert!(!context.adapter_changed(), "the context was not renewed");
    assert!(!Rc::ptr_eq(&old_gl, &context.gleam_gl_api()));
    assert_eq!(picture(&servo_test, &webview), before);
}
