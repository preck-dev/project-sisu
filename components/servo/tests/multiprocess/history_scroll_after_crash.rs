// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! After a crash, each entry of the lost page has its own scroll place and scroll restoration
//! mode, also after a reload, which renames the entries (issue #2833).

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{JSValue, WebView, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, evaluate_javascript};
use crate::multiprocess::lost_pages::Delegate;
use crate::{
    CONTENT_PROCESS_LIST_VARIABLE, FIRST_PAGE_LIMIT, comes_true, content_processes, kill,
    spin_for_at_most,
};

tests![
    test_back_after_a_reload_and_a_crash_has_the_first_entrys_own_place,
    test_back_after_a_reload_and_a_crash_has_the_first_entrys_own_mode,
    test_back_after_a_crash_without_a_reload_has_the_first_entrys_own_place,
    test_back_after_a_cut_a_reload_and_a_crash_has_the_first_entrys_own_place,
    test_back_after_a_cut_and_a_crash_without_a_reload_has_the_first_entrys_own_place,
];

/// A long page that notes the mode that it has when its first script runs.
const PAGE: &str = "<!DOCTYPE html><title>long</title><body style='margin: 0; height: 8000px'>\
     <script>window.atStart = history.scrollRestoration;</script>\
     <div id='r' style='position: absolute; top: 2000px'>place</div>";

/// The first entry is left at 100 by a link within the page, and the second is at 700, with
/// `mode_of_second`. Then the page's process is lost, Reload is pressed on the crash page, and
/// Back leads to the first entry, which must be at 100 and `auto`.
///
/// With `cut_second`, the tab first goes Back to the first entry and on to another page, which
/// cuts the second. Only the history holds the first page when the process is lost.
fn back_after_a_crash(reload_first: bool, mode_of_second: &str, cut_second: bool) {
    let list = PathBuf::from(
        std::env::var(CONTENT_PROCESS_LIST_VARIABLE)
            .expect("The test program should have been started with a list of processes"),
    );
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        opts.hard_fail = false;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    servo_test.set_deadline(FIRST_PAGE_LIMIT + Duration::from_secs(4));
    let (_server, url) = make_server(
        |_: HyperRequest<Incoming>, response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            response.headers_mut().insert(
                CONTENT_TYPE,
                HeaderValue::from_static("text/html; charset=utf-8"),
            );
            *response.body_mut() = make_body(PAGE.as_bytes().to_vec());
        },
    );
    let delegate = Rc::new(Delegate::default());
    let tab = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url.url().into_url())
        .build();
    let loaded = "!window.before && document.title === 'long' && \
                  document.readyState === 'complete'";
    assert!(comes_true(&servo_test, &tab, loaded));

    run(
        &servo_test,
        &tab,
        &format!(
            "scrollTo(0, 100); location.hash = 'r'; scrollTo(0, 700); \
             history.scrollRestoration = '{mode_of_second}'"
        ),
    );
    if reload_first {
        run(&servo_test, &tab, "window.before = true");
        tab.reload();
        assert!(comes_true(&servo_test, &tab, loaded));
    }

    if cut_second {
        tab.go_back(1);
        assert!(comes_true(
            &servo_test,
            &tab,
            "location.hash === '' && scrollY === 100"
        ));
        // Let the traversal end in the engine too before the next load.
        spin_for_at_most(&servo_test, Duration::from_millis(300), || true);
        let mut other = url.url().into_url();
        other.set_path("/other");
        tab.load(other);
        assert!(comes_true(
            &servo_test,
            &tab,
            "location.pathname === '/other' && document.readyState === 'complete'"
        ));
    }

    kill(
        *content_processes(&list)
            .last()
            .expect("The tab should have a content process"),
    );
    assert!(
        !spin_for_at_most(&servo_test, Duration::from_secs(10), || {
            delegate.crashes.get() == 0
        }),
        "no crash"
    );
    assert!(comes_true(
        &servo_test,
        &tab,
        "!!document.body?.textContent.includes('Servo crashed!')"
    ));
    tab.reload();
    assert!(comes_true(&servo_test, &tab, loaded));

    tab.go_back(1);
    let first = format!(
        "location.pathname === '/' && location.hash === '' && ({loaded}) && scrollY === 100"
    );
    if !comes_true(&servo_test, &tab, &first) {
        let found = run(&servo_test, &tab, "`${location.href} ${scrollY}`");
        panic!("wanted the first entry at 100, got {found:?}");
    }
    assert_eq!(
        run(
            &servo_test,
            &tab,
            "`${window.atStart} ${history.scrollRestoration}`"
        ),
        JSValue::String("auto auto".into())
    );
}

fn run(servo_test: &ServoTest, tab: &WebView, script: &str) -> JSValue {
    evaluate_javascript(servo_test, tab.clone(), script).expect(script)
}

fn test_back_after_a_reload_and_a_crash_has_the_first_entrys_own_place() {
    back_after_a_crash(true, "auto", false);
}

fn test_back_after_a_reload_and_a_crash_has_the_first_entrys_own_mode() {
    back_after_a_crash(true, "manual", false);
}

fn test_back_after_a_crash_without_a_reload_has_the_first_entrys_own_place() {
    back_after_a_crash(false, "auto", false);
}

fn test_back_after_a_cut_a_reload_and_a_crash_has_the_first_entrys_own_place() {
    back_after_a_crash(true, "manual", true);
}

fn test_back_after_a_cut_and_a_crash_without_a_reload_has_the_first_entrys_own_place() {
    back_after_a_crash(false, "manual", true);
}
