/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The interfaces of Media Source Extensions (issue #2699): behind their preference, and
//! with no claim to play anything yet.
use std::rc::Rc;

use servo::{JSValue, WebView, WebViewBuilder};
use servo_config::prefs::Preferences;
use url::Url;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};

fn answer(enabled: bool, script: &str) -> String {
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
