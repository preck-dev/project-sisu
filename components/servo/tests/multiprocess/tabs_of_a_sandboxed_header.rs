// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A frame that its own `Content-Security-Policy` header sandboxes asks for a tab as a site of its
//! own, although its address is of the page's site (issue #2593): the embedder is not told the
//! page's origin, which a saved leave goes by, and a click in the page does not count for it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use http::header::{self, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server, replace_host_table};
use servo::{
    CreateNewWebViewRequest, LoadStatus, MouseButton, WebView, WebViewBuilder, WebViewDelegate,
};
use servo_config::opts;
use webrender_api::units::DevicePoint;

use crate::common::{ServoTest, click_at_point, evaluate_javascript};
use crate::{page_limit, spin_for_at_most};

tests![
    test_a_frame_that_its_header_sandboxes_asks_for_a_tab_in_one_process,
    test_a_frame_that_its_header_sandboxes_asks_for_a_tab_in_several_processes,
];

/// The page of the tab. Its frame is at the left top, and the rest is the page's own.
const TOP: &str = "<!DOCTYPE html><body style='margin:0'><iframe \
    style='position:absolute;left:0;top:0;width:100px;height:100px;border:0' \
    src='/frame'></iframe><script>
onclick = () => document.title = 'clicked';
</script>";

const FRAME: &str = "<!DOCTYPE html><body><script>
onmessage = () => window.open('/new');
onclick = () => open('/new');
</script>";

/// What the embedder was told of each request for a tab: the asker's origin and whether a
/// click counts for it. No tab is made.
#[derive(Default)]
struct Asked {
    tabs: RefCell<Vec<(Option<String>, bool)>>,
    new_frames: Cell<usize>,
}

impl WebViewDelegate for Asked {
    fn notify_new_frame_ready(&self, webview: WebView) {
        webview.paint();
        self.new_frames.set(self.new_frames.get() + 1);
    }

    fn request_create_new(&self, _parent: WebView, request: CreateNewWebViewRequest) {
        self.tabs.borrow_mut().push((
            request.asker_origin().map(String::from),
            request.activation_reaching_asker().is_some(),
        ));
    }
}

fn a_frame_that_its_header_sandboxes_asks_for_a_tab(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    replace_host_table(HashMap::from([(
        "a.localhost".to_owned(),
        "127.0.0.1".parse().unwrap(),
    )]));
    let (_server, url) = make_server(
        |request: HyperRequest<Incoming>,
         response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let body = match request.uri().path() {
                "/top" => TOP,
                "/frame" => FRAME,
                _ => "",
            };
            let headers = response.headers_mut();
            headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html"));
            if request.uri().path() == "/frame" {
                headers.insert(
                    header::CONTENT_SECURITY_POLICY,
                    HeaderValue::from_static("sandbox allow-scripts allow-popups"),
                );
            }
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    let mut address = url.url().into_url();
    address.set_host(Some("a.localhost")).unwrap();
    let asked = Rc::new(Asked::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(asked.clone())
        .url(address.join("top").unwrap())
        .build();
    let limit = page_limit(Duration::from_secs(20));
    // The load waits for the frame's. A click needs a picture of both.
    spin_for_at_most(&servo_test, limit, || {
        webview.load_status() != LoadStatus::Complete
    });
    assert_eq!(webview.load_status(), LoadStatus::Complete);
    let frames = asked.new_frames.get();
    evaluate_javascript(
        &servo_test,
        webview.clone(),
        "requestAnimationFrame(() => document.body.style.background = 'green')",
    )
    .unwrap();
    spin_for_at_most(&servo_test, limit, || asked.new_frames.get() == frames);

    let next = |count: usize| {
        spin_for_at_most(&servo_test, limit, || asked.tabs.borrow().len() < count);
        asked
            .tabs
            .borrow()
            .get(count - 1)
            .cloned()
            .unwrap_or_else(|| panic!("no request {count} for a tab"))
    };
    let ask_by_message = || {
        evaluate_javascript(
            &servo_test,
            webview.clone(),
            "frames[0].postMessage('open', '*')",
        )
        .unwrap();
    };

    // A leave that is saved for `a.localhost` is not the frame's: its origin is not told.
    ask_by_message();
    assert_eq!(next(1), (None, false));

    // A click in the page, outside the frame, does not count for the frame.
    click_at_point(&webview, DevicePoint::new(300., 300.), MouseButton::Primary);
    spin_for_at_most(&servo_test, limit, || {
        webview.page_title().as_deref() != Some("clicked")
    });
    assert_eq!(webview.page_title().as_deref(), Some("clicked"));
    ask_by_message();
    assert_eq!(next(2), (None, false), "the page's click counted");

    // One in the frame does.
    click_at_point(&webview, DevicePoint::new(50., 50.), MouseButton::Primary);
    assert_eq!(next(3), (None, true));
}

fn test_a_frame_that_its_header_sandboxes_asks_for_a_tab_in_one_process() {
    a_frame_that_its_header_sandboxes_asks_for_a_tab(false);
}

fn test_a_frame_that_its_header_sandboxes_asks_for_a_tab_in_several_processes() {
    a_frame_that_its_header_sandboxes_asks_for_a_tab(true);
}
