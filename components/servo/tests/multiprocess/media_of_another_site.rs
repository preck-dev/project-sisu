// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Sound of another site that is known only by its first bytes: FLAC, and MP3 without an ID3
//! tag (issue #2815).

#![cfg(all(target_os = "linux", feature = "media-gstreamer"))]

use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::WebViewBuilder;
use servo_config::opts;

use crate::common::{ServoTest, WebViewDelegateImpl};
use crate::wait_for_title_within;

tests![
    test_media_in_a_content_process_plays_sound_of_another_site_in_one_process,
    test_media_in_a_content_process_plays_sound_of_another_site,
];

fn sound_of_another_site_plays(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        builder.opts(opts)
    });
    let read = |file: &str| {
        std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/wpt/tests")
                .join(file),
        )
        .expect("The sound should be read")
    };
    let mp3 = read("media/sound_5.mp3");
    let flac = read("webcodecs/sfx.flac");
    // Another port is another origin.
    let (sounds, sounds_url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let (kind, body) = match request.uri().path() {
                "/sound.mp3" => ("audio/mpeg", mp3.clone()),
                _ => ("audio/flac", flac.clone()),
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(kind));
            *response.body_mut() = make_body(body);
        },
    );
    let page = format!(
        r#"<!doctype html><title>loading</title><script>
        const play = name => new Promise((resolve, reject) => {{
            const audio = new Audio();
            audio.onended = resolve;
            audio.onerror = () => reject(`${{name}}: error ${{audio.error.code}}`);
            audio.src = new URL(name, "{}").href;
            audio.play().catch(error => reject(`${{name}}: ${{error}}`));
        }});
        Promise.all([play("sound.mp3"), play("sound.flac")])
            .then(() => document.title = "played", error => document.title = error);
        </script>"#,
        sounds_url.url()
    );
    let (server, url) = make_server(
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(page.clone().into_bytes());
        },
    );

    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.url().into_url())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .build();
    let played = wait_for_title_within(&servo_test, &webview, "played", Duration::from_secs(45));
    let title = webview.page_title();
    let _ = server.close();
    let _ = sounds.close();
    assert!(played, "title: {title:?}");
}

fn test_media_in_a_content_process_plays_sound_of_another_site_in_one_process() {
    sound_of_another_site_plays(false);
}

fn test_media_in_a_content_process_plays_sound_of_another_site() {
    sound_of_another_site_plays(true);
}
