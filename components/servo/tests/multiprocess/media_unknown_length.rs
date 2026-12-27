// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A seek made while the end of a file is still on its way is carried out, and a player of a
//! resource of unknown length is given up when others need one (issue #1488).
//!
//! The length of a WebM or Ogg file that a server with ranges sends is known with the metadata,
//! or grows with what has arrived. It stays unknown for a live stream: Ogg from a server that
//! names no size, has no ranges and never ends.

#![cfg(all(target_os = "linux", feature = "media-gstreamer"))]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::rc::Rc;
use std::thread;
use std::time::Duration;

use servo::{JSValue, WebViewBuilder};
use servo_config::{opts, prefs};
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};
use crate::{comes_true, wait_for_title};

tests![
    test_media_process_seeks_and_takes_back_unknown_length,
    test_media_in_a_content_process_seeks_and_takes_back_unknown_length,
];

/// `live` has no length. The eight others are as many as a page may hold players for, so the
/// last of them needs that of `live`.
const PAGE: &str = r#"<!DOCTYPE html><title>media</title><body><script>
function video(source) {
    const video = document.body.appendChild(document.createElement('video'));
    video.width = 40;
    video.muted = true;
    video.loop = true;
    video.src = source;
    return video;
}
function seek_late() {
    window.late = video('/late');
    late.onloadedmetadata = () => {
        window.known = String(late.duration);
        late.currentTime = 20;
    };
    late.onseeked = () => window.sought = true;
    late.play();
}
function start_live() {
    late.removeAttribute('src');
    late.load();
    window.live = video('/live');
}
function fill() {
    window.others = [];
    window.played = 0;
    for (let i = 0; i < 8; i++) {
        others.push(video('/short?' + i));
        others[i].play().then(() => played++, error => window.refused = String(error));
    }
}
function again() {
    others[0].pause();
    live.play().then(() => window.back = true, error => window.refused = String(error));
}
</script>"#;

/// The bytes of `/late` that are sent at once: about a minute of its five.
const SENT: usize = 1_000_000;
/// How long the rest of `/late` takes, which also holds what tells where to seek to.
const LATE: Duration = Duration::from_secs(3);
/// How long `/live` waits before it sends its five seconds of sound again.
const AGAIN: Duration = Duration::from_secs(4);

fn media_file(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/wpt/tests/media")
            .join(name),
    )
    .expect("The clip should be read")
}

/// Serves ranges, except for `/live`, which names no size and never ends.
fn serve() -> Url {
    let late = media_file("movie_300.webm");
    let short = media_file("movie_5.webm");
    let live = media_file("sound_5.oga");
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = listener.local_addr().expect("an address");
    thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let (late, short, live) = (late.clone(), short.clone(), live.clone());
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
                if path == "/live" {
                    let _ = stream.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Type: audio/ogg\r\n\
                          Cache-Control: no-store\r\nConnection: close\r\n\r\n",
                    );
                    // A live stream has no end and keeps sending. With `playbin` (GStreamer
                    // before 1.24.9) one that stops after five seconds never loads.
                    while stream.write_all(&live).is_ok() {
                        thread::sleep(AGAIN);
                    }
                    return;
                }
                let (kind, body, sent) = if path == "/late" {
                    ("video/webm", &late[..], SENT)
                } else if path.starts_with("/short") {
                    ("video/webm", &short[..], short.len())
                } else {
                    ("text/html", PAGE.as_bytes(), PAGE.len())
                };
                let from = head
                    .split_once("range: bytes=")
                    .and_then(|(_, range)| range.split('-').next()?.parse::<usize>().ok());
                let start = from.unwrap_or(0).min(body.len());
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
                let first = sent.max(start);
                let _ = stream.write_all(&body[start..first]);
                if first < body.len() {
                    thread::sleep(LATE);
                    let _ = stream.write_all(&body[first..]);
                }
            });
        }
    });
    Url::parse(&format!("http://{address}/page")).expect("a URL")
}

fn a_late_end_and_a_live_stream(media_process: bool) {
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
    let run = |script: &str| evaluate_javascript(&servo_test, webview.clone(), script);
    let holds = |script: &str| comes_true(&servo_test, &webview, script);
    let state = || {
        run(
            "[window.known, window.late?.currentTime, window.late?.error?.code, \
             window.live?.duration, window.live?.readyState, window.live?.error?.code, \
             window.played, window.refused].join(' | ')",
        )
    };

    let _ = run("seek_late()");
    assert!(
        holds("window.sought === true"),
        "no `seeked`: {:?}",
        state()
    );
    assert_eq!(
        run("window.known.startsWith('300') && Math.abs(late.currentTime - 20) < 2"),
        Ok(JSValue::Boolean(true)),
        "{:?}",
        state()
    );

    let _ = run("start_live()");
    assert!(
        holds("live.readyState >= 2"),
        "the live stream does not load: {:?}",
        state()
    );
    assert_eq!(
        run("live.duration === Infinity"),
        Ok(JSValue::Boolean(true)),
        "{:?}",
        state()
    );

    let _ = run("fill()");
    assert!(
        holds("window.played === 8"),
        "not every video plays: {:?}",
        state()
    );
    let _ = run("again()");
    assert!(
        holds("window.back === true && live.currentTime > 0.2"),
        "the live stream does not play: {:?}",
        state()
    );
}

fn test_media_process_seeks_and_takes_back_unknown_length() {
    a_late_end_and_a_live_stream(true);
}

fn test_media_in_a_content_process_seeks_and_takes_back_unknown_length() {
    a_late_end_and_a_live_stream(false);
}
