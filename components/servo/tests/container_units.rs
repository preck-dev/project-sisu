/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The container query length units (`cqw` and the others) where there is no query
//! container: they are a hundredth of the small viewport. Without the pref for container
//! queries the size of a font does not take them.
//! <https://drafts.csswg.org/css-conditional-5/#container-lengths>
mod common;

use std::rc::Rc;

use dpi::PhysicalSize;
use servo::{JSValue, WebView, WebViewBuilder};
use servo_config::prefs::Preferences;
use url::Url;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};

/// `#sum` is sized as a page sizes a video: `calc` around `100cqw` and a custom property.
/// Such a declaration is read only when the value is computed, and a unit that is not
/// known then leaves the element with its own width. `#units` uses each unit once. The
/// element in `#container` has a query container only with the pref for container queries.
const PAGE: &str = "data:text/html,<!DOCTYPE html>\
<style>\
  html { font-size: 2cqw }\
  %23rem { width: 10rem }\
  body { margin: 0; --rest: 40px }\
  %23sum { inline-size: calc(min(100cqw - var(--rest), 9000px)) }\
  %23units { width: 10cqw; height: 10cqh; margin-left: 10cqi; margin-top: 10cqb;\
    padding-left: 10cqmin; padding-right: 10cqmax }\
  %23container { container-type: inline-size; width: 100px }\
  %23inner { width: 50cqw; height: 1px }\
  @container (min-width: 1px) { %23inner { height: 2px } }\
  %23text { font-size: 20px }\
  %23plain { font-size: 20px; font-size: 100cqh }\
  %23computed { --icon: 1; font-size: min(100cqh, 100cqw / var(--icon)) }\
  %23short { font: 20px serif; font: 100cqmin serif }\
</style>\
<div id=sum></div>\
<div id=units></div>\
<div id=rem></div>\
<div id=container><div id=inner></div></div>\
<div id=text><div id=plain></div><div id=computed></div><div id=short></div></div>";

/// What the page measures, and what it must measure in a window of its own size.
const MEASURE: &str = "\
(queries => {\
  const px = (id, name) => Math.round(parseFloat(getComputedStyle(document.getElementById(id))[name]));\
  const w = innerWidth / 100, h = innerHeight / 100;\
  const got = [px('sum', 'width'), px('units', 'width'), px('units', 'height'),\
    px('units', 'marginLeft'), px('units', 'marginTop'), px('units', 'paddingLeft'),\
    px('units', 'paddingRight'), px('inner', 'width'), px('inner', 'height'),\
    px('plain', 'fontSize'), px('computed', 'fontSize'), px('short', 'fontSize'),\
    px('rem', 'width'),\
    CSS.supports('width', '1cqw')];\
  try {\
    CSS.registerProperty({ name: '--fixed', syntax: '<length>', inherits: false, initialValue: '1cqw' });\
    got.push('registered');\
  } catch (error) { got.push(error.name); }\
  const wanted = [100 * w - 40, 10 * w, 10 * h, 10 * w, 10 * h, 10 * Math.min(w, h),\
    10 * Math.max(w, h)].map(Math.round).concat([queries ? 50 : Math.round(50 * w), queries ? 2 : 1],\
    (queries ? [100 * h, 100 * Math.min(w, h), 100 * Math.min(w, h), 20 * w] : [20, 20, 20, 160])\
    .map(Math.round), [true, 'SyntaxError']);\
  return got.join() === wanted.join() ? 'as wanted' : `got ${got}, wanted ${wanted}`;\
})";

fn measure_before_and_after_resize(container_queries: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.layout_css_container_queries_enabled = container_queries;
        builder.preferences(preferences)
    });
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview: WebView =
        WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(Url::parse(PAGE).unwrap())
            .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    let script = format!("{MEASURE}({container_queries})");
    let measure = || evaluate_javascript(&servo_test, webview.clone(), script.clone());
    let as_wanted = Ok(JSValue::String("as wanted".into()));
    assert_eq!(measure(), as_wanted);

    webview.resize(PhysicalSize::new(300, 400));
    servo_test.spin(|| {
        evaluate_javascript(&servo_test, webview.clone(), "innerWidth") != Ok(JSValue::Number(300.))
    });
    assert_eq!(measure(), as_wanted);
}

#[test]
fn test_container_units_without_a_container_follow_the_viewport() {
    measure_before_and_after_resize(false);
}

/// With the pref, `#inner` has `#container` for its query container.
#[test]
fn test_container_units_with_the_pref_for_container_queries() {
    measure_before_and_after_resize(true);
}
