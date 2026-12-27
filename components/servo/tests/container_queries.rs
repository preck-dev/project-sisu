/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Size container queries for the inline size.
//! <https://drafts.csswg.org/css-conditional-5/#container-queries>
mod common;

use std::rc::Rc;

use servo::{JSValue, WebView, WebViewBuilder};
use servo_config::prefs::Preferences;
use url::Url;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};

/// `.col` moves to the second grid column once the named container `page` is wide enough.
/// `#inner` asks `#half`, which is half of `#outer` only once `#outer`'s own query has
/// matched: the second pass depends on the first. `#shrink` shows inline-size containment:
/// a container that would take the width of its contents is as wide as an empty one.
const PAGE: &str = "data:text/html,<!DOCTYPE html>\
<style>\
  body { margin: 0; container: page / inline-size }\
  .grid { display: grid; grid-template-columns: 0 1fr }\
  .col { grid-column: 2; height: 10px }\
  @container page (min-width: 500px) { .grid { grid-template-columns: 58px 300px } }\
  %23outer { container-type: inline-size; width: 400px }\
  %23half { container-type: inline-size; width: 10px }\
  @container (min-width: 300px) { %23half { width: 50% } }\
  %23inner { height: 1px }\
  @container (min-width: 150px) { %23inner { height: 2px } }\
  %23shrink { float: left; container-type: inline-size; padding: 0 3px }\
  %23shrink div { width: 70px; height: 1px }\
</style>\
<div class=grid><div class=col id=col></div></div>\
<div id=outer><div id=half><div id=inner></div></div></div>\
<div id=shrink><div></div></div>";

const LATE_PAGE: &str = "data:text/html,<!DOCTYPE html>\
<style>\
  %23outer { width: 300px }\
  %23inner { height: 1px }\
  @container (min-width: 200px) { %23inner { height: 2px } }\
</style>\
<div id=outer><div id=inner></div></div>";

/// The column's left edge and width, the widths of `#half` and `#shrink`, and the height
/// of `#inner`.
const MEASURE: &str = "\
(() => {\
  const box = id => document.getElementById(id).getBoundingClientRect();\
  return [box('col').x, box('col').width, box('half').width, box('inner').height,\
    box('shrink').width].join();\
})()";

#[test]
fn test_size_container_queries_follow_the_container() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.layout_css_container_queries_enabled = true;
        builder.preferences(preferences)
    });
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview: WebView =
        WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(Url::parse(PAGE).unwrap())
            .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    let run = |script: &str| evaluate_javascript(&servo_test, webview.clone(), script);
    let string = |value: &str| Ok(JSValue::String(value.into()));

    // The window of the tests is 500px wide.
    assert_eq!(run("String(innerWidth)"), string("500"));
    assert_eq!(run(MEASURE), string("58,300,200,2,6"));

    // A script that changes a container must get the new answers at once.
    run("document.body.style.width = '499px'").unwrap();
    assert_eq!(run(MEASURE), string("0,499,200,2,6"));
    run("document.getElementById('outer').style.width = '200px'").unwrap();
    assert_eq!(run(MEASURE), string("0,499,10,1,6"));
    run("document.getElementById('outer').style.width = '600px'").unwrap();
    assert_eq!(run(MEASURE), string("0,499,300,2,6"));
}

/// The page has no query container at first, so layout does not look for one. A script
/// that makes one must still get the answers.
#[test]
fn test_a_query_container_made_by_script() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.layout_css_container_queries_enabled = true;
        builder.preferences(preferences)
    });
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview: WebView =
        WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(Url::parse(LATE_PAGE).unwrap())
            .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    let run = |script: &str| evaluate_javascript(&servo_test, webview.clone(), script);
    let height = "String(document.getElementById('inner').getBoundingClientRect().height)";
    let string = |value: &str| Ok(JSValue::String(value.into()));

    assert_eq!(run(height), string("1"));
    run("document.getElementById('outer').style.containerType = 'inline-size'").unwrap();
    assert_eq!(run(height), string("2"));
    // No container any more, and then one again with another width.
    run("document.getElementById('outer').style.containerType = 'normal'").unwrap();
    assert_eq!(run(height), string("1"));
    run("document.getElementById('outer').style.width = '100px'").unwrap();
    run("document.getElementById('outer').style.containerType = 'inline-size'").unwrap();
    assert_eq!(run(height), string("1"));
    run("document.getElementById('outer').style.width = '300px'").unwrap();
    assert_eq!(run(height), string("2"));
}
