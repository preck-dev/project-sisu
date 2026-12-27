// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `location.replace('#x')` while Back waits for an earlier page changes the entry that is
//! current for the page that calls it (issue #1589).

use std::io::{Read, Write};
use std::net::TcpListener;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use servo::{JSValue, LoadStatus, WebView, WebViewBuilder};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};
use crate::{first_page_seen, page_limit, spin_for_at_most};

tests![
    test_replace_with_a_fragment_while_back_waits_in_one_process,
    test_replace_with_a_fragment_while_back_waits_in_several_processes,
];

/// Answers every request with an empty page, but holds the second one for `/a` until it is
/// released. Returns its port, the number of requests for `/a`, and the release.
fn server() -> (u16, Arc<AtomicUsize>, Arc<AtomicBool>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("A listener");
    let port = listener
        .local_addr()
        .expect("The listener's address")
        .port();
    let requests = Arc::new(AtomicUsize::new(0));
    let released = Arc::new(AtomicBool::new(false));
    let (counted, release) = (requests.clone(), released.clone());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let (counted, release) = (counted.clone(), release.clone());
            std::thread::spawn(move || {
                let mut request = [0; 4096];
                let length = stream.read(&mut request).unwrap_or(0);
                if request[..length].starts_with(b"GET /a ") &&
                    counted.fetch_add(1, Ordering::SeqCst) == 1
                {
                    while !release.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                }
                let body = "<!DOCTYPE html>";
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n\
                     Connection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    (port, requests, released)
}

/// The tab comes to show `url`, loaded.
fn wait_for_page(servo_test: &ServoTest, webview: &WebView, url: &Url) {
    let timed_out = spin_for_at_most(servo_test, page_limit(Duration::from_secs(15)), || {
        webview.url().as_ref() != Some(url) || webview.load_status() != LoadStatus::Complete
    });
    assert!(!timed_out, "gave up waiting for {url}");
    first_page_seen();
}

/// The page's path, fragment and `history.state` come to be `wanted`.
fn wait_for_entry(servo_test: &ServoTest, webview: &WebView, wanted: &str) {
    let script = "`${location.pathname}${location.hash} ${history.state}`";
    let wanted = Ok(JSValue::String(wanted.to_owned()));
    let mut last = evaluate_javascript(servo_test, webview.clone(), script);
    for _ in 0..1000 {
        if last == wanted {
            return;
        }
        spin_for_at_most(servo_test, Duration::from_millis(10), || true);
        last = evaluate_javascript(servo_test, webview.clone(), script);
    }
    panic!("wanted {wanted:?}, got {last:?}");
}

/// The page runs `scripts` while Back waits for an earlier page, two entries back from the one
/// it pushed. Forward then comes to the entries in `wanted`.
fn check(servo_test: &ServoTest, scripts: &[&str], wanted: &[&str]) {
    let (port, requests, released) = server();
    let at = |path: &str| Url::parse(&format!("http://127.0.0.1:{port}{path}")).expect("A URL");
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(at("/a"))
        .build();
    wait_for_page(servo_test, &webview, &at("/a"));
    for path in ["/c", "/d"] {
        webview.load(at(path));
        wait_for_page(servo_test, &webview, &at(path));
    }
    let run = |script: &str| {
        evaluate_javascript(servo_test, webview.clone(), script).expect("the script runs");
    };
    // Give the constellation the time to hear of what the page did.
    let settle = || spin_for_at_most(servo_test, Duration::from_secs(1), || true);

    webview.go_back(1);
    wait_for_page(servo_test, &webview, &at("/c"));
    run("history.pushState(1, '', '/one')");
    settle();

    // Only one page is kept, so `/a` is loaded again, and the server holds it.
    webview.go_back(2);
    let timed_out = spin_for_at_most(servo_test, Duration::from_secs(15), || {
        requests.load(Ordering::SeqCst) < 2
    });
    assert!(!timed_out, "gave up waiting for the second request of /a");
    for script in scripts {
        run(script);
    }
    settle();
    released.store(true, Ordering::SeqCst);
    wait_for_page(servo_test, &webview, &at("/a"));

    for entry in wanted {
        webview.go_forward(1);
        wait_for_entry(servo_test, &webview, entry);
    }
    assert!(!webview.can_go_forward());
}

fn test_replace_with_a_fragment_while_back_waits(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        // Only the document next to the current entry is kept, on each side.
        preferences.session_history_max_length = 1;
        builder.opts(opts).preferences(preferences)
    });

    // The entry that the page pushed while Back waits is the current one for it.
    check(
        &servo_test,
        &[
            "history.pushState(2, '', '/pushed')",
            "location.replace('#x')",
        ],
        &["/c null", "/one 1", "/pushed#x null"],
    );
    // A page that pushed nothing meanwhile is on the first of its entries that Back passes.
    check(
        &servo_test,
        &["location.replace('#x')"],
        &["/c#x null", "/one 1"],
    );
}

fn test_replace_with_a_fragment_while_back_waits_in_one_process() {
    test_replace_with_a_fragment_while_back_waits(false);
}

fn test_replace_with_a_fragment_while_back_waits_in_several_processes() {
    test_replace_with_a_fragment_while_back_waits(true);
}
