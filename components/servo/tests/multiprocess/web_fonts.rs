// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! With the process split, honest pages are given their web fonts: in a worker, in two tabs of
//! one site, and in a page that is left and come back to (issue #1197). The text is drawn in the
//! font, and the first process refuses nothing.
//!
//! The font is Ahem, whose `X` is a full square: a system font's `X` has nothing near the left
//! and right edges of its box.

use std::cell::Cell;
use std::io::Read;
use std::process::Command;
use std::rc::Rc;
use std::time::{Duration, Instant};

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{Server, make_body, make_server};
use servo::{JSValue, Preferences, WebView, WebViewBuilder};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};
use crate::{spin_for_at_most, wait_for_title};

tests![
    test_web_font_in_a_worker_in_several_processes,
    test_web_font_in_two_tabs_in_several_processes,
    test_web_font_of_a_page_come_back_to_in_several_processes,
];

const AHEM: &[u8] = include_bytes!("../../../../tests/wpt/tests/fonts/Ahem.ttf");

/// A line of text in the web font, in the colour that the query names. The title is `text` when
/// the page has the font.
const TEXT_PAGE: &str = "<!DOCTYPE html><title>loading</title>\
    <style>@font-face { font-family: ahem; src: url(/Ahem.ttf) }\
    body { margin: 0; font: 100px/1 ahem }</style>\
    <body>XXXX<script>\
    document.body.style.color = location.search.slice(1);\
    document.fonts.load('100px ahem').then(\
        faces => document.title = faces.length == 1 ? 'text' : 'no font',\
        error => document.title = 'error: ' + error);\
    </script>";

const WORKER_PAGE: &str = "<!DOCTYPE html><title>loading</title><script>\
    new Worker('/worker.js').onmessage = event => document.title = event.data;\
    </script>";

/// Draws two characters of the web font on a canvas of the worker's own. The title that it sends
/// is the green of three pixels across the first of them and in the second, the green of a pixel
/// below the text, and the width of the text.
const WORKER: &str = "(async () => {\
    try {\
        const face = new FontFace('ahem', 'url(/Ahem.ttf)');\
        self.fonts.add(face);\
        await face.load();\
        const context = new OffscreenCanvas(100, 100).getContext('2d');\
        context.font = '50px ahem';\
        context.fillStyle = '#00ff00';\
        context.textBaseline = 'top';\
        context.fillText('XX', 0, 0);\
        const green = (x, y) => context.getImageData(x, y, 1, 1).data[1];\
        postMessage(['drawn', green(2, 25), green(48, 25), green(98, 25), green(50, 90),\
            context.measureText('XX').width].join(' '));\
    } catch (error) {\
        postMessage('error: ' + error);\
    }\
})();";

fn serve() -> (Server, Url) {
    let (server, url) = make_server(
        |request: HyperRequest<Incoming>,
         response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let (kind, body): (_, &[u8]) = match request.uri().path() {
                "/Ahem.ttf" => ("font/ttf", AHEM),
                "/worker.js" => ("text/javascript", WORKER.as_bytes()),
                "/worker" => ("text/html", WORKER_PAGE.as_bytes()),
                "/text" => ("text/html", TEXT_PAGE.as_bytes()),
                _ => (
                    "text/html",
                    b"<!DOCTYPE html><title>elsewhere</title>elsewhere",
                ),
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(kind));
            *response.body_mut() = make_body(body.to_vec());
        },
    );
    (server, url.as_url().clone())
}

fn servo_with_several_processes() -> ServoTest {
    ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        let mut preferences = Preferences::default();
        preferences.dom_fontface_enabled = true;
        preferences.dom_offscreen_canvas_enabled = true;
        builder.opts(opts).preferences(preferences)
    })
}

fn open(servo_test: &ServoTest, url: Url, title: &str) -> WebView {
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url)
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .build();
    expect_title(servo_test, &webview, title);
    webview
}

fn expect_title(servo_test: &ServoTest, webview: &WebView, title: &str) {
    assert!(
        wait_for_title(servo_test, webview, title),
        "The page should be titled {title:?}: {:?}",
        webview.page_title()
    );
}

/// Wait until the picture of `webview` shows its line of text as squares of `colour`.
fn expect_text_in_the_font(servo_test: &ServoTest, webview: &WebView, colour: [u8; 4]) {
    const WHITE: [u8; 4] = [255, 255, 255, 255];
    // Near the edges of the first and third character, and below the line.
    let wanted = [colour, colour, colour, WHITE];
    let start = Instant::now();
    loop {
        let seen = Rc::new(Cell::new(None));
        webview.take_screenshot(None, {
            let seen = seen.clone();
            move |result| {
                let image = result.expect("A picture of the page should be taken");
                seen.set(Some(
                    [(3, 50), (97, 50), (203, 50), (3, 150)].map(|(x, y)| image.get_pixel(x, y).0),
                ));
            }
        });
        servo_test.spin_for(
            || "a picture of the page".to_owned(),
            || seen.get().is_none(),
        );
        if seen.get() == Some(wanted) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "The text is not drawn in the font: {:?}, not {wanted:?}",
            seen.get()
        );
        spin_for_at_most(servo_test, Duration::from_millis(100), || true);
    }
}

/// Set in the program that [`nothing_is_refused`] starts.
const REFUSALS_ARE_READ_VARIABLE: &str = "SERVO_TEST_FONT_REFUSALS_ARE_READ";

/// Run `test`, whose name is `name`, in a program of its own, and fail if the first process
/// refused anything in it. It writes a refusal to standard error.
pub(crate) fn nothing_is_refused(name: &str, test: fn()) {
    if std::env::var_os(REFUSALS_ARE_READ_VARIABLE).is_some() {
        return test();
    }

    let mut errors = tempfile::NamedTempFile::new().expect("A file for the standard error");
    let program = std::env::current_exe().expect("The test program should know its path");
    let status = Command::new(program)
        .arg(name)
        .env(REFUSALS_ARE_READ_VARIABLE, "1")
        .stderr(errors.reopen().expect("The file should open again"))
        .status()
        .expect("The test program should be able to start itself");
    let mut written = Vec::new();
    errors
        .read_to_end(&mut written)
        .expect("The standard error should be readable");
    let written = String::from_utf8_lossy(&written);
    eprintln!("{written}");
    assert!(status.success(), "The test failed: {status}");
    assert!(
        !written.contains(": refused "),
        "Something of an honest page was refused"
    );
}

fn web_font_in_a_worker() {
    let servo_test = servo_with_several_processes();
    let (_server, url) = serve();
    let webview = open(
        &servo_test,
        url.join("/worker").expect("an address"),
        "drawn 255 255 255 0 100",
    );
    // The page is still there, and so is its process.
    assert_eq!(
        evaluate_javascript(&servo_test, webview, "1"),
        Ok(JSValue::Number(1.0))
    );
}

fn test_web_font_in_a_worker_in_several_processes() {
    nothing_is_refused(
        "test_web_font_in_a_worker_in_several_processes",
        web_font_in_a_worker,
    );
}

fn web_font_in_two_tabs() {
    const LIME: [u8; 4] = [0, 255, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];
    let servo_test = servo_with_several_processes();
    let (_server, url) = serve();
    let address = |path| url.join(path).expect("an address");

    let first = open(&servo_test, address("/text?lime"), "text");
    expect_text_in_the_font(&servo_test, &first, LIME);
    let second = open(&servo_test, address("/text?blue"), "text");
    // The tabs share the rendering context: one is shown at a time.
    first.hide();
    second.show();
    expect_text_in_the_font(&servo_test, &second, BLUE);
    second.hide();
    first.show();
    expect_text_in_the_font(&servo_test, &first, LIME);

    // The second still draws with the font when the first is closed.
    drop(first);
    second.show();
    expect_text_in_the_font(&servo_test, &second, BLUE);
}

fn test_web_font_in_two_tabs_in_several_processes() {
    nothing_is_refused(
        "test_web_font_in_two_tabs_in_several_processes",
        web_font_in_two_tabs,
    );
}

fn web_font_of_a_page_come_back_to() {
    const LIME: [u8; 4] = [0, 255, 0, 255];
    let servo_test = servo_with_several_processes();
    let (_server, url) = serve();

    let webview = open(
        &servo_test,
        url.join("/text?lime").expect("an address"),
        "text",
    );
    expect_text_in_the_font(&servo_test, &webview, LIME);
    for _ in 0..3 {
        webview.load(url.join("/elsewhere").expect("an address"));
        expect_title(&servo_test, &webview, "elsewhere");
        webview.go_back(1);
        expect_title(&servo_test, &webview, "text");
        expect_text_in_the_font(&servo_test, &webview, LIME);
    }
}

fn test_web_font_of_a_page_come_back_to_in_several_processes() {
    nothing_is_refused(
        "test_web_font_of_a_page_come_back_to_in_several_processes",
        web_font_of_a_page_come_back_to,
    );
}
