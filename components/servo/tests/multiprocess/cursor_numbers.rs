// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A page with a cursor of its own is refused nothing (#1600).

use std::rc::Rc;
use std::time::Duration;

use euclid::Point2D;
use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use preck_broker::trail;
use servo::{Cursor, InputEvent, MouseMoveEvent, WebViewBuilder, WebViewPoint};
use servo_config::opts;

use crate::common::{ServoTest, WebViewDelegateImpl};
use crate::{spin_for_at_most, wait_for_title};

tests![test_a_page_with_a_cursor_of_its_own_is_refused_nothing];

const PAGE: &str = "<!doctype html><title>here</title>\
    <div style='width: 100vw; height: 100vh; cursor: url(/cursor.bmp), auto'></div>";

/// A BMP file of 16 by 16 black pixels.
fn bitmap() -> Vec<u8> {
    const SIDE: u32 = 16;
    let pixels = SIDE * SIDE * 3;
    let mut file = b"BM".to_vec();
    for number in [54 + pixels, 0, 54, 40, SIDE, SIDE] {
        file.extend_from_slice(&number.to_le_bytes());
    }
    file.extend_from_slice(&[1, 0, 24, 0]);
    file.extend_from_slice(&[0; 24]);
    file.resize(file.len() + pixels as usize, 0);
    file
}

fn test_a_page_with_a_cursor_of_its_own_is_refused_nothing() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        builder.opts(opts)
    });
    trail::keep();
    let (server, url) = make_server(
        |request: HyperRequest<Incoming>,
         response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let (kind, body) = match request.uri().path() {
                "/cursor.bmp" => ("image/bmp", bitmap()),
                "/next" => ("text/html", b"<title>next</title>".to_vec()),
                _ => ("text/html", PAGE.as_bytes().to_vec()),
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(kind));
            *response.body_mut() = make_body(body);
        },
    );
    servo_test.set_deadline(Duration::from_secs(40));
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.url().into_url())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .build();
    webview.show();
    assert!(wait_for_title(&servo_test, &webview, "here"));

    // The picture is fetched when the pointer first comes to it, so the pointer moves until it is
    // shown.
    for step in 0..100 {
        let at = 20. + (step % 2) as f32;
        webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(
            WebViewPoint::Device(Point2D::new(at, at)),
        )));
        spin_for_at_most(&servo_test, Duration::from_millis(100), || true);
        if matches!(webview.cursor(), Cursor::Image(_)) {
            break;
        }
    }
    assert!(
        matches!(webview.cursor(), Cursor::Image(_)),
        "{:?}",
        webview.cursor()
    );

    // Leaving the page takes its cursors away.
    webview.load(url.join("/next").expect("an address").into_url());
    assert!(wait_for_title(&servo_test, &webview, "next"));
    spin_for_at_most(&servo_test, Duration::from_millis(500), || true);
    assert_eq!(trail::refusals(), Vec::<String>::new());
    drop(server);
}
