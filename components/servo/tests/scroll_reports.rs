// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Scroll reports from painting: the `scroll` events they send, and the reports that name
//! no element of the document.

use std::rc::Rc;

use dpi::PhysicalSize;
use servo::{JSValue, Preferences, Scroll, WebView, WebViewBuilder};
use url::Url;
use webrender_api::units::{DevicePoint, DeviceVector2D};

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};

const PAGE: &str = r#"<!DOCTYPE html>
<style>
  body { margin: 0; }
  .box { position: absolute; left: 0; width: 100px; height: 80px; overflow: auto; }
  .tall { height: 1000px; }
  #plain { top: 0; }
  #before { position: absolute; top: 100px; left: 0; }
  #after { position: absolute; top: 200px; left: 0; }
  #before::before, #after::after {
    content: "a\a a\a a\a a\a a\a a\a a\a a\a a\a a\a a\a a";
    white-space: pre; display: block; width: 100px; height: 80px; overflow: auto;
  }
  #host { position: absolute; top: 300px; left: 0; display: block; }
</style>
<div id="plain" class="box"><div class="tall"></div></div>
<div id="before"></div>
<div id="after"></div>
<div id="host"></div>
<iframe id="frame" style="position: absolute; top: 400px"></iframe>
<script>
  const root = document.getElementById("host").attachShadow({ mode: "open" });
  root.innerHTML = '<div id="inner" style="width: 100px; height: 80px; overflow: auto">' +
    '<div style="height: 1000px"></div></div>';
  window.seen = [];
  for (const id of ["plain", "before", "after"]) {
    document.getElementById(id).addEventListener("scroll", () => seen.push(id));
  }
  root.getElementById("inner").addEventListener("scroll", () => seen.push("inner"));
</script>"#;

fn open_page(servo_test: &ServoTest) -> WebView {
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(&format!("data:text/html,{}", urlencode(PAGE))).unwrap())
        .build();
    webview.show();
    webview.resize(PhysicalSize::new(500, 500));
    servo_test.spin(|| !delegate.new_frame_ready.get());
    wait_for_frames(servo_test, &webview);
    webview
}

fn urlencode(text: &str) -> String {
    text.replace('%', "%25").replace('#', "%23")
}

fn new_servo_test() -> ServoTest {
    ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_servo_helpers_enabled = true;
        preferences.dom_testutils_enabled = true;
        builder.preferences(preferences)
    })
}

fn run(servo_test: &ServoTest, webview: &WebView, script: &str) -> JSValue {
    evaluate_javascript(servo_test, webview.clone(), script).expect(script)
}

fn wait_until(servo_test: &ServoTest, webview: &WebView, condition: &str) {
    while run(servo_test, webview, condition) != JSValue::Boolean(true) {
        servo_test.servo().spin_event_loop();
    }
}

/// Wait for two rendering updates: `scroll` events are sent in the first.
fn wait_for_frames(servo_test: &ServoTest, webview: &WebView) {
    run(
        servo_test,
        webview,
        "window.drawn = false; \
         requestAnimationFrame(() => requestAnimationFrame(() => window.drawn = true));",
    );
    wait_until(servo_test, webview, "window.drawn");
}

fn seen(servo_test: &ServoTest, webview: &WebView) -> JSValue {
    wait_for_frames(servo_test, webview);
    run(servo_test, webview, "seen.splice(0).join()")
}

fn text(value: &str) -> JSValue {
    JSValue::String(value.into())
}

#[test]
fn an_ordinary_scroll_sends_its_event() {
    let servo_test = new_servo_test();
    let webview = open_page(&servo_test);

    for (top, name) in [
        (0., "plain"),
        (100., "before"),
        (200., "after"),
        (300., "inner"),
    ] {
        // Twice: the second report names the same element as the one before.
        for _ in 0..2 {
            webview.notify_scroll_event(
                Scroll::Delta(DeviceVector2D::new(0., 10.).into()),
                DevicePoint::new(50., top + 40.).into(),
            );
            wait_until(&servo_test, &webview, "seen.length > 0");
            assert_eq!(seen(&servo_test, &webview), text(name));
        }
    }
}

#[test]
fn a_report_for_a_removed_and_collected_element_is_ignored() {
    let servo_test = new_servo_test();
    let webview = open_page(&servo_test);

    run(
        &servo_test,
        &webview,
        "(() => { \
           const gone = document.createElement('div'); \
           gone.style = 'width: 10px; height: 10px; overflow: auto'; \
           document.body.append(gone); \
           window.gone = gone; \
         })()",
    );
    wait_for_frames(&servo_test, &webview);
    run(
        &servo_test,
        &webview,
        "(() => { \
           window.number = ServoTestUtils.scrollIdOf(window.gone); \
           window.ref = new WeakRef(window.gone); \
           window.gone.remove(); \
           delete window.gone; \
         })()",
    );
    wait_for_frames(&servo_test, &webview);
    wait_until(
        &servo_test,
        &webview,
        "TestUtils.gc(), window.ref.deref() === undefined",
    );
    wait_for_frames(&servo_test, &webview);

    // The element itself, and its `::before` and `::after`.
    for kind in 0..3 {
        run(
            &servo_test,
            &webview,
            &format!("ServoTestUtils.reportScroll(number + {kind})"),
        );
    }
    assert_eq!(seen(&servo_test, &webview), text(""));
}

#[test]
fn a_report_with_a_number_of_no_element_of_the_document_is_ignored() {
    let servo_test = new_servo_test();
    let webview = open_page(&servo_test);

    // 1 to 3 are the null address with the bits for `::before` and `::after`.
    for number in ["1", "2", "3", "4", "4096", "2 ** 46"] {
        run(
            &servo_test,
            &webview,
            &format!("ServoTestUtils.reportScroll({number})"),
        );
    }
    // An element of another document.
    run(
        &servo_test,
        &webview,
        "(() => { \
           const other = document.getElementById('frame').contentDocument; \
           const element = other.body; \
           element.addEventListener('scroll', () => seen.push('other')); \
           ServoTestUtils.reportScroll(ServoTestUtils.scrollIdOf(element)); \
         })()",
    );
    assert_eq!(seen(&servo_test, &webview), text(""));
}

#[test]
fn a_report_for_an_element_that_has_left_the_document_is_ignored() {
    let servo_test = new_servo_test();
    let webview = open_page(&servo_test);
    run(
        &servo_test,
        &webview,
        "window.plain = document.getElementById('plain'); \
         window.number = ServoTestUtils.scrollIdOf(plain); \
         ServoTestUtils.reportScroll(number);",
    );
    assert_eq!(seen(&servo_test, &webview), text("plain"));

    run(
        &servo_test,
        &webview,
        "plain.remove(); ServoTestUtils.reportScroll(number);",
    );
    assert_eq!(seen(&servo_test, &webview), text(""));

    run(&servo_test, &webview, "document.body.append(plain)");
    wait_for_frames(&servo_test, &webview);
    run(&servo_test, &webview, "ServoTestUtils.reportScroll(number)");
    assert_eq!(seen(&servo_test, &webview), text("plain"));

    // In another document: connected, but no longer one of this document's.
    run(
        &servo_test,
        &webview,
        "document.getElementById('frame').contentDocument.body.append(plain); \
         ServoTestUtils.reportScroll(number);",
    );
    assert_eq!(seen(&servo_test, &webview), text(""));
}
