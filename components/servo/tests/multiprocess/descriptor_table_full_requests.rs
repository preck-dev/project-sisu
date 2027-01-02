// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Issue #2444: single places of the first process where no channel can be made. Each test fills
//! the descriptor table (see `descriptor_table_full.rs`) when the place is next, and sees the line
//! that the place writes to the log, so that the test is known to have been there.
//!
//! Not tested here:
//!
//! * The certificate exception: in several processes a content process is refused every `chrome:`
//!   address, so `components/net/tests/fetch.rs` has the test.
//! * The developer tools: their places are reached by the requests of a client of the debugging
//!   protocol, and these programs have no such client.
//! * Bluetooth: the person is asked for a device only after the system has found one, and the
//!   machines that run the tests have no adapter.

#![cfg(target_os = "linux")]

use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dpi::PhysicalSize;
use http::header::{CONTENT_TYPE, HeaderValue, LOCATION};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse, StatusCode};
use net::test_util::{make_body, make_server};
use servo::{JSValue, RenderingContext, SoftwareRenderingContext, WebView, WebViewBuilder};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, evaluate_javascript};
use crate::multiprocess::descriptor_table_full::FullTable;
use crate::wait_for_title;

tests![
    test_multiprocess_a_body_is_not_sent_again_with_a_full_descriptor_table,
    test_multiprocess_a_webgl_painter_goes_with_a_full_descriptor_table,
    test_multiprocess_quit_with_a_full_descriptor_table,
];

const PAGE: &str = r#"<!doctype html><title>ready</title><body><script>
    function post() {
        document.title = "posting";
        fetch("/again", { method: "POST", body: "a body" })
            .then(() => document.title = "sent", () => document.title = "failed");
    }
    function webgl() {
        const gl = document.createElement("canvas").getContext("webgl");
        if (!gl) return "none";
        gl.clearColor(1, 0, 0, 1);
        gl.clear(gl.COLOR_BUFFER_BIT);
        const pixel = new Uint8Array(4);
        gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixel);
        return pixel[0];
    }
    </script>"#;

/// The warnings and errors of this program, which is the first process.
struct Lines(Mutex<Vec<String>>);

impl log::Log for Lines {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Warn
    }

    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            self.0.lock().unwrap().push(record.args().to_string());
        }
    }

    fn flush(&self) {}
}

static LINES: Lines = Lines(Mutex::new(Vec::new()));

/// The panics of this program.
static PANICS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn logged(words: &str) -> bool {
    LINES
        .0
        .lock()
        .unwrap()
        .iter()
        .any(|line| line.contains(words))
}

fn assert_no_panic() {
    assert_eq!(*PANICS.lock().unwrap(), Vec::<String>::new());
}

/// An engine with its pages in content processes, whose log and panics are kept.
fn engine() -> ServoTest {
    log::set_logger(&LINES).expect("Each test runs in its own process");
    log::set_max_level(log::LevelFilter::Warn);
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        PANICS.lock().unwrap().push(info.to_string());
        previous(info);
    }));
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        builder.opts(opts)
    });
    servo_test.set_deadline(Duration::from_secs(60));
    servo_test
}

fn answer_with_page(response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>) {
    response
        .headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
    *response.body_mut() = make_body(PAGE.as_bytes().to_vec());
}

fn open(servo_test: &ServoTest, rendering_context: Rc<dyn RenderingContext>, url: &Url) -> WebView {
    let webview = WebViewBuilder::new(servo_test.servo(), rendering_context)
        .url(url.clone())
        .build();
    assert!(wait_for_title(servo_test, &webview, "ready"), "no page");
    webview
}

/// A redirect that keeps the method asks the page for the body again, on a new channel.
fn test_multiprocess_a_body_is_not_sent_again_with_a_full_descriptor_table() {
    let servo_test = engine();

    // The server is part of this program: it fills the table when the whole request has come,
    // just before it answers with the redirect.
    let fill = Arc::new(AtomicBool::new(true));
    let full = Arc::new(Mutex::new(None::<FullTable>));
    let arrived = Arc::new(AtomicUsize::new(0));
    let (server_full, server_arrived) = (full.clone(), arrived.clone());
    let handler =
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            match request.uri().path() {
                "/again" => {
                    *response.status_mut() = StatusCode::TEMPORARY_REDIRECT;
                    response
                        .headers_mut()
                        .insert(LOCATION, HeaderValue::from_static("/there"));
                    if fill.swap(false, Ordering::SeqCst) {
                        *server_full.lock().unwrap() = Some(FullTable::but_for(0));
                    }
                },
                "/there" => {
                    server_arrived.fetch_add(1, Ordering::SeqCst);
                },
                _ => answer_with_page(response),
            }
        };
    let (server, url) = make_server(handler);
    let webview = open(
        &servo_test,
        servo_test.rendering_context.clone(),
        url.as_url(),
    );

    let _ = evaluate_javascript(&servo_test, webview.clone(), "setTimeout(post, 0); 0");
    assert!(wait_for_title(&servo_test, &webview, "failed"));
    drop(full.lock().unwrap().take().expect("the table was filled"));
    assert!(logged("Could not ask for the request body again"));
    assert_eq!(arrived.load(Ordering::SeqCst), 0);

    // With room again, the same request is sent on.
    let _ = evaluate_javascript(&servo_test, webview.clone(), "setTimeout(post, 0); 0");
    assert!(wait_for_title(&servo_test, &webview, "sent"));
    assert_eq!(arrived.load(Ordering::SeqCst), 1);

    assert_no_panic();
    server.close();
}

/// The last view of a rendering context goes: WebGL is told to let go of what it holds for it.
fn test_multiprocess_a_webgl_painter_goes_with_a_full_descriptor_table() {
    let servo_test = engine();
    let handler =
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            answer_with_page(response)
        };
    let (server, url) = make_server(handler);
    let own_context = || -> Rc<dyn RenderingContext> {
        Rc::new(
            SoftwareRenderingContext::new(PhysicalSize::new(200, 200))
                .expect("a rendering context"),
        )
    };
    let draws = |webview: &WebView| {
        assert_eq!(
            evaluate_javascript(&servo_test, webview.clone(), "webgl()"),
            Ok(JSValue::Number(255.0))
        );
    };
    let stays = open(
        &servo_test,
        servo_test.rendering_context.clone(),
        url.as_url(),
    );
    let goes = open(&servo_test, own_context(), url.as_url());
    draws(&goes);

    // The page's content process leaves as soon as the view is closed and gives numbers back,
    // which could be enough for the channel.
    let full = FullTable::and_nothing_given_back();
    // WebGL is told, or not, before the drop returns.
    drop(goes);
    drop(full);
    assert!(logged("WebGL is not told of a painter"));

    draws(&stays);
    draws(&open(&servo_test, own_context(), url.as_url()));
    assert_no_panic();
    server.close();
}

/// The browser quits: the threads that cannot be given a channel to answer on are not waited for.
fn test_multiprocess_quit_with_a_full_descriptor_table() {
    let servo_test = engine();
    let handler =
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            answer_with_page(response)
        };
    let (server, url) = make_server(handler);
    let webview = open(
        &servo_test,
        servo_test.rendering_context.clone(),
        url.as_url(),
    );

    // The page's content process leaves during the quit and gives numbers back, which would
    // be enough for some of the channels.
    let full = FullTable::and_nothing_given_back();
    drop(webview);
    // Returns when the quit is over.
    drop(servo_test);
    drop(full);

    assert!(logged("thread is not told to exit"));
    assert_no_panic();
    // The server runs on the engine's runtime and has ended with the engine: nothing to close.
    drop(server);
}
