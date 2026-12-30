/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! `pointer-events` with a value of SVG on an HTML element, where it means `auto` (issue #2377).
//! <https://svgwg.org/svg2-draft/interact.html#PointerEventsProperty>

use std::rc::Rc;

use servo::{JSValue, MouseButton, WebViewBuilder};
use url::Url;
use webrender_api::units::DevicePoint;

use crate::common::{
    ServoTest, WebViewDelegateImpl, click_at_point, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};

/// A header that lets the pointer through, and gives it back to the box with the menu button.
#[test]
fn test_pointer_events_all_gives_clicks_back_under_none() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let page = "data:text/html,<!DOCTYPE html><style>\
                body { margin: 0 } \
                header { pointer-events: none } \
                div { pointer-events: all } \
                button { display: block; width: 200px; height: 100px }\
                </style><header><div><button onclick=\"document.title += 'open'\">Menu\
                </button></div></header>";
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(page).unwrap())
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    let evaluate = |script: &str| evaluate_javascript(&servo_test, webview.clone(), script);

    // Every value of SVG is taken, not dropped.
    assert_eq!(
        evaluate(
            "['visiblePainted', 'visibleFill', 'visibleStroke', 'visible', 'painted', 'fill', \
             'stroke', 'all'].filter(v => !CSS.supports('pointer-events', v)).join()"
        ),
        Ok(JSValue::String(String::new()))
    );
    assert_eq!(
        evaluate("getComputedStyle(document.querySelector('button')).pointerEvents"),
        Ok(JSValue::String("all".into()))
    );

    click_at_point(&webview, DevicePoint::new(100., 50.), MouseButton::Primary);
    servo_test.spin(|| webview.page_title().as_deref() != Some("open"));
}
