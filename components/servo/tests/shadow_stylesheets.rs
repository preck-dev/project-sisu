/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A `<style>` that comes into or leaves a shadow root whose styles were already computed.
mod common;

use std::rc::Rc;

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

#[test]
fn test_a_style_element_added_to_or_removed_from_a_shadow_root_restyles_it() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview: WebView =
        WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(Url::parse(PAGE).unwrap())
            .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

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
