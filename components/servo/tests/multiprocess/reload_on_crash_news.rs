// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A reload that is asked for on the news of the crash itself, before the page shown for the
//! crash has come (issue #1389): the page that crashed is loaded again, once, and what a form
//! sent is not sent again.

use std::cell::Cell;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use servo::{WebView, WebViewBuilder, WebViewDelegate};
use servo_config::opts;
use url::Url;

use crate::common::ServoTest;
use crate::{
    CONTENT_PROCESS_LIST_VARIABLE, FIRST_PAGE_LIMIT, content_processes, kill, spin_for_at_most,
    wait_for_title,
};

tests![
    test_reload_on_the_news_of_a_crash_loads_the_page_once,
    test_reload_on_the_news_of_a_crash_does_not_send_a_form_again,
];

#[derive(Default)]
struct Delegate {
    crashes: Cell<u32>,
}

impl WebViewDelegate for Delegate {
    fn notify_new_frame_ready(&self, webview: WebView) {
        webview.paint();
    }

    fn notify_crashed(&self, webview: WebView, _reason: String, _backtrace: Option<String>) {
        self.crashes.set(self.crashes.get() + 1);
        webview.reload();
    }
}

/// The requests that a server got, as method and path.
type Requests = Arc<Mutex<Vec<String>>>;

/// A server on the loopback address. The title of each of its pages is the request that asked
/// for it. `/form` sends a form to `/order` at once.
fn serve() -> (u16, Requests) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("A listener");
    let port = listener.local_addr().expect("The address").port();
    let requests = Requests::default();
    let seen = requests.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let seen = seen.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream);
                let mut head = Vec::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    if line == "\r\n" {
                        break;
                    }
                    head.push(line);
                }
                // The body is read too: a connection closed with it unread is reset.
                let length = head
                    .iter()
                    .filter_map(|line| line.split_once(':'))
                    .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                    .and_then(|(_, value)| value.trim().parse().ok())
                    .unwrap_or(0);
                if reader.read_exact(&mut vec![0; length]).is_err() {
                    return;
                }
                let mut words = head[0].split(' ');
                let request = format!(
                    "{} {}",
                    words.next().unwrap_or_default(),
                    words.next().unwrap_or_default()
                );
                let form = if request == "GET /form" {
                    "<form method=post action=/order><input name=item value=book></form>\
                     <script>onload = () => document.forms[0].submit()</script>"
                } else {
                    ""
                };
                let body = format!("<!DOCTYPE html><title>{request}</title><body>{form}");
                seen.lock().unwrap().push(request);
                let _ = write!(
                    reader.get_mut(),
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    (port, requests)
}

/// Opens `path` in a tab, waits for the page with the title `before`, ends its content process,
/// and waits for the page with the title `after`, which the reload on the news brings. Returns
/// what the server was asked for.
fn crash_and_reload(path: &str, before: &str, after: &str) -> Vec<String> {
    let list = PathBuf::from(
        std::env::var(CONTENT_PROCESS_LIST_VARIABLE)
            .expect("The test program should have been started with a list of content processes"),
    );
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        opts.hard_fail = false;
        builder.opts(opts)
    });
    // `nextest` ends a test after 20 seconds, without its message.
    servo_test.set_deadline(FIRST_PAGE_LIMIT + Duration::from_secs(4));
    let (port, requests) = serve();
    let delegate = Rc::new(Delegate::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(&format!("http://127.0.0.1:{port}{path}")).expect("A URL"))
        .build();
    assert!(
        wait_for_title(&servo_test, &webview, before),
        "no page {before}: {:?}",
        requests.lock().unwrap()
    );

    kill(
        *content_processes(&list)
            .last()
            .expect("The tab should have a content process"),
    );
    // A script sent to the process before its loss is known is never answered.
    let crashed = delegate.clone();
    servo_test.spin(move || crashed.crashes.get() == 0);
    assert!(
        wait_for_title(&servo_test, &webview, after),
        "no page {after} after the reload: {:?}",
        requests.lock().unwrap()
    );

    // A time in which a second load, or the page shown for the crash, would arrive.
    spin_for_at_most(&servo_test, Duration::from_secs(1), || true);
    assert!(wait_for_title(&servo_test, &webview, after));
    assert_eq!(delegate.crashes.get(), 1);
    requests
        .lock()
        .unwrap()
        .iter()
        .filter(|request| !request.ends_with("/favicon.ico"))
        .cloned()
        .collect()
}

fn test_reload_on_the_news_of_a_crash_loads_the_page_once() {
    let requests = crash_and_reload("/page", "GET /page", "GET /page");
    assert_eq!(requests, ["GET /page", "GET /page"]);
}

fn test_reload_on_the_news_of_a_crash_does_not_send_a_form_again() {
    let requests = crash_and_reload("/form", "POST /order", "GET /order");
    assert_eq!(requests, ["GET /form", "POST /order", "GET /order"]);
}
