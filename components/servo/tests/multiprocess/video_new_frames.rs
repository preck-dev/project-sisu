// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A video on a page where nothing else changes is drawn again and again (issue #1925).

#![cfg(all(target_os = "linux", feature = "media-gstreamer"))]

use std::time::Duration;

use super::media_process::{MediaPage, media_page_with};
use crate::common::evaluate_javascript;
use crate::{comes_true, spin_for_at_most};

tests![
    test_media_process_video_on_a_still_page_gets_new_frames,
    test_media_in_a_content_process_video_on_a_still_page_gets_new_frames,
];

/// No screenshot here: taking one asks for a frame by itself.
fn test_video_on_a_still_page_gets_new_frames(media_process: bool) {
    let MediaPage {
        servo_test,
        webview,
        delegate,
        server,
        ..
    } = media_page_with(media_process, "");
    let _ = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "play(); video.muted = true; video.loop = true;",
    );
    assert!(comes_true(&servo_test, &webview, "video.currentTime > 0.5"));

    let before = delegate.new_frames.get();
    spin_for_at_most(&servo_test, Duration::from_secs(2), || true);
    let frames = delegate.new_frames.get() - before;
    // The clip has many pictures a second; a busy machine may drop many of them.
    assert!(frames >= 10, "{frames} new frames in two seconds of video");
    server.close();
}

fn test_media_process_video_on_a_still_page_gets_new_frames() {
    test_video_on_a_still_page_gets_new_frames(true);
}

fn test_media_in_a_content_process_video_on_a_still_page_gets_new_frames() {
    test_video_on_a_still_page_gets_new_frames(false);
}
