// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Issue #2604: a piece of a request's body for which the content process can make no shared
//! memory. The request ends in a network error. The test takes the process's descriptors away
//! while the request is under way.

#![cfg(target_os = "linux")]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{JSValue, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{CONTENT_PROCESS_LIST_VARIABLE, content_processes, wait_for_title};

tests![test_multiprocess_a_body_with_no_shared_memory_is_a_network_error];

/// The body gives its piece only after a while, in which the test takes the descriptors.
const PAGE: &str = r#"<!doctype html><title>ready</title><body><script>
    function post() {
        const body = new ReadableStream({
            start(controller) {
                setTimeout(() => {
                    controller.enqueue(new Uint8Array(1000));
                    controller.close();
                }, 5000);
            }
        });
        fetch("/upload", { method: "POST", body, duplex: "half" })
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

fn test_multiprocess_a_body_with_no_shared_memory_is_a_network_error() {
    let list = PathBuf::from(
        std::env::var(CONTENT_PROCESS_LIST_VARIABLE)
            .expect("The test program should have been started with a list of content processes"),
    );
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        builder.opts(opts)
    });
    servo_test.set_deadline(Duration::from_secs(60));

    let arrived = Arc::new(AtomicBool::new(false));
    let server_arrived = arrived.clone();
    let handler =
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            if request.uri().path() == "/upload" {
                server_arrived.store(true, Ordering::SeqCst);
                return;
            }
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(PAGE.as_bytes().to_vec());
        };
    let (server, url) = make_server(handler);
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.as_url().clone())
        .build();
    assert!(wait_for_title(&servo_test, &webview, "ready"), "no page");
    let process = *content_processes(&list)
        .last()
        .expect("the page has a content process");

    assert_eq!(
        evaluate_javascript(&servo_test, webview.clone(), "post(); true"),
        Ok(JSValue::Boolean(true))
    );
    servo_test.spin_for(
        || "the request to reach the server".to_owned(),
        || !arrived.load(Ordering::SeqCst),
    );
    // No new descriptor: only the three standard streams are below the limit.
    let before = set_descriptor_limit(process, 3);
    servo_test.spin_for(
        || "the request to be over".to_owned(),
        || webview.page_title().as_deref() == Some("ready"),
    );
    set_descriptor_limit(process, before);
    assert_eq!(webview.page_title().as_deref(), Some("TypeError"));
    server.close();
}
