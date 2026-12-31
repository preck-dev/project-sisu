// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! With content processes too, a wheel moves a page at once beside a `wheel` listener, and waits
//! for script over it (issue #2467): what a place blocks comes to `Paint` in the display list of
//! the content process.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use servo::{
    DeviceIntRect, InputEvent, InputEventId, InputEventResult, JSValue, Preferences, WebView,
    WebViewBuilder, WebViewDelegate, WheelDelta, WheelEvent, WheelMode,
};
use servo_config::opts;
use url::Url;
use webrender_api::units::DevicePoint;

use crate::common::{ServoTest, evaluate_javascript, wait_for_webview_scene_to_be_up_to_date};
use crate::{page_limit, spin_for_at_most, wait_for_title};

tests![test_wheel_beside_and_over_a_listener_in_several_processes];

#[derive(Default)]
struct Delegate {
    answered: RefCell<Vec<InputEventId>>,
}

impl WebViewDelegate for Delegate {
    fn notify_new_frame_ready(&self, webview: WebView) {
        webview.paint();
    }

    fn notify_input_event_handled(
        &self,
        _webview: WebView,
        event: InputEventId,
        _result: InputEventResult,
    ) {
        self.answered.borrow_mut().push(event);
    }
}

/// A page whose top is red, with an element in its corner that prevents the wheel.
const PAGE: &str = "<!DOCTYPE html><title>loading</title>\
    <body style='margin:0;height:3000px' onload=\"document.title = 'loaded'\">\
    <div style='height:299px;background:red'></div>\
    <div id=corner style='position:fixed;top:0;left:0;width:100px;height:100px'></div>\
    <script>corner.addEventListener('wheel', e => e.preventDefault())</script>";

fn test_wheel_beside_and_over_a_listener_in_several_processes() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        let mut preferences = Preferences::default();
        // No test reaches it: what moves here does not move because script took too long.
        preferences.input_event_script_wait_ms = 600_000;
        builder.opts(opts).preferences(preferences)
    });
    let delegate = Rc::new(Delegate::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(&format!("data:text/html,{PAGE}")).expect("an address"))
        .build();
    assert!(wait_for_title(&servo_test, &webview, "loaded"));
    wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);

    let shows_the_top = || {
        servo_test
            .rendering_context
            .read_to_image(DeviceIntRect::from_size((500, 500).into()))
            .is_some_and(|image| {
                let pixel = image.get_pixel(250, 150).0;
                pixel[0] > 200 && pixel[1] < 80
            })
    };
    let send_wheel = |x: f32, y: f32| {
        let delta = WheelDelta {
            x: 0.,
            y: -200.,
            z: 0.,
            mode: WheelMode::DeltaPixel,
        };
        webview.notify_input_event(InputEvent::Wheel(WheelEvent::new(
            delta,
            DevicePoint::new(x, y).into(),
            Default::default(),
        )))
    };
    let limit = page_limit(Duration::from_secs(20));
    assert!(shows_the_top(), "the page is not at its top");

    webview.evaluate_javascript(
        "{ const end = Date.now() + 5000; while (Date.now() < end) {} }",
        |_| {},
    );
    let free = send_wheel(250., 250.);
    assert!(
        !spin_for_at_most(&servo_test, limit, shows_the_top),
        "the page did not move"
    );
    assert!(
        !delegate.answered.borrow().contains(&free),
        "the picture waited for the script"
    );
    assert!(
        !spin_for_at_most(&servo_test, limit, || !delegate
            .answered
            .borrow()
            .contains(&free)),
        "the wheel got no answer"
    );

    wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);
    let before = evaluate_javascript(&servo_test, webview.clone(), "scrollY");
    let held = send_wheel(50., 50.);
    assert!(
        !spin_for_at_most(&servo_test, limit, || !delegate
            .answered
            .borrow()
            .contains(&held)),
        "the wheel over the listener got no answer"
    );
    spin_for_at_most(&servo_test, Duration::from_millis(500), || true);
    let after = evaluate_javascript(&servo_test, webview.clone(), "scrollY");
    assert!(
        matches!(before, Ok(JSValue::Number(y)) if y > 0.),
        "{before:?}"
    );
    assert!(
        before == after,
        "the page moved under the listener: {after:?}"
    );
}
