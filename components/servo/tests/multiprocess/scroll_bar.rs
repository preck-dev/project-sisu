// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page's scroll bar is drawn and dragged in the first process, while the script of a
//! content process is busy (issue #2854).

use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::ensure;
use dpi::PhysicalSize;
use servo::{
    DeviceIntRect, InputEvent, MouseButton, MouseButtonAction, MouseButtonEvent, MouseMoveEvent,
    Preferences, WebView, WebViewBuilder,
};
use servo_config::opts;
use url::Url;
use webrender_api::units::DevicePoint;

use crate::common::{ServoTest, WebViewDelegateImpl};
use crate::{spin_for_at_most, wait_for_title};

tests![test_the_scroll_bar_is_dragged_while_a_content_process_is_busy];

fn test_the_scroll_bar_is_dragged_while_a_content_process_is_busy() {
    if let Err(error) = drag_while_busy() {
        panic!("{error}");
    }
}

/// Whether the thumb's colour is there in time.
fn shows(servo_test: &ServoTest, x: u32, y: u32, grey: u8) -> bool {
    !spin_for_at_most(servo_test, Duration::from_secs(8), || {
        servo_test
            .rendering_context
            .read_to_image(DeviceIntRect::from_size((500, 500).into()))
            .is_none_or(|image| image.get_pixel(x, y).0[0].abs_diff(grey) > 3)
    })
}

fn drag_while_busy() -> anyhow::Result<()> {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.gfx_scroll_bars_enabled = true;
        builder.opts(opts).preferences(preferences)
    });
    let url = "data:text/html,<!DOCTYPE html><title>here</title>\
        <body style='margin:0;height:2000px;background:white'>";
    let webview: WebView =
        WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .url(Url::parse(url)?)
            .delegate(Rc::new(WebViewDelegateImpl::default()))
            .build();
    webview.show();
    webview.resize(PhysicalSize::new(500, 500));
    ensure!(wait_for_title(&servo_test, &webview, "here"), "no page");
    ensure!(shows(&servo_test, 495, 60, 0x76), "no bar");

    webview.evaluate_javascript(
        "{ const end = Date.now() + 12000; while (Date.now() < end) {} }",
        |_| {},
    );
    spin_for_at_most(&servo_test, Duration::from_millis(100), || true);
    let busy_since = Instant::now();
    let button = |action, y| {
        webview.notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(
            action,
            MouseButton::Primary,
            DevicePoint::new(495., y).into(),
        )));
    };
    button(MouseButtonAction::Down, 60.);
    webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(
        DevicePoint::new(495., 360.).into(),
    )));
    ensure!(shows(&servo_test, 490, 400, 0x5e), "the drag moved nothing");
    button(MouseButtonAction::Up, 360.);
    ensure!(
        busy_since.elapsed() < Duration::from_secs(10),
        "the script was waited for"
    );
    Ok(())
}
