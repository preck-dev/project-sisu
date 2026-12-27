// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! After Back over an entry of `pushState`, the first process judges the page's requests by the
//! address that the page is back at (issue #1415).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue, REFERER};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{JSValue, WebResourceLoad, WebView, WebViewBuilder, WebViewDelegate};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{first_page_seen, page_limit, spin_for_at_most};

tests![test_back_over_a_pushed_state_in_several_processes];

/// The address of the page by which each request for `/probe` was judged, by the first process.
#[derive(Default)]
struct PagesOfProbes(RefCell<Vec<Option<Url>>>);

impl WebViewDelegate for PagesOfProbes {
    fn load_web_resource(&self, _webview: WebView, load: WebResourceLoad) {
        let request = load.request();
        if request.url.path() == "/probe" {
            let page = request.page_url.clone().map(|url| url.into_url());
            self.0.borrow_mut().push(page);
        }
    }
}

fn test_back_over_a_pushed_state_in_several_processes() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    let referrers = Arc::new(Mutex::new(Vec::<String>::new()));
    let received = referrers.clone();
    let (_server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            if request.uri().path() == "/probe" {
                let referrer = request.headers().get(REFERER);
                let referrer = referrer.and_then(|value| value.to_str().ok());
                received
                    .lock()
                    .unwrap()
                    .push(referrer.unwrap_or_default().to_owned());
            }
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(b"<!DOCTYPE html><p>a page</p>".to_vec());
        },
    );
    let first = url.url().into_url().join("first").expect("A URL");
    let pushed = first.join("pushed").expect("A URL");

    let delegate = Rc::new(PagesOfProbes::default());
    let tab = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(first.clone())
        .delegate(delegate.clone())
        .build();
    // The constellation tells the tab its address after it has told the first process.
    let is_at = |url: &Url| {
        !spin_for_at_most(&servo_test, page_limit(Duration::from_secs(5)), || {
            tab.url().as_ref() != Some(url)
        })
    };
    // A request of the page: the address that its referrer shows, and that of its page.
    let probe = |count: usize| {
        let sent = evaluate_javascript(&servo_test, tab.clone(), "fetch('/probe'); true");
        assert_eq!(sent, Ok(JSValue::Boolean(true)));
        spin_for_at_most(&servo_test, Duration::from_secs(5), || {
            referrers.lock().unwrap().len() < count
        });
        (
            referrers.lock().unwrap().get(count - 1).cloned(),
            delegate.0.borrow().get(count - 1).cloned().flatten(),
        )
    };

    assert!(is_at(&first));
    first_page_seen();
    let result = evaluate_javascript(
        &servo_test,
        tab.clone(),
        "history.pushState(null, '', '/pushed'); true",
    );
    assert_eq!(result, Ok(JSValue::Boolean(true)));
    assert!(is_at(&pushed));
    assert_eq!(probe(1), (Some(pushed.to_string()), Some(pushed.clone())));

    tab.go_back(1);
    assert!(is_at(&first));
    assert_eq!(probe(2), (Some(first.to_string()), Some(first.clone())));
}
