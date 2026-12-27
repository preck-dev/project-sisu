// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The pipes that carry the sound of media processes (issue #1336): one for each page, which the
//! first process stops reading with the media process. And what goes by the page or by the
//! document since each page has a media process of its own.

#![cfg(all(target_os = "linux", feature = "media-gstreamer"))]

use std::cell::RefCell;
use std::fs::OpenOptions;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use servo::{CreateNewWebViewRequest, JSValue, WebView, WebViewBuilder, WebViewDelegate};

use super::media_process::{
    MediaPage, descriptors, goes_away, media_page, media_page_with, samples_of,
};
use crate::common::{ServoTest, evaluate_javascript};
use crate::{comes_true, content_processes, kill, spin_for_at_most, wait_for_title};

tests![
    test_media_process_sound_ends_while_the_pipe_is_held,
    test_media_process_sound_of_one_page_is_muted_alone,
    test_media_process_of_a_page_that_closes_itself,
    test_media_process_of_a_page_that_goes_to_another_site,
    test_media_process_of_a_page_that_plays_as_it_is_closed,
    test_media_process_sound_of_a_video_moved_to_a_muted_page,
    test_media_process_of_a_page_that_is_left_stands_still,
    test_media_of_a_page_that_is_left_stands_still,
];

/// A media process that was taken over can pass the writing end of its pipe on, so that the pipe
/// does not end with it. The first process stops reading all the same.
fn test_media_process_sound_ends_while_the_pipe_is_held() {
    let MediaPage {
        servo_test,
        webview,
        delegate: _delegate,
        server,
        list,
        ..
    } = media_page();
    let before = content_processes(&list);
    let _ = evaluate_javascript(&servo_test, webview.clone(), "play()");
    assert!(comes_true(&servo_test, &webview, "video.currentTime > 0"));
    let media = *content_processes(&list)
        .iter()
        .find(|process| !before.contains(process))
        .expect("A media process should have been started");
    let (number, pipe, _) = descriptors(media)
        .into_iter()
        .find(|(number, target, _)| *number > 2 && target.to_string_lossy().starts_with("pipe:"))
        .expect("The media process should have a pipe");
    // The other holder of the writing end.
    let _held = OpenOptions::new()
        .write(true)
        .open(format!("/proc/{media}/fd/{number}"))
        .expect("The pipe should open");
    let read_ends = || {
        descriptors(std::process::id())
            .iter()
            .filter(|(_, target, access)| *target == pipe && *access == libc::O_RDONLY)
            .count()
    };
    assert_eq!(read_ends(), 1);

    kill(media);
    spin_for_at_most(&servo_test, Duration::from_secs(5), || read_ends() > 0);
    assert_eq!(read_ends(), 0, "The first process still reads the pipe");
    server.close();
}

/// Keeps the page that the first one opens.
struct Opener {
    servo_test_context: Rc<dyn servo::RenderingContext>,
    opened: RefCell<Option<WebView>>,
}

impl WebViewDelegate for Opener {
    fn notify_new_frame_ready(&self, webview: WebView) {
        webview.paint();
    }

    fn request_create_new(&self, parent_webview: WebView, request: CreateNewWebViewRequest) {
        let webview = request
            .builder(self.servo_test_context.clone())
            .delegate(parent_webview.delegate())
            .build();
        self.opened.borrow_mut().replace(webview);
    }
}

/// The samples of `file` from `start` on that are not silence.
fn loud(file: &Path, start: usize) -> usize {
    samples_of(file)[start..]
        .iter()
        .filter(|sample| sample.abs() > 0.001)
        .count()
}

/// Waits until the clip that `script` started has ended.
fn ends(servo_test: &ServoTest, webview: &WebView, seconds: &str) {
    assert!(
        comes_true(servo_test, webview, &format!("{seconds} > 0")),
        "The clip should play to its end"
    );
}

/// Two pages that share a content process, a page and the one that it opened, each have a media
/// process and a pipe of their own: the sound of one is muted alone.
fn test_media_process_sound_of_one_page_is_muted_alone() {
    let directory = tempfile::tempdir().expect("A directory for the sound");
    let file = directory.path().join("sound");
    let MediaPage {
        servo_test,
        webview: _first,
        delegate: _delegate,
        server,
        url,
        list,
    } = media_page_with(
        true,
        &format!(
            "identity sync=true ! filesink append=true buffer-mode=unbuffered location={}",
            file.display()
        ),
    );
    let delegate = Rc::new(Opener {
        servo_test_context: servo_test.rendering_context.clone(),
        opened: Default::default(),
    });
    let opener = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url)
        .delegate(delegate.clone())
        .build();
    assert!(wait_for_title(&servo_test, &opener, "media"));
    let _ = evaluate_javascript(
        &servo_test,
        opener.clone(),
        "window.popup = window.open('popup')",
    );
    assert!(comes_true(
        &servo_test,
        &opener,
        "typeof popup.play === 'function'"
    ));
    let popup = delegate
        .opened
        .borrow()
        .clone()
        .expect("The popup should have a web view");

    let before = content_processes(&list);
    popup.set_muted(true);
    let _ = evaluate_javascript(&servo_test, opener.clone(), "popup.play()");
    ends(&servo_test, &opener, "popup.seconds");
    let muted = samples_of(&file).len();
    // Frames of two samples, 48,000 in a second.
    assert!(muted > 96_000, "The device should be given the clip");
    assert_eq!(loud(&file, 0), 0, "The muted page was heard");

    let _ = evaluate_javascript(&servo_test, opener.clone(), "play()");
    ends(&servo_test, &opener, "window.seconds");
    assert!(loud(&file, muted) > 0, "The other page should be heard");
    let media = content_processes(&list)
        .into_iter()
        .filter(|process| !before.contains(process))
        .count();
    assert_eq!(media, 2, "Each page should have a media process of its own");

    // Unmuted while its media process runs.
    let unmuted = samples_of(&file).len();
    popup.set_muted(false);
    let _ = evaluate_javascript(
        &servo_test,
        opener.clone(),
        "popup.seconds = 0; popup.video.remove(); popup.play()",
    );
    ends(&servo_test, &opener, "popup.seconds");
    assert!(loud(&file, unmuted) > 0, "The page should be heard again");
    server.close();
}

/// A page that closes itself ends its media process, while its content process lives on with
/// the page that opened it.
fn test_media_process_of_a_page_that_closes_itself() {
    let MediaPage {
        servo_test,
        webview: _first,
        delegate: _delegate,
        server,
        url,
        list,
    } = media_page();
    let delegate = Rc::new(Opener {
        servo_test_context: servo_test.rendering_context.clone(),
        opened: Default::default(),
    });
    let opener = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url)
        .delegate(delegate.clone())
        .build();
    assert!(wait_for_title(&servo_test, &opener, "media"));
    let _ = evaluate_javascript(
        &servo_test,
        opener.clone(),
        "window.popup = window.open('popup')",
    );
    assert!(comes_true(
        &servo_test,
        &opener,
        "typeof popup.play === 'function'"
    ));
    let before = content_processes(&list);
    let _ = evaluate_javascript(&servo_test, opener.clone(), "popup.play()");
    assert!(comes_true(
        &servo_test,
        &opener,
        "popup.video.currentTime > 0"
    ));
    let media = *content_processes(&list)
        .iter()
        .find(|process| !before.contains(process))
        .expect("A media process should have been started");

    let _ = evaluate_javascript(&servo_test, opener.clone(), "popup.close()");
    assert!(
        goes_away(&servo_test, media),
        "The media process of the closed page still runs"
    );
    // The page that opened it can still have one.
    let _ = evaluate_javascript(&servo_test, opener.clone(), "play()");
    assert!(comes_true(&servo_test, &opener, "video.currentTime > 0"));
    server.close();
}

/// A page that goes to another site leaves its content process to the page that opened it. Its
/// media process ends, though its web view stays open.
fn test_media_process_of_a_page_that_goes_to_another_site() {
    let MediaPage {
        servo_test,
        webview: _first,
        delegate: _delegate,
        server,
        url,
        list,
    } = media_page();
    let delegate = Rc::new(Opener {
        servo_test_context: servo_test.rendering_context.clone(),
        opened: Default::default(),
    });
    let opener = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.clone())
        .delegate(delegate.clone())
        .build();
    assert!(wait_for_title(&servo_test, &opener, "media"));
    let _ = evaluate_javascript(
        &servo_test,
        opener.clone(),
        "window.popup = window.open('popup')",
    );
    assert!(comes_true(
        &servo_test,
        &opener,
        "typeof popup.play === 'function'"
    ));
    let popup = delegate
        .opened
        .borrow()
        .clone()
        .expect("The popup should have a web view");
    let before = content_processes(&list);
    let _ = evaluate_javascript(&servo_test, opener.clone(), "popup.play()");
    assert!(comes_true(
        &servo_test,
        &opener,
        "popup.video.currentTime > 0"
    ));
    let media = *content_processes(&list)
        .iter()
        .find(|process| !before.contains(process))
        .expect("A media process should have been started");

    let mut other = url;
    other.set_host(Some("127.0.0.1")).expect("A host");
    // In the place of its entry in the history, so that the page that is left is closed.
    let _ = evaluate_javascript(
        &servo_test,
        opener.clone(),
        &format!("popup.location.replace('{other}')"),
    );
    assert!(
        goes_away(&servo_test, media),
        "The media process of the page that was left still runs"
    );
    let on_the_other_site = || {
        popup
            .url()
            .is_some_and(|url| url.host_str() == Some("127.0.0.1"))
    };
    spin_for_at_most(&servo_test, Duration::from_secs(5), || !on_the_other_site());
    assert!(
        on_the_other_site(),
        "The web view should be open, on the other site"
    );
    // The page that opened it can still have one.
    let _ = evaluate_javascript(&servo_test, opener.clone(), "play()");
    assert!(comes_true(&servo_test, &opener, "video.currentTime > 0"));
    server.close();
}

/// A clip in a frame of a page that is left for the history stands still, and goes on when the
/// page is back. The clip is five seconds long. A frame, because it is not unloaded: a media
/// element of the page itself is paused by the unload, and stays so.
fn left_page_stands_still(media_process: bool) {
    let MediaPage {
        servo_test,
        webview,
        delegate: _delegate,
        server,
        ..
    } = media_page_with(media_process, "");
    let _ = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "window.frame = document.body.appendChild(document.createElement('iframe')); \
         frame.src = 'frame'",
    );
    assert!(comes_true(
        &servo_test,
        &webview,
        "typeof frame.contentWindow.play === 'function'"
    ));
    let seconds =
        || match evaluate_javascript(&servo_test, webview.clone(), "frames[0].video.currentTime") {
            Ok(JSValue::Number(seconds)) => seconds,
            other => panic!("No position: {other:?}"),
        };
    let _ = evaluate_javascript(&servo_test, webview.clone(), "frames[0].play()");
    assert!(comes_true(
        &servo_test,
        &webview,
        "frames[0].video.currentTime > 0"
    ));
    let left = seconds();
    let _ = evaluate_javascript(&servo_test, webview.clone(), "location.href = 'left'");
    assert!(comes_true(
        &servo_test,
        &webview,
        "location.pathname === '/left'"
    ));
    spin_for_at_most(&servo_test, Duration::from_secs(4), || true);
    webview.go_back(1);
    assert!(comes_true(
        &servo_test,
        &webview,
        "location.pathname === '/' && !!(window.frames[0] && frames[0].video)"
    ));
    // What the player said meanwhile is taken in.
    spin_for_at_most(&servo_test, Duration::from_millis(500), || true);
    let back = seconds();
    assert!(
        back < left + 2.5,
        "The clip played on in the history: {left} then {back}"
    );
    assert!(
        comes_true(
            &servo_test,
            &webview,
            &format!("frames[0].video.currentTime > {back}")
        ),
        "The clip should go on"
    );
    server.close();
}

fn test_media_process_of_a_page_that_is_left_stands_still() {
    left_page_stands_still(true);
}

/// The same without a media process, where the content process plays the clip itself.
fn test_media_of_a_page_that_is_left_stands_still() {
    left_page_stands_still(false);
}

/// A clip that a page starts as it is closed leaves no media process behind.
fn test_media_process_of_a_page_that_plays_as_it_is_closed() {
    let MediaPage {
        servo_test,
        webview: _first,
        delegate: _delegate,
        server,
        url,
        list,
    } = media_page();
    let delegate = Rc::new(Opener {
        servo_test_context: servo_test.rendering_context.clone(),
        opened: Default::default(),
    });
    let opener = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url)
        .delegate(delegate.clone())
        .build();
    assert!(wait_for_title(&servo_test, &opener, "media"));
    let _ = evaluate_javascript(
        &servo_test,
        opener.clone(),
        "window.popup = window.open('popup')",
    );
    assert!(comes_true(
        &servo_test,
        &opener,
        "typeof popup.play === 'function'"
    ));
    let before = content_processes(&list);
    let _ = evaluate_javascript(
        &servo_test,
        opener.clone(),
        "popup.addEventListener('pagehide', () => popup.play())",
    );
    // The last handle of the web view goes, which closes it.
    drop(delegate.opened.borrow_mut().take());

    spin_for_at_most(&servo_test, Duration::from_secs(5), || true);
    let left = content_processes(&list)
        .into_iter()
        .filter(|process| !before.contains(process))
        .filter(|process| Path::new(&format!("/proc/{process}")).exists())
        .count();
    assert_eq!(left, 0, "A media process of the closed page runs");
    server.close();
}

/// A video that is moved into a muted page is silent, though another page made and loaded it.
fn test_media_process_sound_of_a_video_moved_to_a_muted_page() {
    let directory = tempfile::tempdir().expect("A directory for the sound");
    let file = directory.path().join("sound");
    let MediaPage {
        servo_test,
        webview: _first,
        delegate: _delegate,
        server,
        url,
        list,
    } = media_page_with(
        true,
        &format!(
            "identity sync=true ! filesink append=true buffer-mode=unbuffered location={}",
            file.display()
        ),
    );
    let delegate = Rc::new(Opener {
        servo_test_context: servo_test.rendering_context.clone(),
        opened: Default::default(),
    });
    let opener = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url)
        .delegate(delegate.clone())
        .build();
    assert!(wait_for_title(&servo_test, &opener, "media"));
    let _ = evaluate_javascript(
        &servo_test,
        opener.clone(),
        "window.popup = window.open('popup')",
    );
    assert!(comes_true(
        &servo_test,
        &opener,
        "typeof popup.play === 'function'"
    ));
    let popup = delegate
        .opened
        .borrow()
        .clone()
        .expect("The popup should have a web view");
    popup.set_muted(true);

    let before = content_processes(&list);
    let _ = evaluate_javascript(
        &servo_test,
        opener.clone(),
        "window.moved = document.body.appendChild(document.createElement('video')); \
         moved.src = 'clip.webm'",
    );
    assert!(comes_true(&servo_test, &opener, "moved.readyState >= 1"));
    let _ = evaluate_javascript(
        &servo_test,
        opener.clone(),
        "popup.document.body.appendChild(moved); \
         moved.onended = () => { window.ended = true; }; moved.play()",
    );
    assert!(comes_true(&servo_test, &opener, "window.ended === true"));
    assert_eq!(loud(&file, 0), 0, "The muted page was heard");
    let media = content_processes(&list)
        .into_iter()
        .filter(|process| !before.contains(process))
        .count();
    assert_eq!(media, 2, "The muted page should have a media process");
    server.close();
}
