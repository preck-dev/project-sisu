// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A box with `overflow: hidden` and nothing to scroll has no scroll node (issue #2357). What a
//! page can tell of such a node must stay as it was.
//!
//! In every page here `#box` is such a box to begin with.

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
        preferences.layout_animations_test_enabled = true;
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

#[test]
fn test_a_script_scrolls_a_hidden_box_once_there_is_something_to_scroll() {
    let (test, webview) = open(
        "<!DOCTYPE html><div id=box style='overflow: hidden; width: 100px'>\
         <div id=child style='height: 10px'></div></div>",
    );
    let answer = text(
        &test,
        &webview,
        "const box = document.getElementById('box'); \
         const child = document.getElementById('child'); \
         const offset = () => { box.scrollLeft = 50; return box.scrollLeft; }; \
         const narrow = offset(); \
         child.style.width = '300px'; const wide = offset(); \
         child.style.width = '80px'; const again = box.scrollLeft; \
         child.style.width = '300px'; const after = box.scrollLeft; \
         [narrow, wide, again, after].join()",
    );
    assert_eq!(answer, "0,50,0,0");
}

/// A sticky box sticks to the nearest box that can scroll, here `#box`, and so does not follow
/// the page. 100 pixels down the page and scrolled by 120, it is 20 above the viewport.
#[test]
fn test_a_sticky_box_in_a_hidden_box_does_not_stick_to_the_page() {
    const STICKY: &str = "<div id=sticky style='position: sticky; top: 0; height: 10px'></div>";
    /// Not sticky yet, and in a box that is laid out by itself.
    const LATER: &str = "<div style='display: flow-root; height: 50px'>\
                         <div id=sticky style='top: 0; height: 10px'></div></div>";
    let in_an_absolute = |inside: &str| {
        format!("<div style='position: absolute; top: 0; width: 100%; height: 50px'>{inside}</div>")
    };
    let pages = [
        ("directly", STICKY.to_owned()),
        (
            "in a block",
            format!("<div style='height: 50px'>{STICKY}</div>"),
        ),
        ("through an absolute box", in_an_absolute(STICKY)),
        (
            "in a line",
            "<span id=sticky style='display: inline-block; position: sticky; top: 0; \
             vertical-align: top; width: 10px; height: 10px'></span>"
                .to_owned(),
        ),
        // Made sticky later, inside an absolute box, which is laid out again on its own: the
        // boxes around it are kept. The rows and the table around the cell have no element.
        ("later", in_an_absolute(LATER)),
        (
            "later, in a table",
            format!(
                "<div style='display: table-cell'><div style='position: relative; height: 50px'>\
                 {}</div></div>",
                in_an_absolute(LATER)
            ),
        ),
    ];
    let (test, webview) = open(
        "<!DOCTYPE html><style>body { margin: 0; height: 2000px } \
         #box { position: relative; top: 0; overflow: hidden; margin-top: 100px; height: 50px } \
         </style><div id=box></div>",
    );
    for (name, inside) in pages {
        let script = format!(
            "scrollTo(0, 0); \
             document.getElementById('box').innerHTML = \"{}\"; \
             ServoTestUtils.forceLayout(); \
             (() => {{ \
                 const sticky = document.getElementById('sticky'); \
                 if (!sticky.style.position) {{ sticky.style.position = 'sticky'; }} \
                 ServoTestUtils.forceLayout(); \
                 scrollTo(0, 120); \
                 return String(sticky.getBoundingClientRect().top); \
             }})()",
            inside.replace('"', "\\\""),
        );
        assert_eq!(text(&test, &webview, &script), "-20", "{name}");
    }
}

/// A step of an animation builds no new tree, so it has to see that a box that it moves leaves a
/// box without a scroll node: that one can then be scrolled.
#[test]
fn test_a_box_that_an_animation_moves_out_can_be_scrolled_to() {
    let (test, webview) = open(
        "<!DOCTYPE html><style>\
         @keyframes go { from { transform: translateX(0px) } to { transform: translateX(1000px) } }\
         #box { overflow: hidden; width: 100px; height: 100px } \
         #child { width: 20px; height: 20px; animation: go 100s linear forwards }\
         </style><div id=box><div><div id=child></div></div></div>\
         <script>\
         function step(milliseconds) { \
             ServoTestUtils.advanceClock(milliseconds); \
             return ServoTestUtils.forceLayout().phases.join(' '); \
         } \
         </script>",
    );
    // Bound, and then a step that only changes a value, with the box still inside.
    let phases = text(&test, &webview, "step(1000); step(100); step(100)");
    assert_eq!(phases, "UpdatedProperties");
    // Now from 112 to 132 pixels.
    let answer = text(
        &test,
        &webview,
        "step(10000); const box = document.getElementById('box'); \
         box.scrollLeft = 20; String(box.scrollLeft)",
    );
    assert_eq!(answer, "20");
}
