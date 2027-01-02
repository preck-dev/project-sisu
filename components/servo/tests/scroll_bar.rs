// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The scroll bar of a page, which `Paint` draws over it and which can be dragged (issue #2854,
//! `docs/design/ux/scroll-bars.md`). The picture is 500 by 500 pixels at scale 1, so the thumb
//! is 4 pixels wide at rest from x = 493, and 8 from x = 489 under the pointer.

use std::rc::Rc;
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use servo::{
    Cursor, DeviceIntRect, InputEvent, JSValue, MouseButton, MouseButtonAction, MouseButtonEvent,
    MouseMoveEvent, PrefValue, Preferences, ScrollBarColours, ScrollBarStyle, WebView,
    WebViewBuilder, WheelDelta, WheelEvent, WheelMode,
};
use url::Url;
use webrender_api::units::DevicePoint;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready, wait_for_webview_scene_to_be_up_to_date,
};

/// A white page of 2,000 pixels with a red line at its top, which records what it is told.
const PAGE: &str = r#"<!DOCTYPE html>
<style>
  html { cursor: text; background: white; }
  body { margin: 0; height: 2000px; }
  #top { height: 100px; width: 400px; background: rgb(255, 0, 0); }
</style>
<div id="top"></div>
<script>
  window.told = [];
  for (const kind of ["mousemove", "mousedown", "mouseup", "click", "auxclick", "contextmenu"]) {
    addEventListener(kind, (event) => told.push(`${kind} ${event.clientX} ${event.clientY}`));
  }
</script>"#;

struct Page {
    servo_test: ServoTest,
    webview: WebView,
}

impl Page {
    fn open(more: &str) -> Self {
        Self::open_with(more, true)
    }

    fn open_with(more: &str, bars: bool) -> Self {
        Self::build(more, bars, Default::default())
    }

    fn open_styled(more: &str, style: ScrollBarStyle) -> Self {
        Self::build(more, true, style)
    }

    fn build(more: &str, bars: bool, style: ScrollBarStyle) -> Self {
        let servo_test = ServoTest::new_with_builder(move |builder| {
            let mut preferences = Preferences::default();
            preferences.network_proxy_mode = "none".into();
            preferences.gfx_scroll_bars_enabled = bars;
            preferences.input_event_script_wait_ms = 600_000;
            builder.preferences(preferences)
        });
        servo_test.set_deadline(Duration::from_secs(60));
        servo_test.servo().set_scroll_bar_style(style);
        let delegate = Rc::new(WebViewDelegateImpl::default());
        let url = format!(
            "data:text/html,{}",
            format!("{PAGE}{more}").replace('#', "%23")
        );
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(Url::parse(&url).unwrap())
            .build();
        webview.show();
        webview.resize(PhysicalSize::new(500, 500));
        show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
        // The helper above leaves the body green.
        evaluate_javascript(
            &servo_test,
            webview.clone(),
            "document.body.style.background = ''",
        )
        .expect("Could not take the helper's colour away");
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
            other => panic!("{script}: {other:?}"),
        }
    }

    fn pixel(&self, x: u32, y: u32) -> [u8; 3] {
        let image = self
            .servo_test
            .rendering_context
            .read_to_image(DeviceIntRect::from_size((500, 500).into()))
            .expect("Could not read the picture");
        let [red, green, blue, _] = image.get_pixel(x, y).0;
        [red, green, blue]
    }

    fn wait_for_pixel(&self, x: u32, y: u32, expected: [u8; 3]) {
        self.servo_test.spin_for(
            || format!("{expected:?} at {x},{y}, which is {:?}", self.pixel(x, y)),
            || {
                let seen = self.pixel(x, y);
                seen.iter().zip(expected).any(|(a, b)| a.abs_diff(b) > 3)
            },
        );
    }

    fn wait(&self, time: Duration) {
        let until = Instant::now() + time;
        self.servo_test.spin(|| Instant::now() < until);
    }

    fn move_to(&self, x: f32, y: f32) {
        self.webview
            .notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(
                DevicePoint::new(x, y).into(),
            )));
    }

    fn button(&self, action: MouseButtonAction, button: MouseButton, x: f32, y: f32) {
        self.webview
            .notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(
                action,
                button,
                DevicePoint::new(x, y).into(),
            )));
    }

    fn press(&self, x: f32, y: f32) {
        self.button(MouseButtonAction::Down, MouseButton::Primary, x, y);
    }

    fn release(&self, x: f32, y: f32) {
        self.button(MouseButtonAction::Up, MouseButton::Primary, x, y);
    }

    /// Turn the wheel so that the page goes 200 pixels down.
    fn wheel(&self, x: f32, y: f32) {
        let delta = WheelDelta {
            x: 0.,
            y: -200.,
            z: 0.,
            mode: WheelMode::DeltaPixel,
        };
        let event = WheelEvent::new(delta, DevicePoint::new(x, y).into(), Default::default());
        self.webview.notify_input_event(InputEvent::Wheel(event));
    }

    /// Let script hear of the input that was sent.
    fn settle(&self) {
        wait_for_webview_scene_to_be_up_to_date(&self.servo_test, &self.webview);
        self.wait(Duration::from_millis(200));
    }
}

const WHITE: [u8; 3] = [255, 255, 255];
const GREY: [u8; 3] = [0x76, 0x76, 0x76];
const HELD: [u8; 3] = [0x5e, 0x5e, 0x5e];

#[test]
fn the_bar_is_drawn_can_be_dragged_and_needs_no_new_scene() {
    let page = Page::open("");
    // At rest: thin.
    page.wait_for_pixel(495, 60, GREY);
    assert_eq!(page.pixel(490, 60), WHITE);
    let scenes = page.webview.scenes_built_for_testing();

    // Under the pointer: wide.
    page.move_to(495., 60.);
    page.wait_for_pixel(490, 60, GREY);

    page.press(495., 60.);
    page.wait_for_pixel(490, 60, HELD);
    // 100 pixels of the pointer are 100 * 1500 / 373 of the page.
    // The thumb of 125 pixels now begins at 101.
    page.move_to(495., 160.);
    page.wait_for_pixel(490, 200, HELD);
    page.wait_for_pixel(490, 60, [230, 230, 230]);
    // Outside the window, and beyond the end.
    page.move_to(900., 2000.);
    page.wait_for_pixel(490, 480, HELD);
    page.move_to(495., 60.);
    page.wait_for_pixel(490, 60, HELD);
    page.move_to(495., 160.);
    page.release(495., 160.);
    page.wait_for_pixel(490, 200, GREY);
    page.move_to(200., 200.);
    page.wait_for_pixel(495, 200, GREY);
    page.wait_for_pixel(490, 200, WHITE);

    // 200 pixels of the page move the thumb from 101 to 151.
    page.wheel(495., 300.);
    page.wait_for_pixel(495, 120, WHITE);
    page.wait(Duration::from_millis(500));
    assert_eq!(
        page.webview.scenes_built_for_testing(),
        scenes,
        "scrolling or the pointer built a scene"
    );
    let scrolled = page.number("scrollY");
    assert!(
        (scrolled - (100. * 1500. / 373. + 200.)).abs() < 2.,
        "{scrolled}"
    );

    // A page that gets longer has a shorter thumb.
    page.run("document.body.style.height = '20000px'");
    page.servo_test
        .spin(|| page.webview.scenes_built_for_testing() == scenes);
}

#[test]
fn the_zone_is_not_the_pages() {
    let page = Page::open(
        "<div id=edge style='position:fixed;right:0;top:0;width:100px;height:500px'></div>",
    );
    let hovered = "document.getElementById('edge').matches(':hover')";
    page.move_to(450., 60.);
    page.servo_test
        .spin(|| page.webview.cursor() != Cursor::Named(servo::NamedCursor::Text));
    assert_eq!(page.run(hovered), JSValue::Boolean(true));
    page.run("told.length = 0");

    page.move_to(495., 300.);
    page.servo_test
        .spin(|| page.webview.cursor() != Cursor::default());
    // On the track, by every button: nothing moves and nothing is told.
    for button in [
        MouseButton::Primary,
        MouseButton::Secondary,
        MouseButton::Auxiliary,
    ] {
        page.button(MouseButtonAction::Down, button, 495., 300.);
        page.button(MouseButtonAction::Up, button, 495., 300.);
    }
    page.move_to(496., 310.);
    page.settle();
    assert_eq!(page.run(hovered), JSValue::Boolean(false));
    assert_eq!(page.run("told.join()"), JSValue::String("".into()));
    assert_eq!(page.number("scrollY"), 0.);
    assert_eq!(page.webview.cursor(), Cursor::default());

    // A drag that began on the page goes on through the zone.
    page.move_to(450., 60.);
    page.press(450., 60.);
    page.move_to(495., 60.);
    page.release(495., 60.);
    page.settle();
    assert_eq!(
        page.run("told.filter((it) => it.includes('495')).join()"),
        JSValue::String("mousemove 495 60,mouseup 495 60".into())
    );
    assert_eq!(page.number("scrollY"), 0.);
}

#[test]
fn a_page_that_prevents_the_wheel_still_can_in_the_zone() {
    let page = Page::open(
        "<script>addEventListener('wheel', (e) => { told.push('wheel'); e.preventDefault(); }, \
         { passive: false })</script>",
    );
    page.move_to(495., 60.);
    page.wheel(495., 60.);
    page.settle();
    assert_eq!(page.run("told.includes('wheel')"), JSValue::Boolean(true));
    assert_eq!(page.number("scrollY"), 0.);
}

#[test]
fn the_bar_follows_the_wheel_and_a_drag_while_script_is_busy() {
    let page = Page::open("");
    page.wait_for_pixel(495, 60, GREY);
    page.webview.evaluate_javascript(
        "{ const end = Date.now() + 10000; while (Date.now() < end) {} }",
        |_| {},
    );
    page.wait(Duration::from_millis(100));
    let busy_since = Instant::now();
    page.wheel(250., 250.);
    // 200 of 1,500 pixels: the thumb begins at 51, and the red line is gone.
    page.wait_for_pixel(495, 40, WHITE);
    page.wait_for_pixel(250, 50, WHITE);
    page.press(495., 60.);
    page.move_to(495., 360.);
    page.wait_for_pixel(490, 400, HELD);
    page.release(495., 360.);
    assert!(
        busy_since.elapsed() < Duration::from_secs(8),
        "the script was waited for"
    );
}

#[test]
fn a_drag_ends_when_the_web_view_loses_the_focus() {
    let page = Page::open("");
    page.wait_for_pixel(495, 60, GREY);
    page.press(495., 60.);
    page.move_to(495., 160.);
    page.settle();
    let dragged_to = page.number("scrollY");
    assert!(dragged_to > 0.);
    // The release never comes.
    page.webview.set_focused(false);
    page.move_to(495., 360.);
    page.settle();
    assert_eq!(page.number("scrollY"), dragged_to);
}

#[test]
fn a_page_that_is_too_wide_has_a_bar_at_its_lower_edge() {
    let page = Page::open("<div style='width: 1000px; height: 1px'></div>");
    page.wait_for_pixel(60, 495, GREY);
    // The corner is free.
    assert_eq!(page.pixel(495, 495), WHITE);
    page.press(60., 495.);
    page.move_to(460., 495.);
    page.release(460., 495.);
    page.settle();
    assert_eq!(page.number("scrollX"), 500.);
    assert_eq!(page.number("scrollY"), 0.);
}

#[test]
fn zoomed_with_two_fingers_a_drag_moves_the_view_and_the_page() {
    let page = Page::open("");
    page.webview.adjust_pinch_zoom(2., DevicePoint::new(0., 0.));
    page.servo_test
        .spin(|| page.number("visualViewport.scale") != 2.);
    // The way is 1,500 of the page and 250 of the view; the thumb is 500 * 250 / 2,000.
    page.wait_for_pixel(495, 60, GREY);
    // Below it is the page, which shows its red line twice as large.
    assert_eq!(page.pixel(495, 70), [255, 0, 0]);
    page.press(495., 30.);
    page.move_to(495., 900.);
    page.release(495., 900.);
    page.settle();
    assert_eq!(page.number("scrollY"), 1500.);
    assert_eq!(page.number("visualViewport.offsetTop"), 250.);
    page.wait_for_pixel(495, 480, GREY);
    // And back, all the way.
    page.press(495., 480.);
    page.move_to(495., -900.);
    page.release(495., -900.);
    page.settle();
    assert_eq!(page.number("scrollY"), 0.);
    assert_eq!(page.number("visualViewport.offsetTop"), 0.);
}

/// What a page measures of its width.
const WIDTHS: &str = "`${innerWidth} ${document.documentElement.clientWidth} \
    ${document.body.clientWidth} ${matchMedia('(width: 500px)').matches}`";

#[test]
fn a_page_measures_the_same_with_the_bar() {
    let page = Page::open("");
    assert_eq!(page.run(WIDTHS), JSValue::String("500 500 500 true".into()));
}

#[test]
fn a_page_measures_the_same_without_the_bar() {
    let page = Page::open_with("", false);
    assert_eq!(page.run(WIDTHS), JSValue::String("500 500 500 true".into()));
    assert_eq!(page.pixel(495, 60), WHITE);
}

/// What a page can learn of colours, of its size and of the person's wishes.
const ANSWERS: &str = r#"(() => {
  const queries = ["(prefers-color-scheme: dark)", "(prefers-contrast: more)",
    "(prefers-contrast: less)", "(prefers-contrast: custom)", "(forced-colors: active)",
    "(prefers-reduced-motion: reduce)", "(width: 500px)", "(hover: hover)"];
  const told = queries.map((query) => matchMedia(query).matches);
  const probe = document.createElement("div");
  document.body.append(probe);
  for (const name of ["Canvas", "CanvasText", "ButtonFace", "ButtonText", "Highlight",
      "HighlightText", "AccentColor", "LinkText", "GrayText"]) {
    probe.style.color = name;
    told.push(getComputedStyle(probe).color);
  }
  probe.remove();
  const root = document.documentElement;
  told.push(innerWidth, innerHeight, outerWidth, outerHeight, root.clientWidth,
    root.clientHeight, document.body.clientWidth, visualViewport.width, screen.colorDepth);
  return told.join();
})()"#;

const YELLOW: [u8; 3] = [255, 255, 0];
const NAVY: [u8; 3] = [0, 0, 128];

fn the_styles() -> [ScrollBarStyle; 3] {
    [
        ScrollBarStyle {
            wide: true,
            contrast: None,
        },
        ScrollBarStyle {
            wide: false,
            contrast: Some(ScrollBarColours {
                thumb: YELLOW,
                track: NAVY,
            }),
        },
        ScrollBarStyle::default(),
    ]
}

#[test]
fn the_wishes_of_the_system_show_at_once_and_the_page_is_not_told() {
    let page = Page::open(
        "<div id=edge style='position:fixed;right:0;top:200px;width:100px;height:300px'></div>",
    );
    page.wait_for_pixel(495, 60, GREY);
    let answers = page.run(ANSWERS);
    let scenes = page.webview.scenes_built_for_testing();
    let hovered = "document.getElementById('edge').matches(':hover')";
    // The zone begins at x = 486, whatever the system wishes.
    let zone = || {
        page.move_to(485., 300.);
        page.settle();
        assert_eq!(page.run(hovered), JSValue::Boolean(true));
        page.run("told.length = 0");
        page.move_to(486., 300.);
        page.button(MouseButtonAction::Down, MouseButton::Primary, 486., 300.);
        page.button(MouseButtonAction::Up, MouseButton::Primary, 486., 300.);
        page.settle();
        assert_eq!(page.run(hovered), JSValue::Boolean(false));
        assert_eq!(page.run("told.join()"), JSValue::String("".into()));
        page.move_to(200., 200.);
    };

    let [always, contrast, none] = the_styles();
    page.servo_test.servo().set_scroll_bar_style(always);
    // Wide without the pointer.
    page.wait_for_pixel(490, 60, GREY);
    assert_eq!(page.pixel(487, 300), WHITE);
    zone();
    assert_eq!(page.run(ANSWERS), answers);

    page.servo_test.servo().set_scroll_bar_style(contrast);
    page.wait_for_pixel(490, 60, YELLOW);
    page.wait_for_pixel(487, 300, NAVY);
    assert_eq!(page.pixel(485, 300), WHITE);
    zone();
    assert_eq!(page.run(ANSWERS), answers);

    page.servo_test.servo().set_scroll_bar_style(none);
    page.wait_for_pixel(490, 60, WHITE);
    page.wait_for_pixel(495, 60, GREY);
    page.wait_for_pixel(487, 300, WHITE);
    assert_eq!(
        page.webview.scenes_built_for_testing(),
        scenes,
        "a wish of the system built a scene"
    );

    // No animations: the window switches the glide off (`Engine::set_system_less_motion`).
    page.servo_test
        .servo()
        .set_preference("layout_scroll_glide_enabled", PrefValue::Bool(false));
    zone();
    assert_eq!(page.run(ANSWERS), answers);
}

#[test]
fn a_page_that_opens_later_has_the_bar_as_the_system_wishes() {
    // Set before there is a window to draw in.
    let [_, contrast, _] = the_styles();
    let page = Page::open_styled("", contrast);
    page.wait_for_pixel(490, 60, YELLOW);
    page.wait_for_pixel(487, 300, NAVY);
}
