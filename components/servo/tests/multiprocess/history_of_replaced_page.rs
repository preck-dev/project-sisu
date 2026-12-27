// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `location.replace` replaces the current entry of the history alone: the other entries of
//! the page before load that page again (issue #1570). A reload keeps them all.

use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{JSValue, LoadStatus, WebView, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{first_page_seen, page_limit, spin_for_at_most};

tests![
    test_history_after_replace_in_one_process,
    test_history_after_replace_in_several_processes,
];

/// The page, or its frame, with the entry it is on.
struct Page<'a> {
    servo_test: &'a ServoTest,
    webview: WebView,
    in_frame: bool,
}

impl Page<'_> {
    fn window(&self) -> &'static str {
        if self.in_frame {
            "document.querySelector('iframe').contentWindow"
        } else {
            "window"
        }
    }

    fn run(&self, script: &str) {
        let script = format!("{}.{script}; 0", self.window());
        evaluate_javascript(self.servo_test, self.webview.clone(), script).expect("it runs");
    }

    /// Wait until the document, which has the path it was loaded from as its title, is at the
    /// address `path` and holds `mark`, which a document loaded anew does not.
    fn wait_for(&self, loaded: &str, path: &str, mark: &str) {
        let window = self.window();
        let script = format!(
            "{window}.document.title + ' ' + {window}.location.pathname + ' ' + {window}.mark"
        );
        let wanted = Ok(JSValue::String(format!("{loaded} {path} {mark}")));
        let mut last = evaluate_javascript(self.servo_test, self.webview.clone(), &script);
        for _ in 0..1000 {
            if last == wanted {
                break;
            }
            spin_for_at_most(self.servo_test, Duration::from_millis(10), || true);
            last = evaluate_javascript(self.servo_test, self.webview.clone(), &script);
        }
        assert_eq!(last, wanted);
        if !self.in_frame {
            spin_for_at_most(self.servo_test, Duration::from_secs(5), || {
                self.webview.url().is_none_or(|url| url.path() != path)
            });
            assert_eq!(self.webview.url().expect("an address").path(), path);
        }
    }
}

fn open<'a>(servo_test: &'a ServoTest, url: &url::Url, in_frame: bool) -> Page<'a> {
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.clone())
        .build();
    spin_for_at_most(servo_test, page_limit(Duration::from_secs(15)), || {
        webview.load_status() != LoadStatus::Complete
    });
    first_page_seen();
    Page {
        servo_test,
        webview,
        in_frame,
    }
}

/// Entries `/one`, `/m`, `/a` and `/b` of one document, and `location.replace` on `/a`.
fn replace_the_middle_entry(page: &Page) {
    page.wait_for("/one", "/one", "undefined");
    page.run("history.pushState(null, '', '/m')");
    page.run("history.pushState(null, '', '/a')");
    page.run("history.pushState(null, '', '/b')");
    page.run("history.back()");
    page.run("mark = 'first'");
    page.wait_for("/one", "/a", "first");
    page.run("location.replace('/two')");
    page.wait_for("/two", "/two", "undefined");

    // The entry before: the page is loaded again, and is one document for its entries there.
    page.run("history.back()");
    page.wait_for("/m", "/m", "undefined");
    page.run("mark = 'loaded'");
    page.run("history.back()");
    page.wait_for("/m", "/one", "loaded");

    // Forward to the new page, and on to the entry after it.
    page.run("history.forward()");
    page.wait_for("/m", "/m", "loaded");
    page.run("history.forward()");
    page.wait_for("/two", "/two", "undefined");
    page.run("history.forward()");
    page.wait_for("/b", "/b", "undefined");

    // Across the new page at once, and back. A frame has let the document go when it went on,
    // and loads it again.
    page.run("history.go(-3)");
    if page.in_frame {
        page.wait_for("/one", "/one", "undefined");
    } else {
        page.wait_for("/m", "/one", "loaded");
    }
    page.run("history.go(3)");
    page.wait_for("/b", "/b", "undefined");
}

/// The entry that a fragment navigation made.
fn replace_a_fragment_entry(page: &Page) {
    page.wait_for("/one", "/one", "undefined");
    page.run("location.hash = 'part'");
    page.run("mark = 'first'");
    page.wait_for("/one", "/one", "first");
    page.run("location.replace('/two')");
    page.wait_for("/two", "/two", "undefined");
    page.run("history.back()");
    page.wait_for("/one", "/one", "undefined");
    page.run("history.forward()");
    page.wait_for("/two", "/two", "undefined");
}

/// A reload is the same page again, also for its other entries.
fn reload_keeps_the_entries(page: &Page) {
    page.wait_for("/one", "/one", "undefined");
    page.run("history.pushState(null, '', '/a')");
    page.run("mark = 'first'");
    page.wait_for("/one", "/a", "first");
    page.run("location.reload()");
    page.wait_for("/a", "/a", "undefined");
    page.run("mark = 'again'");
    page.run("history.back()");
    page.wait_for("/a", "/one", "again");
}

fn test_history_after_replace(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    let (_server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let body = match request.uri().path() {
                "/with-frame" => "<!DOCTYPE html><iframe src='/one'></iframe>".to_owned(),
                path => format!("<!DOCTYPE html><title>{path}</title>"),
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(body.into_bytes());
        },
    );
    let url = url.url().into_url();

    for (path, in_frame) in [("one", false), ("with-frame", true)] {
        let url = url.join(path).unwrap();
        replace_the_middle_entry(&open(&servo_test, &url, in_frame));
        replace_a_fragment_entry(&open(&servo_test, &url, in_frame));
        reload_keeps_the_entries(&open(&servo_test, &url, in_frame));
    }
}

fn test_history_after_replace_in_one_process() {
    test_history_after_replace(false);
}

fn test_history_after_replace_in_several_processes() {
    test_history_after_replace(true);
}
