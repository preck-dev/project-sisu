// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A page that stopped a smooth scroll while it was left hears its scrolls after Back
//! (issue #1222).

use std::rc::Rc;
use std::time::{Duration, Instant};

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{InputEvent, JSValue, WebViewBuilder, WheelDelta, WheelEvent, WheelMode};
use servo_config::opts;
use webrender_api::units::DevicePoint;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};
use crate::{FIRST_PAGE_LIMIT, comes_true, spin_for_at_most, wait_for_title};

tests![test_a_page_that_is_shown_again_hears_its_scrolls];

fn test_a_page_that_is_shown_again_hears_its_scrolls() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    servo_test.set_deadline(FIRST_PAGE_LIMIT + Duration::from_secs(4));
    let (_server, url) = make_server(
        |request: HyperRequest<Incoming>,
         response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let body = match request.uri().path() {
                "/first" => {
                    "<!DOCTYPE html><title>first</title><body style='height: 3000px'>\
                     <script>addEventListener('pagehide', () => scrollTo(0, 0));</script>"
                },
                _ => "<!DOCTYPE html><title>second</title>second",
            };
            response.headers_mut().insert(
                CONTENT_TYPE,
                HeaderValue::from_static("text/html; charset=utf-8"),
            );
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    // Another site, so that the second page has a process of its own.
    let mut first = url.url().into_url();
    first.set_host(Some("localhost")).expect("a host");
    first.set_path("/first");
    let mut second = first.clone();
    second.set_host(Some("127.0.0.1")).expect("a host");
    second.set_path("/second");

    let delegate = Rc::new(WebViewDelegateImpl::default());
    let tab = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(first)
        .build();
    tab.show();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &tab, &delegate);

    let run = |script: &str| evaluate_javascript(&servo_test, tab.clone(), script).expect(script);
    run("scrollTo({ top: 100, behavior: 'smooth' }); 0");
    assert!(comes_true(&servo_test, &tab, "scrollY == 100"));

    tab.load(second);
    assert!(wait_for_title(&servo_test, &tab, "second"));
    tab.go_back(1);
    assert!(wait_for_title(&servo_test, &tab, "first"));
    assert_eq!(run("scrollY"), JSValue::Number(0.));

    // A step of the wheel is lost as long as painting has no picture of the page again.
    let begun = Instant::now();
    while run("scrollY > 0") != JSValue::Boolean(true) {
        assert!(
            begun.elapsed() < Duration::from_secs(5),
            "the page hears nothing of where it is scrolled to"
        );
        let delta = WheelDelta {
            x: 0.,
            y: -30.,
            z: 0.,
            mode: WheelMode::DeltaPixel,
        };
        let event = WheelEvent::new(
            delta,
            DevicePoint::new(250., 250.).into(),
            Default::default(),
        );
        tab.notify_input_event(InputEvent::Wheel(event));
        spin_for_at_most(&servo_test, Duration::from_millis(100), || true);
    }
}
