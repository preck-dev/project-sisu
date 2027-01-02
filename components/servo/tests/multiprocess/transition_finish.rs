// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `finish()` and `cancel()` of a CSS transition send its events (issue #2780).
//! <https://drafts.csswg.org/css-transitions-2/#event-dispatch>

use std::rc::Rc;
use std::time::Duration;

use servo::{JSValue, PrefValue, WebView, WebViewBuilder};
use url::Url;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};

tests![
    test_finish_of_a_running_transition_sends_transitionend_once,
    test_finish_of_a_transition_in_its_delay_sends_start_and_end,
    test_finished_transitions_end_in_composite_order,
    test_finish_of_a_new_transition_sends_run_before_start,
    test_finish_of_a_new_transition_with_a_delay_sends_run_before_start,
    test_cancel_of_a_transition_sends_transitioncancel,
    test_cancel_right_after_finish_sends_transitioncancel_only,
];

/// `begin` makes an element with transitions of the given `transition` value and starts them.
/// `log` holds every event of a transition, `settle` two frames later sets `settled`.
const PAGE: &str = "<body><script>\
  window.log = [];\
  for (const type of ['transitionrun', 'transitionstart', 'transitionend', 'transitioncancel'])\
    addEventListener(type, e => log.push(`${type} ${e.propertyName}`));\
  window.begin = transition => {\
    window.x = document.body.appendChild(document.createElement('div'));\
    x.style.cssText = 'margin-left: 0px; opacity: 1';\
    x.offsetWidth;\
    x.style.transition = transition;\
    x.style.marginLeft = '10px';\
    x.style.opacity = '0.5';\
    window.animations = x.getAnimations();\
  };\
  window.settle = () => {\
    window.settled = false;\
    requestAnimationFrame(() => requestAnimationFrame(() => settled = true));\
  };\
</script>";

struct Page {
    servo_test: ServoTest,
    webview: WebView,
}

impl Page {
    fn new() -> Page {
        let servo_test = ServoTest::new();
        // For `getAnimations`.
        servo_test
            .servo()
            .set_preference("dom_web_animations_enabled", PrefValue::Bool(true));
        // Before the test runner's limit, so that a wait that hangs says what it waits for.
        servo_test.set_deadline(Duration::from_secs(20));
        let delegate = Rc::new(WebViewDelegateImpl::default());
        let url = format!("data:text/html,<!DOCTYPE html>{PAGE}");
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(Url::parse(&url).unwrap())
            .build();
        show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
        Page {
            servo_test,
            webview,
        }
    }

    fn run(&self, script: &str) -> String {
        let script = format!("String((() => {{ {script} }})())");
        match evaluate_javascript(&self.servo_test, self.webview.clone(), &script) {
            Ok(JSValue::String(value)) => value,
            other => panic!("{script}: {other:?}"),
        }
    }

    fn wait_for(&self, condition: &str) {
        self.servo_test.spin_for(
            || {
                format!(
                    "{condition}, the log: {}",
                    self.run("return log.join('; ')")
                )
            },
            || self.run(&format!("return {condition}")) != "true",
        );
    }

    /// The events so far and those of the next two frames, after which the log is emptied.
    fn take_log(&self, count: usize) -> String {
        self.wait_for(&format!("log.length >= {count}"));
        self.run("settle();");
        self.wait_for("settled");
        self.run("return log.splice(0).join(';')")
    }
}

fn test_finish_of_a_running_transition_sends_transitionend_once() {
    let page = Page::new();
    page.run("begin('margin-left 100s');");
    assert_eq!(
        page.take_log(2),
        "transitionrun margin-left;transitionstart margin-left"
    );
    // The event waits for the next frame, and comes after that of the object.
    assert_eq!(
        page.run(
            "x.addEventListener('transitionend', e => window.elapsed = e.elapsedTime);\
             animations[0].onfinish = () => log.push('finish');\
             animations[0].finish();\
             animations[0].finish();\
             return log.length;"
        ),
        "0"
    );
    assert_eq!(page.take_log(2), "finish;transitionend margin-left");
    assert_eq!(page.run("return elapsed"), "100");
    page.run("animations[0].finish();");
    assert_eq!(page.take_log(0), "");
}

fn test_finish_of_a_transition_in_its_delay_sends_start_and_end() {
    let page = Page::new();
    page.run("begin('margin-left 100s 100s');");
    assert_eq!(page.take_log(1), "transitionrun margin-left");
    page.run("animations[0].finish();");
    assert_eq!(
        page.take_log(2),
        "transitionstart margin-left;transitionend margin-left"
    );
}

fn test_finished_transitions_end_in_composite_order() {
    let page = Page::new();
    // Made by one change of style, so the property names order them, not the durations.
    page.run("begin('opacity 200s, margin-left 100s');");
    page.take_log(4);
    page.run("for (const animation of [...animations].reverse()) animation.finish();");
    assert_eq!(
        page.take_log(2),
        "transitionend margin-left;transitionend opacity"
    );
}

/// Made and finished in one script, so that `transitionrun` is still to be sent.
fn finish_at_once(transition: &str) {
    let page = Page::new();
    page.run(&format!("begin('{transition}'); animations[0].finish();"));
    assert_eq!(
        page.take_log(3),
        "transitionrun margin-left;transitionstart margin-left;transitionend margin-left"
    );
}

fn test_finish_of_a_new_transition_sends_run_before_start() {
    finish_at_once("margin-left 100s");
}

fn test_finish_of_a_new_transition_with_a_delay_sends_run_before_start() {
    finish_at_once("margin-left 100s 100s");
}

fn test_cancel_of_a_transition_sends_transitioncancel() {
    let page = Page::new();
    page.run("begin('margin-left 100s');");
    page.take_log(2);
    page.run("animations[0].cancel(); x.style.transition = 'none';");
    assert_eq!(page.take_log(1), "transitioncancel margin-left");
}

fn test_cancel_right_after_finish_sends_transitioncancel_only() {
    let page = Page::new();
    page.run("begin('margin-left 100s 100s');");
    page.take_log(1);
    page.run("animations[0].finish(); animations[0].cancel(); x.style.transition = 'none';");
    assert_eq!(page.take_log(1), "transitioncancel margin-left");
}
