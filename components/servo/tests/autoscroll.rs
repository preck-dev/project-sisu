// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the engine gives an embedder that scrolls with the middle button (issue #1227): which
//! presses the page leaves to it, the links clicked with that button, and the scrolling.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::header::{CONTENT_TYPE, HeaderValue};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{
    AutoscrollAxes, DeviceIntRect, InputEvent, InputEventId, JSValue, MouseButton,
    MouseButtonAction, MouseButtonEvent, Preferences, WebView, WebViewBuilder,
};
use url::Url;
use webrender_api::units::{DevicePoint, DeviceVector2D};

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready, wait_for_webview_scene_to_be_up_to_date,
};

/// A page of 3000 pixels that cannot go sideways, red for the first 299 of them. At the left
/// an inner area that can go sideways by 100 and not up, and beside it a link.
const PAGE: &str = r#"<!DOCTYPE html>
<style>
  body { margin: 0; height: 3000px; }
  #top { height: 299px; background: rgb(255, 0, 0); }
  #inner { position: absolute; top: 320px; left: 0; width: 100px; height: 100px; overflow: auto; }
  #inner div { width: 200px; height: 50px; }
  a { position: absolute; top: 320px; left: 200px; width: 100px; height: 100px; }
</style>
<div id="top"></div>
<div id="inner"><div></div></div>
<a href="https://example.org/a">a link</a>
<script>
  for (const type of ["pointerdown", "mousedown", "auxclick"]) {
    addEventListener(type, (event) => {
      if (window.prevent == type) {
        event.preventDefault();
      }
    });
  }
</script>"#;

/// A plain part of the page, the inner area and the link.
const ON_PAGE: (f32, f32) = (400., 400.);
const ON_INNER: (f32, f32) = (50., 350.);
const ON_LINK: (f32, f32) = (250., 350.);

struct Page {
    servo_test: ServoTest,
    delegate: Rc<WebViewDelegateImpl>,
    webview: WebView,
}

impl Page {
    fn open_document(document: &str) -> Self {
        let url = format!("data:text/html,{}", document.replace('#', "%23"));
        Self::open_url(Url::parse(&url).unwrap())
    }

    fn engine() -> ServoTest {
        ServoTest::new_with_builder(|builder| {
            let mut preferences = Preferences::default();
            preferences.network_proxy_mode = "none".into();
            builder.preferences(preferences)
        })
    }

    fn open_url(url: Url) -> Self {
        Self::open_in(Self::engine(), url)
    }

    fn open_in(servo_test: ServoTest, url: Url) -> Self {
        servo_test.set_deadline(Duration::from_secs(60));
        let delegate = Rc::new(WebViewDelegateImpl::default());
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(url)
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

    fn open() -> Self {
        Self::open_document(PAGE)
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

    /// Click with the middle button, and wait until the page had both events.
    /// Returns the number of the press.
    fn middle_click(&self, (x, y): (f32, f32)) -> InputEventId {
        let [press, _] = [MouseButtonAction::Down, MouseButtonAction::Up].map(|action| {
            let handled = self.delegate.input_events_handled.get();
            let id =
                self.webview
                    .notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(
                        action,
                        MouseButton::Auxiliary,
                        DevicePoint::new(x, y).into(),
                    )));
            self.servo_test
                .spin(|| self.delegate.input_events_handled.get() == handled);
            id
        });
        // What the page's thread sent to the embedder has arrived by now.
        self.run("1");
        press
    }

    fn start(&self, (x, y): (f32, f32)) -> Option<AutoscrollAxes> {
        self.webview.start_autoscroll(DevicePoint::new(x, y))
    }

    fn speed(&self, x: f32, y: f32) {
        self.webview.set_autoscroll_speed(DeviceVector2D::new(x, y));
    }

    fn wait_for(&self, condition: &str) {
        while self.run(condition) != JSValue::Boolean(true) {
            self.servo_test.servo().spin_event_loop();
        }
    }

    fn rest(&self) {
        let until = Instant::now() + Duration::from_millis(400);
        self.servo_test.spin(|| Instant::now() < until);
    }
}

#[test]
fn a_press_on_a_plain_part_of_the_page_is_left_to_the_embedder() {
    let page = Page::open();
    let press = page.middle_click(ON_PAGE);
    assert_eq!(page.delegate.middle_presses.get(), 1);
    assert_eq!(page.delegate.middle_press.get(), Some(press));
    assert!(page.delegate.middle_links.borrow().is_empty());
}

#[test]
fn a_page_that_prevents_the_press_keeps_the_button() {
    let page = Page::open();
    for prevented in ["pointerdown", "mousedown"] {
        page.run(&format!("window.prevent = '{prevented}'"));
        page.middle_click(ON_PAGE);
        assert_eq!(page.delegate.middle_presses.get(), 0, "{prevented}");
    }
}

#[test]
fn a_click_on_a_link_is_told_of_and_is_not_left_for_scrolling() {
    let page = Page::open();
    page.middle_click(ON_LINK);
    assert_eq!(page.delegate.middle_presses.get(), 0);
    let links: Vec<String> = page
        .delegate
        .middle_links
        .borrow()
        .iter()
        .map(|(link, _)| link.to_string())
        .collect();
    assert_eq!(links, ["https://example.org/a"]);

    // The page that prevents the click keeps the link from opening.
    page.run("window.prevent = 'auxclick'");
    page.middle_click(ON_LINK);
    assert_eq!(page.delegate.middle_links.borrow().len(), 1);
}

#[test]
fn a_link_in_a_frame_is_told_of_with_the_address_of_the_frame() {
    let page = Page::open_document(
        r#"<!DOCTYPE html>
<style>body { margin: 0; } iframe { border: 0; width: 500px; height: 500px; }</style>
<iframe src="data:text/html,<a href='https://example.org/a' style='position: fixed; inset: 0'>a</a>"></iframe>"#,
    );
    page.middle_click(ON_PAGE);
    let links = page.delegate.middle_links.borrow();
    let [(link, document)] = links.as_slice() else {
        panic!("{links:?}");
    };
    assert_eq!(link.as_str(), "https://example.org/a");
    assert!(
        document.as_str().starts_with("data:text/html,<a") ||
            document.as_str().starts_with("data:text/html,%3Ca"),
        "{document}"
    );
}

#[test]
fn a_file_link_in_a_frame_of_the_web_is_told_of_with_the_address_of_the_frame() {
    // The engine first: a server made before it starts the async runtime that the engine
    // then cannot start again.
    let servo_test = Page::engine();
    let (server, frame) = make_server(
        |_: HyperRequest<Incoming>, response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(
                b"<a href='file:///tmp/a.html' style='position: fixed; inset: 0'>a</a>".to_vec(),
            );
        },
    );
    let frame = frame.url().into_url();
    let file = tempfile::Builder::new()
        .suffix(".html")
        .tempfile()
        .expect("a file");
    std::fs::write(
        file.path(),
        format!(
            "<!DOCTYPE html>\
             <style>body {{ margin: 0; }} iframe {{ border: 0; width: 500px; height: 500px; }}</style>\
             <iframe src=\"{frame}\"></iframe>"
        ),
    )
    .expect("the page");
    let url = Url::from_file_path(file.path()).expect("an address");
    let page = Page::open_in(servo_test, url);
    page.middle_click(ON_PAGE);
    let links = page.delegate.middle_links.borrow();
    let [(link, document)] = links.as_slice() else {
        panic!("{links:?}");
    };
    assert_eq!(link.as_str(), "file:///tmp/a.html");
    assert_eq!(document, &frame);
    drop(server);
}

#[test]
fn the_innermost_area_that_can_scroll_is_taken() {
    let page = Page::open();
    assert_eq!(
        page.start(ON_PAGE),
        Some(AutoscrollAxes {
            sideways: false,
            up_and_down: true,
        })
    );
    assert_eq!(
        page.start(ON_INNER),
        Some(AutoscrollAxes {
            sideways: true,
            up_and_down: false,
        })
    );
    page.speed(2000., 2000.);
    page.wait_for("document.getElementById('inner').scrollLeft == 100");
    page.rest();
    assert_eq!(page.number("scrollY"), 0.);
    // At its end it is still held: the way back begins.
    page.speed(-2000., 0.);
    page.wait_for("document.getElementById('inner').scrollLeft == 0");
}

#[test]
fn an_area_behind_what_was_pressed_is_not_taken() {
    // The page cannot scroll. A fixed box lies over an area that can.
    let page = Page::open_document(
        "<!DOCTYPE html>\
         <style>\
           body { margin: 0; }\
           #area { position: absolute; top: 0; left: 0; width: 300px; height: 300px; overflow: auto; }\
           #area div { height: 1000px; }\
           #box { position: fixed; top: 0; left: 0; width: 100px; height: 100px; background: blue; }\
         </style>\
         <div id=\"area\"><div></div></div>\
         <div id=\"box\"></div>",
    );
    assert_eq!(page.start((50., 50.)), None);
    assert_eq!(
        page.start((200., 200.)),
        Some(AutoscrollAxes {
            sideways: false,
            up_and_down: true,
        })
    );
}

#[test]
fn a_page_that_cannot_scroll_is_not_taken() {
    let page = Page::open_document("<!DOCTYPE html><p>a short page</p>");
    assert_eq!(page.start((100., 100.)), None);
}

#[test]
fn the_page_moves_by_the_clock_until_it_is_stopped() {
    let page = Page::open();
    page.start(ON_PAGE).expect("the page can scroll");
    page.speed(0., 300.);
    page.wait_for("scrollY > 100");
    page.speed(0., -300.);
    page.wait_for("scrollY < 50");
    page.speed(0., 300.);
    page.wait_for("scrollY > 100");
    page.webview.stop_autoscroll();
    page.rest();
    let at = page.number("scrollY");
    page.rest();
    assert_eq!(page.number("scrollY"), at);
}

/// A million pixels down, the offset goes in steps of a sixteenth of a pixel, and one frame of
/// a slow speed can be less than half of that: it moves nothing, and yet the next one has to
/// come.
#[test]
fn a_slow_speed_far_down_a_long_page_gets_on() {
    let page =
        Page::open_document("<!DOCTYPE html><style>body { margin: 0; height: 1100000px; }</style>");
    page.run("scrollTo(0, 1000000)");
    wait_for_webview_scene_to_be_up_to_date(&page.servo_test, &page.webview);
    assert_eq!(page.number("scrollY"), 1_000_000.);
    page.start(ON_PAGE).expect("the page can scroll");
    page.speed(0., 2.);
    page.wait_for("scrollY >= 1000001");
}

#[test]
fn it_goes_on_while_the_script_of_the_page_is_busy() {
    let page = Page::open();
    // The script is busy for a second from now.
    let answered = Rc::new(Cell::new(false));
    let callback_answered = answered.clone();
    page.webview.evaluate_javascript(
        "const end = Date.now() + 1000; while (Date.now() < end) {}",
        move |_| callback_answered.set(true),
    );
    page.start(ON_PAGE).expect("the page can scroll");
    page.speed(0., 1000.);

    // The pixel is red until the page has gone 199 pixels down.
    let red = || {
        let image = page
            .servo_test
            .rendering_context
            .read_to_image(DeviceIntRect::from_size((500, 500).into()))
            .expect("Could not read the picture");
        image.get_pixel(250, 100).0[0] > 200
    };
    page.servo_test.spin(red);
    assert!(!answered.get(), "the script was not busy while it moved");
}
