// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Check 50 and the service worker of a closed page (issue #1305), with service workers on. The
//! preference is one for the whole program, so these tests are apart from `rules.rs`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use embedder_traits::{
    ConsoleLogLevel, EmbedderMsg, MediaSessionEvent, MediaSessionPlaybackState, PermissionFeature,
    PermissionSource,
};
use euclid::default::Size2D;
use fonts_traits::SystemFontServiceMessage;
use net_traits::CoreResourceMsg;
use paint_api::PaintMessage;
use preck_broker::{
    ProcessRecord, RELEASED_GRACE, constellation, embedder, fonts, paint, resource, webgl,
};
use servo_base::generic_channel::{GenericCallback, channel};
use servo_base::id::{
    PainterId, PipelineId, PipelineNamespace, PipelineNamespaceId, TEST_WEBVIEW_ID, WebViewId,
};
use servo_canvas_traits::webgl::{GLContextAttributes, WebGLMsg, WebGLVersion};
use servo_constellation_traits::{DOMMessage, ScriptToConstellationMessage};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use webrender_api::IdNamespace;

#[path = "support/never_ends.rs"]
mod never_ends;
#[path = "support/register.rs"]
mod register;
use register::register_a_service_worker;

const OWN_ORIGIN: &str = "http://www.own.example";
const OTHER_ORIGIN: &str = "http://www.other.example";

fn url(text: &str) -> ServoUrl {
    ServoUrl::parse(text).expect("an address")
}

fn own() -> ServoUrl {
    url("http://www.own.example/page.html")
}

fn switch_service_workers_on() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let mut preferences = servo_config::prefs::get().clone();
        preferences.dom_serviceworker_enabled = true;
        servo_config::prefs::set(preferences);
    });
}

/// Page numbers of the namespace 9, which this installs for the thread of the test.
fn pipeline(index: u32) -> PipelineId {
    PipelineId {
        namespace_id: PipelineNamespaceId(9),
        index: servo_base::id::Index::new(index).expect("an index"),
    }
}

fn window(number: u32) -> WebViewId {
    WebViewId::new(PainterId::from(IdNamespace(number)))
}

fn long_ago() -> Instant {
    Instant::now() - RELEASED_GRACE - Duration::from_secs(1)
}

fn ask_a_permission(
    record: &Arc<ProcessRecord>,
    webview: WebViewId,
    origin: &str,
    iframe: bool,
    pipeline: PipelineId,
) {
    let (callback, _answer) = GenericCallback::new_blocking().expect("a callback");
    let source = PermissionSource {
        origin: origin.to_owned(),
        is_frame: iframe,
        pipeline_id: pipeline,
    };
    let message =
        EmbedderMsg::RequestPermission(webview, PermissionFeature::Notifications, source, callback);
    assert!(embedder::rule(record, message).is_none());
}

/// Whether refusing `ask` often enough ends the process.
fn ends(record: &ProcessRecord, ask: impl Fn()) -> bool {
    for _ in 0..preck_broker::MOST_REFUSALS_IN_WINDOW {
        ask();
    }
    record.why_to_end(Duration::from_secs(60)).is_some()
}

/// What a service worker says for `pipeline` of `webview` on the channel `on`, which is refused.
fn say_as_the_worker(
    record: &Arc<ProcessRecord>,
    on: &str,
    webview: WebViewId,
    iframe: bool,
    pipeline: PipelineId,
) {
    let painter = PainterId::from(webview);
    match on {
        "constellation" => {
            let message = (
                webview,
                pipeline,
                ScriptToConstellationMessage::ActivateDocument,
            );
            assert!(constellation::rule(record, message).is_none());
        },
        "console" => {
            let message = EmbedderMsg::ShowConsoleApiMessage(
                Some(webview),
                ConsoleLogLevel::Log,
                "from the worker".to_owned(),
            );
            assert!(embedder::rule(record, message).is_none());
        },
        "permission" => ask_a_permission(record, webview, OWN_ORIGIN, iframe, pipeline),
        // A `fetch` with `keepalive`.
        "network" => {
            let (reply, _answer) = channel().expect("a channel");
            let message = CoreResourceMsg::TotalSizeOfInFlightKeepAliveRecords(pipeline, reply);
            assert!(resource::rule(record, message).is_none());
        },
        "webgl" => {
            let (reply, _answer) = channel().expect("a channel");
            let attributes = GLContextAttributes {
                alpha: true,
                depth: true,
                stencil: false,
                antialias: false,
                premultiplied_alpha: true,
                preserve_drawing_buffer: false,
            };
            let message = WebGLMsg::CreateContext(
                webview,
                WebGLVersion::WebGL2,
                Size2D::new(1, 1),
                attributes,
                reply,
            );
            assert!(webgl::rule(record, message).is_none());
        },
        "fonts" => {
            let message = SystemFontServiceMessage::PrefetchFontKeys(painter);
            assert!(fonts::rule(record, message).is_none());
        },
        "painting" => {
            let message = PaintMessage::RemoveFonts(painter, Vec::new(), Vec::new());
            assert!(paint::rule(record, message).is_none());
        },
        _ => unreachable!("no channel {on}"),
    }
}

/// What plays in the tab, said for `page` of `webview`.
fn say_what_plays(record: &Arc<ProcessRecord>, webview: WebViewId, page: PipelineId) {
    let message = ScriptToConstellationMessage::MediaSessionEvent(
        page,
        MediaSessionEvent::PlaybackStateChange(MediaSessionPlaybackState::Playing),
    );
    assert!(constellation::rule(record, (webview, page, message)).is_none());
}

/// Check 50: a service worker keeps the channels of the page that registered it, and speaks in
/// its name after the page has closed. That is refused, and does not end the page's process.
/// The page is one that the constellation numbered, or the page of an iframe, whose number is
/// in the process's own namespace.
#[test]
fn check_50_a_service_worker_of_a_closed_page_does_not_end_its_process() {
    switch_service_workers_on();
    PipelineNamespace::install(PipelineNamespaceId(9));
    let webview = window(3);
    let (page, stays, never_held) = (pipeline(20), pipeline(21), pipeline(22));
    let process = |registers: bool, iframe: bool, stays_in: WebViewId| {
        let record = ProcessRecord::quiet("test");
        if iframe {
            record.set_own_namespace(page.namespace_id);
        }
        record.hold_url(&own());
        record.hold_pipeline(page, webview, &own());
        record.hold_pipeline(stays, stays_in, &own());
        // In the tab of the closed page, the other page is one that was left: in the history.
        if stays_in == webview {
            record.leave_tab_at(
                stays,
                Instant::now() - RELEASED_GRACE - Duration::from_secs(1),
            );
        }
        if registers {
            register_a_service_worker(&record, webview, page);
        }
        record.release_pipeline_at(
            page,
            Instant::now() - RELEASED_GRACE - Duration::from_secs(1),
        );
        record
    };
    let say = |record: &Arc<ProcessRecord>, on: &str, iframe, pipeline| {
        say_as_the_worker(record, on, webview, iframe, pipeline)
    };
    let ends = |record: &Arc<ProcessRecord>, on, iframe, pipeline| {
        ends(record, || say(record, on, iframe, pipeline))
    };
    let check = |on, iframe, stays_in| {
        let record = process(true, iframe, stays_in);
        never_ends::never_ends(&record, || say(&record, on, iframe, page));
        let record = process(false, iframe, stays_in);
        // The constellation's gate and that of a permission count no refusal for a closed page,
        // whatever registered (#1281, #1366, #1425). An iframe's number is the process's own,
        // so while the window has a page of the process, it passes for that window, and what
        // is refused is that the window does not show it.
        if (on == "constellation" || on == "permission") && !(iframe && stays_in == webview) {
            never_ends::never_ends(&record, || say(&record, on, iframe, page));
        } else {
            assert!(
                ends(&record, on, iframe, page),
                "channel {on}, iframe {iframe}"
            );
        }
    };

    // The tab of the page has gone with it.
    for iframe in [false, true] {
        for on in [
            "constellation",
            "console",
            "permission",
            "webgl",
            "fonts",
            "painting",
        ] {
            check(on, iframe, TEST_WEBVIEW_ID);
        }
    }
    // The number of an iframe's page is the process's own, so this question of the network
    // passes for it.
    check("network", false, TEST_WEBVIEW_ID);
    // The process still has another page in the tab.
    check("permission", false, webview);
    // And it shows none of them now, when an iframe that has closed asks.
    check("permission", true, webview);

    // A page that the process never held is not a service worker's page.
    for (on, iframe) in [
        ("constellation", false),
        ("constellation", true),
        ("permission", false),
        ("network", false),
    ] {
        let record = process(true, iframe, TEST_WEBVIEW_ID);
        assert!(ends(&record, on, iframe, never_held), "channel {on}");
    }
}

/// Check 50: only the page that registered is excused, and its window, not the other pages and
/// windows that the process has closed.
///
/// The gates of the constellation and of a permission count no refusal for a closed page,
/// whatever registered (#1281, #1366, #1425). For them the two are iframes' pages, and each
/// window keeps a page that was left: the number of a closed iframe then passes, and what is
/// refused is that the window does not show it (check 44).
#[test]
fn check_50_a_service_worker_excuses_only_the_page_that_registered_it() {
    switch_service_workers_on();
    PipelineNamespace::install(PipelineNamespaceId(9));
    let (window_a, window_b) = (window(3), window(4));
    let (a, b) = (pipeline(20), pipeline(21));
    let process = |iframes: bool| {
        let record = ProcessRecord::quiet("test");
        if iframes {
            record.set_own_namespace(a.namespace_id);
        }
        record.hold_url(&own());
        record.hold_pipeline(a, window_a, &own());
        record.hold_pipeline(b, window_b, &own());
        if iframes {
            for (left, webview) in [(pipeline(22), window_a), (pipeline(23), window_b)] {
                record.hold_pipeline(left, webview, &own());
                record.leave_tab_at(left, long_ago());
            }
        }
        register_a_service_worker(&record, window_a, a);
        record.release_pipeline_at(a, long_ago());
        record.release_pipeline_at(b, long_ago());
        record
    };
    for on in [
        "constellation",
        "console",
        "permission",
        "network",
        "webgl",
        "fonts",
        "painting",
    ] {
        let iframes = on == "constellation" || on == "permission";
        let say = |record: &Arc<ProcessRecord>, webview, page| {
            if on == "constellation" {
                say_what_plays(record, webview, page);
            } else {
                say_as_the_worker(record, on, webview, false, page);
            }
        };
        let record = process(iframes);
        never_ends::never_ends(&record, || say(&record, window_a, a));
        let record = process(iframes);
        assert!(ends(&record, || say(&record, window_b, b)), "channel {on}");
    }
}

/// Check 50: a permission that is asked for a closed page is excused only in the window of that
/// page, and for a site that the process holds.
#[test]
fn check_50_a_service_worker_excuses_no_other_window_or_site() {
    switch_service_workers_on();
    PipelineNamespace::install(PipelineNamespaceId(9));
    let (window_a, window_b) = (window(3), window(4));
    let a = pipeline(20);
    // The page is an iframe's, and each window keeps a page that was left. In a window with no
    // page of the process the gate refuses before it looks at the site, and does not count
    // that if the page that has gone was in it (#1366, #1425, #1489).
    let process = || {
        let record = ProcessRecord::quiet("test");
        record.set_own_namespace(a.namespace_id);
        record.hold_url(&own());
        record.hold_pipeline(a, window_a, &own());
        for (left, webview) in [(pipeline(22), window_a), (pipeline(23), window_b)] {
            record.hold_pipeline(left, webview, &own());
            record.leave_tab_at(left, long_ago());
        }
        register_a_service_worker(&record, window_a, a);
        record.release_pipeline_at(a, long_ago());
        record
    };
    for (webview, origin) in [(window_b, OWN_ORIGIN), (window_a, OTHER_ORIGIN)] {
        let record = process();
        let ask = || ask_a_permission(&record, webview, origin, false, a);
        assert!(ends(&record, ask), "{webview:?}, {origin}");
    }
}

/// Check 50: for a closed iframe, whose number is the process's own, what the message holds is
/// still looked at, and a refusal for that counts. That the page is not shown does not.
#[test]
fn check_50_a_service_worker_excuses_the_page_and_not_what_it_sends() {
    switch_service_workers_on();
    PipelineNamespace::install(PipelineNamespaceId(9));
    let webview = window(3);
    let (iframe, stays) = (pipeline(20), pipeline(21));
    let process = || {
        let record = ProcessRecord::quiet("test");
        record.set_own_namespace(iframe.namespace_id);
        record.hold_url(&own());
        record.hold_pipeline(iframe, webview, &own());
        record.hold_pipeline(stays, webview, &own());
        // The other page is in the history, so the window shows no page of the process.
        record.leave_tab_at(stays, long_ago());
        register_a_service_worker(&record, webview, iframe);
        record.release_pipeline_at(iframe, long_ago());
        record
    };

    let record = process();
    never_ends::never_ends(&record, || say_what_plays(&record, webview, iframe));

    let record = process();
    let other = url("http://www.other.example/");
    let forward = || {
        let message = ScriptToConstellationMessage::ForwardDOMMessage(
            DOMMessage {
                origin: other.origin(),
                pipeline_id: iframe,
                data: Default::default(),
            },
            other.clone(),
        );
        assert!(constellation::rule(&record, (webview, iframe, message)).is_none());
    };
    assert!(ends(&record, forward));
}
