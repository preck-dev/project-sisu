/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The interfaces of Media Source Extensions (issue #2699): behind their preference, and
//! with no claim to play anything yet. A media element opens a `MediaSource`.
use std::rc::Rc;
use std::time::{Duration, Instant};

use servo::{JSValue, WebView, WebViewBuilder};
use servo_config::prefs::Preferences;
use url::Url;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};

fn page(enabled: bool) -> (ServoTest, WebView) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.dom_mediasource_enabled = enabled;
        builder.preferences(preferences)
    });
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview: WebView =
        WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(Url::parse("data:text/html,<!DOCTYPE html>").unwrap())
            .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    (servo_test, webview)
}

fn answer(enabled: bool, script: &str) -> String {
    let (servo_test, webview) = page(enabled);
    match evaluate_javascript(&servo_test, webview.clone(), script) {
        Ok(JSValue::String(answer)) => answer,
        other => panic!("Expected a string, got {other:?}"),
    }
}

#[test]
fn test_media_source_is_not_there_without_its_preference() {
    let answer = answer(
        false,
        "['MediaSource', 'SourceBuffer', 'SourceBufferList']\
         .map(name => name in window).join(' ')",
    );
    assert_eq!(answer, "false false false");
}

#[test]
fn test_a_closed_media_source_claims_and_takes_nothing() {
    let answer = answer(
        true,
        "(() => {\
           const source = new MediaSource();\
           const thrown = f => { try { f(); return 'nothing'; } catch (e) { return e.name; } };\
           class Own extends MediaSource {}\
           return [\
             source instanceof EventTarget,\
             new Own() instanceof Own,\
             source.readyState,\
             String(source.duration),\
             source.sourceBuffers.length,\
             source.activeSourceBuffers.length,\
             source.sourceBuffers === source.sourceBuffers,\
             source.sourceBuffers !== source.activeSourceBuffers,\
             String(source.sourceBuffers[0]),\
             MediaSource.isTypeSupported('video/mp4; codecs=\"avc1.42E01E\"'),\
             MediaSource.isTypeSupported('audio/webm; codecs=\"opus\"'),\
             thrown(() => source.addSourceBuffer('')),\
             thrown(() => source.addSourceBuffer('audio/webm')),\
             thrown(() => source.removeSourceBuffer({})),\
             thrown(() => source.endOfStream()),\
             thrown(() => { source.duration = -1; }),\
             thrown(() => { source.duration = NaN; }),\
             thrown(() => { source.duration = 1; }),\
             thrown(() => source.setLiveSeekableRange(0, 1)),\
             thrown(() => source.clearLiveSeekableRange()),\
           ].join(' ');\
         })()",
    );
    assert_eq!(
        answer,
        "true true closed NaN 0 0 true true undefined false false \
         TypeError NotSupportedError TypeError InvalidStateError \
         TypeError TypeError InvalidStateError InvalidStateError InvalidStateError"
    );
}

/// Runs the body of an `async` function, which logs what it sees with `log.push`, and
/// returns the log when it is done. It may wait for an event with `next(target, name)`.
fn log_of(body: &str) -> String {
    let start = format!(
        "window.result = '';\
         (async () => {{\
           const log = [];\
           const next = (target, name) =>\
             new Promise(done => target.addEventListener(name, done, {{ once: true }}));\
           const thrown = f => {{ try {{ f(); return 'nothing'; }} catch (e) {{ return e.name; }} }};\
           {body};\
           return log.join(' ');\
         }})().then(done => window.result = done, e => window.result = 'failed: ' + e);\
         window.result"
    );
    let (servo_test, webview) = page(true);
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut script = start.as_str();
    loop {
        match evaluate_javascript(&servo_test, webview.clone(), script) {
            Ok(JSValue::String(log)) if !log.is_empty() => return log,
            Ok(JSValue::String(_)) => {},
            other => panic!("Expected a string, got {other:?}"),
        }
        assert!(Instant::now() < deadline, "An event of the page never came");
        script = "window.result";
    }
}

#[test]
fn test_an_object_url_opens_a_media_source_and_gives_it_a_duration() {
    let log = log_of(
        "const source = new MediaSource();\
         const video = document.createElement('video');\
         video.preload = 'none';\
         const url = URL.createObjectURL(source);\
         video.src = url + '#t=1';\
         await next(source, 'sourceopen');\
         URL.revokeObjectURL(url);\
         log.push(url.startsWith('blob:'), source.readyState, source.duration,\
                  video.networkState, video.readyState);\
         const changed = next(video, 'durationchange');\
         source.duration = 10;\
         await changed;\
         log.push(source.duration, video.duration, video.seekable.length,\
                  video.seekable.end(0), video.buffered.length);\
         source.duration = Infinity;\
         log.push(video.duration, video.seekable.length);\
         source.setLiveSeekableRange(2, 5);\
         log.push(video.seekable.start(0), video.seekable.end(0));\
         source.clearLiveSeekableRange();\
         log.push(video.seekable.length,\
                  thrown(() => source.setLiveSeekableRange(5, 2)),\
                  thrown(() => source.setLiveSeekableRange(-1, 2)),\
                  thrown(() => source.addSourceBuffer('audio/webm')));\
         source.duration = 10;\
         const ended = next(source, 'sourceended');\
         source.endOfStream();\
         log.push(source.readyState, source.duration, video.duration);\
         await ended;\
         log.push(thrown(() => source.endOfStream()),\
                  thrown(() => { source.duration = 1; }),\
                  thrown(() => source.setLiveSeekableRange(0, 1)));\
         const closed = next(source, 'sourceclose');\
         video.removeAttribute('src');\
         video.load();\
         await closed;\
         log.push(source.readyState, source.duration, video.duration)",
    );
    assert_eq!(
        log,
        "true open NaN 2 0 \
         10 10 1 10 0 \
         Infinity 0 \
         2 5 \
         0 TypeError TypeError NotSupportedError \
         ended 0 0 \
         InvalidStateError InvalidStateError InvalidStateError \
         closed NaN NaN"
    );
}

#[test]
fn test_a_media_source_has_one_element_at_a_time() {
    let log = log_of(
        "const source = new MediaSource();\
         const first = document.createElement('video');\
         first.srcObject = source;\
         await next(source, 'sourceopen');\
         log.push(first.srcObject === source, source.readyState);\
         const second = document.createElement('video');\
         second.srcObject = source;\
         await next(second, 'error');\
         log.push(second.error.code, source.readyState);\
         const closed = next(source, 'sourceclose');\
         first.srcObject = null;\
         await closed;\
         log.push(source.readyState);\
         const opened = next(source, 'sourceopen');\
         second.load();\
         await opened;\
         log.push(source.readyState)",
    );
    assert_eq!(log, "true open 4 open closed open");
}

#[test]
fn test_a_media_source_ended_with_an_error_fails_its_element() {
    let log = log_of(
        "const source = new MediaSource();\
         const audio = new Audio();\
         audio.src = URL.createObjectURL(source);\
         await next(source, 'sourceopen');\
         const played = audio.play().then(() => 'played', e => e.name);\
         const failed = next(audio, 'error');\
         source.endOfStream('network');\
         await failed;\
         log.push(source.readyState, audio.error.code, await played);\
         const revoked = URL.createObjectURL(new MediaSource());\
         URL.revokeObjectURL(revoked);\
         const other = new Audio(revoked);\
         await next(other, 'error');\
         log.push(other.error.code,\
                  URL.createObjectURL(new Blob()).startsWith('blob:'),\
                  thrown(() => URL.createObjectURL({})))",
    );
    assert_eq!(log, "ended 4 NotSupportedError 4 true TypeError");
}

#[test]
fn test_an_object_url_revoked_right_after_src_is_set_still_opens() {
    let log = log_of(
        "const source = new MediaSource();\
         const audio = new Audio();\
         const url = URL.createObjectURL(source);\
         const opened = next(source, 'sourceopen');\
         const failed = next(audio, 'error');\
         audio.src = url;\
         URL.revokeObjectURL(url);\
         await Promise.race([opened, failed]);\
         log.push(source.readyState, audio.error === null)",
    );
    assert_eq!(log, "open true");
}

#[test]
fn test_the_next_source_child_detaches_a_media_source_that_failed() {
    let log = log_of(
        "const first = new MediaSource();\
         const second = new MediaSource();\
         const video = document.createElement('video');\
         for (const source of [first, second]) {\
           const child = document.createElement('source');\
           child.src = URL.createObjectURL(source);\
           video.append(child);\
         }\
         await next(first, 'sourceopen');\
         let closed = false;\
         first.onsourceclose = () => closed = true;\
         const opened = next(second, 'sourceopen');\
         first.endOfStream('decode');\
         await opened;\
         log.push(closed, first.readyState, second.readyState)",
    );
    assert_eq!(log, "true closed open");
}

#[test]
fn test_preload_none_does_not_hide_a_revoked_object_url() {
    let log = log_of(
        "const url = URL.createObjectURL(new MediaSource());\
         URL.revokeObjectURL(url);\
         const audio = new Audio();\
         audio.preload = 'none';\
         audio.src = url;\
         await next(audio, 'error');\
         log.push(audio.error.code)",
    );
    assert_eq!(log, "4");
}
