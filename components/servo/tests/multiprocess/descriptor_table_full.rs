// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Issue #2399: with no file descriptor left, what a page or the window asks of the first process
//! fails, and the browser goes on. The test lowers the limit of its own program, which is the
//! first process, with `room` descriptors left, for each small `room`: making a channel then fails
//! at one place after another.

#![cfg(target_os = "linux")]

use std::cell::RefCell;
use std::fs::File;
use std::os::fd::AsRawFd;
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{JSValue, PageKind, StorageType, WebView, WebViewBuilder, WebViewDelegate};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, evaluate_javascript};
use crate::wait_for_title;

tests![test_multiprocess_full_descriptor_table];

const PAGE: &str = r#"<!doctype html><title>ready</title><body><script>
    function draw() {
        const context = document.createElement("canvas").getContext("2d");
        if (!context) return "none";
        context.fillStyle = "red";
        context.fillRect(0, 0, 1, 1);
        return context.getImageData(0, 0, 1, 1).data[0];
    }
    function act() {
        navigator.serviceWorker.register("/worker.js");
        draw();
    }
    </script>"#;

/// The rooms that are tried: every one up to where each place has had its turn, and then enough
/// for all of them.
const ROOMS: std::ops::RangeInclusive<u64> = 0..=24;

/// The reasons of the crash pages that the views of the test were given.
#[derive(Default)]
struct Crashes(RefCell<Vec<String>>);

impl WebViewDelegate for Crashes {
    fn notify_crashed(&self, _webview: WebView, reason: String, _backtrace: Option<String>) {
        self.0.borrow_mut().push(reason);
    }
}

fn limit() -> libc::rlimit {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes a `rlimit` into the pointer, which is valid for the call.
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) },
        0
    );
    limit
}

fn set_soft_limit(soft: u64) {
    let new = libc::rlimit {
        rlim_cur: soft,
        ..limit()
    };
    // SAFETY: `setrlimit` reads a `rlimit` from the pointer, which is valid for the call.
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &new) }, 0);
}

/// The descriptor table of this program, full but for `room` numbers, until it is dropped.
pub(crate) struct FullTable {
    _held: Vec<File>,
    before: u64,
}

impl FullTable {
    pub(crate) fn but_for(room: u64) -> Self {
        let before = limit().rlim_cur;
        // Well above what is open, so that the limit stays above the number of descriptors that
        // are on their way through sockets (`too_many_unix_fds`).
        let highest = 2000.min(before - 100);
        let mut held = Vec::new();
        loop {
            let file = File::open("/dev/null").expect("/dev/null");
            if file.as_raw_fd() as u64 > highest {
                break;
            }
            held.push(file);
        }
        set_soft_limit(highest + 1 + room);
        Self {
            _held: held,
            before,
        }
    }

    /// No number at all, also not one that is given back while the table is held: the limit is
    /// below every number but those of the three standard streams, which stay open.
    pub(crate) fn and_nothing_given_back() -> Self {
        let before = limit().rlim_cur;
        set_soft_limit(3);
        Self {
            _held: Vec::new(),
            before,
        }
    }
}

impl Drop for FullTable {
    fn drop(&mut self) {
        set_soft_limit(self.before);
    }
}

fn spin(servo_test: &ServoTest, time: Duration) {
    let start = Instant::now();
    servo_test.spin(|| start.elapsed() < time);
}

fn open(servo_test: &ServoTest, url: &Url, private: bool) -> (WebView, Rc<Crashes>) {
    let crashes = Rc::new(Crashes::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(crashes.clone())
        .private(private)
        .url(url.clone())
        .build();
    (webview, crashes)
}

/// Every first process's thread is there and answers: a page loads, in a window of the kind
/// `private`, and a canvas of it draws.
fn assert_the_browser_is_there(servo_test: &ServoTest, url: &Url, private: bool) {
    let (webview, crashes) = open(servo_test, url, private);
    assert!(
        wait_for_title(servo_test, &webview, "ready"),
        "no page (private: {private}): {:?}",
        crashes.0.borrow()
    );
    assert_eq!(
        evaluate_javascript(servo_test, webview, "draw()"),
        Ok(JSValue::Number(255.0))
    );
}

/// The panics of this program, which is the first process.
static PANICS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn test_multiprocess_full_descriptor_table() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        PANICS.lock().unwrap().push(info.to_string());
        previous(info);
    }));

    // Before the server: Servo makes the async runtime, which the server then shares.
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        builder.opts(opts)
    });
    servo_test.set_deadline(Duration::from_secs(150));
    let handler =
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let (kind, body) = match request.uri().path() {
                "/worker.js" => ("text/javascript", ""),
                _ => ("text/html", PAGE),
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(kind));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        };
    let (server, url) = make_server(handler);
    let url = url.as_url().clone();

    let (ordinary, _) = open(&servo_test, &url, false);
    assert!(wait_for_title(&servo_test, &ordinary, "ready"));

    // What the window asks for: lists and removals of what is kept.
    for room in 0..=6 {
        let full = FullTable::but_for(room);
        let sites = servo_test.servo().site_data_manager();
        sites.site_data(PageKind::Both, StorageType::all());
        sites.clear_site_data(PageKind::Both, &["localhost"], StorageType::all());
        sites.clear_cookies(PageKind::Both, None);
        sites.clear_session_cookies(PageKind::Both, None);
        sites.cookies_for_url(PageKind::Both, url.clone(), servo::CookieSource::HTTP);
        {
            let network = servo_test.servo().network_manager();
            network.cache_entries(PageKind::Both);
            network.clear_cache(PageKind::Both);
            network.store_http_cache_to_disk();
        }
        drop(full);
        spin(&servo_test, Duration::from_millis(50));
    }
    assert_the_browser_is_there(&servo_test, &url, false);

    // The window: the last private window is closed, which starts the next private session, and
    // another one is opened.
    let mut refused = 0;
    for room in ROOMS {
        let (private, crashes) = open(&servo_test, &url, true);
        assert!(
            wait_for_title(&servo_test, &private, "ready"),
            "no private page before room {room}: {:?}",
            crashes.0.borrow()
        );
        let full = FullTable::but_for(room);
        drop(private);
        spin(&servo_test, Duration::from_millis(100));
        // The process of the closed page has left and given its descriptors back: the table is
        // filled again, so that the new window finds it as full.
        drop(full);
        let full = FullTable::but_for(room);
        let (next, crashes) = open(&servo_test, &url, true);
        spin(&servo_test, Duration::from_millis(200));
        drop(full);
        refused += crashes
            .0
            .borrow()
            .iter()
            .filter(|reason| reason.starts_with("The private window could not be opened"))
            .count();
        drop(next);
        spin(&servo_test, Duration::from_millis(100));
    }
    assert!(refused > 0, "no private window was refused");
    assert_the_browser_is_there(&servo_test, &url, true);

    // What a page asks for: a canvas and a service worker.
    for room in ROOMS {
        let (webview, _) = open(&servo_test, &url, false);
        if !wait_for_title(&servo_test, &webview, "ready") {
            panic!("no page before room {room}");
        }
        let _ = evaluate_javascript(&servo_test, webview.clone(), "setTimeout(act, 100); 0");
        let full = FullTable::but_for(room);
        spin(&servo_test, Duration::from_millis(400));
        drop(full);
        spin(&servo_test, Duration::from_millis(50));
    }
    assert_the_browser_is_there(&servo_test, &url, false);
    assert_the_browser_is_there(&servo_test, &url, true);

    assert_eq!(*PANICS.lock().unwrap(), Vec::<String>::new());
    drop(ordinary);
    server.close();
}
