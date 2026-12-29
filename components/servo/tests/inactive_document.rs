// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A document that is not fully active keeps its old layout. Queries must not answer with
//! the nodes that this layout names, and default actions must cope with getting no answer.

use std::rc::Rc;

use dpi::PhysicalSize;
use servo::{
    InputEvent, JSValue, Key, KeyState, KeyboardEvent, NamedKey, Preferences, WebViewBuilder,
};
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};

/// Ask `query` about the document of an `<iframe>`, after the frame has navigated away.
/// `parent_style` is the style of the element around the paragraph. With `collect_parent`,
/// the paragraph leaves that element, which is then removed and collected. An element with
/// a scroll box cannot be collected here, because the old document keeps it.
fn answer_of_old_document(parent_style: &str, collect_parent: bool, query: &str) -> JSValue {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_testutils_enabled = true;
        builder.preferences(preferences)
    });
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate)
        .url(Url::parse("data:text/html,<iframe></iframe>").unwrap())
        .build();
    let run =
        |script: &str| evaluate_javascript(&servo_test, webview.clone(), script).expect(script);
    let wait = |condition: &str| {
        while run(condition) != JSValue::Boolean(true) {
            servo_test.servo().spin_event_loop();
        }
    };

    wait("document.querySelector('iframe').contentDocument.body !== null");
    run(&format!(
        "const frame = document.querySelector('iframe'); \
         window.old = frame.contentDocument; \
         old.body.style.margin = '0'; \
         old.body.innerHTML = '<div style=\"{parent_style}; width: 50px; height: 50px\">\
             <p style=\"margin: 0\">text</p></div>'; \
         window.child = old.querySelector('p'); \
         child.offsetParent; \
         old.elementFromPoint(10, 10); \
         window.loaded = false; \
         frame.onload = () => window.loaded = true; \
         frame.src = 'data:text/html,second';"
    ));
    wait("window.loaded");
    if collect_parent {
        // The parent is removed before the child leaves it. A change to a parent that is still
        // in the document marks it for restyling, and a document that is no longer restyled
        // may then keep it.
        run("(() => { \
               const parent = old.body.firstChild; \
               window.ref = new WeakRef(parent); \
               parent.remove(); \
               old.body.append(child); \
             })()");
        wait("TestUtils.gc(), window.ref.deref() === undefined");
    }
    run(query)
}

#[test]
fn element_from_point_of_an_old_document() {
    let answer = answer_of_old_document(
        "position: relative",
        true,
        "String(old.elementFromPoint(10, 10))",
    );
    assert_ne!(
        answer,
        JSValue::String("[object HTMLParagraphElement]".into())
    );
}

#[test]
fn elements_from_point_of_an_old_document() {
    let answer = answer_of_old_document(
        "position: relative",
        true,
        "String(old.elementsFromPoint(10, 10))",
    );
    // The root element ends every answer. It does not come from layout.
    assert_eq!(answer, JSValue::String("[object HTMLHtmlElement]".into()));
}

#[test]
fn offset_parent_in_an_old_document() {
    let answer = answer_of_old_document("position: relative", false, "child.offsetParent === null");
    assert_eq!(answer, JSValue::Boolean(true));
}

#[test]
fn scroll_parent_in_an_old_document() {
    let answer = answer_of_old_document("overflow: auto", false, "child.scrollParent() === null");
    assert_eq!(answer, JSValue::Boolean(true));
}

/// Press an arrow key in an `<iframe>` whose `keydown` listener runs `handler`.
fn arrow_key_in_a_frame(handler: &str) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.preferences(preferences)
    });
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse("data:text/html,<!DOCTYPE html><iframe></iframe>").unwrap())
        .build();
    webview.show();
    webview.resize(PhysicalSize::new(500, 500));
    servo_test.spin(|| !delegate.new_frame_ready.get());
    let run =
        |script: &str| evaluate_javascript(&servo_test, webview.clone(), script).expect(script);
    let wait = |condition: &str| {
        while run(condition) != JSValue::Boolean(true) {
            servo_test.servo().spin_event_loop();
        }
    };
    wait("document.querySelector('iframe').contentDocument.body !== null");
    run(&format!(
        "window.pressed = 0; \
         const frame = document.querySelector('iframe'); \
         const inner = frame.contentDocument; \
         inner.body.innerHTML = '<div tabindex=0 id=t>text</div>'; \
         inner.addEventListener('keydown', () => {{ window.pressed++; {handler} }}); \
         inner.getElementById('t').offsetParent; \
         inner.getElementById('t').focus(); \
         window.drawn = false; \
         requestAnimationFrame(() => requestAnimationFrame(() => window.drawn = true));"
    ));
    wait("window.drawn");
    webview.notify_input_event(InputEvent::Keyboard(KeyboardEvent::from_state_and_key(
        KeyState::Down,
        Key::Named(NamedKey::ArrowDown),
    )));
    wait("window.pressed === 1");
    assert_eq!(run("1 + 1"), JSValue::Number(2.));
}

#[test]
fn arrow_key_whose_handler_keeps_the_frame() {
    arrow_key_in_a_frame("");
}

#[test]
fn arrow_key_whose_handler_removes_the_frame() {
    arrow_key_in_a_frame("frame.remove();");
}
