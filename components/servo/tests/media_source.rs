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

fn page(enabled: bool, types: bool) -> (ServoTest, WebView) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.dom_mediasource_enabled = enabled;
        preferences.dom_testing_mediasource_types_enabled = types;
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
    let (servo_test, webview) = page(enabled, false);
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
    let (servo_test, webview) = page(true, true);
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

/// The body of an `async` function like `log_of`'s, with an open `source` on an `audio`
/// element, the bytes of a second of Vorbis in WebM in `bytes`, and `done(buffer)`.
fn log_with_bytes(body: &str) -> String {
    let bytes = include_bytes!("../../../tests/wpt/tests/media-source/webm/test-a-1s.webm");
    let bytes: Vec<String> = bytes.iter().map(u8::to_string).collect();
    log_of(&format!(
        "const bytes = new Uint8Array([{}]);\
         const type = 'audio/webm; codecs=\\\"vorbis\\\"';\
         const source = new MediaSource();\
         const audio = new Audio();\
         audio.src = URL.createObjectURL(source);\
         await next(source, 'sourceopen');\
         const done = target => next(target, 'updateend');\
         {body}",
        bytes.join(",")
    ))
}

#[test]
fn test_a_source_buffer_lists_what_is_appended() {
    let log = log_with_bytes(
        "const added = next(source.sourceBuffers, 'addsourcebuffer');\
         const buffer = source.addSourceBuffer(type);\
         await added;\
         log.push(MediaSource.isTypeSupported(type), source.sourceBuffers.length,\
                  source.activeSourceBuffers.length, buffer.buffered.length);\
         const events = [];\
         for (const name of ['updatestart', 'update', 'updateend', 'error', 'abort'])\
           buffer.addEventListener(name, () => events.push(name));\
         let end = done(buffer);\
         buffer.appendBuffer(bytes);\
         log.push(buffer.updating, thrown(() => buffer.appendBuffer(bytes)),\
                  thrown(() => source.endOfStream()), thrown(() => { source.duration = 5; }));\
         await end;\
         log.push(events.join(','), buffer.updating, source.activeSourceBuffers.length,\
                  buffer.buffered.start(0), buffer.buffered.end(0) > 0.8,\
                  audio.buffered.end(0) === buffer.buffered.end(0),\
                  source.duration >= buffer.buffered.end(0),\
                  thrown(() => { source.duration = 0.1; }));\
         source.endOfStream();\
         log.push(source.readyState, source.duration === buffer.buffered.end(0),\
                  thrown(() => buffer.abort()));\
         end = done(buffer);\
         buffer.remove(0, Infinity);\
         log.push(source.readyState, buffer.updating, thrown(() => buffer.abort()));\
         await end;\
         log.push(buffer.buffered.length, thrown(() => buffer.remove(1, 1)));\
         events.length = 0;\
         end = done(buffer);\
         buffer.appendBuffer(bytes);\
         buffer.abort();\
         await end;\
         log.push(events.join(','), buffer.updating);\
         await new Promise(later => setTimeout(later, 100));\
         log.push(buffer.buffered.length);\
         const removed = next(source.sourceBuffers, 'removesourcebuffer');\
         source.removeSourceBuffer(buffer);\
         await removed;\
         log.push(source.sourceBuffers.length, source.activeSourceBuffers.length,\
                  thrown(() => buffer.buffered), thrown(() => buffer.appendBuffer(bytes)),\
                  thrown(() => source.removeSourceBuffer(buffer)))",
    );
    assert_eq!(
        log,
        "true 1 0 0 \
         true InvalidStateError InvalidStateError InvalidStateError \
         updatestart,update,updateend false 1 0 true true true InvalidStateError \
         ended true InvalidStateError \
         open true InvalidStateError \
         0 TypeError \
         updatestart,abort,updateend false \
         0 \
         0 0 InvalidStateError InvalidStateError NotFoundError"
    );
}

#[test]
fn test_bytes_that_are_not_segments_end_the_stream_with_an_error() {
    let log = log_with_bytes(
        "const buffer = source.addSourceBuffer(type);\
         const failed = next(buffer, 'error');\
         const ended = next(source, 'sourceended');\
         const element = next(audio, 'error');\
         buffer.appendBuffer(new Uint8Array(64).fill(1));\
         await failed;\
         await ended;\
         await element;\
         log.push(buffer.updating, audio.error.code,\
                  thrown(() => buffer.appendBuffer(bytes)))",
    );
    assert_eq!(log, "false 4 InvalidStateError");
}

#[test]
fn test_a_source_buffer_and_its_source_are_limited() {
    let log = log_with_bytes(
        "const buffer = source.addSourceBuffer(type);\
         log.push(thrown(() => buffer.appendBuffer(new Uint8Array(12 * 1024 * 1024 + 1))),\
                  buffer.updating);\
         for (let i = 0; i < 3; i++) source.addSourceBuffer(type);\
         log.push(thrown(() => source.addSourceBuffer(type)));\
         const closed = next(source, 'sourceclose');\
         audio.removeAttribute('src');\
         audio.load();\
         await closed;\
         log.push(source.sourceBuffers.length, thrown(() => buffer.buffered))",
    );
    assert_eq!(
        log,
        "QuotaExceededError false QuotaExceededError 0 InvalidStateError"
    );
}

#[test]
fn test_the_timestamp_offset_stays_while_a_segment_has_not_ended() {
    // The first 4000 bytes end inside the only cluster of the file.
    let log = log_with_bytes(
        "const buffer = source.addSourceBuffer(type);\
         const end = done(buffer);\
         buffer.appendBuffer(bytes.subarray(0, 4000));\
         await end;\
         log.push(thrown(() => { buffer.timestampOffset = 1; }), buffer.timestampOffset);\
         buffer.abort();\
         buffer.timestampOffset = 1;\
         log.push(buffer.timestampOffset)",
    );
    assert_eq!(log, "InvalidStateError 0 1");
}

/// A second of sound goes from `appendBuffer` to the player, which plays to its end. Only the
/// backend that is written in Rust takes frames. The file holds sound only: a buffer of sound
/// takes no pictures.
#[cfg(feature = "media-rust")]
#[test]
fn test_appended_sound_plays_to_its_end() {
    let bytes = include_bytes!("../../../tests/wpt/tests/media-source/webm/test-a-1s.webm");
    let bytes: Vec<String> = bytes.iter().map(u8::to_string).collect();
    let log = log_of(&format!(
        "const source = new MediaSource();\
         const audio = new Audio();\
         audio.src = URL.createObjectURL(source);\
         await next(source, 'sourceopen');\
         const buffer = source.addSourceBuffer('audio/webm; codecs=\\\"opus\\\"');\
         const known = next(audio, 'loadedmetadata');\
         const playable = next(audio, 'canplay');\
         buffer.appendBuffer(new Uint8Array([{}]));\
         await next(buffer, 'updateend');\
         await known;\
         await playable;\
         source.endOfStream();\
         const ended = next(audio, 'ended');\
         await audio.play();\
         await ended;\
         log.push(audio.currentTime > 0.5, audio.currentTime === audio.duration)",
        bytes.join(",")
    ));
    assert_eq!(log, "true true");
}

/// A duration that no player can hold, named by the page or by the file, stays the element's.
#[cfg(feature = "media-rust")]
#[test]
fn test_a_huge_duration_stays_and_harms_nothing() {
    let bytes = include_bytes!("../../../tests/wpt/tests/media-source/webm/test-a-1s.webm");
    let bytes: Vec<String> = bytes.iter().map(u8::to_string).collect();
    let log = log_of(&format!(
        "const bytes = new Uint8Array([{}]);\
         const load = async (bytes, duration) => {{\
           const source = new MediaSource();\
           const audio = new Audio();\
           audio.src = URL.createObjectURL(source);\
           await next(source, 'sourceopen');\
           if (duration) source.duration = duration;\
           const buffer = source.addSourceBuffer('audio/webm; codecs=\\\"opus\\\"');\
           const known = next(audio, 'loadedmetadata');\
           buffer.appendBuffer(bytes);\
           await known;\
           log.push(audio.duration > 1e19, audio.duration === source.duration);\
         }};\
         await load(bytes, 1e300);\
         const long = bytes.slice();\
         const at = long.findIndex((byte, i) => byte === 0x44 && long[i + 1] === 0x89);\
         const view = new DataView(long.buffer);\
         if (long[at + 2] === 0x88) view.setFloat64(at + 3, 1e300);\
         else view.setFloat32(at + 3, 1e38);\
         await load(long)",
        bytes.join(",")
    ));
    assert_eq!(log, "true true true true");
}
