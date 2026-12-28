// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A new name in `animation-name` starts, also after a name whose animation goes on, and an
//! animation which has ended does not start again while its name stays (issue #2208).
//! <https://drafts.csswg.org/css-animations/#animation-name>

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use servo::{JSValue, Preferences, WebView, WebViewBuilder};
use url::Url;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};

tests![
    test_a_new_second_name_starts_and_the_replaced_one_is_canceled,
    test_a_name_added_after_a_running_one_starts,
    test_an_ended_animation_after_a_running_one_stays_ended,
    test_an_ended_animation_before_a_running_one_stays_ended,
    test_an_ended_animation_alone_stays_ended,
    test_an_animation_finished_by_script_stays_finished,
];

/// An element, a `::before` and an `::after`. The animation `a` moves their width by 1000px a
/// second, so that one which started again would be narrower. `b` makes them 100px high, `c`
/// gives them a margin of 7px. The class `paused` pauses the animations.
const PAGE: &str = "<style>\
  @keyframes a { from { width: 0px } to { width: 1000000px } }\
  @keyframes b { from { height: 100px } to { height: 100px } }\
  @keyframes c { from { margin-left: 7px } to { margin-left: 7px } }\
  %23e, %23b::before, %23f::after { content: ''; display: block; height: 20px }\
  %23e.a, %23b.a::before, %23f.a::after { animation: a 1000s linear }\
  %23e.ab, %23b.ab::before, %23f.ab::after { animation: a 1000s linear, b 1000s linear }\
  %23e.ac, %23b.ac::before, %23f.ac::after { animation: a 1000s linear, c 1000s linear }\
  %23e.a-short, %23b.a-short::before, %23f.a-short::after {\
    animation: a 1000s linear, b 0.3s linear }\
  %23e.short-a, %23b.short-a::before, %23f.short-a::after {\
    animation: b 0.3s linear, a 1000s linear }\
  %23e.short, %23b.short::before, %23f.short::after { animation: b 0.3s linear }\
  %23e.a-thrice, %23b.a-thrice::before, %23f.a-thrice::after {\
    animation: a 1000s linear, b 1000s linear 3 }\
  %23e.paused, %23b.paused::before, %23f.paused::after { animation-play-state: paused }\
</style><script>\
  window.events = [];\
  for (const type of ['animationstart', 'animationend', 'animationcancel'])\
    addEventListener(type, e =>\
      events.push(type.slice(9) + ' ' + e.target.id + e.pseudoElement + ' ' + e.animationName));\
</script><div id=e class=CLASS></div><div id=b class=CLASS></div><div id=f class=CLASS></div>";

/// Width, height and left margin of the three boxes, as script sees them.
const BOXES: &str = "[[e], [b, '::before'], [f, '::after']].map(([element, pseudo]) => {\
  const style = getComputedStyle(element, pseudo);\
  return [style.width, style.height, style.marginLeft].map(parseFloat);\
})";

struct Page {
    servo_test: ServoTest,
    webview: WebView,
}

impl Page {
    /// Shows the page with the three boxes in the class `class`.
    fn new(class: &str) -> Page {
        // For `document.getAnimations()`.
        let servo_test = ServoTest::new_with_builder(|builder| {
            builder.preferences(Preferences {
                dom_web_animations_enabled: true,
                ..Preferences::default()
            })
        });
        // Before the test runner's limit, so that a wait that hangs says what it waits for.
        servo_test.set_deadline(Duration::from_secs(15));
        let delegate = Rc::new(WebViewDelegateImpl::default());
        let content = PAGE.replace("CLASS", class);
        let url = format!("data:text/html,<!DOCTYPE html>{content}");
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

    /// Waits until the script answers `true`.
    fn wait_for(&self, condition: &str) {
        let events = RefCell::new(String::new());
        self.servo_test.spin_for(
            || format!("{condition}, with the events: {}", events.borrow()),
            || {
                let answer = self.run(&format!("return ({condition}) || events.join(', ')"));
                let waiting = answer != "true";
                *events.borrow_mut() = answer;
                waiting
            },
        );
    }

    /// Lets the page render twice, so that events that are due have been sent.
    fn render_twice(&self) {
        self.run(
            "window.done = false;\
            requestAnimationFrame(() => requestAnimationFrame(() => window.done = true))",
        );
        self.wait_for("window.done");
    }

    /// Changes the class of the three boxes to `ac` and answers whether, right after, `a` has
    /// gone on from where it was, `c` applies and `b` does not.
    fn change_to_a_and_c(&self) {
        self.wait_for(&format!("{BOXES}.every(([width]) => width > 500)"));
        let boxes = self.run(&format!(
            "const before = {BOXES};\
            for (const element of [e, b, f]) element.className = 'ac';\
            const after = {BOXES};\
            return after.every(([width, height, margin], i) =>\
              width >= before[i][0] && height === 20 && margin === 7)\
              || JSON.stringify([before, after])"
        ));
        assert_eq!(boxes, "true");
    }

    /// The heights of the three boxes, which `b` makes 100px.
    fn heights(&self) -> String {
        self.run(&format!("return {BOXES}.map(([width, height]) => height)"))
    }

    /// Adds a style sheet, then pauses the animations and lets them go on, and checks that
    /// none of this brings `b` back.
    fn restyle_without_b(&self) {
        self.render_twice();
        let events = self.run("return events.sort().join(', ')");
        for change in [
            "document.head.appendChild(document.createElement('style')).textContent = \
             '#e, #b::before, #f::after { color: green }'",
            "for (const element of [e, b, f]) element.classList.add('paused')",
            "for (const element of [e, b, f]) element.classList.remove('paused')",
        ] {
            self.run(change);
            assert_eq!(self.heights(), "20,20,20", "{change}");
            self.render_twice();
            self.render_twice();
            assert_eq!(
                self.run("return events.sort().join(', ')"),
                events,
                "{change}"
            );
        }
    }

    /// Every event so far, in order of its text.
    fn events(&self, count: usize) -> String {
        self.wait_for(&format!("events.length >= {count}"));
        self.render_twice();
        self.render_twice();
        self.run("return events.sort().join(', ')")
    }
}

fn test_a_new_second_name_starts_and_the_replaced_one_is_canceled() {
    let page = Page::new("ab");
    page.wait_for("events.length >= 6");
    page.change_to_a_and_c();
    assert_eq!(
        page.events(12),
        "cancel b::before b, cancel e b, cancel f::after b, \
         start b::before a, start b::before b, start b::before c, \
         start e a, start e b, start e c, \
         start f::after a, start f::after b, start f::after c"
    );
}

fn test_a_name_added_after_a_running_one_starts() {
    let page = Page::new("a");
    page.wait_for("events.length >= 3");
    page.change_to_a_and_c();
    assert_eq!(
        page.events(6),
        "start b::before a, start b::before c, start e a, start e c, \
         start f::after a, start f::after c"
    );
}

/// Lets `b` of the class `class` end and restyles the boxes. Then takes the names away and gives
/// them back, which does start `b` again.
fn check_that_an_ended_animation_stays_ended(class: &str) {
    let page = Page::new(class);
    page.wait_for("events.filter(e => e.startsWith('end ')).length === 3");
    page.restyle_without_b();

    page.run("for (const element of [e, b, f]) element.className = ''");
    page.render_twice();
    page.run(&format!(
        "for (const element of [e, b, f]) element.className = '{class}'"
    ));
    page.wait_for("events.filter(e => e.startsWith('start ') && e.endsWith(' b')).length === 6");
}

fn test_an_ended_animation_after_a_running_one_stays_ended() {
    check_that_an_ended_animation_stays_ended("a-short");
}

fn test_an_ended_animation_before_a_running_one_stays_ended() {
    check_that_an_ended_animation_stays_ended("short-a");
}

fn test_an_ended_animation_alone_stays_ended() {
    check_that_an_ended_animation_stays_ended("short");
}

fn test_an_animation_finished_by_script_stays_finished() {
    let page = Page::new("a-thrice");
    page.wait_for("events.length >= 6");
    page.run(
        "document.getAnimations().filter(x => x.animationName === 'b').forEach(x => x.finish())",
    );
    assert_eq!(page.heights(), "20,20,20");
    page.restyle_without_b();
}
