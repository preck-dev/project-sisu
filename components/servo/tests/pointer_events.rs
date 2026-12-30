/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A page's menu button: `pointer-events` with a value of SVG on an HTML element, where it means
//! `auto`, and a `click` that says which pointer made it (issue #2377).
//! <https://svgwg.org/svg2-draft/interact.html#PointerEventsProperty>
//! <https://w3c.github.io/pointerevents/#the-click-auxclick-and-contextmenu-events>

use std::rc::Rc;
use std::time::Duration;

use servo::{
    InputEvent, JSValue, MouseButton, MouseMoveEvent, TouchEvent, TouchEventType, TouchId,
    TouchPointerType, WebViewBuilder, WebViewPoint,
};
use url::Url;
use webrender_api::units::DevicePoint;

use crate::common::{
    ServoTest, WebViewDelegateImpl, click_at_point, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready, wait_for_webview_scene_to_be_up_to_date,
};

/// The `click` of a tap names the finger, not the mouse whose events stand in for it.
#[test]
fn test_click_of_a_tap_names_the_finger() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let page = "data:text/html,<!DOCTYPE html><style>\
                body { margin: 0 } button { display: block; width: 200px; height: 100px }\
                </style><button>Menu</button><script>\
                let down; const button = document.querySelector('button'); \
                button.onpointerdown = e => { down = e.pointerId }; \
                button.onclick = e => { document.title = \
                    [e.constructor.name, e.pointerType, e.pointerId === down, e.isPrimary].join(' ') }\
                </script>";
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(page).unwrap())
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);

    // Below the time limit of the test runner, so that a wait that fails says so.
    servo_test.set_deadline(Duration::from_secs(10));
    for event_type in [TouchEventType::Down, TouchEventType::Up] {
        webview.notify_input_event(InputEvent::Touch(TouchEvent::new(
            event_type,
            TouchId(1),
            WebViewPoint::Device(DevicePoint::new(100., 50.)),
            TouchPointerType::Touch,
        )));
    }
    // Either kind of event ends the wait, so that the assertion says which one came.
    servo_test.spin(|| {
        webview.page_title().is_none_or(|title| {
            !title.starts_with("PointerEvent") && !title.starts_with("MouseEvent")
        })
    });
    assert_eq!(
        webview.page_title().as_deref(),
        Some("PointerEvent touch true false")
    );
}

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

/// A menu that the mouse opens by hovering, and whose click handler leaves the mouse alone: the
/// handler closes the menu for every other click. It needs the `pointerType` of the click.
#[test]
fn test_click_of_the_mouse_is_a_pointer_event() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let page = "data:text/html,<!DOCTYPE html><style>\
                body { margin: 0 } button { display: block; width: 200px; height: 100px }\
                </style><button>Menu</button><p style='margin:0;height:100px'>Outside</p><script>\
                const button = document.querySelector('button'); \
                document.querySelector('p').onmousemove = () => { document.title = 'outside' }; \
                let open = false; const seen = []; \
                button.onpointerenter = () => { open = true }; \
                for (const type of ['click', 'auxclick', 'dblclick']) button.addEventListener(type, e => { \
                    seen.push([type, e.constructor.name, e.pointerType, e.pointerId, e.button, e.detail, e.isTrusted].join(' ')); \
                    if (type == 'click' %26%26 e.pointerType != 'mouse') open = !open; \
                    document.title = String(seen.length) })\
                </script>";
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(page).unwrap())
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);

    // The pointer comes from elsewhere on the page: the very first move onto a page has no
    // `pointerenter`.
    webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(
        DevicePoint::new(100., 150.).into(),
    )));
    servo_test.spin(|| webview.page_title().as_deref() != Some("outside"));

    let point = DevicePoint::new(100., 50.);
    click_at_point(&webview, point, MouseButton::Primary);
    click_at_point(&webview, point, MouseButton::Primary);
    click_at_point(&webview, point, MouseButton::Auxiliary);
    servo_test.spin(|| webview.page_title().as_deref() != Some("4"));

    assert_eq!(
        evaluate_javascript(&servo_test, webview.clone(), "[open, ...seen].join()"),
        Ok(JSValue::String(
            "true,\
             click PointerEvent mouse 0 0 1 true,\
             click PointerEvent mouse 0 0 2 true,\
             dblclick MouseEvent   0 2 true,\
             auxclick PointerEvent mouse 0 1 1 true"
                .into()
        ))
    );
}
