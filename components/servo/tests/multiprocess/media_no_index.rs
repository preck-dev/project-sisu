// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A WebM without an index, in which nothing can be sought (issue #1745): a seek does not end
//! playback, it can be played again, and a long one is fetched to its end.

#![cfg(all(target_os = "linux", feature = "media-gstreamer"))]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use servo::{JSValue, WebView, WebViewBuilder};
use servo_config::{opts, prefs};
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};
use crate::{comes_true, wait_for_title};

tests![
    test_media_process_seeks_without_an_index,
    test_media_in_a_content_process_seeks_without_an_index,
    test_media_process_plays_again_without_an_index,
    test_media_in_a_content_process_plays_again_without_an_index,
    test_media_process_plays_a_long_file_without_an_index,
];

const PAGE: &str = r#"<!DOCTYPE html><title>media</title><body><video muted></video><script>
const video = document.querySelector('video');
window.errors = 0;
window.seeks = 0;
video.onerror = () => errors++;
video.onseeking = () => seeks++;
function load(path) {
    video.src = path;
    video.play();
}
/// As many videos with an index as a page may hold players for.
function fill() {
    window.others = [];
    window.played = 0;
    for (let i = 0; i < 8; i++) {
        const other = document.body.appendChild(document.createElement('video'));
        other.width = 40;
        other.muted = other.loop = true;
        other.src = '/indexed?' + i;
        other.play().then(() => played++);
        others.push(other);
    }
}
</script>"#;

fn media(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/wpt/tests/media")
            .join(name),
    )
    .expect("The clip should be read")
}

/// The clip without its index: what names the `Cues` and the `Cues` themselves get an ID that
/// means nothing.
fn without_index(name: &str) -> Vec<u8> {
    let mut clip = media(name);
    let cues = [0x1c, 0x53, 0xbb, 0x6b];
    let mut found = 0;
    for at in 0..clip.len() - cues.len() {
        if clip[at..].starts_with(&cues) {
            clip[at + 3] = 0x6a;
            found += 1;
        }
    }
    assert_eq!(found, 2, "the entry of the `SeekHead` and the `Cues`");
    clip
}

/// `movie_5.webm` without its index, made longer than what a player takes at once: 96 MiB that
/// the demuxer passes over are put before its last cluster.
fn long_clip() -> Vec<u8> {
    let mut clip = without_index("movie_5.webm");
    let cluster = [0x1f, 0x43, 0xb6, 0x75];
    let last = clip
        .windows(4)
        .rposition(|bytes| bytes == cluster)
        .expect("a cluster");
    // The segment's size becomes unknown, as it no longer holds.
    let segment = clip
        .windows(4)
        .position(|bytes| bytes == [0x18, 0x53, 0x80, 0x67])
        .expect("the segment");
    assert_eq!(clip[segment + 4], 0x01, "a size of eight bytes");
    clip[segment + 5..segment + 12].fill(0xff);
    // A `Void` of one MiB.
    let mut void = vec![0xec, 0x30, 0x00, 0x00];
    void.resize(void.len() + (1 << 20), 0);
    let rest = clip.split_off(last);
    for _ in 0..96 {
        clip.extend_from_slice(&void);
    }
    clip.extend(rest);
    clip
}

/// Serves ranges. Counts the requests for `/long` that do not start at its beginning.
fn serve(went_on: Arc<AtomicUsize>) -> Url {
    let bodies = Arc::new([
        ("/clip", without_index("movie_300.webm")),
        ("/short", without_index("movie_5.webm")),
        ("/long", long_clip()),
        ("/indexed", media("movie_5.webm")),
    ]);
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = listener.local_addr().expect("an address");
    thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let (bodies, went_on) = (bodies.clone(), went_on.clone());
            thread::spawn(move || {
                let mut head = Vec::new();
                let mut byte = [0];
                while !head.ends_with(b"\r\n\r\n") {
                    if stream.read_exact(&mut byte).is_err() {
                        return;
                    }
                    head.push(byte[0]);
                }
                let head = String::from_utf8_lossy(&head).to_lowercase();
                let path = head.split(' ').nth(1).unwrap_or_default();
                let (kind, body) = bodies
                    .iter()
                    .find(|(name, _)| path.split('?').next() == Some(name))
                    .map_or(("text/html", PAGE.as_bytes()), |(_, body)| {
                        ("video/webm", &body[..])
                    });
                let from = head
                    .split_once("range: bytes=")
                    .and_then(|(_, range)| range.split('-').next()?.parse::<usize>().ok());
                let start = from.unwrap_or(0).min(body.len());
                if path == "/long" && start != 0 {
                    went_on.fetch_add(1, Ordering::SeqCst);
                }
                let status = match from {
                    Some(_) => format!(
                        "206 Partial Content\r\nContent-Range: bytes {start}-{}/{}",
                        body.len() - 1,
                        body.len()
                    ),
                    None => "200 OK".to_owned(),
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\
                     Accept-Ranges: bytes\r\nCache-Control: no-store\r\n\
                     Connection: close\r\n\r\n",
                    body.len() - start
                );
                let _ = stream.write_all(&body[start..]);
            });
        }
    });
    Url::parse(&format!("http://{address}/page")).expect("a URL")
}

/// The page with its video.
struct Page {
    servo_test: ServoTest,
    webview: WebView,
    went_on: Arc<AtomicUsize>,
}

impl Page {
    fn new(media_process: bool) -> Page {
        let servo_test = ServoTest::new_with_builder(|builder| {
            let mut opts = opts::Opts::default();
            opts.multiprocess = true;
            opts.sandbox = media_process;
            opts.hard_fail = false;
            let mut prefs = prefs::Preferences::default();
            prefs.media_process_enabled = media_process;
            builder.opts(opts).preferences(prefs)
        });
        let went_on = Arc::new(AtomicUsize::new(0));
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .url(serve(went_on.clone()))
            .delegate(Rc::new(WebViewDelegateImpl::default()))
            .build();
        assert!(wait_for_title(&servo_test, &webview, "media"));
        Page {
            servo_test,
            webview,
            went_on,
        }
    }

    fn run(&self, script: &str) -> Result<JSValue, servo::JavaScriptEvaluationError> {
        evaluate_javascript(&self.servo_test, self.webview.clone(), script)
    }

    fn holds(&self, script: &str) -> bool {
        comes_true(&self.servo_test, &self.webview, script)
    }

    #[track_caller]
    fn comes(&self, script: &str, what: &str) {
        assert!(self.holds(script), "{what}: {:?}", self.state());
    }

    #[track_caller]
    fn is(&self, script: &str) {
        assert_eq!(
            self.run(script),
            Ok(JSValue::Boolean(true)),
            "{script}: {:?}",
            self.state()
        );
    }

    fn state(&self) -> Result<JSValue, servo::JavaScriptEvaluationError> {
        self.run(
            "[video.currentTime, video.duration, video.readyState, video.seeking, \
             video.seekable.length, video.paused, video.ended, video.error?.message, \
             errors, seeks, window.played].join(' | ')",
        )
    }
}

fn seeks_without_an_index(media_process: bool) {
    let page = Page::new(media_process);
    // A seek as soon as the page may make one.
    let _ = page.run("video.onloadedmetadata = () => video.currentTime = 3; load('/clip')");
    page.comes("video.currentTime > 0.5", "no playback");
    page.is("video.seekable.length === 0");

    // Forward, back and beyond the end: each leaves the video where it was.
    for to in ["video.currentTime + 2", "0", "1000"] {
        page.is(&format!(
            "window.before = video.currentTime; video.currentTime = {to}; \
             !video.seeking && video.currentTime === before"
        ));
        page.comes(
            "video.currentTime > before + 0.3 && errors === 0",
            "playback does not go on",
        );
    }
    // A paused video answers where it is, not where it was told to go.
    page.is(
        "video.pause(); window.before = video.currentTime; video.currentTime = 1000; \
         video.currentTime === before",
    );

    // A player that stopped where no new one could go is not given to another video. The eight
    // others want one more player than there is left.
    let _ = page.run("fill()");
    page.comes("played >= 7", "the others do not play");
    let _ = page.run(
        "window.went_back = false; \
         video.ontimeupdate = () => went_back ||= video.currentTime < before - 0.3; \
         video.play()",
    );
    page.comes(
        "video.currentTime > before + 0.3 && errors === 0",
        "it does not play on",
    );
    page.is("!went_back");

    // A change of the rate is a seek for GStreamer.
    let _ = page.run("window.before = video.currentTime; video.playbackRate = 2");
    page.comes(
        "video.currentTime > before + 0.3 && errors === 0",
        "another rate: playback does not go on",
    );
    page.is("errors === 0 && seeks === 0");
}

/// Waits for the video to be at the start and playing, then for its end.
#[track_caller]
fn plays_from_the_start_to_the_end(page: &Page) {
    page.comes(
        "!video.ended && !video.paused && video.currentTime > 0.3 && video.currentTime < 3",
        "it does not start again",
    );
    page.comes("video.ended && video.currentTime > 4.5", "no end");
    page.is("errors === 0");
}

fn plays_again_without_an_index(media_process: bool) {
    let page = Page::new(media_process);
    let _ = page.run("load('/short')");
    page.comes("video.ended && video.currentTime > 4.5", "no end");

    let _ = page.run(
        "window.playing = 0; video.onplaying = () => playing++; \
         video.play()",
    );
    plays_from_the_start_to_the_end(&page);
    page.is("playing > 0");

    // `loop` starts it again by itself.
    let _ = page.run(
        "window.wraps = 0; window.last = 0; \
         video.ontimeupdate = () => { \
             if (video.currentTime < last - 1) wraps++; \
             last = video.currentTime; \
         }; \
         video.loop = true; video.play()",
    );
    page.comes("wraps >= 1", "it does not start");
    page.comes("wraps >= 2 && errors === 0", "it does not loop");
    let _ = page.run("video.loop = false; video.ontimeupdate = null");
    page.comes("video.ended", "no end after the loop");

    // One that gave its player back at its end. The eight others want one more player than
    // there is left, and one of them is paused again so that there is one to be had.
    let _ = page.run("fill()");
    page.comes("played === 8", "the others do not play");
    let _ = page.run("others[0].pause(); video.play()");
    plays_from_the_start_to_the_end(&page);
}

/// Only with the media process: it takes the bytes slowly enough for the fetch to be broken off.
/// In a content process the demuxer passes over the filling as fast as it arrives.
fn test_media_process_plays_a_long_file_without_an_index() {
    let page = Page::new(true);
    // With `preload="auto"` the player downloads the file and has room for all of it.
    let _ = page.run("video.preload = 'metadata'; load('/long')");
    page.comes("video.currentTime > 2", "no playback");
    page.comes("video.ended && video.currentTime > 4.5", "no end");
    page.is("errors === 0 && seeks === 0 && video.seekable.length === 0");
    // The fetch was broken off because the player had enough, and went on where it was.
    assert!(
        page.went_on.load(Ordering::SeqCst) > 0,
        "the whole file was taken at once"
    );
}

fn test_media_process_seeks_without_an_index() {
    seeks_without_an_index(true);
}

fn test_media_in_a_content_process_seeks_without_an_index() {
    seeks_without_an_index(false);
}

fn test_media_process_plays_again_without_an_index() {
    plays_again_without_an_index(true);
}

fn test_media_in_a_content_process_plays_again_without_an_index() {
    plays_again_without_an_index(false);
}
