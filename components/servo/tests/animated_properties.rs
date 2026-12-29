/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A step of an animation that only moves or fades a box changes values of the display list that
//! there is, and builds no new one (issue #2192).
//!
//! The animation clock is the test's, so each step is taken where the test says. Time makes no
//! step build a list: every five seconds the last one is sent again (#2326).

use std::rc::Rc;
use std::time::Duration;

use image::RgbaImage;
use servo::{JSValue, LoadStatus, Preferences, WebView, WebViewBuilder};
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};

/// A box of 100 by 100 that moves 100 to the right in each second, with text, a rounded clip and
/// a box inside it, and a box that fades out over ten seconds.
const PAGE: &str = "<!DOCTYPE html><style>\
    @keyframes go { from { transform: translateX(0px) } to { transform: translateX(10000px) } }\
    @keyframes fade { from { opacity: 0.9 } to { opacity: 0.1 } }\
    body { margin: 0; background: white; overflow: hidden }\
    #moving { position: absolute; left: 0; top: 0; width: 100px; height: 100px; \
              overflow: hidden; border-radius: 20px; background: rgb(0, 0, 255); \
              color: white; font-size: 24px; animation: go 100s linear forwards }\
    #moving div { margin: 40px; width: 20px; height: 20px; background: rgb(0, 255, 0) }\
    #fading { position: absolute; left: 0; top: 200px; width: 100px; height: 100px; \
              background: rgb(0, 0, 0); animation: fade 10s linear forwards }\
    #pulsing { position: absolute; left: 200px; top: 200px } \
    #pulsing::before { content: ''; display: block; width: 100px; height: 100px; \
                       background: rgb(0, 0, 0); animation: fade 10s linear forwards }\
    </style><div id=moving>Text<div></div></div><div id=fading></div><div id=pulsing></div>\
    <div id=still></div>\
    <script>\
    function step(milliseconds) { \
        ServoTestUtils.advanceClock(milliseconds); \
        return ServoTestUtils.forceLayout().phases.join(' '); \
    } \
    </script>";

struct Page {
    test: ServoTest,
    webview: WebView,
}

impl Page {
    fn new() -> Self {
        Self::of(PAGE)
    }

    fn of(source: &str) -> Self {
        let test = ServoTest::new_with_builder(|builder| {
            let mut preferences = Preferences::default();
            preferences.network_proxy_mode = "none".into();
            preferences.dom_servo_helpers_enabled = true;
            preferences.layout_animations_test_enabled = true;
            preferences.accessibility_enabled = true;
            builder.preferences(preferences)
        });
        test.set_deadline(Duration::from_secs(30));
        // A `#` would end the address there.
        let page = source.replace('%', "%25").replace('#', "%23");
        let url = Url::parse(&format!("data:text/html,{page}")).unwrap();
        let webview = WebViewBuilder::new(test.servo(), test.rendering_context.clone())
            .delegate(Rc::new(WebViewDelegateImpl::default()))
            .url(url)
            .build();
        Self { test, webview }
    }

    /// The text that `script` gives.
    fn text(&self, script: &str) -> String {
        match evaluate_javascript(&self.test, self.webview.clone(), script) {
            Ok(JSValue::String(text)) => text,
            other => panic!("{script} gave {other:?}"),
        }
    }

    /// Steps of `script` up to the one that the box's binding is made by.
    fn bind(&self) {
        self.text("step(1000); step(100)");
    }

    fn picture(&self) -> RgbaImage {
        let picture = Rc::new(std::cell::RefCell::new(None));
        let callback_picture = picture.clone();
        self.webview.take_screenshot(None, move |result| {
            *callback_picture.borrow_mut() = Some(result);
        });
        self.test.spin_for(
            || "the picture of the page".to_owned(),
            || picture.borrow().is_none(),
        );
        picture
            .take()
            .unwrap()
            .expect("Should get a picture of the page")
    }
}

#[test]
fn test_a_step_of_a_moving_box_changes_values_and_builds_no_list() {
    let page = Page::new();
    page.bind();
    // Two steps with a question between them and no frame, as scripts ask.
    let answer = page.text(
        "const box = document.getElementById('moving'); \
         const first = step(100); \
         const between = box.getBoundingClientRect().x; \
         const second = step(100); \
         const after = box.getBoundingClientRect().x; \
         const hit = document.elementFromPoint(after + 50, 25).id; \
         const missed = document.elementFromPoint(after - 5, 50).id; \
         [first, between, second, after, hit, missed].join('|')",
    );
    assert_eq!(
        answer,
        "UpdatedProperties|120|UpdatedProperties|130|moving|"
    );
}

#[test]
fn test_an_assistive_tool_does_not_make_a_step_build_anew() {
    let page = Page::new();
    assert!(page.webview.set_accessibility_active(true).is_some());
    // The tree is there: a new name of a box goes into it.
    let phases = page.text(
        "step(1000); document.getElementById('still').setAttribute('aria-label', 'a'); step(0)",
    );
    assert!(phases.contains("UpdatedAccessibilityTree"), "{phases}");
    page.bind();
    // Steps that move and fade boxes build no list and leave the tree as it is.
    let phases = page.text("[step(100), step(100)].join('|')");
    assert_eq!(phases, "UpdatedProperties|UpdatedProperties");
}

#[test]
fn test_steps_by_value_give_the_picture_of_a_new_list() {
    let page = Page::new();
    page.bind();
    // `forceLayout` sends what it makes but asks for no frame, so the last step is left to the
    // rendering update of the page itself. A list there would give the same picture: what
    // this compares is a step by value, which the test above shows these to be.
    let phases = page.text(
        "const first = [step(100), step(100)].join('|'); \
         ServoTestUtils.advanceClock(1700); \
         first",
    );
    assert_eq!(phases, "UpdatedProperties|UpdatedProperties");
    let by_value = page.picture();
    // The box is at 300, with its own box below the line of text, and the faded one is between
    // black and white.
    assert_eq!(by_value.get_pixel(350, 78).0, [0, 255, 0, 255]);
    assert_eq!(by_value.get_pixel(50, 50).0, [255, 255, 255, 255]);
    let faded = by_value.get_pixel(50, 250).0[0];
    assert!((80..=95).contains(&faded), "{faded}");
    // The pseudo-element fades as the element beside it does.
    assert_eq!(by_value.get_pixel(250, 250).0[0], faded);

    // A change of another property takes the ordinary way, and says every value again.
    page.text("document.body.style.color = 'red'; ''");
    let by_list = page.picture();
    assert!(by_value == by_list, "The two pictures differ");
}

#[test]
fn test_a_step_long_after_the_list_sends_it_again_and_builds_none() {
    let page = Page::new();
    page.bind();
    assert_eq!(page.text("step(100)"), "UpdatedProperties");
    // By the clock of the machine, past the time after which the list goes to `Paint` again.
    std::thread::sleep(Duration::from_millis(5100));
    assert_eq!(page.text("step(100)"), "UpdatedProperties");
    // As above: the last step is left to the rendering update of the page.
    page.text("ServoTestUtils.advanceClock(1700); ''");
    let by_value = page.picture();
    assert_eq!(by_value.get_pixel(350, 78).0, [0, 255, 0, 255]);
    assert_eq!(by_value.get_pixel(50, 50).0, [255, 255, 255, 255]);
    let faded = by_value.get_pixel(50, 250).0[0];
    assert!((80..=95).contains(&faded), "{faded}");

    page.text("document.body.style.color = 'red'; ''");
    let by_list = page.picture();
    assert!(by_value == by_list, "The two pictures differ");
}

/// A frame with a moving box, in a page. Each of the two nests its content in 300 transforms that
/// move nothing, the page only while its body has the class `deep`. Together they are more than
/// `Paint` takes, so it leaves the frame out then.
const NESTED_PAGE: &str = "<!DOCTYPE html><style>\
    body { margin: 0; background: white; overflow: hidden }\
    body.deep div { transform: translateX(0px) }\
    iframe { display: block; border: 0; width: 400px; height: 100px }\
    </style><body>\
    <script>\
    let inner = document.body; \
    for (let i = 0; i < 300; i++) { inner = inner.appendChild(document.createElement('div')); } \
    const frame = document.createElement('iframe'); \
    frame.srcdoc = `<!DOCTYPE html><style>\
        @keyframes go { from { transform: translateX(0px) } to { transform: translateX(10000px) } }\
        body { margin: 0; background: white; overflow: hidden }\
        div { transform: translateX(0px) }\
        #moving { width: 40px; height: 40px; background: rgb(0, 0, 255); \
                  animation: go 100s linear forwards }\
        </style><body><script>\
        let inner = document.body; \
        for (let i = 0; i < 300; i++) { inner = inner.appendChild(document.createElement('div')); } \
        inner.appendChild(document.createElement('div')).id = 'moving'; \
        </scr` + `ipt>`; \
    inner.appendChild(frame); \
    function step(milliseconds) { \
        const view = frame.contentWindow; \
        view.ServoTestUtils.advanceClock(milliseconds); \
        return view.ServoTestUtils.forceLayout().phases.join(' '); \
    } \
    </script>";

#[test]
fn test_a_frame_that_was_left_out_comes_back_with_the_list_that_is_sent_again() {
    let page = Page::of(NESTED_PAGE);
    page.test.spin_for(
        || "the page and its frame to load".to_owned(),
        || page.webview.load_status() != LoadStatus::Complete,
    );
    page.text("step(1000); step(100)");
    assert_eq!(page.text("step(100)"), "UpdatedProperties");
    let blue = [0, 0, 255, 255];
    let white = [255, 255, 255, 255];
    assert_eq!(page.picture().get_pixel(140, 20).0, blue);

    page.text("document.body.className = 'deep'; ServoTestUtils.forceLayout(); ''");
    assert_eq!(page.picture().get_pixel(140, 20).0, white);
    // There is room again, but the frame's page has no reason to build a list.
    page.text("document.body.className = ''; ServoTestUtils.forceLayout(); ''");
    assert_eq!(page.picture().get_pixel(140, 20).0, white);

    std::thread::sleep(Duration::from_millis(5100));
    assert_eq!(page.text("step(100)"), "UpdatedProperties");
    page.text("frame.contentWindow.ServoTestUtils.advanceClock(700); ''");
    assert_eq!(page.picture().get_pixel(220, 20).0, blue);
}

#[test]
fn test_what_takes_the_ordinary_way() {
    let page = Page::new();
    page.bind();
    // Something else changes in the same step.
    let phases = page.text("document.body.style.background = 'silver'; step(100)");
    assert!(phases.contains("BuiltDisplayList"), "{phases}");
    assert!(!phases.contains("UpdatedProperties"), "{phases}");
    // A paused animation changes no style, but the box goes back to a list without a binding.
    let phases = page.text(
        "const box = document.getElementById('moving'); \
         const moving = step(100); \
         box.style.animationPlayState = 'paused'; \
         document.getElementById('fading').style.animationPlayState = 'paused'; \
         document.styleSheets[0].insertRule( \
             '#pulsing::before { animation-play-state: paused !important }', 0); \
         [moving, step(100), step(100)].join('|')",
    );
    let phases: Vec<&str> = phases.split('|').collect();
    assert_eq!(phases[0], "UpdatedProperties");
    assert!(phases[1].contains("BuiltDisplayList"), "{phases:?}");
    // The list that takes the bindings out, though no style changes in this step.
    assert!(phases[2].contains("BuiltDisplayList"), "{phases:?}");
    assert!(!phases[2].contains("UpdatedProperties"), "{phases:?}");

    // A transform that a script sets has no animation.
    let phases = page.text(
        "const still = document.getElementById('still'); \
         still.style.transform = 'translateX(1px)'; step(0); \
         still.style.transform = 'translateX(2px)'; step(0)",
    );
    assert!(phases.contains("BuiltDisplayList"), "{phases}");
    assert!(!phases.contains("UpdatedProperties"), "{phases}");
}

/// A box that fades out and stays at 0 for most of its time, then comes back; and one whose
/// animation starts when the test says.
const HELD_PAGE: &str = "<!DOCTYPE html><style>\
    @keyframes away { 0% { opacity: 0.9 } 10% { opacity: 0 } 50% { opacity: 0 } \
                      60% { opacity: 0.9 } 100% { opacity: 0.1 } }\
    @keyframes fade { from { opacity: 0.9 } to { opacity: 0.1 } }\
    div { width: 100px; height: 100px; background: black }\
    #held { animation: away 100s linear forwards }\
    </style><div id=held></div><div id=later></div>\
    <script>\
    function step(milliseconds) { \
        ServoTestUtils.advanceClock(milliseconds); \
        return ServoTestUtils.forceLayout().phases.join(' '); \
    } \
    </script>";

#[test]
fn test_a_box_keeps_its_opacity_binding_at_nothing() {
    let page = Page::of(HELD_PAGE);
    // Bound, then down to 0, where the second box starts. It moves two steps later, so the
    // tree is built again to bind it while the first box is at 0.
    let phases = page.text(
        "[step(1000), step(1000), step(18000), \
          (document.getElementById('later').style.animation = 'fade 100s linear', step(1000)), \
          step(1000), step(1000), step(34000), step(1000)].join('|')",
    );
    let steps: Vec<&str> = phases.split('|').collect();
    assert!(steps[5].contains("BuiltStackingContextTree"), "{phases}");
    assert_eq!(steps[7], "UpdatedProperties", "{phases}");
}

/// More fading boxes than there are bindings for one list: three for each element. All but the
/// last one stop changing after a second, though their animations go on.
const MANY_PAGE: &str = "<!DOCTYPE html><style>\
    @keyframes hold { 0% { opacity: 0.9 } 1% { opacity: 0.5 } 100% { opacity: 0.5 } }\
    @keyframes fade { from { opacity: 0.9 } to { opacity: 0.1 } }\
    div, div::before, div::after { display: block; width: 2px; height: 2px; \
                                   animation: hold 100s linear forwards }\
    div::before, div::after { content: '' }\
    #last::after { animation-name: fade }\
    </style><body>\
    <script>\
    for (let i = 0; i < 342; i++) { document.body.appendChild(document.createElement('div')); } \
    document.body.lastChild.id = 'last'; \
    function step(milliseconds) { \
        ServoTestUtils.advanceClock(milliseconds); \
        return ServoTestUtils.forceLayout().phases.join(' '); \
    } \
    </script>";

#[test]
fn test_a_box_past_the_last_binding_takes_the_ordinary_way() {
    let page = Page::of(MANY_PAGE);
    // All move once and are bound, in the order of the tree: the last one is number 1,025.
    // From 1% on only that one moves.
    let phases = page.text("step(500); step(1000); step(100)");
    assert!(phases.contains("BuiltDisplayList"), "{phases}");
    assert!(!phases.contains("UpdatedProperties"), "{phases}");
}
