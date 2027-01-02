// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The mute of a web view whose pages share their content process with another's
//! (`docs/design/media-rust.md`). What is heard is recorded from the default sink of a
//! PulseAudio server, which the test needs: run it where that is a null sink. It needs the Rust
//! media stack too.

#![cfg(all(
    target_os = "linux",
    feature = "media-rust",
    not(feature = "media-gstreamer")
))]

use std::cell::RefCell;
use std::f64::consts::TAU;
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;
use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{CreateNewWebViewRequest, WebView, WebViewBuilder, WebViewDelegate};
use servo_config::opts;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{
    CONTENT_PROCESS_LIST_VARIABLE, comes_true, content_processes, spin_for_at_most, wait_for_title,
};

tests![test_content_sound_of_one_web_view_is_muted_alone];

const RATE: u32 = 48_000;
/// The tone of the opener, and the one of the window that it opens. Whole cycles in the half
/// second that is looked at.
const OPENER: f64 = 440.;
const POPUP: f64 = 1_320.;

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

/// One second of a tone: mono, 16 bits.
fn tone(frequency: f64) -> Vec<u8> {
    let samples: Vec<u8> = (0..RATE)
        .flat_map(|frame| {
            let value = (TAU * frequency * f64::from(frame) / f64::from(RATE)).sin();
            ((value * 10_000.) as i16).to_le_bytes()
        })
        .collect();
    let size = samples.len() as u32;
    [
        b"RIFF".as_slice(),
        &(36 + size).to_le_bytes(),
        b"WAVEfmt ",
        &16u32.to_le_bytes(),
        &1u16.to_le_bytes(),
        &1u16.to_le_bytes(),
        &RATE.to_le_bytes(),
        &(2 * RATE).to_le_bytes(),
        &2u16.to_le_bytes(),
        &16u16.to_le_bytes(),
        b"data",
        &size.to_le_bytes(),
        &samples,
    ]
    .concat()
}

/// Whether each tone is in what is heard now: in the last half second of a recording.
fn heard(servo_test: &ServoTest, file: &PathBuf) -> (bool, bool) {
    // What was on its way before the last change is gone.
    spin_for_at_most(servo_test, Duration::from_secs(1), || true);
    let mut recorder = Command::new("parec")
        .args([
            "-d",
            "@DEFAULT_MONITOR@",
            "--raw",
            "--rate=48000",
            "--channels=2",
            "--format=float32le",
            "--latency-msec=20",
        ])
        .stdout(std::fs::File::create(file).expect("A file for the recording"))
        .spawn()
        .expect("parec should start");
    spin_for_at_most(servo_test, Duration::from_secs(2), || true);
    recorder.kill().expect("parec should end");
    recorder.wait().expect("parec should be collected");

    let bytes = std::fs::read(file).expect("The recording");
    let left: Vec<f64> = bytes
        .chunks_exact(8)
        .map(|frame| f64::from(f32::from_le_bytes(frame[..4].try_into().unwrap())))
        .collect();
    let half = RATE as usize / 2;
    assert!(left.len() > half, "Too little was recorded");
    let last = &left[left.len() - half..];
    let has = |frequency: f64| {
        let (mut sine, mut cosine) = (0., 0.);
        for (frame, value) in last.iter().enumerate() {
            let angle = TAU * frequency * frame as f64 / f64::from(RATE);
            sine += value * angle.sin();
            cosine += value * angle.cos();
        }
        2. * f64::hypot(sine, cosine) / half as f64 > 0.03
    };
    (has(OPENER), has(POPUP))
}

/// A page and the same-site window that it opened share one content process. A muted web view is
/// silent and the other is heard, also a page that comes into the muted one later.
fn test_content_sound_of_one_web_view_is_muted_alone() {
    static PAGE: &str = r#"<!doctype html><title>sound</title><script>
        function play(file) {
            window.audio = new Audio(file);
            audio.loop = true;
            audio.play();
        }
        </script>"#;
    let directory = tempfile::tempdir().expect("A directory for the recording");
    let file = directory.path().join("recording");
    let list = PathBuf::from(
        std::env::var(CONTENT_PROCESS_LIST_VARIABLE)
            .expect("The test program should have been started with a list of content processes"),
    );
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        opts.hard_fail = false;
        builder.opts(opts)
    });
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let (kind, body) = match request.uri().path() {
                "/opener.wav" => ("audio/wav", tone(OPENER)),
                "/popup.wav" => ("audio/wav", tone(POPUP)),
                _ => ("text/html", PAGE.as_bytes().to_vec()),
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(kind));
            *response.body_mut() = make_body(body);
        },
    );

    let delegate = Rc::new(Opener {
        servo_test_context: servo_test.rendering_context.clone(),
        opened: Default::default(),
    });
    let opener = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.url().into_url())
        .delegate(delegate.clone())
        .build();
    assert!(wait_for_title(&servo_test, &opener, "sound"));
    let run = |script: &str| {
        let _ = evaluate_javascript(&servo_test, opener.clone(), script);
    };
    let wait = |script: &str| assert!(comes_true(&servo_test, &opener, script), "{script}");
    run("window.popup = window.open('popup')");
    wait("typeof popup.play === 'function'");
    let popup = delegate
        .opened
        .borrow()
        .clone()
        .expect("The popup should have a web view");
    assert_eq!(
        content_processes(&list).len(),
        1,
        "The two pages should share a content process"
    );

    run("play('opener.wav'); popup.play('popup.wav')");
    wait("audio.currentTime > 0 && popup.audio.currentTime > 0");
    assert_eq!(heard(&servo_test, &file), (true, true), "Both play");

    popup.set_muted(true);
    assert_eq!(
        heard(&servo_test, &file),
        (true, false),
        "The popup is muted"
    );

    run("popup.location = 'popup?again'");
    wait("popup.location.search === '?again' && typeof popup.play === 'function' && !popup.audio");
    run("popup.play('popup.wav')");
    wait("popup.audio.currentTime > 0");
    assert_eq!(
        heard(&servo_test, &file),
        (true, false),
        "A new page of the muted web view is muted"
    );

    popup.set_muted(false);
    assert_eq!(heard(&servo_test, &file), (true, true), "Both play again");
    server.close();
}
