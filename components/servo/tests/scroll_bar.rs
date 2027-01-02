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
    Code, Cursor, DeviceIntRect, InputEvent, JSValue, Key, KeyState, KeyboardEvent, Location,
    Modifiers, MouseButton, MouseButtonAction, MouseButtonEvent, MouseMoveEvent, NamedKey,
    PrefValue, Preferences, ScrollBarColours, ScrollBarStyle, WebView, WebViewBuilder, WheelDelta,
    WheelEvent, WheelMode,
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

    fn key(&self, state: KeyState, key: NamedKey, code: Code, modifiers: Modifiers) {
        self.webview
            .notify_input_event(InputEvent::Keyboard(KeyboardEvent::new_without_event(
                state,
                Key::Named(key),
                code,
                Location::Standard,
                modifiers,
                false,
                false,
            )));
    }

    /// Wait until the page is at `offset` along this axis, and see that it stays there.
    fn stays_at(&self, scroll: &str, offset: f64) {
        self.servo_test.spin_for(
            || format!("{scroll} to be {offset}, not {}", self.number(scroll)),
            || (self.number(scroll) - offset).abs() >= 1.,
        );
        self.wait(Duration::from_millis(500));
        let stayed = self.number(scroll);
        assert!((stayed - offset).abs() < 1., "{scroll} went on to {stayed}");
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
    page.move_to(600., 2000.);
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
    // On the track, by the other buttons: nothing moves and nothing is told.
    for button in [MouseButton::Secondary, MouseButton::Auxiliary] {
        page.button(MouseButtonAction::Down, button, 495., 300.);
        page.button(MouseButtonAction::Up, button, 495., 300.);
    }
    page.move_to(496., 310.);
    page.settle();
    assert_eq!(page.run(hovered), JSValue::Boolean(false));
    assert_eq!(page.run("told.join()"), JSValue::String("".into()));
    assert_eq!(page.number("scrollY"), 0.);
    assert_eq!(page.webview.cursor(), Cursor::default());

    // Nor is the page told of the press that scrolls it.
    page.press(495., 300.);
    page.release(495., 300.);
    page.stays_at("scrollY", 348.);
    assert_eq!(page.run("told.join()"), JSValue::String("".into()));
    page.run("scrollTo(0, 0)");
    page.settle();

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
    // Below it is the page, which shows its red line twice as large. Script hears of the zoom
    // before the picture shows it, and the picture from before has a grey thumb of 125 at 60
    // and at 70: only the red says that this is the zoomed one.
    page.wait_for_pixel(495, 70, [255, 0, 0]);
    assert_eq!(page.pixel(495, 60), GREY);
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

#[test]
fn a_press_on_the_track_goes_as_far_as_the_page_down_key() {
    let page = Page::open("");
    page.wait_for_pixel(495, 60, GREY);
    let down = |state| {
        page.key(
            state,
            NamedKey::PageDown,
            Code::PageDown,
            Modifiers::empty(),
        )
    };
    down(KeyState::Down);
    down(KeyState::Up);
    page.stays_at("scrollY", 348.);
    page.press(495., 400.);
    page.release(495., 400.);
    page.stays_at("scrollY", 696.);
    // Above the thumb, which is at 174, it goes up.
    page.press(495., 60.);
    page.release(495., 60.);
    page.stays_at("scrollY", 348.);
}

#[test]
fn a_held_track_stops_when_the_thumb_is_under_the_pointer() {
    let page = Page::open("<style>body { height: 20000px }</style>");
    page.wait_for_pixel(495, 10, GREY);
    // The thumb is 32 pixels long and goes 466, for a range of 19,500. After eight steps of
    // 348 it begins at 68, after nine at 76: the pointer at 105 is then on it.
    page.press(495., 105.);
    page.stays_at("scrollY", 9. * 348.);
    page.release(495., 105.);
    page.stays_at("scrollY", 9. * 348.);
}

#[test]
fn a_held_track_stops_when_the_button_is_let_go() {
    let page = Page::open("<style>body { height: 1000000px }</style>");
    page.wait_for_pixel(495, 10, GREY);
    let pressed = Instant::now();
    page.press(495., 400.);
    page.servo_test.spin(|| page.number("scrollY") < 3. * 348.);
    assert!(pressed.elapsed() >= Duration::from_millis(250));
    page.release(495., 400.);
    page.wait(Duration::from_millis(500));
    let stopped = page.number("scrollY");
    page.wait(Duration::from_millis(500));
    assert_eq!(page.number("scrollY"), stopped);
}

#[test]
fn a_held_track_stops_at_the_end_of_the_page() {
    let page = Page::open("");
    page.wait_for_pixel(495, 60, GREY);
    page.press(495., 499.);
    page.stays_at("scrollY", 1500.);
    // At the other end of the track: it does not turn round.
    page.move_to(495., 0.);
    page.stays_at("scrollY", 1500.);
    page.release(495., 0.);
}

#[test]
fn a_press_on_the_lower_track_goes_sideways() {
    let page = Page::open("<div style='width: 2000px; height: 1px'></div>");
    page.wait_for_pixel(60, 495, GREY);
    page.press(400., 495.);
    page.release(400., 495.);
    page.stays_at("scrollX", 348.);
    assert_eq!(page.number("scrollY"), 0.);
}

#[test]
fn with_shift_the_thumb_comes_to_the_pointer_and_can_be_dragged() {
    let page = Page::open("");
    page.wait_for_pixel(495, 60, GREY);
    page.key(
        KeyState::Down,
        NamedKey::Shift,
        Code::ShiftLeft,
        Modifiers::empty(),
    );
    // The thumb of 125 pixels goes 373: its middle at 300 has it begin 236.5 down.
    page.press(495., 300.);
    page.stays_at("scrollY", (236.5_f64 * 1500. / 373.).round());
    page.wait_for_pixel(490, 300, HELD);
    page.move_to(495., 250.);
    page.stays_at("scrollY", (186.5_f64 * 1500. / 373.).round());
    page.release(495., 250.);
    page.key(
        KeyState::Up,
        NamedKey::Shift,
        Code::ShiftLeft,
        Modifiers::empty(),
    );
    // Without Shift again: a step of a page.
    page.press(495., 10.);
    page.release(495., 10.);
    page.stays_at("scrollY", (186.5_f64 * 1500. / 373.).round() - 348.);

    // Where the page was not given the key, the embedder says it.
    page.webview.set_shift_held(true);
    page.press(495., 499.);
    page.release(495., 499.);
    page.stays_at("scrollY", 1500.);
}

#[test]
fn far_beside_the_bar_a_drag_goes_back_on_windows_only() {
    let page = Page::open("");
    page.wait_for_pixel(495, 60, GREY);
    page.press(495., 60.);
    page.move_to(495., 160.);
    let dragged = (100_f64 * 1500. / 373.).round();
    page.stays_at("scrollY", dragged);
    page.move_to(300., 160.);
    let beside = if cfg!(target_os = "windows") {
        0.
    } else {
        dragged
    };
    page.stays_at("scrollY", beside);
    page.move_to(495., 160.);
    page.stays_at("scrollY", dragged);
    page.release(300., 160.);
    page.stays_at("scrollY", beside);
}

#[test]
fn no_bar_while_a_part_of_the_page_fills_the_screen() {
    let page = Page::open(
        "<button id=b style='width:200px;height:50px' onclick='this.requestFullscreen()'>b\
         </button>",
    );
    page.wait_for_pixel(495, 60, GREY);
    page.move_to(20., 120.);
    page.press(20., 120.);
    page.release(20., 120.);
    page.servo_test
        .spin(|| page.run("document.fullscreenElement !== null") != JSValue::Boolean(true));
    page.settle();
    assert_ne!(page.pixel(495, 60), GREY);
    // The press is the page's.
    page.run("told.length = 0");
    page.press(495., 300.);
    page.release(495., 300.);
    page.settle();
    assert_eq!(
        page.run("told.some((it) => it === 'mousedown 495 300')"),
        JSValue::Boolean(true)
    );
    page.webview.exit_fullscreen();
    page.wait_for_pixel(495, 60, GREY);
}

#[test]
fn a_drag_at_200_percent_follows_the_thumb() {
    let page = Page::open("");
    page.webview.set_hidpi_scale_factor(euclid::Scale::new(2.));
    page.servo_test.spin(|| page.number("innerWidth") != 250.);
    page.settle();
    // The thumb is 8 wide at 6 from the edge, and 64 long. The page is 400 wide, so there is
    // a bar at the lower edge too, and the track is 472.
    page.wait_for_pixel(488, 40, GREY);
    page.press(488., 30.);
    page.move_to(488., 130.);
    page.release(488., 130.);
    // 1,750 of the page for 404 of the thumb's way.
    page.stays_at("scrollY", (100_f64 * 1750. / 404.).round());
}

#[test]
fn hover_in_a_frame_ends_on_the_bar() {
    let page = Page::open(
        "<iframe style='position:fixed;right:0;top:0;width:100px;height:500px;border:0' \
         srcdoc='<body style=\"margin:0;height:500px;cursor:pointer\">x'></iframe>",
    );
    page.settle();
    let hovered = "document.querySelector('iframe').contentDocument.body.matches(':hover')";
    page.move_to(440., 300.);
    page.servo_test
        .spin(|| page.run(hovered) != JSValue::Boolean(true));
    page.move_to(495., 300.);
    page.servo_test
        .spin(|| page.run(hovered) != JSValue::Boolean(false));
    page.settle();
    assert_eq!(page.webview.cursor(), Cursor::default());
    // And back: the page's own pointer comes again.
    page.move_to(440., 300.);
    page.servo_test
        .spin(|| page.webview.cursor() != Cursor::Named(servo::NamedCursor::Pointer));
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
        "<div id=edge style='position:fixed;right:0;top:0;width:100px;height:500px'></div>",
    );
    page.wait_for_pixel(495, 60, GREY);
    let answers = page.run(ANSWERS);
    let scenes = page.webview.scenes_built_for_testing();
    let hovered = "document.getElementById('edge').matches(':hover')";
    // The zone begins at x = 486, whatever the system wishes. The press is on the thumb: on the
    // track it would scroll the page.
    let zone = || {
        page.move_to(485., 60.);
        page.settle();
        assert_eq!(page.run(hovered), JSValue::Boolean(true));
        page.run("told.length = 0");
        page.move_to(486., 60.);
        page.button(MouseButtonAction::Down, MouseButton::Primary, 486., 60.);
        page.button(MouseButtonAction::Up, MouseButton::Primary, 486., 60.);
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

/// Give the root element these classes.
fn set_classes(page: &Page, classes: &str) {
    page.run(&format!("document.documentElement.className = '{classes}'"));
}

const SITE_STYLES: &str = "<style>
  html.none { scrollbar-width: none }
  html.thin { scrollbar-width: thin }
  html.colour { scrollbar-color: red blue }
  html.hide::-webkit-scrollbar { display: none }
  html.flat::-webkit-scrollbar { width: 0 }
  html.low::-webkit-scrollbar { height: 0 }
  body.hide::-webkit-scrollbar { display: none }
</style>";

#[test]
fn a_site_can_hide_the_bar_and_have_it_back() {
    let page = Page::open(SITE_STYLES);
    page.wait_for_pixel(495, 60, GREY);
    // Each case changes what the one before showed. Where only a pseudo-element changes, no
    // style of an element does.
    for (classes, shown) in [
        ("none", false),
        ("", true),
        ("hide", false),
        ("", true),
        ("flat", false),
        // The height is that of the lower bar.
        ("low", true),
        ("hide", false),
        // `scrollbar-width` and `scrollbar-color` win over the older pseudo-element.
        ("hide thin", true),
        ("hide", false),
        ("hide colour", true),
        ("hide", false),
    ] {
        set_classes(&page, classes);
        page.wait_for_pixel(495, 60, if shown { GREY } else { WHITE });
    }

    // What `<body>` says does not go for the page.
    set_classes(&page, "");
    page.wait_for_pixel(495, 60, GREY);
    page.run("document.body.className = 'hide'");
    page.settle();
    assert_eq!(page.pixel(495, 60), GREY);

    // A style sheet that comes, and goes, with no change to any element's own style.
    page.run(
        "const sheet = document.createElement('style'); sheet.id = 'late'; \
         sheet.textContent = '::-webkit-scrollbar { display: none }'; \
         document.head.append(sheet)",
    );
    page.wait_for_pixel(495, 60, WHITE);
    page.run("document.getElementById('late').remove()");
    page.wait_for_pixel(495, 60, GREY);
}

#[test]
fn a_page_without_a_bar_keeps_the_pointer_and_scrolls() {
    let page = Page::open("<style>html { scrollbar-width: none }</style>");
    page.settle();
    assert_eq!(page.pixel(495, 60), WHITE);
    page.press(495., 60.);
    page.release(495., 60.);
    page.settle();
    let told = page.run("told.filter((it) => it.startsWith('mousedown')).join()");
    assert_eq!(told, JSValue::String("mousedown 495 60".into()));
    page.wheel(200., 200.);
    page.stays_at("scrollY", 200.);
    page.run("scrollTo(0, 700)");
    page.stays_at("scrollY", 700.);
}

#[test]
fn a_thin_bar_is_narrower_under_the_pointer() {
    let page = Page::open("<style>html { scrollbar-width: thin }</style>");
    // At rest it is as on every page.
    page.wait_for_pixel(495, 60, GREY);
    assert_eq!(page.pixel(492, 60), WHITE);
    page.move_to(495., 60.);
    // 6 pixels from x = 491, and the light line beside them.
    page.wait_for_pixel(492, 60, GREY);
    assert_eq!(page.pixel(490, 60), WHITE);
}

#[test]
fn a_width_or_height_of_nothing_hides_one_bar() {
    let page = Page::open(&format!(
        "{SITE_STYLES}<div style='width: 1000px; height: 1px'></div>"
    ));
    page.wait_for_pixel(495, 60, GREY);
    page.wait_for_pixel(60, 495, GREY);
    set_classes(&page, "flat");
    page.wait_for_pixel(495, 60, WHITE);
    page.wait_for_pixel(60, 495, GREY);
    set_classes(&page, "low");
    page.wait_for_pixel(60, 495, WHITE);
    page.wait_for_pixel(495, 60, GREY);
}

#[test]
fn a_site_is_told_that_scrollbar_width_is_known() {
    let page = Page::open("<style>html { scrollbar-width: thin }</style>");
    let computed = page.run("getComputedStyle(document.documentElement).scrollbarWidth");
    assert_eq!(computed, JSValue::String("thin".into()));
    let supported = page.run("CSS.supports('selector(::-webkit-scrollbar)')");
    assert_eq!(supported, JSValue::Boolean(true));
}
