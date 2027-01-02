// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! An honest page loses no picture when the first process holds its display lists to the images
//! of its own process (issue #1421).

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use preck_broker::trail;
use servo::{Preferences, WebView, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, WebViewDelegateImpl};
use crate::{BUSY_MACHINE_LIMIT, first_page_seen, spin_for_at_most};

tests![test_an_honest_page_keeps_its_pictures_in_several_processes];

/// An image, a repeating one, a border of one, a mask, a 2D canvas, a WebGL canvas, a video and
/// a frame of another site. Then, frame after frame, pictures are added and taken away again, so
/// that lists are on their way while their images are let go. The title is `done` after that,
/// or says that the video never played.
/// The WebGL canvas does not ask for `preserveDrawingBuffer`: on Windows that ends the WebGL
/// thread.
const PAGE: &str = "<!DOCTYPE html><title>loading</title>\
    <style>body { margin: 0; background: white } div, img, canvas, video, iframe { \
    display: block; float: left; width: 40px; height: 40px; border: 0 }</style>\
    <img src='/red.bmp'>\
    <div style='background: url(/blue.bmp) repeat; background-size: 10px 10px'></div>\
    <div style='box-sizing: border-box; border: 10px solid; \
    border-image: url(/magenta.bmp) 10 fill'></div>\
    <div style='background: #00ff00; mask-image: url(/red.bmp)'></div>\
    <canvas id=flat width=40 height=40></canvas>\
    <canvas id=gl width=40 height=40></canvas>\
    <video muted src='/clip.webm'></video>\
    <iframe></iframe>\
    <div id=churn></div>\
    <script>\
    onload = () => {\
    const flat = document.getElementById('flat').getContext('2d');\
    flat.fillStyle = '#808000';\
    flat.fillRect(0, 0, 40, 40);\
    const gl = document.getElementById('gl').getContext('webgl');\
    gl.clearColor(0, 1, 1, 1);\
    gl.clear(gl.COLOR_BUFFER_BIT);\
    const video = document.querySelector('video');\
    let playing = false;\
    const played = new Promise(done => { video.onplaying = () => { playing = true; done(); }; \
        video.onerror = done; video.play().catch(done); setTimeout(done, 5000); });\
    const frame = document.querySelector('iframe');\
    const framed = new Promise(done => { frame.onload = done; });\
    frame.src = `http://127.0.0.1:${location.port}/frame.html`;\
    Promise.all([played, framed]).then(() => {\
        let count = 0;\
        const step = () => {\
            const churn = document.getElementById('churn');\
            const image = new Image();\
            image.src = `/red.bmp?${count}`;\
            image.decode().then(() => churn.replaceChildren(image));\
            flat.canvas.width = 40;\
            flat.fillStyle = '#808000';\
            flat.fillRect(0, 0, 40, 40);\
            if (++count < 60) { requestAnimationFrame(step); }\
            else { churn.replaceChildren(); \
                document.title = playing ? 'done' : 'done, but the video did not play'; }\
        };\
        step();\
    });\
    };\
    </script>";

const FRAME: &str = "<!DOCTYPE html><body style='margin: 0'>\
    <img src='/orange.bmp' style='display: block; width: 40px; height: 40px'>";

/// The colour of each picture of the page, and what draws it.
const PICTURES: [([u8; 3], &str); 7] = [
    ([255, 0, 0], "an image"),
    ([0, 0, 255], "a repeating image"),
    ([255, 0, 255], "a border of an image"),
    ([0, 255, 0], "a mask"),
    ([128, 128, 0], "a 2D canvas"),
    ([0, 255, 255], "a WebGL canvas"),
    ([255, 128, 0], "an image in a frame of another site"),
];

/// A BMP file of 40 by 40 pixels of one colour.
fn bitmap(red: u8, green: u8, blue: u8) -> Vec<u8> {
    const SIDE: u32 = 40;
    let pixels = SIDE * SIDE * 3;
    let mut file = b"BM".to_vec();
    // The file's header, then the one of the picture.
    for number in [54 + pixels, 0, 54, 40, SIDE, SIDE] {
        file.extend_from_slice(&number.to_le_bytes());
    }
    // One plane, 24 bits a pixel; no compression and nothing else to say.
    file.extend_from_slice(&[1, 0, 24, 0]);
    file.extend_from_slice(&[0; 24]);
    for _ in 0..SIDE * SIDE {
        file.extend_from_slice(&[blue, green, red]);
    }
    file
}

/// The pictures of which fewer than 1,000 pixels are in a picture of `webview`.
fn missing(servo_test: &ServoTest, webview: &WebView) -> Vec<&'static str> {
    let result = Rc::new(RefCell::new(None));
    let taken = result.clone();
    webview.take_screenshot(None, move |screenshot| {
        *taken.borrow_mut() = Some(screenshot);
    });
    spin_for_at_most(servo_test, Duration::from_secs(5), || {
        result.borrow().is_none()
    });
    let Some(Ok(picture)) = result.take() else {
        return vec!["the screenshot"];
    };
    PICTURES
        .iter()
        .filter(|(color, _)| {
            let near = picture
                .pixels()
                .filter(|pixel| (0..3).all(|index| pixel.0[index].abs_diff(color[index]) < 8));
            near.count() < 1_000
        })
        .map(|(_, what)| *what)
        .collect()
}

/// Issue #1421: every kind of picture is drawn, and nothing is refused.
fn test_an_honest_page_keeps_its_pictures_in_several_processes() {
    let clip = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/wpt/tests/media/movie_5.webm"),
    )
    .expect("The clip should be read");
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        let mut preferences = Preferences::default();
        preferences.layout_css_masking_enabled = true;
        builder.opts(opts).preferences(preferences)
    });
    trail::keep();
    let (_server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let (kind, body) = match request.uri().path() {
                "/red.bmp" => ("image/bmp", bitmap(255, 0, 0)),
                "/blue.bmp" => ("image/bmp", bitmap(0, 0, 255)),
                "/magenta.bmp" => ("image/bmp", bitmap(255, 0, 255)),
                "/orange.bmp" => ("image/bmp", bitmap(255, 128, 0)),
                "/clip.webm" => ("video/webm", clip.clone()),
                "/frame.html" => ("text/html", FRAME.as_bytes().to_vec()),
                _ => ("text/html", PAGE.as_bytes().to_vec()),
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(kind));
            *response.body_mut() = make_body(body);
        },
    );
    servo_test.set_deadline(Duration::from_secs(120));
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.url().into_url())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .build();
    webview.show();
    let limit = BUSY_MACHINE_LIMIT.max(Duration::from_secs(25));
    spin_for_at_most(&servo_test, limit, || {
        !webview
            .page_title()
            .is_some_and(|title| title.starts_with("done"))
    });
    // Without a media back end (`-p servo` alone) the clip cannot play; the pictures are checked all the same.
    let done = if cfg!(feature = "media-gstreamer") {
        "done"
    } else {
        "done, but the video did not play"
    };
    assert_eq!(webview.page_title().as_deref(), Some(done));
    first_page_seen();

    let mut not_drawn = Vec::new();
    for _ in 0..40 {
        not_drawn = missing(&servo_test, &webview);
        if not_drawn.is_empty() {
            break;
        }
        spin_for_at_most(&servo_test, Duration::from_millis(100), || true);
    }
    assert_eq!(not_drawn, Vec::<&str>::new());
    assert_eq!(trail::refusals(), Vec::<String>::new());
}
