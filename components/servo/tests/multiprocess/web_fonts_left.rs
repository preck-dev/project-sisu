// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! With the process split, the web fonts of a page that is left, and of a worker that is ended,
//! stop loading: also when there are more of them than a content process asks for at once
//! (issue #2611). The first process refuses nothing.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use servo::{Preferences, WebViewBuilder};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};
use crate::multiprocess::web_fonts::nothing_is_refused;
use crate::{spin_for_at_most, wait_for_title};

tests![
    test_web_fonts_of_a_left_page_stop_in_several_processes,
    test_web_fonts_of_an_ended_worker_stop_in_several_processes,
];

/// Asks for 120 fonts at once: more than a content process has under way
/// (`net_traits::MOST_FETCHES_AT_ONCE`), so that some wait for their turn.
const LOAD_FONTS: &str = "const load = fonts => {\
        for (let i = 0; i < 120; i++) {\
            const face = new FontFace('font' + i, `url(/font?${i})`);\
            fonts.add(face);\
            face.load().catch(() => {});\
        }\
    };";

/// The fonts that the server was asked for and has not finished: it finishes none.
#[derive(Default)]
struct Fonts {
    /// How many connections have asked for a font.
    asked: AtomicUsize,
    /// How many of them are still open.
    open: AtomicUsize,
}

/// A server that begins to answer each request for a font, and holds it until the browser
/// closes the connection.
fn serve() -> (Arc<Fonts>, Url) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = listener.local_addr().expect("an address");
    let fonts = Arc::new(Fonts::default());
    let counted = fonts.clone();
    thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let fonts = counted.clone();
            thread::spawn(move || {
                let mut head = Vec::new();
                let mut byte = [0];
                while !head.ends_with(b"\r\n\r\n") {
                    if stream.read_exact(&mut byte).is_err() {
                        return;
                    }
                    head.push(byte[0]);
                }
                let head = String::from_utf8_lossy(&head);
                let path = head.split(' ').nth(1).unwrap_or_default();
                if path.starts_with("/font?") {
                    fonts.asked.fetch_add(1, Ordering::SeqCst);
                    fonts.open.fetch_add(1, Ordering::SeqCst);
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: font/ttf\r\n\
                         Content-Length: 1000000\r\nCache-Control: no-store\r\n\r\nfont"
                    );
                    while stream.read(&mut byte).is_ok_and(|read| read > 0) {}
                    fonts.open.fetch_sub(1, Ordering::SeqCst);
                    return;
                }
                let (kind, body) = match path {
                    "/page" => (
                        "text/html",
                        format!(
                            "<!DOCTYPE html><title>loading</title><script>{LOAD_FONTS}\
                             load(document.fonts); document.title = 'asked';</script>"
                        ),
                    ),
                    "/worker" => (
                        "text/html",
                        "<!DOCTYPE html><title>loading</title><script>\
                         const worker = new Worker('/worker.js');\
                         worker.onmessage = event => document.title = event.data;\
                         </script>"
                            .to_owned(),
                    ),
                    "/worker.js" => (
                        "text/javascript",
                        format!("{LOAD_FONTS} load(self.fonts); postMessage('asked');"),
                    ),
                    _ => (
                        "text/html",
                        "<!DOCTYPE html><title>elsewhere</title>elsewhere".to_owned(),
                    ),
                };
                let length = body.len();
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {length}\r\n\
                     Cache-Control: no-store\r\nConnection: close\r\n\r\n{body}"
                );
            });
        }
    });
    let url = Url::parse(&format!("http://{address}/")).expect("a URL");
    (fonts, url)
}

/// Opens `path`, which asks for the fonts, does `leave` to it once they load, and waits for all of
/// them to stop.
fn fonts_stop(path: &str, leave: &str) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        let mut preferences = Preferences::default();
        preferences.dom_fontface_enabled = true;
        builder.opts(opts).preferences(preferences)
    });
    let (fonts, url) = serve();
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.join(path).expect("an address"))
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .build();
    assert!(wait_for_title(&servo_test, &webview, "asked"));

    // Wait until no more of them arrive: the network has its own bound on the connections to one
    // site, which is lower than the number of requests under way.
    let start = Instant::now();
    let mut asked = 0;
    loop {
        spin_for_at_most(&servo_test, Duration::from_secs(1), || true);
        let now = fonts.asked.load(Ordering::SeqCst);
        if now > 0 && now == asked {
            break;
        }
        asked = now;
        assert!(start.elapsed() < Duration::from_secs(30), "{now} fonts");
    }
    assert_eq!(fonts.open.load(Ordering::SeqCst), asked);

    let _ = evaluate_javascript(&servo_test, webview.clone(), leave);
    let start = Instant::now();
    while fonts.open.load(Ordering::SeqCst) > 0 {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "{} fonts still load",
            fonts.open.load(Ordering::SeqCst)
        );
        spin_for_at_most(&servo_test, Duration::from_millis(100), || true);
    }
    // None of those that waited is loaded afterwards either.
    spin_for_at_most(&servo_test, Duration::from_secs(3), || true);
    assert_eq!(fonts.open.load(Ordering::SeqCst), 0);
}

fn a_left_page() {
    fonts_stop("page", "location.replace('/elsewhere')");
}

fn test_web_fonts_of_a_left_page_stop_in_several_processes() {
    nothing_is_refused(
        "test_web_fonts_of_a_left_page_stop_in_several_processes",
        a_left_page,
    );
}

/// The page stays, so the network does not end the fonts with it: only the worker's end does.
fn an_ended_worker() {
    fonts_stop("worker", "worker.terminate()");
}

fn test_web_fonts_of_an_ended_worker_stop_in_several_processes() {
    nothing_is_refused(
        "test_web_fonts_of_an_ended_worker_stop_in_several_processes",
        an_ended_worker,
    );
}
