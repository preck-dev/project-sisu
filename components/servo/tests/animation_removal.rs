/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! An animation or a transition that is taken away leaves nothing behind.
//! <https://drafts.csswg.org/css-animations/#animations>
mod common;

use std::cell::RefCell;
use std::rc::Rc;

use servo::{JSValue, PrefValue, WebView, WebViewBuilder};
use url::Url;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};

/// Three black boxes of 20px in a column: an element, a `::before` and an `::after`. With the
/// class `a` each is light grey because of an animation that does not end.
const PAGE: &str = "<style>\
  body { margin: 0; background: white }\
  @keyframes k { from { background-color: rgb(200, 200, 200) }\
                 to { background-color: rgb(220, 220, 220) } }\
  %23e, %23b::before, %23f::after { display: block; width: 20px; height: 20px; background: black }\
  %23b::before, %23f::after { content: '' }\
  %23e.a, %23b.a::before, %23f.a::after { animation: k 1000s infinite }\
  %23e.none, %23b.none::before, %23f.none::after { animation: none }\
  %23e.other, %23b.other::before, %23f.other::after { animation-name: no-such-keyframes }\
</style><div id=e class=a></div><div id=b class=a></div><div id=f class=a></div>";

/// The background colour of the three boxes, as script sees it.
const COLOURS: &str = "[[e], [b, '::before'], [f, '::after']]\
  .map(([element, pseudo]) => getComputedStyle(element, pseudo).backgroundColor).join('; ')";

const BLACK: &str = "rgb(0, 0, 0); rgb(0, 0, 0); rgb(0, 0, 0)";

struct Page {
    servo_test: ServoTest,
    webview: WebView,
}

impl Page {
    fn new(content: &str) -> Page {
        Page::open(ServoTest::new(), content)
    }

    fn open(servo_test: ServoTest, content: &str) -> Page {
        let delegate = Rc::new(WebViewDelegateImpl::default());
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
        self.servo_test.spin_for(
            || condition.to_owned(),
            || self.run(&format!("return {condition}")) != "true",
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

    /// The grey of the picture in the middle of each of the three boxes.
    fn greys(&self) -> [u8; 3] {
        let screenshot = Rc::new(RefCell::new(None));
        let callback_screenshot = screenshot.clone();
        self.webview.take_screenshot(None, move |result| {
            *callback_screenshot.borrow_mut() = Some(result);
        });
        self.servo_test.spin_for(
            || "the picture of the page".to_owned(),
            || screenshot.borrow().is_none(),
        );
        let picture = screenshot
            .take()
            .unwrap()
            .expect("Should get a picture of the page");
        [10, 30, 50].map(|y| picture.get_pixel(10, y).0[0])
    }
}

fn assert_animated(page: &Page) {
    let colours = page.run(&format!("return {COLOURS}"));
    assert!(
        colours.split("; ").all(|c| c.starts_with("rgb(20")),
        "{colours}"
    );
}

/// Takes the animation away by giving all three boxes the class `class`.
fn check_taken_away(class: &str) {
    let page = Page::new(PAGE);
    assert_animated(&page);
    let greys = page.greys();
    assert!(greys.iter().all(|&grey| grey > 150), "{greys:?}");

    let colours = page.run(&format!(
        "for (const element of [e, b, f]) element.className = '{class}'; return {COLOURS}"
    ));
    assert_eq!(colours, BLACK);
    assert_eq!(page.greys(), [0, 0, 0]);
}

#[test]
fn test_the_class_with_the_animation_is_taken_away() {
    check_taken_away("");
}

#[test]
fn test_animation_none() {
    check_taken_away("a none");
}

#[test]
fn test_a_name_without_keyframes() {
    check_taken_away("a other");
}

/// The style of `::before` and `::after` is only cascaded again here, with the rules that it
/// had: nothing but a variable changes.
#[test]
fn test_taken_away_from_pseudo_elements_by_a_variable() {
    let page = Page::new(
        "<style>@keyframes k { from { opacity: 0.2 } to { opacity: 0.3 } }\
        %23e::before, %23e::after { content: 'x'; animation: var(--animation) }</style>\
        <div id=e style='--animation: k 1000s infinite'></div>",
    );
    let opacities =
        "[getComputedStyle(e, '::before').opacity, getComputedStyle(e, '::after').opacity]";
    let animated = page.run(&format!("return {opacities}"));
    assert!(
        animated.split(',').all(|o| o.starts_with("0.2")),
        "{animated}"
    );
    let taken = page.run(&format!(
        "e.style.setProperty('--animation', 'none'); return {opacities}"
    ));
    assert_eq!(taken, "1,1");
}

#[test]
fn test_a_finished_animation_without_fill_mode() {
    let page = Page::new(&PAGE.replace("k 1000s infinite", "k 0.3s"));
    page.wait_for(&format!("{COLOURS} === '{BLACK}'"));
    assert_eq!(page.greys(), [0, 0, 0]);
}

/// The colours of `::before` and `::after`, which they inherit from their element.
const INHERITED: &str = "['::before', '::after']\
  .map((pseudo) => getComputedStyle(e, pseudo).color).join('; ')";

#[test]
fn test_pseudo_elements_do_not_keep_an_inherited_value_of_an_animation() {
    let page = Page::new(
        "<style>@keyframes k { from { color: rgb(200, 0, 0) } to { color: rgb(220, 0, 0) } }\
        %23e::before, %23e::after { content: 'x' }\
        %23e.a { animation: k 1000s infinite }</style><div id=e class=a></div>",
    );
    page.wait_for(&format!(
        "{INHERITED}.split('; ').every((c) => c.startsWith('rgb(20'))"
    ));
    let taken = page.run(&format!("e.className = ''; return {INHERITED}"));
    assert_eq!(taken, "rgb(0, 0, 0); rgb(0, 0, 0)");
}

#[test]
fn test_pseudo_elements_do_not_keep_an_inherited_value_of_a_transition() {
    let page = Page::new(
        "<style>%23e::before, %23e::after { content: 'x' }\
        %23e { color: black; transition: color 1000s linear }\
        %23e.dim { color: rgb(200, 200, 200) }\
        %23e.off { transition: none }</style><div id=e></div>",
    );
    let started = page.run(&format!("e.className = 'dim'; return {INHERITED}"));
    assert!(
        started
            .split("; ")
            .all(|c| c.starts_with("rgb(0,") || c.starts_with("rgb(1,")),
        "{started}"
    );
    let taken = page.run(&format!("e.className = 'dim off'; return {INHERITED}"));
    assert_eq!(taken, "rgb(200, 200, 200); rgb(200, 200, 200)");
}

/// One `animationcancel` for each animation that was still going, and none for one that had
/// ended and only filled, whether its style or script takes it away.
#[test]
fn test_animationcancel_is_sent_once() {
    let servo_test = ServoTest::new();
    // For `getAnimations`.
    servo_test
        .servo()
        .set_preference("dom_web_animations_enabled", PrefValue::Bool(true));
    let page = Page::open(
        servo_test,
        &PAGE.replace("%23f.a::after { animation", "%23never { animation")
            .replace("<div id=f class=a>", "<div id=f class=ended>")
            .replace(
                "</style>",
                "%23f.ended, %23g { animation: k 0.1s forwards }</style><div id=g></div>\
                <script>window.cancels = []; window.ends = 0;\
                addEventListener('animationcancel', e => cancels.push(e.target.id + e.pseudoElement));\
                addEventListener('animationend', () => ++ends);</script>",
            ),
    );
    page.wait_for("ends === 2");
    page.run("g.getAnimations()[0].cancel()");
    page.run("for (const element of [e, b, f]) element.className = ''");
    page.wait_for("cancels.length >= 2");
    page.render_twice();
    page.render_twice();
    assert_eq!(page.run("return cancels.sort()"), "b::before,e");
    assert_eq!(
        page.run("return getComputedStyle(f).backgroundColor"),
        // Only the `::after` of this element is black: the element itself has no background.
        "rgba(0, 0, 0, 0)"
    );
}

#[test]
fn test_a_transition_that_is_taken_away() {
    let page = Page::new(&format!(
        "{}<style>%23e, %23b::before, %23f::after {{ transition: background-color 1000s linear }}\
        .dim%23e, .dim%23b::before, .dim%23f::after {{ background: rgb(200, 200, 200) }}\
        .off%23e, .off%23b::before, .off%23f::after {{ transition: none }}</style>",
        PAGE.replace("class=a", "class=''")
    ));
    // The transitions start from black and have hardly moved.
    let started = page.run(&format!(
        "for (const element of [e, b, f]) element.className = 'dim'; return {COLOURS}"
    ));
    assert!(
        started
            .split("; ")
            .all(|c| c.starts_with("rgb(0,") || c.starts_with("rgb(1,")),
        "{started}"
    );
    let taken = page.run(&format!(
        "for (const element of [e, b, f]) element.className = 'dim off'; return {COLOURS}"
    ));
    assert_eq!(
        taken,
        "rgb(200, 200, 200); rgb(200, 200, 200); rgb(200, 200, 200)"
    );
    let greys = page.greys();
    assert!(greys.iter().all(|&grey| grey > 150), "{greys:?}");
}
