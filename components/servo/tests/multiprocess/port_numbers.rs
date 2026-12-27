// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The routers and ports of worker threads, whose numbers are of namespaces that the threads asked
//! for, are taken as their process's own (check 64, #1600).

use std::rc::Rc;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::WebViewBuilder;
use servo_config::opts;

use crate::common::{ServoTest, WebViewDelegateImpl};
use crate::wait_for_title;

tests![test_workers_make_routers_and_ports_of_their_own];

/// Each worker makes a channel, gives the page one end and listens on the other, and listens to a
/// broadcast channel. Both answers come back only through the routers that the worker registered.
const PAGE: &str = r#"<!doctype html><title>starting</title><script>
    const got = [];
    function hear(event) {
        if (!event.ports.length) {
            got.push(event.data);
            if (got.length == 4) document.title = got.sort().join(" ");
            return;
        }
        const [name] = event.data;
        event.ports[0].postMessage("to the port");
        new BroadcastChannel(name).postMessage("to all");
    }
    new Worker("worker.js").onmessage = hear;
    new SharedWorker("shared.js").port.onmessage = hear;
    </script>"#;

const BOTH: &str = r#"
    function serve(name, page) {
        const channel = new MessageChannel();
        channel.port1.onmessage = () => page.postMessage(name + "-port");
        new BroadcastChannel(name).onmessage = () => page.postMessage(name + "-broadcast");
        page.postMessage([name], [channel.port2]);
    }
    "#;

fn test_workers_make_routers_and_ports_of_their_own() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        opts.hard_fail = false;
        builder.opts(opts)
    });
    let (server, url) = make_server(
        |request: HyperRequest<Incoming>,
         response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let (kind, body) = match request.uri().path() {
                "/worker.js" => (
                    "text/javascript",
                    format!("{BOTH} serve('dedicated', self);"),
                ),
                "/shared.js" => (
                    "text/javascript",
                    format!("{BOTH} onconnect = e => serve('shared', e.ports[0]);"),
                ),
                _ => ("text/html", PAGE.to_owned()),
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(kind));
            *response.body_mut() = make_body(body.into_bytes());
        },
    );
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.url().into_url())
        .delegate(delegate.clone())
        .build();

    assert!(
        wait_for_title(
            &servo_test,
            &webview,
            "dedicated-broadcast dedicated-port shared-broadcast shared-port"
        ),
        "got {:?}",
        webview.page_title()
    );
    assert_eq!(delegate.crashes.get(), 0);
    drop(server);
}
