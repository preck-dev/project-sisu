// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A frame asks for a new page while Back still loads the frame's page before again (issue
//! #2673). The new page takes the place of the traversal, and WebDriver is told that the
//! navigation it waits for is over.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use servo::{JSValue, LoadStatus, WebDriverCommandMsg, WebView, WebViewBuilder};
use servo_base::generic_channel;
use servo_config::opts;
use servo_config::prefs::Preferences;
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};
use crate::{first_page_seen, page_limit, spin_for_at_most};

tests![
    test_a_frame_that_replaces_a_back_of_a_script_ends_the_navigation,
    test_a_frame_that_replaces_a_back_of_the_person_ends_the_navigation,
];

fn test_a_frame_that_replaces_a_back_of_a_script_ends_the_navigation() {
    a_frame_replaces_a_back(|servo_test, tab| {
        let _ = evaluate_javascript(servo_test, tab.clone(), "history.back()");
    });
}

fn test_a_frame_that_replaces_a_back_of_the_person_ends_the_navigation() {
    a_frame_replaces_a_back(|_, tab| {
        tab.go_back(1);
    });
}

/// A server whose second answer for `/a` never comes. Returns its address and how often `/a`
/// was asked for.
fn server() -> (Url, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("A listener");
    let address = listener.local_addr().expect("The listener's address");
    let asked = Arc::new(AtomicUsize::new(0));
    let counted = asked.clone();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
            let path = line.split(' ').nth(1).unwrap_or_default().to_owned();
            let mut header = String::new();
            while reader.read_line(&mut header).unwrap_or(0) > 2 {
                header.clear();
            }
            let mut stream = reader.into_inner();
            if path == "/a" && counted.fetch_add(1, Ordering::SeqCst) > 0 {
                held.push(stream);
                continue;
            }
            let body = match path.as_str() {
                "/page" => "<!DOCTYPE html><title>page</title><iframe src=/a></iframe>".to_owned(),
                _ => format!(
                    "<!DOCTYPE html><title>{}</title>",
                    path.trim_start_matches('/')
                ),
            };
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    let url = Url::parse(&format!("http://{address}/page")).expect("A URL");
    (url, asked)
}

/// Whether the constellation says to WebDriver that the tab is navigating.
fn is_navigating(servo_test: &ServoTest, tab: &WebView) -> bool {
    let (sender, receiver) = generic_channel::oneshot().expect("A channel for the answer");
    servo_test
        .servo()
        .execute_webdriver_command(WebDriverCommandMsg::IsNavigationInProgress(
            tab.id(),
            sender,
        ));
    receiver.recv().expect("No answer from the constellation")
}

fn a_frame_replaces_a_back(go_back: impl Fn(&ServoTest, &WebView)) {
    let (url, asked) = server();
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        // No page is kept, so Back asks the server for the frame's page again.
        preferences.session_history_max_length = 0;
        builder.opts(opts).preferences(preferences)
    });
    let tab = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url)
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .build();
    let limit = Duration::from_secs(10);
    let loaded = || {
        !spin_for_at_most(&servo_test, page_limit(limit), || {
            tab.load_status() != LoadStatus::Complete
        })
    };
    assert!(loaded());
    first_page_seen();

    let frame_shows = |title: &str| {
        let wanted = Ok(JSValue::String(format!("{title} complete")));
        let script = "(inside => inside.title + ' ' + inside.readyState)\
                      (document.querySelector('iframe').contentDocument)";
        let start = std::time::Instant::now();
        while evaluate_javascript(&servo_test, tab.clone(), script) != wanted {
            let shown = evaluate_javascript(&servo_test, tab.clone(), script);
            assert!(
                start.elapsed() < limit,
                "the frame never showed {title}: {shown:?}"
            );
        }
    };
    let open_in_frame = |path: &str| {
        let script =
            format!("document.querySelector('iframe').contentWindow.location.href = '{path}'");
        let _ = evaluate_javascript(&servo_test, tab.clone(), script);
        frame_shows(path.trim_start_matches('/'));
    };
    frame_shows("a");
    open_in_frame("/b");

    go_back(&servo_test, &tab);
    assert!(!spin_for_at_most(&servo_test, limit, || {
        asked.load(Ordering::SeqCst) < 2
    }));
    assert!(is_navigating(&servo_test, &tab), "Back should be under way");

    open_in_frame("/c");
    let start = std::time::Instant::now();
    while is_navigating(&servo_test, &tab) {
        assert!(
            start.elapsed() < limit,
            "the tab stayed navigating after the frame's page took the place of Back"
        );
    }
    assert_eq!(tab.load_status(), LoadStatus::Complete);
}
