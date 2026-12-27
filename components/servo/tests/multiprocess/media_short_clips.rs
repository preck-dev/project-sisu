// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The end of a clip that is shorter than one buffer (issue #1270).

#![cfg(all(target_os = "linux", feature = "media-gstreamer"))]

use std::time::{Duration, Instant};

use servo::JSValue;

use super::media_process::{MediaPage, media_page_with};
use crate::common::evaluate_javascript;
use crate::spin_for_at_most;

tests![
    test_media_in_a_content_process_ends_every_short_clip,
    test_media_process_ends_every_short_clip,
];

/// 200 plays of a clip of 0.1 s, each of which has to fire `ended`: a new element loads it and
/// plays it, then plays it a second time.
fn test_every_short_clip_ends(media_process: bool) {
    let MediaPage {
        servo_test,
        webview,
        delegate: _delegate,
        server,
        ..
    } = media_page_with(media_process, "");
    const PLAY: &str = r#"
        window.result = undefined;
        (async () => {
            let video;
            for (let play = 0; play < 200; play++) {
                if (play % 2 == 0) {
                    if (video) {
                        video.removeAttribute("src");
                        video.load();
                        video.remove();
                    }
                    video = document.body.appendChild(document.createElement("video"));
                    video.src = "short.webm";
                }
                const ended = new Promise(resolve => {
                    video.onended = () => resolve(true);
                    setTimeout(() => resolve(false), 10000);
                });
                video.play();
                if (!await ended) {
                    window.result = `play ${play}: no end at ${video.currentTime} of ` +
                        `${video.duration}, readyState ${video.readyState}, paused ` +
                        `${video.paused}, seeking ${video.seeking}, error ` +
                        `${video.error && video.error.message}`;
                    return;
                }
                window.plays = play + 1;
            }
            window.result = "all ended";
        })();
    "#;
    let _ = evaluate_javascript(&servo_test, webview.clone(), PLAY);
    let start = Instant::now();
    let result = loop {
        match evaluate_javascript(&servo_test, webview.clone(), "window.result") {
            Ok(JSValue::String(result)) => break result,
            _ if start.elapsed() > Duration::from_secs(150) => {
                break format!(
                    "too slow: {:?} plays",
                    evaluate_javascript(&servo_test, webview.clone(), "window.plays")
                );
            },
            _ => {
                spin_for_at_most(&servo_test, Duration::from_millis(100), || true);
            },
        }
    };
    eprintln!("200 plays took {:?}: {result}", start.elapsed());
    assert_eq!(result, "all ended");
    server.close();
}

fn test_media_process_ends_every_short_clip() {
    test_every_short_clip_ends(true);
}

fn test_media_in_a_content_process_ends_every_short_clip() {
    test_every_short_clip_ends(false);
}
