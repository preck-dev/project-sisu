// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A list that goes to `Paint` again, for a `Paint` that does not have it (issue #2326). Only the
//! first process of several says how deep a list is, so only there is a frame left out for that.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use servo::{JSValue, Preferences, WebView, WebViewBuilder};
use servo_config::opts;
use url::Url;

use crate::comes_true;
use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};

tests![test_a_frame_that_was_left_out_comes_back_with_the_list_that_is_sent_again];

/// A frame with a moving box, in a page. Each of the two nests its content in 300 transforms that
/// move nothing, the page only while its body has the class `deep`. Together they are more than
/// `Paint` takes, so it leaves the frame out then.
const PAGE: &str = "<!DOCTYPE html><style>\
    body { margin: 0; background: white; overflow: hidden }\
    body.deep div { transform: translateX(0px) }\
    iframe { display: block; border: 0; width: 400px; height: 100px }\
    </style><body>\
    <script>\
    let inner = document.body; \
    for (let i = 0; i < 300; i++) { inner = inner.appendChild(document.createElement('div')); } \
    const frame = document.createElement('iframe'); \
    frame.srcdoc = `<!DOCTYPE html><style>\
        @keyframes go { from { transform: translateX(0px) } to { transform: translateX(10000px) } }\
        body { margin: 0; background: white; overflow: hidden }\
        div { transform: translateX(0px) }\
        #moving { width: 40px; height: 40px; background: rgb(0, 0, 255); \
                  animation: go 100s linear forwards }\
        </style><body><script>\
        let inner = document.body; \
        for (let i = 0; i < 300; i++) { inner = inner.appendChild(document.createElement('div')); } \
        inner.appendChild(document.createElement('div')).id = 'moving'; \
        </scr` + `ipt>`; \
    inner.appendChild(frame); \
    function step(milliseconds) { \
        const view = frame.contentWindow; \
        view.ServoTestUtils.advanceClock(milliseconds); \
        return view.ServoTestUtils.forceLayout().phases.join(' '); \
    } \
    </script>";

/// The colour of the picture of the page at (`x`, 20).
fn colour(servo_test: &ServoTest, webview: &WebView, x: u32) -> [u8; 4] {
    let pixel = Rc::new(RefCell::new(None));
    webview.take_screenshot(None, {
        let pixel = pixel.clone();
        move |result| {
            let image = result.expect("A picture of the page should be taken");
            *pixel.borrow_mut() = Some(image.get_pixel(x, 20).0);
        }
    });
    servo_test.spin_for(
        || "a picture of the page".to_owned(),
        || pixel.borrow().is_none(),
    );
    pixel.take().expect("A picture was waited for")
}

fn test_a_frame_that_was_left_out_comes_back_with_the_list_that_is_sent_again() {
    const BLUE: [u8; 4] = [0, 0, 255, 255];
    const WHITE: [u8; 4] = [255, 255, 255, 255];

    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_servo_helpers_enabled = true;
        preferences.layout_animations_test_enabled = true;
        builder.opts(opts).preferences(preferences)
    });
    // A `#` would end the address there.
    let page = PAGE.replace('%', "%25").replace('#', "%23");
    let url = Url::parse(&format!("data:text/html,{page}")).expect("A valid URL");
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url)
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .build();
    assert!(comes_true(
        &servo_test,
        &webview,
        "document.readyState === 'complete'"
    ));
    let run = |script: &str| match evaluate_javascript(&servo_test, webview.clone(), script) {
        Ok(JSValue::String(text)) => text,
        other => panic!("{script} gave {other:?}"),
    };
    // Steps by layout send what they make and ask for no frame, so a step whose clock alone is
    // advanced comes before each picture: the rendering update of the page takes it.
    let advance = |milliseconds: u32| {
        run(&format!(
            "frame.contentWindow.ServoTestUtils.advanceClock({milliseconds}); ''"
        ))
    };

    run("step(1000); step(100)");
    assert_eq!(run("step(100)"), "UpdatedProperties");
    advance(300);
    assert_eq!(colour(&servo_test, &webview, 170), BLUE);

    run("document.body.className = 'deep'; ''");
    assert_eq!(colour(&servo_test, &webview, 170), WHITE);
    // There is room again, but the frame's page has no reason to build a list.
    run("document.body.className = ''; ''");
    assert_eq!(colour(&servo_test, &webview, 170), WHITE);

    // By the clock of the machine, past the time after which the list goes to `Paint` again.
    std::thread::sleep(Duration::from_millis(5100));
    assert_eq!(run("step(100)"), "UpdatedProperties");
    advance(700);
    assert_eq!(colour(&servo_test, &webview, 250), BLUE);
}
