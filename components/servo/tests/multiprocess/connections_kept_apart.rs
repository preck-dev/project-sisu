// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A connection that was opened below one page is not used below another
//! (`docs/design/kept-apart.md`, #2738). `a.localhost` and `b.localhost` are in the address field,
//! and both have a picture and a frame of `c.localhost`, whose server counts its connections.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use http::header::{self, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server, replace_host_table};
use servo::WebViewBuilder;
use servo_config::opts;
use url::Url;

use crate::common::ServoTest;
use crate::{first_page_seen, page_limit, spin_for_at_most};

tests![
    test_connections_are_kept_apart_by_site_in_one_process,
    test_connections_are_kept_apart_by_site_in_several_processes,
];

/// The page of a tab. The frame comes after the picture, so each finds the connections idle.
const TOP: &str = "<!DOCTYPE html><body>
<img src='http://c.localhost:PORT/picture'>
<script>onload = () => {
  const frame = document.createElement('iframe');
  frame.src = 'http://c.localhost:PORT/frame';
  frame.onload = () => fetch('/loaded', { cache: 'no-store' });
  document.body.append(frame);
};</script>";

/// What the server of c has seen.
#[derive(Default)]
struct Seen {
    connections: AtomicUsize,
    requests: AtomicUsize,
}

/// A server for c that keeps its connections open. Gives its port.
fn serve_c(seen: Arc<Seen>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            seen.connections.fetch_add(1, Ordering::SeqCst);
            let seen = seen.clone();
            thread::spawn(move || {
                let lines = BufReader::new(stream.try_clone().unwrap()).lines();
                // None of the requests has a body, so an empty line ends each.
                for line in lines.map_while(Result::ok) {
                    if !line.is_empty() {
                        continue;
                    }
                    seen.requests.fetch_add(1, Ordering::SeqCst);
                    let answer = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\
                        Cache-Control: no-store\r\nContent-Length: 4\r\n\r\nhere";
                    if stream.write_all(answer.as_bytes()).is_err() {
                        return;
                    }
                }
            });
        }
    });
    port
}

fn test_connections_are_kept_apart_by_site(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    replace_host_table(HashMap::from(
        ["a", "b", "c"].map(|site| (format!("{site}.localhost"), "127.0.0.1".parse().unwrap())),
    ));

    let seen = Arc::new(Seen::default());
    let top = TOP.replace("PORT", &serve_c(seen.clone()).to_string());
    let loaded = Arc::new(AtomicUsize::new(0));
    let noted = loaded.clone();
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let body = match request.uri().path() {
                "/top" => top.clone(),
                "/loaded" => {
                    noted.fetch_add(1, Ordering::SeqCst);
                    String::new()
                },
                _ => String::new(),
            };
            response
                .headers_mut()
                .insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(body.into_bytes());
        },
    );
    let base = url.url().into_url();

    // How many connections c has had after the visit: below each site one for the page's picture
    // and one for c's own frame, and a second visit below the same site uses them again.
    for (visit, (site, connections)) in [("a", 2), ("a", 2), ("b", 4), ("b", 4), ("a", 4)]
        .into_iter()
        .enumerate()
    {
        let mut address: Url = base.join("top").unwrap();
        address
            .set_host(Some(&format!("{site}.localhost")))
            .unwrap();
        address.set_query(Some(&visit.to_string()));
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .url(address)
            .build();
        let limit = page_limit(Duration::from_secs(10));
        spin_for_at_most(&servo_test, limit, || {
            loaded.load(Ordering::SeqCst) <= visit
        });
        assert_eq!(loaded.load(Ordering::SeqCst), visit + 1, "visit {visit}");
        first_page_seen();
        assert_eq!(
            (
                seen.requests.load(Ordering::SeqCst),
                seen.connections.load(Ordering::SeqCst)
            ),
            (2 * (visit + 1), connections),
            "requests and connections after visit {visit}, of {site}"
        );
        drop(webview);
        // Time for the connections to be given back to the pool.
        thread::sleep(Duration::from_millis(100));
    }
    let _ = server.close();
}

fn test_connections_are_kept_apart_by_site_in_one_process() {
    test_connections_are_kept_apart_by_site(false);
}

fn test_connections_are_kept_apart_by_site_in_several_processes() {
    test_connections_are_kept_apart_by_site(true);
}
