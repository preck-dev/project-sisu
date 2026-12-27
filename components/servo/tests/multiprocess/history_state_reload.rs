// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A reload keeps the `history.state` of the entry shown, also after a crash, and a page that was
//! let go is loaded for the entry one arrives at (issue #1674).

use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use preck_broker::trail;
use servo::{JSValue, LoadStatus, WebView, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, evaluate_javascript};
use crate::multiprocess::lost_pages::Tab;
use crate::{content_processes, kill, spin_for_at_most};

tests![
    test_a_let_go_page_passed_over_is_loaded_for_the_entry_in_one_process,
    test_a_let_go_page_passed_over_is_loaded_for_the_entry_in_several_processes,
    test_a_reload_keeps_the_history_state_in_one_process,
    test_a_reload_keeps_the_history_state_in_several_processes,
    test_a_reload_of_a_frame_of_another_site_keeps_the_history_state,
    test_a_reload_of_the_crash_page_keeps_the_history_state,
    test_a_reload_just_after_a_crash_keeps_the_history_state,
    test_a_crash_keeps_the_only_state_of_a_page_with_a_frame,
];

/// Every page notes the state that it has when its first script runs. A frame of `localhost` also
/// tells the page around it, and stores a state and reloads itself when that page asks.
const PAGE: &str = "<!DOCTYPE html><script>
window.atLoad = String(history.state);
if (parent !== self && location.hostname === 'localhost') {
    onmessage = () => { history.replaceState('framed', ''); location.reload(); };
    parent.postMessage(atLoad, '*');
}
</script><body>";

/// Run `script` until it gives `wanted`, and fail if it does not.
fn wait_for(servo_test: &ServoTest, webview: &WebView, script: &str, wanted: &str) {
    let wanted = Ok(JSValue::String(wanted.to_owned()));
    let mut last = evaluate_javascript(servo_test, webview.clone(), script);
    for _ in 0..1000 {
        if last == wanted {
            return;
        }
        spin_for_at_most(servo_test, Duration::from_millis(10), || true);
        last = evaluate_javascript(servo_test, webview.clone(), script);
    }
    panic!("{script}: wanted {wanted:?}, got {last:?}");
}

/// Run `steps` on a tab that shows `/before` of `127.0.0.1`, with `localhost` as another site.
fn with_tab(
    multiprocess: bool,
    history_length: i64,
    steps: impl Fn(&ServoTest, &WebView, &dyn Fn(&str, &str)),
) {
    // The first process refuses a page that names a state it did not set, and only this shows it.
    trail::keep();
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.session_history_max_length = history_length;
        builder.opts(opts).preferences(preferences)
    });
    let (_server, url) = make_server(
        |_: HyperRequest<Incoming>, response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(PAGE.as_bytes().to_vec());
        },
    );
    let mut before = url.url().into_url().join("before").unwrap();
    before.set_host(Some("127.0.0.1")).unwrap();
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(before)
        .build();
    spin_for_at_most(&servo_test, Duration::from_secs(15), || {
        webview.load_status() != LoadStatus::Complete
    });
    // Runs a script, then waits until the path and the state are as named.
    let go = |script: &str, wanted: &str| {
        evaluate_javascript(&servo_test, webview.clone(), format!("{script}; null"))
            .expect("the script runs");
        wait_for(
            &servo_test,
            &webview,
            "window.atLoad === undefined ? 'loading' : \
             location.pathname + ' ' + history.state",
            wanted,
        );
    };
    steps(&servo_test, &webview, &go);
    assert_eq!(trail::refusals(), Vec::<String>::new());
}

fn passed_over(multiprocess: bool) {
    with_tab(multiprocess, 0, |servo_test, webview, go| {
        let at_load = |wanted| wait_for(servo_test, webview, "window.atLoad", wanted);
        go(
            "location.href = 'http://localhost:' + location.port + '/one'",
            "/one null",
        );
        go("history.replaceState('1', '')", "/one 1");
        go("history.pushState('2', '', '/two')", "/two 2");
        go("history.pushState('3', '', '/three')", "/three 3");
        go(
            "location.href = 'http://127.0.0.1:' + location.port + '/after'",
            "/after null",
        );

        // Past all entries of the page that was let go on `/three`, then onto its first one.
        go("history.go(-4)", "/before null");
        go("history.forward()", "/one 1");
        at_load("1");

        // The same from the other side: it is let go on `/one`, and arrived at on `/three`.
        go("history.back()", "/before null");
        go("history.go(4)", "/after null");
        go("history.back()", "/three 3");
        at_load("3");

        // And onto an entry between the two.
        go("history.go(1)", "/after null");
        go("history.go(-4)", "/before null");
        go("history.go(2)", "/two 2");
        at_load("2");
    });
}

fn test_a_let_go_page_passed_over_is_loaded_for_the_entry_in_one_process() {
    passed_over(false);
}

fn test_a_let_go_page_passed_over_is_loaded_for_the_entry_in_several_processes() {
    passed_over(true);
}

fn reloads(multiprocess: bool) {
    with_tab(multiprocess, 20, |servo_test, webview, go| {
        let reloaded = |wanted: &str| {
            wait_for(
                servo_test,
                webview,
                "String(window.old) + ' ' + window.atLoad + ' ' + history.state",
                &format!("undefined {wanted} {wanted}"),
            )
        };
        // The one entry of its page: no other names the state.
        go("history.replaceState('only', '')", "/before only");
        go("window.old = 1; location.reload()", "/before only");
        reloaded("only");
        // The reloaded page is told it again when it is gone back to.
        go(
            "history.pushState('second', '', '/second')",
            "/second second",
        );
        go("history.back()", "/before only");
        go("history.forward()", "/second second");

        // By the page, twice, and by the embedder.
        for _ in 0..2 {
            go("window.old = 1; location.reload()", "/second second");
            reloaded("second");
        }
        go("window.old = 1", "/second second");
        webview.reload();
        reloaded("second");
        go("history.back()", "/before only");

        // A frame's page.
        go(
            "const frame = document.createElement('iframe'); frame.src = '/frame'; \
             document.body.append(frame)",
            "/before only",
        );
        let frame = |script: &str, wanted: &str| {
            wait_for(
                servo_test,
                webview,
                &format!("(() => {{ const w = frames[0]; {script} }})()"),
                wanted,
            )
        };
        frame("return String(w && w.atLoad)", "null");
        frame(
            "w.history.replaceState('framed', ''); return 'done'",
            "done",
        );
        frame("w.old = 1; w.location.reload(); return 'done'", "done");
        frame(
            "return String(w.old) + ' ' + w.atLoad + ' ' + w.history.state",
            "undefined framed framed",
        );
    });
}

fn test_a_reload_keeps_the_history_state_in_one_process() {
    reloads(false);
}

fn test_a_reload_keeps_the_history_state_in_several_processes() {
    reloads(true);
}

/// The page around the frame cannot reload it: the frame asks for itself, from another process.
fn test_a_reload_of_a_frame_of_another_site_keeps_the_history_state() {
    with_tab(true, 20, |servo_test, webview, go| {
        go(
            "window.said = []; onmessage = event => said.push(event.data); \
             const frame = document.createElement('iframe'); \
             frame.src = 'http://localhost:' + location.port + '/frame'; \
             document.body.append(frame)",
            "/before null",
        );
        wait_for(servo_test, webview, "String(said)", "null");
        evaluate_javascript(
            servo_test,
            webview.clone(),
            "frames[0].postMessage('reload', '*'); null",
        )
        .expect("the script runs");
        wait_for(servo_test, webview, "String(said)", "null,framed");
    });
}

/// Only a tab in several processes can lose a page and go on.
fn crash(reload_at_once: bool, with_frame: bool) {
    let tab = Tab::open();
    // With a frame, no entry names the state: only the page that shows it does.
    let store = if with_frame {
        "replaceState"
    } else {
        "pushState"
    };
    tab.run(&format!("history.{store}('second', '', '/second'); null"));
    tab.comes_true("history.state === 'second'");
    tab.delegate.reload_on_crash.set(reload_at_once);
    // The second round loses a page that was itself loaded after a crash.
    for round in 1..=2 {
        tab.run("window.old = true; null");
        if with_frame {
            tab.run(
                "const frame = document.createElement('iframe'); \
                 frame.onload = () => window.framed = true; frame.src = '/frame'; \
                 document.body.append(frame); null",
            );
            tab.comes_true("window.framed === true");
        }
        kill(
            *content_processes(&tab.list)
                .last()
                .expect("The tab should have a content process"),
        );
        tab.until("the crash", || tab.delegate.crashes.get() == round);
        if !reload_at_once {
            tab.shows_the_crash_page();
            tab.webview.reload();
        }
        tab.comes_true(
            "window.old === undefined && location.pathname === '/second' && \
             document.title === '/second' && history.state === 'second'",
        );
    }
}

fn test_a_reload_of_the_crash_page_keeps_the_history_state() {
    crash(false, false);
}

fn test_a_reload_just_after_a_crash_keeps_the_history_state() {
    crash(true, false);
}

/// Closing the frames of the lost page drops what nothing leads to, which the state is not.
fn test_a_crash_keeps_the_only_state_of_a_page_with_a_frame() {
    crash(false, true);
}
