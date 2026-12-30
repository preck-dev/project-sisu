// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A display list that holds only what is near the visible area (issue #2357): which boxes are
//! left out of it, and which are listed however far away they are.
//!
//! Every page here has a box far below the visible area, `#far`, and what is around it differs.
//! Only the box that ends the page is left out beside it, unless the test says otherwise.

use std::rc::Rc;
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use servo::{JSValue, Preferences, WebView, WebViewBuilder};
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};

fn open(source: &str, interest_area: &str) -> (ServoTest, WebView) {
    let interest_area = interest_area.to_owned();
    let test = ServoTest::new_with_builder(move |builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_servo_helpers_enabled = true;
        preferences.layout_display_list_interest_area = interest_area;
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

fn number(test: &ServoTest, webview: &WebView, script: &str) -> f64 {
    match evaluate_javascript(test, webview.clone(), script) {
        Ok(JSValue::Number(number)) => number,
        other => panic!("{script} gave {other:?}"),
    }
}

/// How many boxes the list leaves out, after `script` has changed the page.
fn left_out(test: &ServoTest, webview: &WebView, script: &str) -> f64 {
    number(
        test,
        webview,
        &format!(
            "{script}; document.body.style.color = \
             document.body.style.color == 'red' ? 'blue' : 'red'; \
             ServoTestUtils.forceLayout(); ServoTestUtils.leftOutOfLastList()"
        ),
    )
}

/// `#top` starts at the top, so it is always listed. `#far` begins 20,000 pixels below, and the
/// box after it ends the page.
const PAGE: &str = "<!DOCTYPE html><style>\
    body { margin: 0 } \
    div { height: 20px } \
    #top { height: 20000px } \
    </style><div id=top></div><div id=far></div><div></div>";

#[test]
fn test_boxes_far_from_the_visible_area_are_left_out_only_when_asked_for() {
    let (test, webview) = open(PAGE, "always");
    assert_eq!(left_out(&test, &webview, "0"), 2.0);
}

#[test]
fn test_every_box_is_listed_without_the_preference() {
    let (test, webview) = open(PAGE, "");
    assert_eq!(left_out(&test, &webview, "0"), 0.0);
}

/// Each of these lets `#far` reach into the listed area, or has a reason to keep it listed.
/// The box after it stays left out.
#[test]
fn test_boxes_that_can_be_seen_or_are_needed_stay_listed() {
    let (test, webview) = open(PAGE, "always");
    let far = "document.getElementById('far')";
    for style in [
        "outline: 30000px solid red",
        "outline: 1px solid red; outline-offset: 30000px",
        "box-shadow: 0 -30000px red",
        "text-shadow: 0 -30000px red",
        "filter: drop-shadow(0 -30000px red)",
        "border: 1px solid; border-image: linear-gradient(red, blue) 1; border-image-outset: 30000px",
        "position: sticky; top: 0",
        "position: fixed",
        "transform: translateY(-20000px)",
        "position: relative; top: -20000px",
        "background-image: url(http://192.0.2.1/never.png)",
    ] {
        let script = format!("{far}.style.cssText = '{style}'");
        assert_eq!(left_out(&test, &webview, &script), 1.0, "{style}");
    }
    // And back again: nothing of the above is kept.
    let script = format!("{far}.style.cssText = ''");
    assert_eq!(left_out(&test, &webview, &script), 2.0);

    for content in [
        "<iframe></iframe>",
        "<div style=\"float: left; width: 1px; margin-top: -20000px\"></div>",
    ] {
        let script = format!("{far}.innerHTML = '{content}'");
        assert_eq!(left_out(&test, &webview, &script), 1.0, "{content}");
    }
}

/// A positioned box is painted on its own, so the box around it says nothing about it.
#[test]
fn test_a_positioned_box_is_judged_apart_from_the_box_around_it() {
    let (test, webview) = open(PAGE, "always");
    let inside = |style: &str| {
        format!("document.getElementById('far').innerHTML = '<div style=\"{style}\"></div>'")
    };
    // Far away too: both, and the box that ends the page.
    let script = inside("position: relative");
    assert_eq!(left_out(&test, &webview, &script), 3.0);
    // In view: only it is listed.
    let script = inside("position: relative; top: -20000px");
    assert_eq!(left_out(&test, &webview, &script), 2.0);
}

/// Boxes inside a filtered box can be shown far from their place.
#[test]
fn test_nothing_inside_a_filtered_box_is_left_out() {
    let (test, webview) = open(PAGE, "always");
    let script = "const far = document.getElementById('far'); \
                  far.style.filter = 'drop-shadow(0 -30000px red)'; \
                  far.innerHTML = '<div></div>'";
    assert_eq!(left_out(&test, &webview, script), 1.0);
}

/// `Paint` is given new values of a moving box without a new list, so its list has to hold it.
#[test]
fn test_a_box_that_an_animation_moves_stays_listed() {
    let (test, webview) = open(PAGE, "always");
    let script = "const sheet = document.createElement('style'); \
                  sheet.textContent = '@keyframes go { from { opacity: 0.9 } to { opacity: 0.1 } }'; \
                  document.head.append(sheet); \
                  document.getElementById('far').style.animation = 'go 1000s linear'";
    left_out(&test, &webview, script);
    // The box is bound once the animation has moved it, which takes some pictures.
    let deadline = Instant::now() + Duration::from_secs(10);
    while left_out(&test, &webview, "0") != 1.0 {
        assert!(Instant::now() < deadline, "The moving box stays left out");
    }
}

/// What scrolls inside the page is listed as before.
#[test]
fn test_nothing_in_a_scroll_frame_of_the_page_is_left_out() {
    let (test, webview) = open(
        "<!DOCTYPE html><style>body { margin: 0; height: 30000px } \
         #frame { height: 100px; overflow: auto } #frame div { height: 10000px }</style>\
         <div id=frame><div></div><div></div><div></div></div>",
        "always",
    );
    assert_eq!(left_out(&test, &webview, "0"), 0.0);
}

/// The list that is built after a script has scrolled is cut around the new place.
#[test]
fn test_the_list_is_cut_around_where_the_page_is_scrolled_to() {
    let (test, webview) = open(PAGE, "always");
    // `#top` begins above the area and reaches into it; `#far` and the last box are in view.
    assert_eq!(left_out(&test, &webview, "scrollTo(0, 20000)"), 0.0);
}
