/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! `aspect-ratio` works with the preferences as they are. Web platform tests turn the
//! experimental features on, so they do not show what a page gets without them.
//! <https://drafts.csswg.org/css-sizing-4/#aspect-ratio>
use std::rc::Rc;

use servo::{JSValue, WebViewBuilder};
use url::Url;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};

/// A picture that fills its box: nothing in the flow gives the box a height.
const PAGE: &str = "data:text/html,<!DOCTYPE html>\
<div id=box style='position: relative; width: 150px; aspect-ratio: 1 / 1'>\
<div style='position: absolute; inset: 0'></div></div>";

#[test]
fn test_a_box_takes_its_height_from_its_aspect_ratio() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(PAGE).unwrap())
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    assert_eq!(
        evaluate_javascript(
            &servo_test,
            webview.clone(),
            "String(document.getElementById('box').offsetHeight)"
        ),
        Ok(JSValue::String("150".into()))
    );
}
