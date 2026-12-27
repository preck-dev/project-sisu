// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! An animated `background-position` draws frames only where a layer with an image uses the
//! values that change (issue #1925).

use std::rc::Rc;
use std::time::Duration;

use servo::WebViewBuilder;
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl};
use crate::{comes_true, spin_for_at_most};

tests![
    test_background_position_that_a_layer_uses_draws_frames,
    test_background_position_that_no_layer_uses_draws_no_frames,
];

/// The frames of two seconds of a page with one image layer, whose position goes from `from` to
/// `to` and back. The position has two values, so the second belongs to no layer.
fn frames_of_moving_background(from: &str, to: &str) -> usize {
    let url = Url::parse(&format!(
        "data:text/html,<!DOCTYPE html><style>\
         @keyframes move {{ from {{ background-position: {from} }} \
         to {{ background-position: {to} }} }}\
         div {{ width: 200px; height: 100px; \
         background-image: linear-gradient(to right, black, white); \
         background-size: 50% 100%; background-repeat: no-repeat; \
         animation: move 1s linear infinite alternate }}</style><div></div>"
    ))
    .expect("The URL of the page should be valid");
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url)
        .build();
    assert!(comes_true(
        &servo_test,
        &webview,
        "document.readyState == 'complete' && performance.now() > 500"
    ));

    let before = delegate.new_frames.get();
    spin_for_at_most(&servo_test, Duration::from_secs(2), || true);
    delegate.new_frames.get() - before
}

fn test_background_position_that_a_layer_uses_draws_frames() {
    let frames = frames_of_moving_background("0% 0px, 0px 0px", "100% 0px, 0px 0px");
    assert!(frames >= 10, "{frames} new frames in two seconds");
}

fn test_background_position_that_no_layer_uses_draws_no_frames() {
    let frames = frames_of_moving_background("0px 0px, 100% 0px", "0px 0px, 0% 0px");
    // A frame of the page's load may come late.
    assert!(frames <= 3, "{frames} new frames in two seconds");
}
