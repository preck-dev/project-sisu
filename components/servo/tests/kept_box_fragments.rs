// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A block that is an independent formatting context keeps the fragment of its box from one
//! layout to the next (issue #2357): when it is made anew, and when it is not.
//!
//! In every page here `#box` is such a block, by `overflow: hidden`, inside `#wrap`, which is one
//! too, so that a float inside `#wrap` changes nothing outside it.

use std::rc::Rc;
use std::time::Duration;

use dpi::PhysicalSize;
use servo::{JSValue, Preferences, WebView, WebViewBuilder};
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};

fn open(source: &str) -> (ServoTest, WebView) {
    let test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_servo_helpers_enabled = true;
        builder.preferences(preferences)
    });
    test.set_deadline(Duration::from_secs(60));
    // A `#` would end the address there.
    let page = source.replace('%', "%25").replace('#', "%23");
    let url = Url::parse(&format!("data:text/html,{page}")).unwrap();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(test.servo(), test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url)
        .build();
    webview.show();
    webview.resize(PhysicalSize::new(500, 500));
    test.spin(move || !delegate.new_frame_ready.get());
    (test, webview)
}

fn text(test: &ServoTest, webview: &WebView, script: &str) -> String {
    match evaluate_javascript(test, webview.clone(), script) {
        Ok(JSValue::String(string)) => string,
        other => panic!("{script} gave {other:?}"),
    }
}

/// Run `change`, then the place and size of `#box`.
fn box_after(test: &ServoTest, webview: &WebView, change: &str) -> String {
    text(
        test,
        webview,
        &format!(
            "{change}; var b = document.getElementById('box'); \
             [b.offsetLeft, b.offsetTop, b.offsetWidth, b.offsetHeight].join()"
        ),
    )
}

/// `#after` follows `#box`; a new height of it lays `#wrap` out again with `#box` untouched.
fn page(wrap_style: &str, box_style: &str, inside: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body {{ margin: 0 }}</style>\
         <div id=wrap style='overflow: hidden; width: 300px; {wrap_style}'>\
         <div id=box style='overflow: hidden; {box_style}'>{inside}</div>\
         <div id=after style='height: 10px'></div></div>"
    )
}

const AGAIN: &str = "document.getElementById('after').style.height = \
    document.getElementById('after').style.height == '10px' ? '11px' : '10px'";

#[test]
fn test_the_box_of_an_unchanged_block_is_not_made_again() {
    let rows = "<div style='overflow: hidden; height: 20px'></div>".repeat(40);
    let (test, webview) = open(&format!(
        "<!DOCTYPE html><div id=wrap>{rows}<div id=after style='height: 10px'></div></div>"
    ));
    let count = evaluate_javascript(
        &test,
        webview.clone(),
        &format!(
            "ServoTestUtils.forceLayout(); {AGAIN}; \
                  ServoTestUtils.forceLayout().rebuiltFragmentCount"
        ),
    );
    let Ok(JSValue::Number(count)) = count else {
        panic!("No count: {count:?}");
    };
    assert!(
        count < 20.0,
        "{count} fragments made anew, with 40 rows unchanged"
    );
}

/// The content is cached again by a layout beside a float, which keeps no box. The box from
/// before must not come back when the float is gone.
#[test]
fn test_no_box_of_earlier_content_comes_back_after_a_float() {
    let (test, webview) = open(&page("", "", "<div id=in style='height: 20px'></div>"));
    assert_eq!(box_after(&test, &webview, AGAIN), "0,0,300,20");
    assert_eq!(
        box_after(
            &test,
            &webview,
            "document.getElementById('in').style.height = '50px'; \
             document.getElementById('wrap').insertAdjacentHTML('afterbegin', \
                 '<div id=float style=\"float: left; width: 50px; height: 10px\"></div>')"
        ),
        "50,0,250,50"
    );
    assert_eq!(
        box_after(&test, &webview, "document.getElementById('float').remove()"),
        "0,0,300,50"
    );
}

/// The content of `#box` does not depend on the height of `#wrap`, so its layout is taken from
/// the cache, but the box around it does.
#[test]
fn test_the_box_is_made_again_when_the_containing_block_grows() {
    let (test, webview) = open(&page("height: 100px", "min-height: 50%", ""));
    assert_eq!(box_after(&test, &webview, AGAIN), "0,0,300,50");
    let change = "document.getElementById('wrap').style.height = '200px'";
    assert_eq!(box_after(&test, &webview, change), "0,0,300,100");
}

/// As above, for where the box is placed in the width of `#wrap`. A test of its own, because a
/// test can start the engine only once.
#[test]
fn test_the_box_is_placed_again_when_the_containing_block_changes() {
    let wrap = "document.getElementById('wrap').style";
    let (test, webview) = open(&page("", "width: 100px; height: 20px", ""));
    assert_eq!(box_after(&test, &webview, AGAIN), "0,0,100,20");
    let change = format!("{wrap}.justifyItems = 'center'");
    assert_eq!(box_after(&test, &webview, &change), "100,0,100,20");
    let change = format!("{wrap}.width = '200px'");
    assert_eq!(box_after(&test, &webview, &change), "50,0,100,20");
}

#[test]
fn test_a_kept_box_is_moved_by_position_relative_once() {
    let (test, webview) = open(&page(
        "height: 100px",
        "position: relative; left: 5px; top: 10%; height: 20px",
        "",
    ));
    for _ in 0..3 {
        assert_eq!(box_after(&test, &webview, AGAIN), "5,10,300,20");
    }
}

/// A box that is positioned further out is handed to the parents by the layout of `#box`, so
/// that layout has to run again with theirs: `#pinned` stands at the bottom of `#wrap`, which
/// grows with `#after`.
#[test]
fn test_a_box_positioned_further_out_is_placed_again() {
    let (test, webview) = open(&page(
        "position: relative",
        "height: 20px",
        "<div id=pinned style='position: absolute; bottom: 0; height: 5px'></div>",
    ));
    let top = "String(document.getElementById('pinned').offsetTop)";
    assert_eq!(text(&test, &webview, &format!("{AGAIN}; {top}")), "26");
    assert_eq!(text(&test, &webview, &format!("{AGAIN}; {top}")), "25");
}

/// `<div align>` places the box by the parent's `text-align`. The box has its own, so a change
/// of the parent's does no damage to it.
#[test]
fn test_a_box_is_placed_again_when_the_parent_aligns_it_anew() {
    let (test, webview) = open(
        "<!DOCTYPE html><style>body { margin: 0 }</style>\
         <div id=p align=right style='width: 300px'>\
         <div id=box style='overflow: hidden; width: 100px; height: 20px; text-align: left'>\
         </div></div>",
    );
    let align = |value: &str| format!("document.getElementById('p').align = '{value}'");
    assert_eq!(box_after(&test, &webview, "0"), "200,0,100,20");
    assert_eq!(box_after(&test, &webview, &align("center")), "100,0,100,20");
    assert_eq!(box_after(&test, &webview, &align("left")), "0,0,100,20");
}

/// What a kept box can scroll to is part of what the page can scroll to, and moves with the box.
#[test]
fn test_the_page_scrolls_no_further_than_where_a_kept_box_has_moved() {
    let (test, webview) = open(
        "<!DOCTYPE html><style>body { margin: 0 } .p { height: 1000px }</style>\
         <div><div id=above style='height: 1000px'></div>\
         <div class=p><div style='height: 10px'></div></div>\
         <div class=p><div style='height: 10px'></div></div></div>",
    );
    for (above, page) in [("2000px", "4000"), ("100px", "2100")] {
        let script = format!(
            "document.getElementById('above').style.height = '{above}'; \
             String(document.documentElement.scrollHeight)"
        );
        assert_eq!(text(&test, &webview, &script), page, "{above}");
    }
}

/// An absolutely positioned box that is only moved can keep its fragment too.
#[test]
fn test_the_page_scrolls_no_further_than_where_an_absolute_box_has_moved() {
    let (test, webview) = open(
        "<!DOCTYPE html><style>body { margin: 0 }</style>\
         <div id=moved style='position: absolute; top: 3000px; width: 10px; height: 100px'>\
         <div style='height: 10px'></div></div>",
    );
    for (top, page) in [("3000px", "3100"), ("1000px", "1100")] {
        let script = format!(
            "document.getElementById('moved').style.top = '{top}'; \
             String(document.documentElement.scrollHeight)"
        );
        assert_eq!(text(&test, &webview, &script), page, "{top}");
    }
}

#[test]
fn test_a_kept_box_has_its_new_paint_style() {
    let (test, webview) = open(&page("", "height: 20px", ""));
    let hit = "String(document.elementFromPoint(10, 10)?.id)";
    let script = format!("{AGAIN}; {hit}");
    assert_eq!(text(&test, &webview, &script), "box");
    let script = format!("document.getElementById('box').style.visibility = 'hidden'; {hit}");
    assert_eq!(text(&test, &webview, &script), "wrap");
    let script = format!("{AGAIN}; {hit}");
    assert_eq!(text(&test, &webview, &script), "wrap");
}
