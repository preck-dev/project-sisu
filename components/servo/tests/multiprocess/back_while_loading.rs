// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Back while a page of another content process loads (issue #1245).

use std::io::{Read, Write};
use std::rc::Rc;
use std::time::Duration;

use servo::{LoadStatus, WebViewBuilder};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl};
use crate::{first_page_seen, page_limit, spin_for_at_most};

tests![test_back_from_a_page_that_loads_in_several_processes];

/// Back while the body of the next page, of another site and so of another content process, is
/// held back: the broker takes what the page that is shown again says of its load (issue #1245).
fn test_back_from_a_page_that_loads_in_several_processes() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("A listener");
    let port = listener
        .local_addr()
        .expect("The listener's address")
        .port();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for mut stream in listener.incoming().flatten() {
            let mut request = [0; 4096];
            let length = stream.read(&mut request).unwrap_or(0);
            let next = request[..length].starts_with(b"GET /next ");
            // Long enough for the engine to make the document and its body.
            let body = format!(
                "<!DOCTYPE html><title>{}</title><body><p>{}</p>",
                if next { "next" } else { "first" },
                "part ".repeat(1000)
            );
            let announced = body.len() + usize::from(next);
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\
                 Content-Length: {announced}\r\n\r\n{body}"
            );
            if next {
                held.push(stream);
            }
        }
    });
    let at =
        |host: &str, path: &str| Url::parse(&format!("http://{host}:{port}{path}")).expect("A URL");

    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        builder.opts(opts)
    });
    let tab = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(at("localhost", "/first"))
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .build();
    let limit = Duration::from_secs(5);
    let waits_for = |url: &Url, status: LoadStatus| {
        !spin_for_at_most(&servo_test, page_limit(limit), || {
            tab.url().as_ref() != Some(url) || tab.load_status() != status
        })
    };
    let first = at("localhost", "/first");
    let next = at("127.0.0.1", "/next");
    assert!(waits_for(&first, LoadStatus::Complete));
    first_page_seen();
    tab.load(next.clone());
    assert!(waits_for(&next, LoadStatus::HeadParsed));
    tab.go_back(1);
    assert!(
        waits_for(&first, LoadStatus::Complete),
        "{:?}",
        tab.load_status()
    );
    tab.go_forward(1);
    assert!(
        waits_for(&next, LoadStatus::HeadParsed),
        "{:?}",
        tab.load_status()
    );
}
