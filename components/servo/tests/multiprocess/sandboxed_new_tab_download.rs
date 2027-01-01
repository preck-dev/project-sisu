// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A download link with `target=_blank` in a sandboxed frame with `allow-downloads` (issue
//! #1572).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use http::header::{CONTENT_DISPOSITION, CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{ConsoleLogLevel, WebView, WebViewBuilder, WebViewDelegate};
use servo_config::{opts, prefs};

use crate::common::ServoTest;
use crate::spin_for_at_most;

tests![test_a_download_link_to_a_new_tab_of_a_sandboxed_frame];

/// Keeps the new windows, the addresses of the downloads and the console's lines.
struct Keeper {
    rendering_context: Rc<dyn servo::RenderingContext>,
    opened: RefCell<Vec<WebView>>,
    downloaded: RefCell<Vec<String>>,
    console: RefCell<Vec<String>>,
}

impl WebViewDelegate for Keeper {
    fn request_create_new(&self, parent: WebView, request: servo::CreateNewWebViewRequest) {
        let popup = request
            .builder(self.rendering_context.clone())
            .delegate(parent.delegate())
            .build();
        self.opened.borrow_mut().push(popup);
    }

    fn request_download(&self, _: WebView, download: net::download::Download) {
        self.downloaded.borrow_mut().push(download.head.url.clone());
    }

    fn show_console_message(&self, _: WebView, _: ConsoleLogLevel, message: String) {
        self.console.borrow_mut().push(message);
    }
}

/// With `allow-popups` the file arrives at the embedder. Without it there is no new tab, and the
/// console says why.
fn test_a_download_link_to_a_new_tab_of_a_sandboxed_frame() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        let mut preferences = prefs::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    // After Servo: a server that is made first starts the async runtime, which Servo then cannot.
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let body = match request.uri().path() {
                "/top" => "<iframe sandbox='allow-scripts allow-popups allow-downloads' \
                           src='/frame?popups'></iframe>\
                           <iframe sandbox='allow-scripts allow-downloads' \
                           src='/frame?no-popups'></iframe>"
                    .to_owned(),
                "/frame" => format!(
                    "<a href='/file?{}' target=_blank>a</a>\
                     <script>document.querySelector('a').click()</script>",
                    request.uri().query().unwrap_or_default()
                ),
                _ => "file".to_owned(),
            };
            let headers = response.headers_mut();
            headers.insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            if request.uri().path() == "/file" {
                headers.insert(CONTENT_DISPOSITION, HeaderValue::from_static("attachment"));
            }
            *response.body_mut() = make_body(body.into_bytes());
        },
    );

    let keeper = Rc::new(Keeper {
        rendering_context: servo_test.rendering_context.clone(),
        opened: Default::default(),
        downloaded: Default::default(),
        console: Default::default(),
    });
    let _webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(keeper.clone())
        .url(url.as_url().join("/top").expect("an address"))
        .build();

    let refusal = "Blocked a new window: this document is sandboxed without allow-popups.";
    let timed_out = spin_for_at_most(&servo_test, crate::page_limit(Duration::ZERO), || {
        keeper.downloaded.borrow().is_empty() ||
            !keeper.console.borrow().iter().any(|line| line == refusal)
    });
    let downloaded = keeper.downloaded.borrow().clone();
    let console = keeper.console.borrow().clone();
    let opened = keeper.opened.borrow().len();
    // A kept window holds its delegate and Servo: the engine would never be shut down.
    keeper.opened.borrow_mut().clear();
    assert!(!timed_out, "Downloads {downloaded:?}, console {console:?}");
    // Only the frame that allows popups downloads.
    assert_eq!(downloaded.len(), 1, "{downloaded:?}");
    assert!(downloaded[0].ends_with("/file?popups"), "{downloaded:?}");
    assert_eq!(opened, 1);

    let _ = server.close();
}
