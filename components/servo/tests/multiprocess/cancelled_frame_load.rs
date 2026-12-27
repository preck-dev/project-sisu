// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A frame whose load the embedder cancels (issue #853).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use servo::{
    LoadStatus, WebResourceLoad, WebResourceResponse, WebView, WebViewBuilder, WebViewDelegate,
};
use servo_config::opts;
use url::Url;

use crate::common::ServoTest;
use crate::{page_limit, spin_for_at_most, wait_for_title};

tests![
    test_frame_with_cancelled_load_in_one_process,
    test_frame_with_cancelled_load_in_several_processes,
];

/// The host whose loads [`CancellingDelegate`] cancels. It does not exist.
const CANCELLED_HOST: &str = "cancelled.invalid";

/// Cancels every load from [`CANCELLED_HOST`], as a content blocker does.
#[derive(Default)]
struct CancellingDelegate {
    /// The paths of the loads that were cancelled.
    cancelled: RefCell<Vec<String>>,
}

impl WebViewDelegate for CancellingDelegate {
    fn notify_new_frame_ready(&self, webview: WebView) {
        webview.paint();
    }

    fn load_web_resource(&self, _webview: WebView, load: WebResourceLoad) {
        let url = load.request.url.clone().into_url();
        if url.host_str() == Some(CANCELLED_HOST) {
            self.cancelled.borrow_mut().push(url.path().to_owned());
            load.intercept(WebResourceResponse::new(url)).cancel();
        }
    }
}

/// Issue #853: a page with a frame whose load the embedder cancels finishes loading and gets its
/// `load` event, whoever sent the frame there.
fn test_frame_with_cancelled_load(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        builder.opts(opts)
    });

    for (path, frame) in [
        // The address that the frame has from the start.
        (
            "/from-the-start",
            "<iframe src='http://cancelled.invalid/from-the-start'></iframe>",
        ),
        // The page sends its frame on before it has finished loading.
        (
            "/by-the-page",
            "<iframe srcdoc='<p>a frame</p>'></iframe><script>\
             const frame = document.querySelector('iframe');\
             frame.removeAttribute('srcdoc');\
             frame.src = 'http://cancelled.invalid/by-the-page';</script>",
        ),
        // The frame goes on by itself: by a script, and by a link.
        (
            "/by-its-script",
            "<iframe srcdoc=\"<script>\
             location.href = 'http://cancelled.invalid/by-its-script';</script>\"></iframe>",
        ),
        (
            "/by-its-link",
            "<iframe srcdoc=\"<a href='http://cancelled.invalid/by-its-link'>a link</a>\
             <script>document.querySelector('a').click();</script>\"></iframe>",
        ),
    ] {
        let delegate = Rc::new(CancellingDelegate::default());
        let page = format!(
            "data:text/html,<!DOCTYPE html><title>loading</title>\
             <body onload=\"document.title = 'loaded'\">{frame}</body>"
        );
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .url(Url::parse(&page).expect("The URL of the page should be valid"))
            .delegate(delegate.clone())
            .build();
        let limit = page_limit(Duration::from_secs(10));
        let finished = !spin_for_at_most(&servo_test, limit, || {
            webview.load_status() != LoadStatus::Complete || delegate.cancelled.borrow().is_empty()
        });
        assert_eq!(*delegate.cancelled.borrow(), [path]);
        assert!(
            finished,
            "{path}: the page with the frame did not finish loading"
        );
        assert!(
            wait_for_title(&servo_test, &webview, "loaded"),
            "{path}: the page got no `load` event"
        );

        // Nothing of the cancelled load is left behind: a picture of the page waits until no load
        // is on its way in the tab.
        let taken = Rc::new(Cell::new(false));
        webview.take_screenshot(None, {
            let taken = taken.clone();
            move |result| taken.set(result.is_ok())
        });
        let pictured = !spin_for_at_most(&servo_test, Duration::from_secs(10), || !taken.get());
        assert!(
            pictured,
            "{path}: no picture of the page could be taken after its load"
        );
    }
}

fn test_frame_with_cancelled_load_in_one_process() {
    test_frame_with_cancelled_load(false);
}

fn test_frame_with_cancelled_load_in_several_processes() {
    test_frame_with_cancelled_load(true);
}
