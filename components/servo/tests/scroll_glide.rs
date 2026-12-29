// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A step of a mouse wheel or of a key and a smooth scroll of a script glide to their place
//! (issue #1222).

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use servo::{
    DeviceIntRect, InputEvent, JSValue, Key, KeyState, KeyboardEvent, Modifiers, NamedKey,
    Preferences, Scroll, TouchEvent, TouchEventType, TouchId, TouchPointerType, WebView,
    WebViewBuilder, WebViewPoint, WheelDelta, WheelEvent, WheelMode,
};
use url::Url;
use webrender_api::units::{DevicePoint, DeviceVector2D};

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready, wait_for_webview_scene_to_be_up_to_date,
};

/// A page of 3000 pixels, red for the first 299 of them, with an inner area at the left that can
/// scroll by 50.
const PAGE: &str = r#"<!DOCTYPE html>
<style>
  body { margin: 0; height: 3000px; }
  #top { height: 299px; background: rgb(255, 0, 0); }
  #inner { position: absolute; top: 320px; left: 0; width: 100px; height: 100px; overflow: auto; }
  #inner div { height: 150px; }
</style>
<div id="top"></div>
<div id="inner"><div></div></div>
<script>
  window.seen = [];
  addEventListener("scroll", () => {
    seen.push(scrollY);
    if (window.goElsewhere) {
      window.goElsewhere = false;
      scrollTo(0, 1000);
    }
  });
  addEventListener("wheel", (event) => {
    if (window.prevent) {
      event.preventDefault();
    }
    if (window.block) {
      setTimeout(() => {
        const end = Date.now() + 1000;
        while (Date.now() < end) {}
      }, 0);
    }
  }, { passive: false });
</script>"#;

/// A point of the page outside the inner area, and one inside it.
const ON_PAGE: (f32, f32) = (400., 400.);
const ON_INNER: (f32, f32) = (50., 350.);
const INNER_BOX: &str = "document.getElementById('inner')";

struct Page {
    servo_test: ServoTest,
    delegate: Rc<WebViewDelegateImpl>,
    webview: WebView,
}

impl Page {
    fn open() -> Self {
        Self::open_with(|_| {})
    }

    fn open_with(set: impl FnOnce(&mut Preferences)) -> Self {
        let servo_test = ServoTest::new_with_builder(|builder| {
            let mut preferences = Preferences::default();
            preferences.network_proxy_mode = "none".into();
            set(&mut preferences);
            builder.preferences(preferences)
        });
        servo_test.set_deadline(Duration::from_secs(60));
        let delegate = Rc::new(WebViewDelegateImpl::default());
        let url = format!("data:text/html,{}", PAGE.replace('#', "%23"));
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(Url::parse(&url).unwrap())
            .build();
        webview.show();
        webview.resize(PhysicalSize::new(500, 500));
        show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
        wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);
        delegate.reset();
        Self {
            servo_test,
            delegate,
            webview,
        }
    }

    fn run(&self, script: &str) -> JSValue {
        evaluate_javascript(&self.servo_test, self.webview.clone(), script).expect(script)
    }

    fn number(&self, script: &str) -> f64 {
        match self.run(script) {
            JSValue::Number(number) => number,
            other => panic!("{script}: {other:?}"),
        }
    }

    /// Turn the wheel so that the page goes `down` pixels, and wait until the page had the event.
    fn wheel(&self, (x, y): (f32, f32), down: f64, glide: bool) {
        let handled = self.delegate.input_events_handled.get();
        self.send_wheel((x, y), down, glide);
        self.servo_test
            .spin(|| self.delegate.input_events_handled.get() == handled);
    }

    fn send_wheel(&self, (x, y): (f32, f32), down: f64, glide: bool) {
        let delta = WheelDelta {
            x: 0.,
            y: -down,
            z: 0.,
            mode: WheelMode::DeltaPixel,
        };
        let mut event = WheelEvent::new(delta, DevicePoint::new(x, y).into(), Modifiers::default());
        event.glide = glide;
        self.webview.notify_input_event(InputEvent::Wheel(event));
    }

    fn press(&self, key: Key) {
        let handled = self.delegate.input_events_handled.get();
        self.webview
            .notify_input_event(InputEvent::Keyboard(KeyboardEvent::from_state_and_key(
                KeyState::Down,
                key,
            )));
        self.servo_test
            .spin(|| self.delegate.input_events_handled.get() == handled);
    }

    /// Let time pass in which anything that still moves would arrive.
    fn rest(&self) {
        let until = Instant::now() + Duration::from_millis(500);
        self.servo_test.spin(|| Instant::now() < until);
    }

    fn wait_for(&self, condition: &str) {
        while self.run(condition) != JSValue::Boolean(true) {
            self.servo_test.servo().spin_event_loop();
        }
    }

    /// The offsets of the page that its `scroll` events saw, without repeats.
    fn seen(&self) -> Vec<f64> {
        let JSValue::String(seen) = self.run("seen.join()") else {
            panic!("`seen` is not a list");
        };
        let mut seen: Vec<f64> = seen.split(',').filter_map(|y| y.parse().ok()).collect();
        seen.dedup();
        seen
    }

    fn assert_at(&self, script: &str, expected: f64) {
        self.wait_for(&format!("Math.abs({script} - {expected}) < 0.5"));
        self.rest();
        let at = self.number(script);
        assert!(
            (at - expected).abs() < 0.5,
            "{script} is {at}, not {expected}"
        );
    }
}

#[test]
fn a_step_passes_places_on_the_way_and_arrives() {
    let page = Page::open();
    page.wheel(ON_PAGE, 200., true);
    page.assert_at("scrollY", 200.);

    let seen = page.seen();
    assert!(seen.len() > 1, "{seen:?}");
    assert!(seen[0] > 0. && seen[0] < 200., "{seen:?}");
    assert!(seen.windows(2).all(|pair| pair[0] < pair[1]), "{seen:?}");
}

#[test]
fn what_does_not_glide_is_there_at_once() {
    let page = Page::open();
    page.wheel(ON_PAGE, 200., false);
    page.assert_at("scrollY", 200.);
    assert_eq!(page.seen(), [200.]);
}

#[test]
fn with_less_motion_the_page_jumps() {
    let page = Page::open_with(|preferences| preferences.layout_prefers_reduced_motion = true);
    page.wheel(ON_PAGE, 200., true);
    page.assert_at("scrollY", 200.);
    assert_eq!(page.seen(), [200.]);
}

#[test]
fn a_page_zoomed_in_with_two_fingers_jumps() {
    let page = Page::open();
    page.webview
        .adjust_pinch_zoom(2.0, DevicePoint::new(0., 0.));
    page.rest();
    page.wheel(ON_PAGE, 800., true);
    page.wait_for("scrollY > 0");
    page.rest();
    let seen = page.seen();
    assert_eq!(seen.len(), 1, "{seen:?}");
}

#[test]
fn a_further_step_extends_the_way() {
    let page = Page::open();
    page.send_wheel(ON_PAGE, 100., true);
    page.send_wheel(ON_PAGE, 100., true);
    page.assert_at("scrollY", 200.);
}

#[test]
fn an_inner_area_takes_a_step_and_passes_the_next_on_to_the_page() {
    let page = Page::open();
    let inner = "document.getElementById('inner').scrollTop";
    // The second step comes while the inner area is still on its way to its end.
    page.send_wheel(ON_INNER, 76., true);
    page.send_wheel(ON_INNER, 76., true);
    page.assert_at("scrollY", 76.);
    page.assert_at(inner, 50.);
}

#[test]
fn a_prevented_wheel_event_scrolls_nothing() {
    let page = Page::open();
    page.run("window.prevent = true");
    page.wheel(ON_PAGE, 200., true);
    page.rest();
    assert_eq!(page.number("scrollY"), 0.);
}

#[test]
fn a_script_that_scrolls_the_page_takes_it_over() {
    let page = Page::open();
    page.run("window.goElsewhere = true");
    page.wheel(ON_PAGE, 200., true);
    page.wait_for("seen.length > 0 && !window.goElsewhere");
    page.rest();
    // Where painting has the page: a report that it sent before it heard of the script's
    // `scrollTo` may have left the script with an older place, until the next report.
    page.wheel(ON_PAGE, 1., false);
    page.assert_at("scrollY", 1001.);
}

/// What the person does in the middle of a glide of 2000 pixels stops it there.
fn assert_stops_a_glide(act: impl FnOnce(&Page)) {
    let page = Page::open();
    page.wheel(ON_PAGE, 2000., true);
    act(&page);
    page.wait_for("scrollY > 0");
    page.rest();
    let at = page.number("scrollY");
    assert!(at < 1999., "the glide went on to {at}");
}

#[test]
fn a_scroll_that_does_not_glide_stops_the_glide() {
    assert_stops_a_glide(|page| {
        page.webview.notify_scroll_event(
            Scroll::Delta(DeviceVector2D::new(0., 10.).into()),
            DevicePoint::new(ON_PAGE.0, ON_PAGE.1).into(),
        );
    });
}

#[test]
fn a_key_that_turns_back_stops_the_glide() {
    let page = Page::open();
    page.wheel(ON_PAGE, 2000., true);
    page.press(Key::Named(NamedKey::Home));
    page.assert_at("scrollY", 0.);
}

#[test]
fn a_step_of_the_wheel_that_turns_back_stops_the_glide() {
    let page = Page::open();
    let handled = page.delegate.input_events_handled.get();
    page.send_wheel(ON_PAGE, 2000., true);
    page.send_wheel(ON_PAGE, -100., true);
    page.servo_test
        .spin(|| page.delegate.input_events_handled.get() < handled + 2);
    page.rest();
    // Had the step only shortened the way, the page would have gone on to 1900.
    let at = page.number("scrollY");
    assert!(at < 1899., "the glide went on to {at}");
}

#[test]
fn the_keys_that_scroll_glide() {
    let page = Page::open();
    // The page is 3000 pixels and the picture 500, and a page key keeps two lines.
    for (key, expected) in [
        (Key::Named(NamedKey::ArrowDown), 76.),
        (Key::Character(" ".into()), 424.),
        (Key::Named(NamedKey::PageUp), 76.),
        (Key::Named(NamedKey::End), 2500.),
        (Key::Named(NamedKey::ArrowUp), 2424.),
        (Key::Named(NamedKey::PageDown), 2500.),
        (Key::Named(NamedKey::Home), 0.),
    ] {
        page.run("seen.length = 0");
        page.press(key.clone());
        page.assert_at("scrollY", expected);
        assert!(page.seen().len() > 1, "{key:?}: {:?}", page.seen());
    }
}

#[test]
fn a_key_glides_an_inner_box() {
    let page = Page::open();
    page.run(&format!(
        "const inner = {INNER_BOX}; inner.tabIndex = 0; inner.focus();
         window.inside = []; inner.onscroll = () => inside.push(inner.scrollTop); 0"
    ));
    page.press(Key::Named(NamedKey::ArrowDown));
    page.assert_at(&format!("{INNER_BOX}.scrollTop"), 50.);
    assert_eq!(page.run("inside.length > 1"), JSValue::Boolean(true));
    assert_eq!(page.number("scrollY"), 0.);
}

/// One test for each preference: a process can start the engine only once.
fn assert_a_key_jumps(set: fn(&mut Preferences)) {
    let page = Page::open_with(set);
    page.press(Key::Named(NamedKey::End));
    page.assert_at("scrollY", 2500.);
    assert_eq!(page.seen(), [2500.]);
}

#[test]
fn a_key_jumps_with_less_motion() {
    assert_a_key_jumps(|preferences| preferences.layout_prefers_reduced_motion = true);
}

#[test]
fn a_key_jumps_without_the_glide() {
    assert_a_key_jumps(|preferences| preferences.layout_scroll_glide_enabled = false);
}

#[test]
fn a_smooth_scroll_of_a_script_glides() {
    let page = Page::open();
    assert_eq!(
        page.number("scrollTo({ top: 1000, behavior: 'smooth' }); scrollY"),
        0.
    );
    page.assert_at("scrollY", 1000.);
    assert!(page.seen().len() > 1, "{:?}", page.seen());
}

#[test]
fn a_page_with_smooth_scroll_behavior_glides() {
    let page = Page::open();
    page.run("document.documentElement.style.scrollBehavior = 'smooth'");
    assert_eq!(page.number("scrollTo(0, 1000); scrollY"), 0.);
    page.assert_at("scrollY", 1000.);
    assert_eq!(
        page.number("scrollTo({ top: 200, behavior: 'instant' }); scrollY"),
        200.
    );

    let top = format!("{INNER_BOX}.scrollTop");
    page.run(&format!("{INNER_BOX}.style.scrollBehavior = 'smooth'"));
    assert_eq!(page.number(&format!("{top} = 50; {top}")), 0.);
    page.assert_at(&top, 50.);
}

#[test]
fn an_instant_scroll_stops_a_smooth_one() {
    let page = Page::open();
    // To where script still has the page: it has heard nothing of the smooth scroll yet.
    page.run("scrollTo({ top: 1000, behavior: 'smooth' }); scrollTo(0, 0)");
    page.rest();
    page.assert_at("scrollY", 0.);
}

/// An item far down an inner box, which is itself far down the page: the box and the page
/// each go their own part of the way.
#[test]
fn a_smooth_scroll_into_view_takes_every_box_to_its_place() {
    let page = Page::open();
    page.run(&format!(
        "const inner = {INNER_BOX}; inner.style.top = '1000px';
         inner.innerHTML = '<div style=\"height: 500px\"></div>' +
             '<div id=\"item\" style=\"height: 20px\"></div><div style=\"height: 500px\"></div>';
         item.scrollIntoView({{ behavior: 'smooth', block: 'start' }}); 0"
    ));
    page.assert_at(&format!("{INNER_BOX}.scrollTop"), 500.);
    page.assert_at("scrollY", 1000.);
}

/// The inner box is still where it was, but on its way: asking for what it shows now keeps
/// it there.
#[test]
fn scroll_into_view_stops_a_smooth_scroll_of_the_box() {
    let page = Page::open();
    let top = format!("{INNER_BOX}.scrollTop");
    page.run(&format!(
        "const inner = {INNER_BOX}; inner.scrollTo({{ top: 50, behavior: 'smooth' }});
         inner.firstElementChild.scrollIntoView({{ behavior: 'instant', block: 'start' }}); 0"
    ));
    page.rest();
    page.assert_at(&top, 0.);
}

/// The page hears of the end of a smooth scroll once, where it ends. A script may scroll a
/// box that the person may not.
#[test]
fn a_smooth_scroll_ends_where_it_arrives() {
    let page = Page::open();
    let top = format!("{INNER_BOX}.scrollTop");
    page.run(&format!(
        "const inner = {INNER_BOX}; inner.style.overflow = 'hidden'; window.ended = [];
         inner.onscrollend = () => ended.push(inner.scrollTop);
         inner.scrollTo({{ top: 50, behavior: 'smooth' }}); 0"
    ));
    page.assert_at(&top, 50.);
    assert_eq!(page.run("ended.join()"), JSValue::String("50".into()));
}

/// A number that is too large for painting means the end, for a box that has glided too.
#[test]
fn a_box_that_is_put_past_every_number_is_at_its_end_and_is_heard_after() {
    let page = Page::open();
    let top = format!("{INNER_BOX}.scrollTop");
    page.run(&format!(
        "{INNER_BOX}.scrollTo({{ top: 10, behavior: 'smooth' }}); 0"
    ));
    page.assert_at(&top, 10.);
    page.run(&format!("{INNER_BOX}.scrollTop = Number.MAX_VALUE; 0"));
    page.assert_at(&top, 50.);
    page.wheel(ON_INNER, -20., false);
    page.assert_at(&top, 30.);
}

/// Make the inner area long, and send it far down by a script. It notes where each of its
/// scrolls ends.
fn send_the_inner_box_far(page: &Page) {
    page.run(&format!(
        "const inner = {INNER_BOX}; inner.firstElementChild.style.height = '5000px';
         window.ended = []; inner.onscrollend = () => ended.push(inner.scrollTop);
         inner.scrollTo({{ top: 4000, behavior: 'smooth' }}); 0"
    ));
}

/// A direct scroll takes over the node that it moves, and no other.
#[test]
fn a_direct_scroll_of_the_page_leaves_a_smooth_scroll_of_a_box() {
    let page = Page::open();
    send_the_inner_box_far(&page);
    page.wheel(ON_PAGE, 200., false);
    page.assert_at("scrollY", 200.);
    page.assert_at(&format!("{INNER_BOX}.scrollTop"), 4000.);
}

#[test]
fn a_direct_scroll_of_a_box_takes_it_from_a_script() {
    let page = Page::open();
    send_the_inner_box_far(&page);
    page.wheel(ON_INNER, 10., false);
    page.wait_for("ended.length > 0");
    page.rest();
    let at = page.number(&format!("{INNER_BOX}.scrollTop"));
    assert!(at < 3999., "the glide went on to {at}");
}

#[test]
fn a_smooth_scroll_that_a_finger_stops_ends_there() {
    let page = Page::open();
    send_the_inner_box_far(&page);
    page.wait_for(&format!("{INNER_BOX}.scrollTop > 0"));
    page.webview
        .notify_input_event(InputEvent::Touch(TouchEvent::new(
            TouchEventType::Down,
            TouchId(1),
            WebViewPoint::Device(DevicePoint::new(ON_PAGE.0, ON_PAGE.1)),
            TouchPointerType::Touch,
        )));
    page.wait_for("ended.length > 0");
    page.rest();
    let at = page.number(&format!("{INNER_BOX}.scrollTop"));
    assert!(at < 3999., "the glide went on to {at}");
    assert_eq!(page.number("ended.length"), 1.);
    assert_eq!(page.number("ended[0]"), at);
}

#[test]
fn without_a_glide_a_smooth_scroll_is_there_at_once() {
    let page = Page::open_with(|preferences| preferences.layout_scroll_glide_enabled = false);
    assert_eq!(
        page.number("scrollTo({ top: 1000, behavior: 'smooth' }); scrollY"),
        1000.
    );
}

#[test]
fn a_finger_on_the_page_stops_the_glide() {
    assert_stops_a_glide(|page| {
        page.webview
            .notify_input_event(InputEvent::Touch(TouchEvent::new(
                TouchEventType::Down,
                TouchId(1),
                WebViewPoint::Device(DevicePoint::new(ON_PAGE.0, ON_PAGE.1)),
                TouchPointerType::Touch,
            )));
    });
}

#[test]
fn a_glide_goes_on_while_the_script_of_the_page_is_busy() {
    let page = Page::open();
    page.run("window.block = true");
    page.wheel(ON_PAGE, 200., true);

    // The script blocks for a second right after the event. This one has to wait for it.
    let answered = Rc::new(Cell::new(false));
    let callback_answered = answered.clone();
    page.webview
        .evaluate_javascript("1", move |_| callback_answered.set(true));

    // The pixel is red until the page has gone 199 pixels down.
    let red_at = || {
        let image = page
            .servo_test
            .rendering_context
            .read_to_image(DeviceIntRect::from_size((500, 500).into()))
            .expect("Could not read the picture");
        image.get_pixel(250, 100).0[0] > 200
    };
    page.servo_test.spin(red_at);
    assert!(!answered.get(), "the script was not busy during the glide");
}
