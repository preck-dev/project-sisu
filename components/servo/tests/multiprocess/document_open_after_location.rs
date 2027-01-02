// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A document written right after the page has sent itself, or its frame, to another address
//! (issue #2771).

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

use servo::WebViewBuilder;
use servo_config::opts;
use url::Url;

use crate::common::ServoTest;
use crate::{page_limit, spin_for_at_most};

tests![
    test_document_open_after_location_keeps_the_loads_in_one_process,
    test_document_open_after_location_keeps_the_loads_in_several_processes,
];

/// Sends its own window, or with `#frame` its frame's, to `/next`, and writes a document with a
/// picture and a script into it at once. The title then says what of it has loaded.
const PAGE: &str = r#"<!DOCTYPE html><title>loading</title><body><script>
const framed = location.hash == '#frame';
if (framed) document.body.appendChild(document.createElement('iframe'));
function write() {
  const target = framed ? frames[0] : window;
  const doc = target.document;
  target.location = '/next';
  doc.open();
  doc.write('<body><script>var seen = []; onload = () => seen.push("load");</' + 'script>' +
    '<img src="/picture" onload="seen.push(\'picture\')"><script src="/script"></' + 'script>');
  doc.close();
  let rounds = 0;
  (function report() {
    const seen = target.seen || [];
    if (seen.length < 3 && ++rounds < 50) return setTimeout(report, 100);
    const title = `written ${seen.sort()}`;
    document.title = title;
    fetch(`/report?${title}`);
  })();
}
onload = () => setTimeout(write);
</script>"#;

/// A picture of one pixel.
const PICTURE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"></svg>"#;

fn answer(stream: &mut TcpStream, content_type: &str, body: &str) {
    // The engine may have closed the connection of a load that it stopped.
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nConnection: close\r\n\
         Cache-Control: no-store\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
}

fn serve(listener: TcpListener) {
    for mut stream in listener.incoming().flatten() {
        std::thread::spawn(move || {
            let mut request = [0; 4096];
            let length = stream.read(&mut request).unwrap_or(0);
            let request = &request[..length];
            // What the written document loads, and the page that must not take its place, come
            // after the task that the navigation queued has run.
            if request.starts_with(b"GET /picture ") {
                std::thread::sleep(Duration::from_millis(500));
                answer(&mut stream, "image/svg+xml", PICTURE);
            } else if request.starts_with(b"GET /script ") {
                std::thread::sleep(Duration::from_millis(500));
                answer(&mut stream, "text/javascript", "seen.push('script');");
            } else if request.starts_with(b"GET /next ") {
                std::thread::sleep(Duration::from_secs(1));
                answer(
                    &mut stream,
                    "text/html",
                    "<!DOCTYPE html><title>next</title>",
                );
            } else {
                answer(&mut stream, "text/html", PAGE);
            }
        });
    }
}

fn test_document_open_after_location_keeps_the_loads(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        builder.opts(opts)
    });

    let listener = TcpListener::bind("127.0.0.1:0").expect("A listener");
    let port = listener
        .local_addr()
        .expect("The listener's address")
        .port();
    std::thread::spawn(move || serve(listener));

    for target in ["", "#frame"] {
        let url = Url::parse(&format!("http://127.0.0.1:{port}/page{target}")).expect("A URL");
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .url(url)
            .build();
        let told = || {
            webview
                .page_title()
                .filter(|title| title.starts_with("written ") || title == "next")
        };
        spin_for_at_most(&servo_test, page_limit(Duration::from_secs(15)), || {
            told().is_none()
        });
        assert_eq!(
            told().as_deref(),
            Some("written load,picture,script"),
            "{target:?}"
        );
    }
}

fn test_document_open_after_location_keeps_the_loads_in_one_process() {
    test_document_open_after_location_keeps_the_loads(false);
}

fn test_document_open_after_location_keeps_the_loads_in_several_processes() {
    test_document_open_after_location_keeps_the_loads(true);
}
