// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! An honest page keeps its text when the first process takes text of a font instance that a
//! content process was not given out of its display lists (issue #1238).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use preck_broker::trail;
use servo::{Preferences, WebView, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, WebViewDelegateImpl};
use crate::{first_page_seen, page_limit, spin_for_at_most};

tests![test_an_honest_page_keeps_its_text_in_several_processes];

/// A web font whose letters are solid squares.
const AHEM: &[u8] = include_bytes!("../../../../tests/wpt/tests/fonts/Ahem.ttf");

/// A line in a web font, in green, and a line in a font of the system's, in blue. The title is
/// `done` once a worker has drawn text in the web font too.
const PAGE: &str = "<!DOCTYPE html><title>loading</title>\
    <style>@font-face { font-family: web; src: url(/ahem.ttf) }\
    body { margin: 0; background: white } p { margin: 0; font-size: 40px; line-height: 1 }\
    </style>\
    <p style='font-family: web; color: #008000'>XXXX</p>\
    <p style='font-family: sans-serif; color: #0000ff'>MMMM</p>\
    <script>new Worker('/worker.js').onmessage = event => { document.title = event.data };\
    </script>";

const WORKER: &str = "new FontFace('web', 'url(/ahem.ttf)').load().then(face => {\
    if (self.fonts) { self.fonts.add(face); }\
    const context = new OffscreenCanvas(100, 100).getContext('2d');\
    context.font = '40px web';\
    context.fillText('XX', 0, 50);\
    const drawn = context.getImageData(0, 0, 100, 100).data.some(byte => byte !== 0);\
    postMessage(drawn ? 'done' : 'the worker drew nothing');\
    }, error => postMessage(String(error)));";

/// How many pixels of the two lines are in a picture of `webview`.
fn colors(servo_test: &ServoTest, webview: &WebView) -> (usize, usize) {
    let result = Rc::new(RefCell::new(None));
    let taken = result.clone();
    webview.take_screenshot(None, move |screenshot| {
        *taken.borrow_mut() = Some(screenshot);
    });
    spin_for_at_most(servo_test, Duration::from_secs(5), || {
        result.borrow().is_none()
    });
    let Some(Ok(picture)) = result.take() else {
        return (0, 0);
    };
    let green = picture
        .pixels()
        .filter(|pixel| pixel.0 == [0, 128, 0, 255])
        .count();
    let blue = picture
        .pixels()
        .filter(|pixel| pixel.0[0] < 100 && pixel.0[1] < 100 && pixel.0[2] > 200)
        .count();
    (green, blue)
}

/// Both lines are drawn in `webview`: the squares of four letters of 40 pixels, and some of the
/// system's text.
fn assert_text_is_drawn(servo_test: &ServoTest, webview: &WebView, at_least: usize, what: &str) {
    let mut drawn = (0, 0);
    for _ in 0..40 {
        drawn = colors(servo_test, webview);
        if drawn.0 >= at_least && drawn.1 >= 100 {
            return;
        }
        spin_for_at_most(servo_test, Duration::from_millis(100), || true);
    }
    panic!("{what}: {drawn:?} pixels of the web font and of the system's font");
}

/// Issue #1238: a web font, a font in a worker, one site in two tabs and zoom. Nothing that the
/// pages draw is taken out of a display list, and nothing is refused.
fn test_an_honest_page_keeps_its_text_in_several_processes() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        let mut preferences = Preferences::default();
        preferences.dom_fontface_enabled = true;
        preferences.dom_offscreen_canvas_enabled = true;
        builder.opts(opts).preferences(preferences)
    });
    trail::keep();
    let (_server, url) = make_server(
        |request: HyperRequest<Incoming>,
         response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let (kind, body) = match request.uri().path() {
                "/ahem.ttf" => ("font/ttf", AHEM.to_vec()),
                "/worker.js" => ("text/javascript", WORKER.as_bytes().to_vec()),
                _ => ("text/html; charset=utf-8", PAGE.as_bytes().to_vec()),
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(kind));
            *response.body_mut() = make_body(body);
        },
    );
    // Two tabs, each with a worker, take longer than one page on a busy machine.
    servo_test.set_deadline(Duration::from_secs(40));
    let open = || {
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .url(url.url().into_url())
            .delegate(Rc::new(WebViewDelegateImpl::default()))
            .build();
        spin_for_at_most(&servo_test, page_limit(Duration::from_secs(10)), || {
            webview.page_title().as_deref() != Some("done")
        });
        assert_eq!(webview.page_title().as_deref(), Some("done"));
        first_page_seen();
        webview.show();
        webview
    };

    let first = open();
    assert_text_is_drawn(&servo_test, &first, 4_000, "the first tab");
    let second = open();
    assert_text_is_drawn(&servo_test, &second, 4_000, "a second tab of the site");
    // The page is laid out zoomed, but in this mode the picture stays at the old size, also after
    // a reload (issue #1314). So this shows that the text stays, not that it is drawn larger.
    second.set_page_zoom(2.0);
    second.reload();
    assert_text_is_drawn(&servo_test, &second, 4_000, "zoomed");

    assert_eq!(trail::refusals(), Vec::<String>::new());
}
