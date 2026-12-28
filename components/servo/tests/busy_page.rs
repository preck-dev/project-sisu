/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A page with many short tasks that wait is still drawn, and input goes before them
//! (issue #2246).

mod common;

use std::rc::Rc;

use servo::{InputEvent, JSValue, Key, KeyState, KeyboardEvent, WebViewBuilder};
use url::Url;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};

/// 200 tasks of 10 ms are queued at once: two seconds of work in one go. The page notes the
/// longest time between two pictures, how many tasks had run when the key arrived, and whether
/// each task and its microtask ran in turn.
const PAGE: &str = "data:text/html,<!DOCTYPE html><body><p id=p>0</p><script>\
    const COUNT = 200;\
    let done = 0, frames = 0, longest = 0, keyAt = -1, inOrder = true, microtasks = 0, last;\
    const channel = new MessageChannel();\
    channel.port1.onmessage = (event) => {\
        inOrder = inOrder && event.data === done && microtasks === done;\
        const end = performance.now() + 10;\
        while (performance.now() < end) {}\
        document.getElementById('p').textContent = ++done;\
        queueMicrotask(() => microtasks++);\
    };\
    function frame() {\
        const now = performance.now();\
        if (done < COUNT) {\
            if (done > 0) frames++;\
            longest = Math.max(longest, now - last);\
            last = now;\
            requestAnimationFrame(frame);\
        } else {\
            longest = Math.max(longest, now - last);\
        }\
    }\
    onkeydown = () => keyAt = done;\
    function start() {\
        last = performance.now();\
        for (let i = 0; i < COUNT; i++) channel.port2.postMessage(i);\
        requestAnimationFrame(frame);\
        console.log('started');\
    }\
    </script>";

#[test]
fn waiting_tasks_do_not_hold_back_the_picture_or_the_input() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(PAGE).unwrap())
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    // The script runs before the tasks that it queues, so this does not wait for them.
    evaluate_javascript(&servo_test, webview.clone(), "setTimeout(start, 0)").unwrap();
    servo_test.spin(|| {
        !delegate
            .console_messages
            .borrow()
            .iter()
            .any(|(_, message)| message == "started")
    });
    webview.notify_input_event(InputEvent::Keyboard(KeyboardEvent::from_state_and_key(
        KeyState::Down,
        Key::Character("a".into()),
    )));

    let number = |script: &str| match evaluate_javascript(&servo_test, webview.clone(), script) {
        Ok(JSValue::Number(number)) => number,
        other => panic!("{script}: {other:?}"),
    };
    // Each question is answered between two tasks.
    servo_test.spin(|| number("done") < 200.);

    let (frames, longest, key_at) = (number("frames"), number("longest"), number("keyAt"));
    assert!(frames >= 5., "{frames} pictures while the tasks ran");
    // About 100 ms and a task; the rest is room for a busy machine.
    assert!(longest < 600., "{longest} ms without a picture");
    // The key was sent when the first tasks ran; behind all of them it would be 200.
    assert!(
        (0. ..100.).contains(&key_at),
        "the key arrived after {key_at} tasks"
    );
    assert_eq!(number("Number(inOrder && microtasks === done)"), 1.);
}
