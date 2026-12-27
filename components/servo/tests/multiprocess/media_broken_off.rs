// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A video whose download breaks off ends where its data ends (issue #1435).

#![cfg(all(target_os = "linux", feature = "media-gstreamer"))]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::rc::Rc;
use std::thread;

use servo::{JSValue, WebViewBuilder};
use servo_config::{opts, prefs};
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};
use crate::{comes_true, wait_for_title};

tests![
    test_media_process_ends_a_broken_off_clip_where_its_data_ends,
    test_media_in_a_content_process_ends_a_broken_off_clip_where_its_data_ends,
];

const PAGE: &str = r#"<!DOCTYPE html><title>media</title><body><script>
function play() {
    window.video = document.body.appendChild(document.createElement('video'));
    video.onended = () => { window.told = 'ended'; };
    video.onerror = () => { window.told = 'error'; };
    video.src = '/clip';
    video.play();
}
function seen() {
    let played = 0;
    for (let i = 0; i < video.played.length; i++) {
        played = Math.max(played, video.played.end(i));
    }
    return [told, video.error?.code, video.networkState, video.ended,
            video.duration > 290, video.currentTime > 0 && video.currentTime < 30,
            played > 0 && played < 30].join(' ');
}
</script>"#;

/// The error is `MEDIA_ERR_NETWORK` (2), the element is `NETWORK_IDLE` (1) and has not ended, its
/// duration is that of the whole clip, and its position and `played` are where the data ends.
const SEEN: &str = "error 2 1 false true true true";

/// The bytes of the clip that are sent: a few seconds of its five minutes.
const SENT: usize = 100_000;

/// The clip is announced whole and breaks off after [`SENT`] bytes.
fn serve() -> Url {
    let clip = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/wpt/tests/media/movie_300.webm"),
    )
    .expect("The clip should be read");
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = listener.local_addr().expect("an address");
    thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let clip = clip.clone();
            thread::spawn(move || {
                let mut head = Vec::new();
                let mut byte = [0];
                while !head.ends_with(b"\r\n\r\n") {
                    if stream.read_exact(&mut byte).is_err() {
                        return;
                    }
                    head.push(byte[0]);
                }
                let (kind, length, body) = if head.starts_with(b"GET /clip ") {
                    ("video/webm", clip.len(), &clip[..SENT])
                } else {
                    ("text/html", PAGE.len(), PAGE.as_bytes())
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {length}\r\n\
                     Cache-Control: no-store\r\nConnection: close\r\n\r\n"
                );
                let _ = stream.write_all(body);
            });
        }
    });
    Url::parse(&format!("http://{address}/page")).expect("a URL")
}

fn a_video_that_breaks_off_ends_where_its_data_ends(media_process: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        opts.sandbox = media_process;
        opts.hard_fail = false;
        let mut prefs = prefs::Preferences::default();
        prefs.media_process_enabled = media_process;
        builder.opts(opts).preferences(prefs)
    });
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(serve())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .build();
    assert!(wait_for_title(&servo_test, &webview, "media"));
    let _ = evaluate_javascript(&servo_test, webview.clone(), "window.told = ''; play()");

    // The first player of a process can take seconds to set up, and the data is over 5 s long.
    assert!(
        comes_true(&servo_test, &webview, "video.currentTime > 0"),
        "{:?}",
        evaluate_javascript(&servo_test, webview.clone(), "seen()")
    );
    let told = comes_true(&servo_test, &webview, "window.told !== ''");
    let seen = evaluate_javascript(&servo_test, webview.clone(), "seen()");
    assert!(told, "neither `error` nor `ended`: {seen:?}");
    assert_eq!(seen, Ok(JSValue::String(SEEN.to_owned())));
}

fn test_media_process_ends_a_broken_off_clip_where_its_data_ends() {
    a_video_that_breaks_off_ends_where_its_data_ends(true);
}

fn test_media_in_a_content_process_ends_a_broken_off_clip_where_its_data_ends() {
    a_video_that_breaks_off_ends_where_its_data_ends(false);
}
