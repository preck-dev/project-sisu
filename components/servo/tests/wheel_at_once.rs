// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A wheel or a finger moves a page without waiting for its script when no listener could
//! prevent it, and after a time limit when one could (issue #2467,
//! `docs/design/wheel-without-script.md`).

use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use embedder_traits::EventLoopWaker;
use servo::{
    DeviceIntRect, InputEvent, JSValue, Key, KeyState, KeyboardEvent, MouseButton,
    MouseButtonAction, MouseButtonEvent, NamedKey, Preferences, TouchEvent, TouchEventType,
    TouchId, TouchPointerType, WebView, WebViewBuilder, WebViewPoint, WheelDelta, WheelEvent,
    WheelMode,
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

/// When the engine asked for its event loop to be woken.
#[derive(Clone, Default)]
struct Wakes(Arc<Mutex<Vec<Instant>>>);

impl EventLoopWaker for Wakes {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {
        self.0.lock().unwrap().push(Instant::now());
    }
}

struct Page {
    servo_test: ServoTest,
    delegate: Rc<WebViewDelegateImpl>,
    webview: WebView,
}

impl Page {
    /// Open the page with a time limit that no test reaches: what moves here does not move
    /// because script took too long.
    fn open(more: &str) -> Self {
        Self::open_with_limit(more, 600_000)
    }

    fn open_with_limit(more: &str, limit: i64) -> Self {
        Self::open_with(more, limit, None)
    }

    fn open_with(more: &str, limit: i64, waker: Option<Wakes>) -> Self {
        let servo_test = ServoTest::new_with_builder(move |mut builder| {
            if let Some(waker) = waker {
                builder = builder.event_loop_waker(Box::new(waker));
            }
            let mut preferences = Preferences::default();
            preferences.network_proxy_mode = "none".into();
            preferences.input_event_script_wait_ms = limit;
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

    fn send_touch(&self, event_type: TouchEventType, (x, y): (f32, f32)) {
        self.webview
            .notify_input_event(InputEvent::Touch(TouchEvent::new(
                event_type,
                TouchId(1),
                WebViewPoint::Device(DevicePoint::new(x, y)),
                TouchPointerType::Touch,
            )));
    }

    /// Drag a finger from `(x, y)` 200 pixels up. In one move: `Paint` does not send a second
    /// one while script has not answered the first, and counts it as handled.
    fn drag(&self, (x, y): (f32, f32)) {
        self.send_touch(TouchEventType::Down, (x, y));
        self.send_touch(TouchEventType::Move, (x, y - 200.));
        self.send_touch(TouchEventType::Up, (x, y - 200.));
    }

    /// Keep the page's script busy for some seconds.
    fn keep_script_busy(&self) {
        self.webview.evaluate_javascript(
            "{ const end = Date.now() + 5000; while (Date.now() < end) {} }",
            |_| {},
        );
    }

    fn wait(&self, time: Duration) {
        let until = Instant::now() + time;
        self.servo_test.spin(|| Instant::now() < until);
    }

    /// Run `input` while a script runs, and expect the picture to move only when the time
    /// limit is over, and before script has answered.
    fn assert_moves_after_the_time_limit(&self, input: impl Fn(&Self)) {
        assert!(self.shows_the_top());
        self.keep_script_busy();
        let handled = self.delegate.input_events_handled.get();
        let sent = Instant::now();
        input(self);
        self.servo_test.spin(|| self.shows_the_top());
        assert!(
            sent.elapsed() >= Duration::from_millis(400),
            "did not wait for the script"
        );
        assert_eq!(
            self.delegate.input_events_handled.get(),
            handled,
            "the picture waited for the script"
        );
    }

    /// Turn the wheel while a script runs, and expect the picture to move before the script has
    /// answered the wheel.
    fn assert_moves_while_the_script_is_busy(&self) {
        assert!(self.shows_the_top());
        self.keep_script_busy();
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

/// A page whose listener for `event` leaves a long task behind it. `input` is sent, and its
/// answer is expected before that task has run.
fn assert_answered_before_the_tasks_that_wait(event: &str, input: InputEvent) {
    let page = Page::open(&format!(
        r#"<script>
          onmessage = () => {{
            const end = Date.now() + 5000;
            while (Date.now() < end) {{}}
            document.title = "done";
          }};
          addEventListener("{event}", () => postMessage("", "*"));
        </script>"#
    ));
    let handled = page.delegate.input_events_handled.get();
    page.webview.notify_input_event(input);
    page.servo_test
        .spin(|| page.delegate.input_events_handled.get() == handled);
    assert_ne!(
        page.webview.page_title().as_deref(),
        Some("done"),
        "the answer waited for the task"
    );
    // The listener did run: its task is still to come.
    page.servo_test
        .spin(|| page.webview.page_title().as_deref() != Some("done"));
}

#[test]
fn the_answer_to_a_key_does_not_wait_for_the_tasks_before_it() {
    assert_answered_before_the_tasks_that_wait(
        "keydown",
        InputEvent::Keyboard(KeyboardEvent::from_state_and_key(
            KeyState::Down,
            Key::Named(NamedKey::Escape),
        )),
    );
}

#[test]
fn the_answer_to_a_mouse_button_does_not_wait_for_the_tasks_before_it() {
    assert_answered_before_the_tasks_that_wait(
        "mousedown",
        InputEvent::MouseButton(MouseButtonEvent::new(
            MouseButtonAction::Down,
            MouseButton::Primary,
            DevicePoint::new(250., 250.).into(),
        )),
    );
}

/// An element over the top left corner of the page only.
const CORNER: &str = r#"<div id="corner"
    style="position: absolute; top: 0; left: 0; width: 100px; height: 100px"></div>
<script>corner.addEventListener("wheel", e => e.preventDefault())</script>"#;

#[test]
fn a_listener_elsewhere_does_not_hold_the_page() {
    Page::open(CORNER).assert_moves_while_the_script_is_busy();
}

#[test]
fn a_listener_on_an_element_holds_the_page_under_it_beside_a_free_place() {
    Page::open(CORNER).assert_holds_after("0", (50., 50.));
}

#[test]
fn a_listener_holds_what_is_positioned_outside_the_box_of_its_element() {
    Page::open(
        r#"<div id="outer" style="position: relative; width: 0; height: 0">
          <div style="position: absolute; top: -99px; left: 200px; width: 99px; height: 99px;
                      transform: translateY(200px); z-index: 2"></div>
        </div>"#,
    )
    .assert_holds_after(
        "outer.addEventListener('wheel', e => e.preventDefault()); 0",
        (250., 440.),
    );
}

/// A host whose child is shown inside a box of the shadow tree.
const SLOTTED: &str = r#"<div id="host" style="position: absolute; top: 200px; left: 200px">
  <div style="width: 100px; height: 100px"></div>
</div>
<script>
  host.attachShadow({ mode: "open" }).innerHTML = "<div><slot></slot></div>";
</script>"#;

#[test]
fn a_listener_in_a_shadow_tree_holds_what_is_slotted_into_it() {
    Page::open(SLOTTED).assert_holds_after(
        "host.shadowRoot.firstChild.addEventListener('wheel', e => e.preventDefault()); 0",
        (250., 250.),
    );
}

/// What layout knows of the listeners' elements is kept between pictures: an element that
/// gets under one of them later has to be found all the same.
#[test]
fn a_listener_holds_an_element_that_is_moved_under_its_element_later() {
    Page::open(
        r#"<div id="holder"></div>
        <script>holder.addEventListener("wheel", e => e.preventDefault())</script>"#,
    )
    .assert_holds_after("holder.append(area); 0", (250., 250.));
}

#[test]
fn a_listener_on_a_shadow_root_holds_the_page_under_its_host() {
    Page::open(SLOTTED).assert_holds_after(
        "host.shadowRoot.addEventListener('wheel', e => e.preventDefault()); 0",
        (250., 250.),
    );
}

#[test]
fn a_listener_on_the_root_element_that_is_not_passive_holds_the_page() {
    Page::open("").assert_holds_after(
        "document.documentElement.addEventListener('wheel', e => e.preventDefault(), \
         { passive: false }); 0",
        (250., 250.),
    );
}

#[test]
fn a_listener_that_is_removed_no_longer_holds_the_page() {
    Page::open(
        r#"<script>
          const prevent = e => e.preventDefault();
          addEventListener("wheel", prevent, { passive: false });
          area.addEventListener("wheel", prevent);
          area.onwheel = prevent;
          removeEventListener("wheel", prevent);
          area.removeEventListener("wheel", prevent);
          area.onwheel = null;
        </script>"#,
    )
    .assert_moves_while_the_script_is_busy();
}

/// A listener that could prevent a scroll, and does not.
const LISTENING: &str = r#"<script>
  area.addEventListener("wheel", () => {});
  area.addEventListener("touchmove", () => {});
</script>"#;

#[test]
fn a_wheel_that_script_does_not_answer_moves_the_page_after_the_time_limit() {
    Page::open_with_limit(LISTENING, 400)
        .assert_moves_after_the_time_limit(|page| page.send_wheel((250., 250.)));
}

#[test]
fn a_finger_that_script_does_not_answer_moves_the_page_after_the_time_limit() {
    Page::open_with_limit(LISTENING, 400)
        .assert_moves_after_the_time_limit(|page| page.drag((250., 400.)));
}

#[test]
fn a_page_without_a_listener_follows_a_finger_while_its_script_is_busy() {
    let page = Page::open("");
    page.keep_script_busy();
    let handled = page.delegate.input_events_handled.get();
    page.drag((250., 400.));
    page.servo_test.spin(|| page.shows_the_top());
    assert_eq!(
        page.delegate.input_events_handled.get(),
        handled,
        "the picture waited for the script"
    );
}

/// Drag over an element whose listener for `event` prevents, and expect the page to stay.
fn assert_touch_listener_holds(event: &str) {
    let page = Page::open(&format!(
        "<script>area.addEventListener('{event}', e => e.preventDefault())</script>"
    ));
    let handled = page.delegate.input_events_handled.get();
    page.drag((250., 400.));
    page.servo_test
        .spin(|| page.delegate.input_events_handled.get() < handled + 3);
    page.wait(Duration::from_millis(500));
    assert!(page.shows_the_top(), "{event}");
}

#[test]
fn a_touchstart_listener_that_prevents_holds_the_page() {
    assert_touch_listener_holds("touchstart");
}

#[test]
fn a_touchmove_listener_that_prevents_holds_the_page() {
    assert_touch_listener_holds("touchmove");
}

#[test]
fn a_finger_on_a_slider_does_not_move_the_page() {
    let page = Page::open(
        r#"<input type="range"
            style="position: absolute; top: 350px; left: 100px; width: 300px; height: 100px">"#,
    );
    page.keep_script_busy();
    page.drag((250., 400.));
    page.wait(Duration::from_millis(500));
    assert!(page.shows_the_top());
}

#[test]
fn a_finger_on_a_slider_with_a_passive_listener_does_not_move_the_page() {
    // A listener that is added to the slider must not take the slider's own hold away.
    let page = Page::open(
        r#"<input type="range"
            style="position: absolute; top: 350px; left: 100px; width: 300px; height: 100px">
        <script>
        document.querySelector('input').addEventListener('touchstart', () => {}, {passive: true});
        </script>"#,
    );
    page.keep_script_busy();
    page.drag((250., 400.));
    page.wait(Duration::from_millis(500));
    assert!(page.shows_the_top());
}

#[test]
fn the_event_loop_is_woken_when_the_time_limit_is_over() {
    // A window sleeps until it is woken, and while script is busy nothing else wakes it.
    let wakes = Wakes::default();
    let page = Page::open_with(LISTENING, 400, Some(wakes.clone()));
    page.keep_script_busy();
    page.wait(Duration::from_millis(500));
    let sent = Instant::now();
    page.send_wheel((250., 250.));
    std::thread::sleep(Duration::from_millis(1500));
    assert!(
        wakes
            .0
            .lock()
            .unwrap()
            .iter()
            .any(|wake| *wake >= sent + Duration::from_millis(400)),
        "nothing woke the event loop"
    );
}

#[test]
fn a_listener_on_the_root_element_holds_the_canvas_around_it() {
    // The point is on no box: the root element and the body end 100 pixels down.
    Page::open(
        r#"<style>html, body { height: 100px } #area { display: none }</style>
        <div style="position: absolute; top: 3000px; width: 1px; height: 1px"></div>"#,
    )
    .assert_holds_after(
        "document.documentElement.addEventListener('wheel', e => e.preventDefault(), \
         { passive: false }); 0",
        (400., 400.),
    );
}
