// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Animations start from their beginning after `display: none`, also on `::before` and
//! `::after`, and of two names which change a property the later one wins (issue #2227).
//! <https://drafts.csswg.org/css-animations/#animation-name>

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use servo::{JSValue, WebView, WebViewBuilder};
use url::Url;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};

tests![
    test_animations_start_again_after_display_none_on_the_element,
    test_animations_start_again_after_display_none_on_the_element_without_rendering,
    test_animations_start_again_after_display_none_on_an_ancestor,
    test_animations_start_again_after_display_none_on_an_ancestor_without_rendering,
    test_animations_start_again_after_display_none_on_the_pseudo_element,
    test_animations_start_again_after_display_none_on_the_pseudo_element_without_rendering,
    test_nothing_starts_on_the_pseudo_elements_of_a_hidden_element,
    test_the_later_name_wins_also_after_a_change_of_the_list,
];

/// An element, a `::before` and an `::after`. The animation `a` moves their width by 1000px a
/// second from nothing, so that one which started again is narrower. `x` and `y` give a left
/// margin of 1px and 2px.
const PAGE: &str = "<style>\
  @keyframes a { from { width: 0px } to { width: 1000000px } }\
  @keyframes x { from { margin-left: 1px } to { margin-left: 1px } }\
  @keyframes y { from { margin-left: 2px } to { margin-left: 2px } }\
  %23e, %23b::before, %23f::after { content: ''; display: block; height: 20px }\
  %23e.a, %23b.a::before, %23f.a::after { animation: a 1000s linear }\
  %23wrap.gone, %23e.gone, %23b.gone, %23f.gone { display: none }\
  %23e.gone-pseudo, %23b.gone-pseudo::before, %23f.gone-pseudo::after { display: none }\
  %23e.x, %23b.x::before, %23f.x::after { animation: x 1000s }\
  %23e.yx, %23b.yx::before, %23f.yx::after { animation: y 1000s, x 1000s }\
  %23e.xy, %23b.xy::before, %23f.xy::after { animation: x 1000s, y 1000s }\
</style><script>\
  window.events = [];\
  for (const type of ['animationstart', 'animationcancel'])\
    addEventListener(type, e =>\
      events.push(type.slice(9) + ' ' + e.target.id + e.pseudoElement + ' ' + e.animationName));\
</script><div id=wrap>\
  <div id=e class=CLASS></div><div id=b class=CLASS></div><div id=f class=CLASS></div></div>";

/// Width and left margin of the three boxes, as script sees them.
const BOXES: &str = "[[e], [b, '::before'], [f, '::after']].map(([element, pseudo]) => {\
  const style = getComputedStyle(element, pseudo);\
  return [style.width, style.marginLeft].map(parseFloat);\
})";

const THREE: &str = "for (const element of [e, b, f])";

struct Page {
    servo_test: ServoTest,
    webview: WebView,
}

impl Page {
    /// Shows the page with the three boxes in the classes `class`.
    fn new(class: &str) -> Page {
        let servo_test = ServoTest::new();
        // Before the test runner's limit, so that a wait that hangs says what it waits for.
        servo_test.set_deadline(Duration::from_secs(15));
        let delegate = Rc::new(WebViewDelegateImpl::default());
        let content = PAGE.replace("CLASS", &format!("'{class}'"));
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

    /// Every event since the last call, in order of its text.
    fn events(&self, count: usize) -> String {
        self.wait_for(&format!("events.length >= {count}"));
        self.render_twice();
        self.render_twice();
        self.run("return events.splice(0).sort().join(', ')")
    }

    /// The left margins of the three boxes.
    fn margins(&self) -> String {
        self.run(&format!("return {BOXES}.map(([width, margin]) => margin)"))
    }
}

const STARTS: &str = "start b::before a, start e a, start f::after a";
const STARTS_AND_CANCELS: &str = "cancel b::before a, cancel e a, cancel f::after a, \
    start b::before a, start e a, start f::after a";

/// Runs `hide`, lets the page render or only asks for a style, then runs `show`. All three
/// animations must be canceled and start again from nothing.
fn check_that_animations_start_again(hide: &str, show: &str, render: bool) {
    let page = Page::new("a");
    assert_eq!(page.events(3), STARTS);
    page.wait_for(&format!("{BOXES}.every(([width]) => width > 2000)"));
    if render {
        page.run(hide);
        page.render_twice();
    }
    // Without rendering, the style is asked for between the two changes.
    let hide_now = if render {
        String::new()
    } else {
        format!("{hide}; getComputedStyle(e).display;")
    };
    let widths = page.run(&format!(
        "{hide_now} {show};\
        const widths = {BOXES}.map(([width]) => width);\
        return widths.every(width => width < 1000) || widths.join()"
    ));
    assert_eq!(widths, "true");
    assert_eq!(page.events(6), STARTS_AND_CANCELS);
    // And they run.
    page.wait_for(&format!("{BOXES}.every(([width]) => width > 1000)"));
}

fn check_the_element(render: bool) {
    check_that_animations_start_again(
        &format!("{THREE} element.classList.add('gone')"),
        &format!("{THREE} element.classList.remove('gone')"),
        render,
    );
}

fn check_an_ancestor(render: bool) {
    check_that_animations_start_again("wrap.className = 'gone'", "wrap.className = ''", render);
}

fn check_the_pseudo_element(render: bool) {
    // The element `e` has no pseudo-element, so it is hidden itself.
    check_that_animations_start_again(
        &format!("{THREE} element.classList.add('gone-pseudo')"),
        &format!("{THREE} element.classList.remove('gone-pseudo')"),
        render,
    );
}

// A process can have only one `ServoTest`, so each case is a test of its own.
fn test_animations_start_again_after_display_none_on_the_element() {
    check_the_element(true);
}

fn test_animations_start_again_after_display_none_on_the_element_without_rendering() {
    check_the_element(false);
}

fn test_animations_start_again_after_display_none_on_an_ancestor() {
    check_an_ancestor(true);
}

fn test_animations_start_again_after_display_none_on_an_ancestor_without_rendering() {
    check_an_ancestor(false);
}

fn test_animations_start_again_after_display_none_on_the_pseudo_element() {
    check_the_pseudo_element(true);
}

fn test_animations_start_again_after_display_none_on_the_pseudo_element_without_rendering() {
    check_the_pseudo_element(false);
}

fn test_nothing_starts_on_the_pseudo_elements_of_a_hidden_element() {
    let page = Page::new("gone a");
    page.render_twice();
    page.render_twice();
    // A change of the list while hidden starts nothing on the pseudo-elements.
    page.run(&format!("{THREE} element.className = 'gone x'"));
    page.render_twice();
    page.render_twice();
    let events = page.run("return events.filter(e => e.includes('::')).join(', ')");
    assert_eq!(events, "");
}

fn test_the_later_name_wins_also_after_a_change_of_the_list() {
    let page = Page::new("x");
    page.wait_for("events.length >= 3");
    assert_eq!(page.margins(), "1,1,1");
    for (class, margins) in [
        // A new name before a running one.
        ("yx", "1,1,1"),
        // Two running ones change places, and back.
        ("xy", "2,2,2"),
        ("yx", "1,1,1"),
    ] {
        page.run(&format!("{THREE} element.className = '{class}'"));
        assert_eq!(page.margins(), margins, "{class}");
        page.render_twice();
        assert_eq!(page.margins(), margins, "{class}, rendered");
    }
}
