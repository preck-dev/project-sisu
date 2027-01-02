// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Issues #2604 and #2629: a content process with no descriptor left, while it sends a request's
//! body. It can make no shared memory for a piece of the body, and it cannot read a message that
//! brings it a channel. Either way the request ends in a network error. The test takes the
//! process's descriptors away while the request is under way.

#![cfg(target_os = "linux")]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use http::Method;
use http::header::{
    ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_ORIGIN, CONTENT_TYPE, HeaderValue,
};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{JSValue, WebView, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{
    CONTENT_PROCESS_LIST_VARIABLE, LOG_PANICS_FILE, PANICS_FILE_PREFIX, content_processes,
    spin_for_at_most, wait_for_title,
};

tests![
    test_multiprocess_a_body_with_no_shared_memory_is_a_network_error,
    test_multiprocess_a_lost_message_about_a_body_is_a_network_error,
];

/// The stream says when it is asked for its piece, and gives it only after a while, in which the
/// test takes the descriptors. The header makes a request to another origin start with a
/// preflight.
const PAGE: &str = r#"<!doctype html><title>ready</title><body><script>
    function post(url) {
        const body = new ReadableStream({
            pull(controller) {
                document.title = "asked";
                return new Promise(given => setTimeout(() => {
                    controller.enqueue(new Uint8Array(1000));
                    controller.close();
                    given();
                }, 5000));
            }
        }, { highWaterMark: 0 });
        fetch(url, { method: "POST", body, duplex: "half", headers: { "x-preflight": "1" } })
            .then(() => document.title = "answered", error => document.title = error.name);
    }
    </script>"#;

/// Sets the soft limit of process `pid` on open descriptors, and gives the one it had.
fn set_descriptor_limit(pid: u32, soft: libc::rlim_t) -> libc::rlim_t {
    let mut old = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    let pid = pid as libc::pid_t;
    // SAFETY: `prlimit` writes a `rlimit` into the last pointer, which is valid for the call.
    let read = unsafe { libc::prlimit(pid, libc::RLIMIT_NOFILE, std::ptr::null(), &mut old) };
    assert_eq!(read, 0);
    let new = libc::rlimit {
        rlim_cur: soft,
        ..old
    };
    // SAFETY: `prlimit` reads a `rlimit` from the pointer, which is valid for the call.
    let set = unsafe { libc::prlimit(pid, libc::RLIMIT_NOFILE, &new, std::ptr::null_mut()) };
    assert_eq!(set, 0);
    old.rlim_cur
}

fn content_process_list() -> PathBuf {
    PathBuf::from(
        std::env::var(CONTENT_PROCESS_LIST_VARIABLE)
            .expect("The test program should have been started with a list of content processes"),
    )
}

fn multiprocess_servo() -> ServoTest {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        builder.opts(opts)
    });
    servo_test.set_deadline(Duration::from_secs(60));
    servo_test
}

/// Serves [`PAGE`], and answers a `POST` at once, without its body.
fn serve(
    request: HyperRequest<Incoming>,
    response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>,
) {
    let headers = response.headers_mut();
    headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    if request.method() == Method::GET {
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
        *response.body_mut() = make_body(PAGE.as_bytes().to_vec());
    } else {
        headers.insert(
            ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static("x-preflight"),
        );
    }
}

/// Takes the descriptors of `process` away, does `then`, and gives the title of the page once it
/// says how the request ended.
///
/// The title that the `WebView` holds can be behind the one that a script sees, so the wait is
/// for an outcome and not for a change: "ready" or "asked" may still be on its way (issue #2901).
fn title_without_descriptors(
    servo_test: &ServoTest,
    webview: &WebView,
    process: u32,
    then: impl FnOnce(),
) -> Option<String> {
    // No new descriptor: only the three standard streams are below the limit.
    let before = set_descriptor_limit(process, 3);
    then();
    servo_test.spin_for(
        || "the request to be over".to_owned(),
        || {
            matches!(
                webview.page_title().as_deref(),
                None | Some("ready" | "asked")
            )
        },
    );
    set_descriptor_limit(process, before);
    webview.page_title()
}

fn test_multiprocess_a_body_with_no_shared_memory_is_a_network_error() {
    let list = content_process_list();
    let servo_test = multiprocess_servo();
    let (server, url) = make_server(serve);
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.as_url().clone())
        .build();
    assert!(wait_for_title(&servo_test, &webview, "ready"), "no page");
    let process = *content_processes(&list)
        .last()
        .expect("the page has a content process");

    assert_eq!(
        evaluate_javascript(&servo_test, webview.clone(), "post('/upload'); true"),
        Ok(JSValue::Boolean(true))
    );
    // The network asks for a piece only after the process has its channel for the answers.
    assert!(
        wait_for_title(&servo_test, &webview, "asked"),
        "the stream was not asked for its piece"
    );
    let title = title_without_descriptors(&servo_test, &webview, process, || {});
    assert_eq!(title.as_deref(), Some("TypeError"));
    server.close();
}

/// The message that connects the network to the body brings a channel. The preflight holds that
/// message back until the descriptors are gone.
fn test_multiprocess_a_lost_message_about_a_body_is_a_network_error() {
    let list = content_process_list();
    std::fs::write(list.join(LOG_PANICS_FILE), "")
        .expect("The test should be able to ask its content processes to log their panics");
    let servo_test = multiprocess_servo();

    let asked = Arc::new(AtomicBool::new(false));
    let go_on = Arc::new(AtomicBool::new(false));
    let (server_asked, server_go_on) = (asked.clone(), go_on.clone());
    let (other_server, other_url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            if request.method() == Method::OPTIONS {
                server_asked.store(true, Ordering::SeqCst);
                let start = Instant::now();
                while !server_go_on.load(Ordering::SeqCst) &&
                    start.elapsed() < Duration::from_secs(30)
                {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            serve(request, response);
        },
    );
    let (server, url) = make_server(serve);
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.as_url().clone())
        .build();
    assert!(wait_for_title(&servo_test, &webview, "ready"), "no page");
    let process = *content_processes(&list)
        .last()
        .expect("the page has a content process");

    let script = format!("post('{}'); true", other_url.as_url());
    assert_eq!(
        evaluate_javascript(&servo_test, webview.clone(), script),
        Ok(JSValue::Boolean(true))
    );
    servo_test.spin_for(
        || "the preflight to reach the server".to_owned(),
        || !asked.load(Ordering::SeqCst),
    );
    let title = title_without_descriptors(&servo_test, &webview, process, || {
        go_on.store(true, Ordering::SeqCst)
    });
    assert_eq!(title.as_deref(), Some("TypeError"));

    // The process asks for a chunk right after it connects: time for that message to be read.
    spin_for_at_most(&servo_test, Duration::from_secs(1), || true);
    let panics: Vec<String> = std::fs::read_dir(&list)
        .expect("The list of content processes should be readable")
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(PANICS_FILE_PREFIX)
        })
        .map(|entry| std::fs::read_to_string(entry.path()).expect("a file of panics"))
        .collect();
    assert!(!panics.is_empty(), "no content process writes its panics");
    assert_eq!(panics.concat(), "", "a content process panicked");
    server.close();
    other_server.close();
}
