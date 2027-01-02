// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! When `requestIdleCallback` runs nothing (issue #2760, `docs/design/idle-and-touch.md`):
//! while somebody scrolls, in a hidden tab more than once in 10 s, and in a page that is left.

use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::header::{CONTENT_TYPE, HeaderValue};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{
    DeviceVector2D, InputEvent, JSValue, Key, KeyState, KeyboardEvent, NamedKey, Scroll,
    TouchEvent, TouchEventType, TouchId, TouchPointerType, WebView, WebViewBuilder, WebViewPoint,
    WebViewVector, WheelDelta, WheelEvent, WheelMode,
};
use url::Url;
use webrender_api::units::DevicePoint;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready, wait_for_webview_scene_to_be_up_to_date,
};

struct Page {
    servo_test: ServoTest,
    webview: WebView,
}

impl Page {
    fn open(url: &str) -> Self {
        Self::open_in(ServoTest::new(), url)
    }

    fn open_in(servo_test: ServoTest, url: &str) -> Self {
        let delegate = Rc::new(WebViewDelegateImpl::default());
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(Url::parse(url).unwrap())
            .build();
        show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
        wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);
        Self {
            servo_test,
            webview,
        }
    }

    fn run(&self, script: &str) -> JSValue {
        evaluate_javascript(&self.servo_test, self.webview.clone(), script).expect(script)
    }

    fn number(&self, script: &str) -> f64 {
        match self.run(script) {
            JSValue::Number(number) => number,
            value => panic!("{script}: {value:?}"),
        }
    }

    fn wait_for(&self, condition: &str) {
        let start = Instant::now();
        while self.run(condition) != JSValue::Boolean(true) {
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "waited for {condition}"
            );
            self.spin_for(Duration::from_millis(5));
        }
    }

    fn spin_for(&self, time: Duration) {
        let until = Instant::now() + time;
        self.servo_test.spin(|| Instant::now() < until);
    }
}

/// `input` scrolls, and `target` hears of it as `event`. A callback that the listener asks for
/// runs no sooner than 200 ms after the input was sent.
fn assert_no_idle_time_after(
    body: &str,
    prepare: &str,
    (target, event): (&str, &str),
    input: impl FnOnce(&WebView),
) {
    let page = Page::open(&format!("data:text/html,<!DOCTYPE html>{body}"));
    page.run(&format!(
        "{prepare}; window.ran = 0; \
         {target}.addEventListener('{event}', \
             () => requestIdleCallback(() => ran = Date.now()), {{once: true}}); 0"
    ));
    wait_for_webview_scene_to_be_up_to_date(&page.servo_test, &page.webview);

    let sent = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as f64;
    input(&page.webview);
    page.wait_for("ran > 0");
    let after = page.number("ran") - sent;
    assert!(after >= 190., "the callback ran {after} ms after {event}");
}

fn point() -> DevicePoint {
    DevicePoint::new(100., 100.)
}

#[test]
fn no_callback_starts_just_after_a_wheel_event() {
    // Nothing to scroll: only the event itself tells of it.
    assert_no_idle_time_after("<p>text</p>", "0", ("window", "wheel"), |webview| {
        let delta = WheelDelta {
            x: 0.,
            y: -200.,
            z: 0.,
            mode: WheelMode::DeltaPixel,
        };
        webview.notify_input_event(InputEvent::Wheel(WheelEvent::new(
            delta,
            point().into(),
            Default::default(),
        )));
    });
}

#[test]
fn no_callback_starts_just_after_a_finger_moves() {
    assert_no_idle_time_after("<p>text</p>", "0", ("window", "touchmove"), |webview| {
        for (event_type, y) in [(TouchEventType::Down, 200.), (TouchEventType::Move, 100.)] {
            webview.notify_input_event(InputEvent::Touch(TouchEvent::new(
                event_type,
                TouchId(1),
                WebViewPoint::Device(DevicePoint::new(100., y)),
                TouchPointerType::Touch,
            )));
        }
    });
}

#[test]
fn no_callback_starts_just_after_a_scroll_of_the_compositor() {
    // No input event, only the new position.
    assert_no_idle_time_after(
        "<body style=\"height: 3000px\">",
        "0",
        ("window", "scroll"),
        |webview| {
            webview.notify_scroll_event(
                Scroll::Delta(WebViewVector::Device(DeviceVector2D::new(0., 40.))),
                WebViewPoint::Device(point()),
            );
        },
    );
}

#[test]
fn no_callback_starts_just_after_a_key_scrolls_a_box() {
    // A box, not the page: the compositor scrolls and reports this one too.
    assert_no_idle_time_after(
        "<div id=box tabindex=0 style=\"height: 200px; overflow: auto\">\
         <div style=\"height: 2000px\"></div></div>",
        "box.focus()",
        ("box", "scroll"),
        |webview| {
            webview.notify_input_event(InputEvent::Keyboard(KeyboardEvent::from_state_and_key(
                KeyState::Down,
                Key::Named(NamedKey::ArrowDown),
            )));
        },
    );
}

#[test]
fn a_hidden_page_has_one_idle_period_in_ten_seconds() {
    let page = Page::open("data:text/html,<!DOCTYPE html>page");
    page.webview.hide();
    page.wait_for("document.hidden");
    // Each callback is longer than the longest period.
    page.run(
        "window.ran = 0; \
         for (let i = 0; i < 5; i++) requestIdleCallback(() => { \
             const end = Date.now() + 60; while (Date.now() < end) {} ran++; }); 0",
    );
    page.wait_for("ran > 0");
    page.spin_for(Duration::from_millis(1500));
    assert_eq!(page.number("ran"), 1.);

    page.webview.show();
    page.wait_for("ran === 5");
}

#[test]
fn a_page_that_is_left_has_no_callbacks_until_it_is_shown_again() {
    // The engine first: it starts the runtime that the server then uses, and starts it only once.
    let servo_test = ServoTest::new();
    let (_server, url) = make_server(
        |_: HyperRequest<Incoming>, response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(b"<!DOCTYPE html>page".to_vec());
        },
    );
    let url = url.url().into_url();
    let page = Page::open_in(servo_test, url.join("page").unwrap().as_str());
    // One callback waits at all times, with a timeout that would end while the page is left.
    page.run(
        "window.ran = []; \
         (function tick() { ran.push(Date.now()); requestIdleCallback(tick, {timeout: 100}); })(); 0",
    );
    page.wait_for("ran.length > 2");

    page.webview.load(url.join("next").unwrap());
    page.wait_for("location.pathname === '/next' && document.readyState === 'complete'");
    let left = page.number("Date.now()");
    page.spin_for(Duration::from_millis(1000));
    let back = page.number("Date.now()");

    page.webview.go_back(1);
    page.wait_for("location.pathname === '/page'");
    page.wait_for(&format!("ran.some(time => time > {back})"));
    assert_eq!(
        page.number(&format!(
            "ran.filter(time => time > {left} && time < {back}).length"
        )),
        0.
    );
}
