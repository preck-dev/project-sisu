// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A request for an icon, or for what a page asks to have fetched ahead, says which page of the
//! tab it is from, so that the first process judges it by that page and not by the one that the
//! tab showed before (issue #1993).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{WebResourceLoad, WebView, WebViewBuilder, WebViewDelegate};
use servo_config::opts;
use url::Url;

use crate::common::ServoTest;
use crate::{first_page_seen, page_limit, spin_for_at_most};

tests![test_icons_and_links_name_their_page_in_several_processes];

/// For each request that the window was asked about: its path, whether it names a pipeline, and
/// the page by which the first process has it judged.
#[derive(Default)]
struct Asked(RefCell<Vec<(String, bool, Option<Url>)>>);

impl WebViewDelegate for Asked {
    fn load_web_resource(&self, _webview: WebView, load: WebResourceLoad) {
        let request = load.request();
        let page = request.page_url.clone().map(|url| url.into_url());
        self.0.borrow_mut().push((
            request.url.path().to_owned(),
            request.pipeline_id.is_some(),
            page,
        ));
    }
}

fn test_icons_and_links_name_their_page_in_several_processes() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    let (_server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let body: &[u8] = match request.uri().path() {
                "/linked" => {
                    b"<!DOCTYPE html><link rel=icon href=/icon.png>\
                      <link rel=prefetch href=/ahead.js><p>a page</p>"
                },
                _ => b"<!DOCTYPE html><p>a page</p>",
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(body.to_vec());
        },
    );
    let linked = url.url().into_url().join("linked").expect("A URL");
    let bare = linked.join("bare").expect("A URL");

    let delegate = Rc::new(Asked::default());
    let tab = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(linked.clone())
        .delegate(delegate.clone())
        .build();
    let asked_for = |path: &str| {
        spin_for_at_most(&servo_test, page_limit(Duration::from_secs(5)), || {
            !delegate.0.borrow().iter().any(|asked| asked.0 == path)
        });
        delegate
            .0
            .borrow()
            .iter()
            .find(|asked| asked.0 == path)
            .map(|asked| (asked.1, asked.2.clone()))
    };

    assert_eq!(asked_for("/icon.png"), Some((true, Some(linked.clone()))));
    first_page_seen();
    assert_eq!(asked_for("/ahead.js"), Some((true, Some(linked.clone()))));

    // A page with no icon of its own: the engine asks for `/favicon.ico`.
    tab.load(bare.clone());
    assert_eq!(asked_for("/favicon.ico"), Some((true, Some(bare.clone()))));
}
