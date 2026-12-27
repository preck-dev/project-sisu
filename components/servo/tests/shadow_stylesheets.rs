/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A style sheet that comes into, leaves or changes in a shadow root whose styles were already
//! computed.
mod common;

use std::rc::Rc;
use std::time::{Duration, Instant};

use servo::{JSValue, WebView, WebViewBuilder};
use url::Url;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};

const PAGE: &str = "data:text/html,<!DOCTYPE html><div id=host></div>";

/// Makes the shadow root and computes its styles once, without a sheet of its own.
const SET_UP: &str = "\
(() => {\
  window.root = document.getElementById('host').attachShadow({ mode: 'closed' });\
  root.innerHTML = '<p>text</p>';\
  window.style = document.createElement('style');\
  style.textContent = 'p { display: inline }';\
  window.width = () => getComputedStyle(root.querySelector('p')).display;\
  return width();\
})()";

fn check(step: &str, wanted: &str, servo_test: &ServoTest, webview: &WebView) {
    assert_eq!(
        evaluate_javascript(servo_test, webview.clone(), step),
        Ok(JSValue::String(wanted.into())),
        "{step}"
    );
}

fn open_page() -> (ServoTest, WebView) {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview: WebView =
        WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(Url::parse(PAGE).unwrap())
            .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    (servo_test, webview)
}

/// Asks `script` again and again until it answers `true`, for what a load has to bring first.
fn wait_until(script: &str, servo_test: &ServoTest, webview: &WebView) {
    let start = Instant::now();
    while evaluate_javascript(servo_test, webview.clone(), script) != Ok(JSValue::Boolean(true)) {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "gave up waiting for {script}"
        );
    }
}

#[test]
fn test_a_style_element_added_to_or_removed_from_a_shadow_root_restyles_it() {
    let (servo_test, webview) = open_page();

    check(SET_UP, "block", &servo_test, &webview);
    check(
        "root.appendChild(style); width()",
        "inline",
        &servo_test,
        &webview,
    );
    // Only the `type` changes, so nothing else marks the tree for a new style pass.
    check(
        "style.type = 'text/plain'; width()",
        "block",
        &servo_test,
        &webview,
    );
    check("style.type = ''; width()", "inline", &servo_test, &webview);
    check("style.remove(); width()", "block", &servo_test, &webview);
}

#[test]
fn test_the_media_of_a_style_element_in_a_shadow_root_restyles_it() {
    let (servo_test, webview) = open_page();

    check(SET_UP, "block", &servo_test, &webview);
    check(
        "root.appendChild(style); width()",
        "inline",
        &servo_test,
        &webview,
    );
    check(
        "style.media = 'print'; width()",
        "block",
        &servo_test,
        &webview,
    );
    check(
        "style.media = 'screen'; width()",
        "inline",
        &servo_test,
        &webview,
    );
    check(
        "style.media = 'print'; width()",
        "block",
        &servo_test,
        &webview,
    );
    check(
        "style.removeAttribute('media'); width()",
        "inline",
        &servo_test,
        &webview,
    );
}

#[test]
fn test_the_media_of_a_link_element_in_a_shadow_root_restyles_it() {
    let (servo_test, webview) = open_page();

    check(SET_UP, "block", &servo_test, &webview);
    check(
        "window.link = document.createElement('link'); \
         link.rel = 'stylesheet'; \
         link.href = 'data:text/css,p { display: inline }'; \
         link.onload = () => window.loaded = true; \
         root.appendChild(link); 'added'",
        "added",
        &servo_test,
        &webview,
    );
    wait_until("window.loaded === true", &servo_test, &webview);
    check("width()", "inline", &servo_test, &webview);
    check(
        "link.media = 'print'; width()",
        "block",
        &servo_test,
        &webview,
    );
    check(
        "link.media = 'screen'; width()",
        "inline",
        &servo_test,
        &webview,
    );
    check(
        "link.media = 'print'; width()",
        "block",
        &servo_test,
        &webview,
    );
    check(
        "link.removeAttribute('media'); width()",
        "inline",
        &servo_test,
        &webview,
    );
}

/// The host is adopted by the document of a frame; what changes in its shadow root afterwards has
/// to reach that document.
#[test]
fn test_a_shadow_root_follows_its_host_into_another_document() {
    let (servo_test, webview) = open_page();

    check(SET_UP, "block", &servo_test, &webview);
    check(
        "root.appendChild(style); width()",
        "inline",
        &servo_test,
        &webview,
    );
    check(
        "window.frame = document.createElement('iframe'); \
         frame.onload = () => window.loaded = true; \
         document.body.appendChild(frame); 'added'",
        "added",
        &servo_test,
        &webview,
    );
    wait_until("window.loaded === true", &servo_test, &webview);
    check(
        "window.host = document.getElementById('host'); \
         frame.contentDocument.body.appendChild(host); \
         window.width = () => \
           frame.contentWindow.getComputedStyle(root.querySelector('p')).display; \
         width()",
        "inline",
        &servo_test,
        &webview,
    );
    check(
        "style.textContent = 'p { display: inline-block }'; width()",
        "inline-block",
        &servo_test,
        &webview,
    );
    check(
        "style.media = 'print'; width()",
        "block",
        &servo_test,
        &webview,
    );
    check(
        "style.media = ''; width()",
        "inline-block",
        &servo_test,
        &webview,
    );
    check("style.remove(); width()", "block", &servo_test, &webview);
}
