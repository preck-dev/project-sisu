// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the opener of a window reads of it after Back to a page that was left while it loaded,
//! before that page has answered that it cannot be kept (issue #1618).
//!
//! The order is forced: the next page is of the same site, so it shares the event loop of the
//! page that was left, and it goes back in the script that first sees its own history entry.
//! The loop cannot answer for the left page before that script has ended.

use std::cell::RefCell;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::rc::Rc;
use std::time::Duration;

use servo::{CreateNewWebViewRequest, RenderingContext, WebView, WebViewBuilder, WebViewDelegate};
use servo_config::opts;
use url::Url;

use crate::common::ServoTest;
use crate::spin_for_at_most;

tests![
    test_opener_reads_the_address_after_back_to_a_page_left_while_loading,
    test_opener_is_refused_the_address_of_another_site_after_back,
];

/// Makes the window that the page opens, and keeps it.
struct Opener {
    rendering_context: Rc<dyn RenderingContext>,
    opened: RefCell<Vec<WebView>>,
}

impl WebViewDelegate for Opener {
    fn request_create_new(&self, parent: WebView, request: CreateNewWebViewRequest) {
        let popup = request
            .builder(self.rendering_context.clone())
            .delegate(parent.delegate())
            .build();
        self.opened.borrow_mut().push(popup);
    }
}

fn answer(mut stream: &TcpStream, more_to_come: usize, body: &str) {
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\
         Content-Length: {}\r\n\r\n{body}",
        body.len() + more_to_come
    );
}

/// A page of `127.0.0.1` opens a window with a page of `host`, which never ends loading and goes
/// on to another page of `host`, which goes back. Returns what the opener reads as the window's
/// address once the first page has been asked for again.
fn address_read_by_the_opener(host: &str) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("A listener");
    let port = listener
        .local_addr()
        .expect("The listener's address")
        .port();
    let first = format!("http://{host}:{port}/first");
    let second = format!("http://{host}:{port}/second");
    let opener = format!(
        r#"<!DOCTYPE html><title>opener</title><script>
        onload = () => {{
            const opened = window.open("{first}", "opened");
            onmessage = async () => {{
                await fetch("/until-loaded-again");
                setTimeout(() => {{
                    try {{
                        document.title = opened.location.href;
                    }} catch (error) {{
                        document.title = error.name;
                    }}
                }}, 500);
            }};
        }};
        </script>"#
    );
    // The first page goes on to the second one, and its body does not end. It is long enough
    // for the engine to make the document and run the script while the rest is awaited. Loaded
    // again, it stays.
    let padding = "part ".repeat(1000);
    let first_page = format!(
        r#"<!DOCTYPE html><title>first</title><body><script>
        setTimeout(() => window.open("{second}", "_self"), 100);
        </script><p>{padding}</p>"#
    );
    let first_page_again = format!("<!DOCTYPE html><title>first</title><body><p>{padding}</p>");
    // The window's history has two entries once the second page is in it.
    let second_page = r#"<!DOCTYPE html><title>second</title><script>
        const limit = Date.now() + 5000;
        while (history.length < 2 && Date.now() < limit) {}
        history.back();
        opener.postMessage("back", "*");
        </script>"#;

    std::thread::spawn(move || {
        let (asked_again_sender, asked_again) = std::sync::mpsc::channel();
        let mut asked_again = Some(asked_again);
        let mut held = Vec::new();
        let mut first_asked = 0;
        for mut stream in listener.incoming().flatten() {
            let mut request = [0; 4096];
            let length = stream.read(&mut request).unwrap_or(0);
            let request = String::from_utf8_lossy(&request[..length]).into_owned();
            match request.split(' ').nth(1).unwrap_or_default() {
                "/opener" => answer(&stream, 0, &opener),
                "/second" => answer(&stream, 0, second_page),
                "/first" => {
                    first_asked += 1;
                    if first_asked == 1 {
                        answer(&stream, 1, &first_page);
                    } else {
                        answer(&stream, 1, &first_page_again);
                        let _ = asked_again_sender.send(());
                    }
                    held.push(stream);
                },
                // Answered when the first page has been asked for twice, or in the end.
                "/until-loaded-again" => {
                    let Some(asked_again) = asked_again.take() else {
                        continue;
                    };
                    std::thread::spawn(move || {
                        let _ = asked_again.recv_timeout(Duration::from_secs(8));
                        answer(&stream, 0, "");
                    });
                },
                _ => answer(&stream, 0, ""),
            }
        }
    });

    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        builder.opts(opts)
    });
    let delegate = Rc::new(Opener {
        rendering_context: servo_test.rendering_context.clone(),
        opened: Default::default(),
    });
    let tab = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(Url::parse(&format!("http://127.0.0.1:{port}/opener")).expect("A URL"))
        .delegate(delegate)
        .build();
    spin_for_at_most(&servo_test, Duration::from_secs(18), || {
        tab.page_title()
            .is_none_or(|title| title.is_empty() || title == "opener")
    });
    tab.page_title().unwrap_or_default()
}

fn test_opener_reads_the_address_after_back_to_a_page_left_while_loading() {
    let read = address_read_by_the_opener("127.0.0.1");
    assert!(
        read.starts_with("http://127.0.0.1:") && read.ends_with("/first"),
        "{read}"
    );
}

fn test_opener_is_refused_the_address_of_another_site_after_back() {
    assert_eq!(address_read_by_the_opener("localhost"), "SecurityError");
}
