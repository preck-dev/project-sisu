// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Painting's record of the numbers of font keys does not grow with the pages that are gone
//! (issue #1501).

use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{WebView, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, WebViewDelegateImpl, wait_for_webview_scene_to_be_up_to_date};
use crate::{
    CONTENT_PROCESS_LIST_VARIABLE, content_processes, content_processes_since, kill, page,
    reported_bytes, spin_for_at_most, wait_for_title,
};

tests![
    test_the_record_of_font_keys_does_not_grow_with_sites_left,
    test_the_record_of_font_keys_lets_go_of_a_lost_process,
];

/// The web fonts of one page. Each takes a key for the font and one for its instance.
const FONTS_OF_A_PAGE: usize = 50;

/// What the record may move by without any page keeping it: the free keys that the font service
/// holds for the window (40 of each kind at most), and a few instances of system fonts.
const SLACK: usize = 90;

/// A page with [`FONTS_OF_A_PAGE`] web fonts, all in use, each from an address of its own (in
/// the page as `data:` addresses they make a debug build too slow). Its title is its path once
/// they are loaded.
fn page_of_fonts() -> String {
    let mut rules = String::new();
    let mut text = String::new();
    for index in 0..FONTS_OF_A_PAGE {
        rules.push_str(&format!(
            "@font-face {{ font-family: f{index}; src: url(/font/{index}) }}"
        ));
        text.push_str(&format!("<span style='font-family: f{index}'>x</span>"));
    }
    format!(
        "<!DOCTYPE html><style>{rules}</style><body>{text}<script>\
         document.body.offsetWidth; \
         document.fonts.ready.then(() => {{ document.title = location.pathname; }});\
         </script></body>"
    )
}

/// The numbers that painting's record holds.
fn numbers_held(servo_test: &ServoTest) -> usize {
    reported_bytes(servo_test, ["paint", "font-keys"]) / size_of::<u32>()
}

/// Wait until the record holds as many numbers as `wanted` accepts, and say how many.
fn wait_for_numbers(servo_test: &ServoTest, what: &str, wanted: impl Fn(usize) -> bool) -> usize {
    let start = Instant::now();
    loop {
        let held = numbers_held(servo_test);
        if wanted(held) {
            return held;
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "{what}: the record holds {held} numbers"
        );
        spin_for_at_most(servo_test, Duration::from_millis(100), || true);
    }
}

fn open(servo_test: &ServoTest, url: url::Url, title: &str) -> WebView {
    // The delegate paints each new frame: without that no screenshot is ever taken.
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url)
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .build();
    assert!(wait_for_title(servo_test, &webview, title));
    webview
}

fn servo_test_and_server() -> (ServoTest, net::test_util::Server, url::Url) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        opts.hard_fail = false;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        // The page before the one shown is kept for the way back, and no more.
        preferences.session_history_max_length = 1;
        builder.opts(opts).preferences(preferences)
    });
    let body = page_of_fonts();
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let (kind, bytes) = if request.uri().path().starts_with("/font/") {
                let font = include_bytes!("../../../../tests/wpt/tests/fonts/Ahem.ttf");
                ("font/ttf", font.to_vec())
            } else {
                ("text/html", body.clone().into_bytes())
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(kind));
            *response.body_mut() = make_body(bytes);
        },
    );
    (servo_test, server, url.url().into_url())
}

/// One tab goes from site to site. The record holds what the pages that are still there use.
fn test_the_record_of_font_keys_does_not_grow_with_sites_left() {
    let (servo_test, _server, base) = servo_test_and_server();
    let address = |visit: usize| {
        let mut url = base.join(&format!("{visit}")).expect("an address");
        let host = ["localhost", "127.0.0.1"][visit % 2];
        url.set_host(Some(host)).expect("a host");
        url
    };
    let tab = open(&servo_test, address(0), "/0");
    let mut held = Vec::new();
    for visit in 1..10 {
        tab.load(address(visit));
        assert!(wait_for_title(&servo_test, &tab, &format!("/{visit}")));
        wait_for_webview_scene_to_be_up_to_date(&servo_test, &tab);
        // Two pages are there: the one shown and the one before it.
        if visit > 2 {
            let most = held[0] + SLACK;
            held.push(wait_for_numbers(
                &servo_test,
                &format!("visit {visit}, after {held:?}"),
                |numbers| numbers <= most,
            ));
        } else if visit == 2 {
            held.push(wait_for_numbers(&servo_test, "two pages", |numbers| {
                numbers >= 4 * FONTS_OF_A_PAGE
            }));
        }
    }
}

/// A content process is killed: it takes nothing back itself.
fn test_the_record_of_font_keys_lets_go_of_a_lost_process() {
    let list = PathBuf::from(
        std::env::var(CONTENT_PROCESS_LIST_VARIABLE)
            .expect("The test program should have been started with a list of processes"),
    );
    let (servo_test, _server, base) = servo_test_and_server();
    // A tab that stays, so that the window's record stays.
    let _staying = open(&servo_test, page("staying"), "staying");
    let before = numbers_held(&servo_test);
    let started = content_processes(&list);

    let tab = open(&servo_test, base.join("lost").expect("an address"), "/lost");
    wait_for_webview_scene_to_be_up_to_date(&servo_test, &tab);
    // Its keys come partly from the free ones that the record counts already.
    let with_page = numbers_held(&servo_test);
    assert!(
        with_page >= before + FONTS_OF_A_PAGE,
        "a page of web fonts: the record holds {with_page} numbers, {before} before it"
    );

    for process in content_processes_since(&list, &started) {
        kill(process);
    }
    wait_for_numbers(&servo_test, "its process was killed", |numbers| {
        numbers <= with_page + SLACK - 2 * FONTS_OF_A_PAGE
    });
}
