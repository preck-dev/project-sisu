// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A wheel moves a page without waiting for its script when no listener could prevent it
//! (issue #2467, `docs/design/wheel-without-script.md`).

use std::rc::Rc;
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use servo::{
    DeviceIntRect, InputEvent, JSValue, Preferences, WebView, WebViewBuilder, WheelDelta,
    WheelEvent, WheelMode,
};
use url::Url;
use webrender_api::units::DevicePoint;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready, wait_for_webview_scene_to_be_up_to_date,
};

/// A page of 3000 pixels, red for the first 299 of them, under an element that covers it.
const PAGE: &str = r#"<!DOCTYPE html>
<style>
  body { margin: 0; height: 3000px; }
  #top { height: 299px; background: rgb(255, 0, 0); }
  #area { position: absolute; top: 0; left: 0; width: 100%; height: 3000px; }
  iframe { position: absolute; top: 320px; left: 320px; width: 160px; height: 160px; border: 0; }
</style>
<div id="top"></div>
<div id="area"></div>"#;

struct Page {
    servo_test: ServoTest,
    delegate: Rc<WebViewDelegateImpl>,
    webview: WebView,
}

impl Page {
    fn open(more: &str) -> Self {
        let servo_test = ServoTest::new_with_builder(|builder| {
            let mut preferences = Preferences::default();
            preferences.network_proxy_mode = "none".into();
            builder.preferences(preferences)
        });
        servo_test.set_deadline(Duration::from_secs(60));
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

    /// Turn the wheel so that the page goes 200 pixels down.
    fn send_wheel(&self, (x, y): (f32, f32)) {
        let delta = WheelDelta {
            x: 0.,
            y: -200.,
            z: 0.,
            mode: WheelMode::DeltaPixel,
        };
        let event = WheelEvent::new(delta, DevicePoint::new(x, y).into(), Default::default());
        self.webview.notify_input_event(InputEvent::Wheel(event));
    }

    /// Whether the picture still shows the top of the page.
    fn shows_the_top(&self) -> bool {
        let image = self
            .servo_test
            .rendering_context
            .read_to_image(DeviceIntRect::from_size((500, 500).into()))
            .expect("Could not read the picture");
        let pixel = image.get_pixel(250, 150).0;
        pixel[0] > 200 && pixel[1] < 80
    }

    /// Turn the wheel while a script runs, and expect the picture to move before the script has
    /// answered the wheel.
    fn assert_moves_while_the_script_is_busy(&self) {
        assert!(self.shows_the_top());
        self.webview.evaluate_javascript(
            "{ const end = Date.now() + 5000; while (Date.now() < end) {} }",
            |_| {},
        );
        let handled = self.delegate.input_events_handled.get();
        self.send_wheel((250., 250.));
        self.servo_test.spin(|| self.shows_the_top());
        // Without this change the page moves only when the answer is here.
        assert_eq!(
            self.delegate.input_events_handled.get(),
            handled,
            "the picture waited for the script"
        );
        // The page is still told of the wheel.
        self.servo_test
            .spin(|| self.delegate.input_events_handled.get() == handled);
    }

    /// Run `add`, which adds a listener that prevents the wheel, and expect the next wheel to
    /// move nothing.
    fn assert_holds_after(&self, add: &str, point: (f32, f32)) {
        self.run(add);
        wait_for_webview_scene_to_be_up_to_date(&self.servo_test, &self.webview);
        let handled = self.delegate.input_events_handled.get();
        self.send_wheel(point);
        self.servo_test
            .spin(|| self.delegate.input_events_handled.get() == handled);
        let until = Instant::now() + Duration::from_millis(500);
        self.servo_test.spin(|| Instant::now() < until);
        assert_eq!(self.run("scrollY"), JSValue::Number(0.), "{add}");
        assert!(self.shows_the_top(), "{add}");
    }
}

#[test]
fn a_page_without_a_listener_moves_while_its_script_is_busy() {
    Page::open("").assert_moves_while_the_script_is_busy();
}

#[test]
fn passive_listeners_do_not_hold_the_page() {
    // On the window, the document and the body a listener is passive unless it says otherwise.
    Page::open(
        r#"<script>
          addEventListener("wheel", () => {});
          onwheel = () => {};
          document.addEventListener("wheel", () => {});
          document.documentElement.addEventListener("wheel", () => {});
          document.body.addEventListener("wheel", () => {});
          area.addEventListener("wheel", () => {}, { passive: true });
          area.addEventListener("click", () => {});
        </script>"#,
    )
    .assert_moves_while_the_script_is_busy();
}

#[test]
fn the_answer_to_a_wheel_does_not_wait_for_the_tasks_before_it() {
    // The listener could prevent the scroll, and leaves a long task behind it.
    let page = Page::open(
        r#"<script>
          onmessage = () => {
            const end = Date.now() + 5000;
            while (Date.now() < end) {}
            document.title = "done";
          };
          addEventListener("wheel", () => postMessage("", "*"), { passive: false });
        </script>"#,
    );
    page.send_wheel((250., 250.));
    page.servo_test.spin(|| page.shows_the_top());
    assert_ne!(
        page.webview.page_title().as_deref(),
        Some("done"),
        "the scroll waited for the task"
    );
}

#[test]
fn a_listener_on_the_window_holds_the_page() {
    Page::open("").assert_holds_after(
        "addEventListener('wheel', e => e.preventDefault(), { passive: false }); 0",
        (250., 250.),
    );
}

#[test]
fn a_listener_on_an_element_holds_the_page() {
    Page::open("").assert_holds_after(
        "area.addEventListener('wheel', e => e.preventDefault()); 0",
        (250., 250.),
    );
}

#[test]
fn a_handler_on_an_element_holds_the_page() {
    Page::open("").assert_holds_after("area.onwheel = e => e.preventDefault(); 0", (250., 250.));
}

#[test]
fn a_listener_that_comes_with_an_adopted_element_holds_the_page() {
    Page::open("<iframe></iframe>").assert_holds_after(
        "const other = document.querySelector('iframe').contentDocument.createElement('div');
         other.addEventListener('wheel', e => e.preventDefault());
         other.id = 'area';
         area.replaceWith(other); 0",
        (250., 250.),
    );
}

#[test]
fn a_listener_in_a_frame_holds_the_page_under_the_frame() {
    let frame = "<iframe srcdoc=\"<script>addEventListener('wheel', e => e.preventDefault(), \
                 { passive: false })</script>\"></iframe>";
    Page::open(frame).assert_holds_after("0", (400., 400.));
}
