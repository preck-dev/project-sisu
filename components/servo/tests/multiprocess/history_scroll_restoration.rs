// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Back and Forward between entries of one document put the page where the person was on the
//! entry arrived at (issue #2656).

use std::rc::Rc;
use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{InputEvent, JSValue, WebView, WebViewBuilder, WheelDelta, WheelEvent, WheelMode};
use servo_config::opts;
use url::Url;
use webrender_api::units::DevicePoint;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};
use crate::{FIRST_PAGE_LIMIT, comes_true, spin_for_at_most, wait_for_title};

tests![
    test_back_and_forward_over_a_fragment_restore_the_scroll_position,
    test_back_and_forward_over_pushed_states_restore_the_scroll_position,
    test_a_page_that_restores_its_own_scroll_position_is_left_alone,
    test_a_page_loaded_again_restores_the_scroll_positions_of_its_entries,
    test_the_scroll_positions_of_entries_outlive_a_reload,
    test_the_scroll_restoration_modes_of_entries_outlive_a_reload,
    test_the_scroll_positions_of_entries_outlive_a_left_page,
    test_a_left_page_loaded_at_an_earlier_entry_is_put_where_that_one_was,
    test_a_left_page_without_its_other_entries_keeps_its_own_place,
    test_a_left_page_without_a_reload_keeps_its_own_place,
    test_a_left_page_without_its_other_entries_keeps_its_own_mode,
    test_a_reloaded_live_page_without_its_other_entries_keeps_its_own_mode,
    test_a_frame_loaded_again_is_not_put_where_it_was_before_it_was_left,
];

/// Three entries of one page, left at 100, 700 and 900: the second one by a link within the
/// page, the third by `pushState`.
const THREE_ENTRIES: &str = "scrollTo(0, 100); location.hash = 'r'; scrollTo(0, 700); \
     history.pushState(2, '', '?two'); scrollTo(0, 900)";

/// Reloads the tab, and waits for the new document.
fn reload(servo_test: &ServoTest, tab: &WebView) {
    run(servo_test, tab, "window.before = true");
    tab.reload();
    assert!(comes_true(
        servo_test,
        tab,
        "!window.before && document.readyState === 'complete'"
    ));
}

/// Leaves for two other pages, so that the one shown is not kept.
fn leave(servo_test: &ServoTest, tab: &WebView, url: &Url) {
    for path in ["/second", "/third"] {
        let mut next = url.clone();
        next.set_path(path);
        tab.load(next);
        assert!(wait_for_title(servo_test, tab, &path[1..]));
    }
}

fn test_the_scroll_positions_of_entries_outlive_a_reload() {
    with_page("/plain", |servo_test, tab, _| {
        run(servo_test, tab, THREE_ENTRIES);
        reload(servo_test, tab);
        tab.go_back(1);
        wait_for_place(servo_test, tab, "#r", 700.);
        tab.go_back(1);
        wait_for_place(servo_test, tab, "", 100.);

        // A second document after the first, made for another entry than that one was.
        reload(servo_test, tab);
        run(servo_test, tab, "scrollTo(0, 300)");
        tab.go_forward(1);
        wait_for_place(servo_test, tab, "#r", 700.);
        tab.go_back(1);
        wait_for_place(servo_test, tab, "", 300.);
    });
}

fn test_the_scroll_restoration_modes_of_entries_outlive_a_reload() {
    with_page("/reads", |servo_test, tab, _| {
        // Set just before a reload, with no other step of the history in between.
        run(servo_test, tab, "history.scrollRestoration = 'manual'");
        reload(servo_test, tab);
        assert_eq!(
            run(servo_test, tab, "window.atStart"),
            JSValue::String("manual".into())
        );
        run(servo_test, tab, "history.scrollRestoration = 'auto'");

        // The second entry and the third, which has the mode of the one before, are `manual`.
        run(
            servo_test,
            tab,
            "location.hash = 'r'; history.scrollRestoration = 'manual'; \
             history.pushState(2, '', '?two')",
        );
        reload(servo_test, tab);
        // There for the first script of the new document.
        assert_eq!(
            run(servo_test, tab, "window.atStart"),
            JSValue::String("manual".into())
        );
        run(
            servo_test,
            tab,
            "history.scrollRestoration = 'auto'; scrollTo(0, 50)",
        );
        tab.go_back(1);
        wait_for_place(servo_test, tab, "#r", 50.);
        assert_eq!(
            run(servo_test, tab, "history.scrollRestoration"),
            JSValue::String("manual".into())
        );
        tab.go_back(1);
        assert!(comes_true(
            servo_test,
            tab,
            "location.hash === '' && history.scrollRestoration === 'auto'"
        ));
    });
}

fn test_the_scroll_positions_of_entries_outlive_a_left_page() {
    with_page("/plain", |servo_test, tab, url| {
        run(servo_test, tab, THREE_ENTRIES);
        leave(servo_test, tab, url);
        tab.go_back(2);
        assert!(wait_for_title(servo_test, tab, "plain"));
        assert!(comes_true(
            servo_test,
            tab,
            "history.state === 2 && scrollY === 900"
        ));
        tab.go_back(1);
        wait_for_place(servo_test, tab, "#r", 700.);
        tab.go_back(1);
        wait_for_place(servo_test, tab, "", 100.);
    });
}

fn test_a_left_page_loaded_at_an_earlier_entry_is_put_where_that_one_was() {
    with_page("/plain", |servo_test, tab, url| {
        run(servo_test, tab, THREE_ENTRIES);
        leave(servo_test, tab, url);
        tab.go_back(4);
        assert!(wait_for_title(servo_test, tab, "plain"));
        wait_for_place(servo_test, tab, "", 100.);
        // The entry that the page was left at.
        tab.go_forward(2);
        assert!(comes_true(
            servo_test,
            tab,
            "history.state === 2 && scrollY === 900"
        ));
    });
}

/// Leaves the first of two entries at 300, by a link to another page, which cuts the second
/// one, and comes back to a page that was let go.
fn leave_the_first_entry(servo_test: &ServoTest, tab: &WebView, url: &Url, with_reload: bool) {
    run(
        servo_test,
        tab,
        "scrollTo(0, 100); location.hash = 'r'; scrollTo(0, 700)",
    );
    if with_reload {
        reload(servo_test, tab);
    }
    tab.go_back(1);
    assert!(comes_true(servo_test, tab, "location.hash === ''"));
    spin_for_at_most(servo_test, Duration::from_millis(300), || true);
    run(servo_test, tab, "scrollTo(0, 300)");
    leave(servo_test, tab, url);
    tab.go_back(2);
    assert!(wait_for_title(servo_test, tab, "plain"));
    wait_for_place(servo_test, tab, "", 300.);
}

fn test_a_left_page_without_its_other_entries_keeps_its_own_place() {
    with_page("/plain", |servo_test, tab, url| {
        leave_the_first_entry(servo_test, tab, url, true)
    });
}

fn test_a_left_page_without_a_reload_keeps_its_own_place() {
    with_page("/plain", |servo_test, tab, url| {
        leave_the_first_entry(servo_test, tab, url, false)
    });
}

/// A reload, then back to the first entry, which is `auto`, from a `manual` one.
fn back_to_an_auto_entry_after_a_reload(servo_test: &ServoTest, tab: &WebView) {
    run(
        servo_test,
        tab,
        "location.hash = 'r'; history.scrollRestoration = 'manual'",
    );
    reload(servo_test, tab);
    tab.go_back(1);
    assert!(comes_true(servo_test, tab, "location.hash === ''"));
    run(servo_test, tab, "history.scrollRestoration = 'auto'");
}

fn test_a_left_page_without_its_other_entries_keeps_its_own_mode() {
    with_page("/reads", |servo_test, tab, url| {
        back_to_an_auto_entry_after_a_reload(servo_test, tab);
        leave(servo_test, tab, url);
        tab.go_back(2);
        assert!(wait_for_title(servo_test, tab, "reads"));
        assert_eq!(
            run(servo_test, tab, "window.atStart"),
            JSValue::String("auto".into())
        );
    });
}

fn test_a_reloaded_live_page_without_its_other_entries_keeps_its_own_mode() {
    with_page("/reads", |servo_test, tab, url| {
        back_to_an_auto_entry_after_a_reload(servo_test, tab);
        // The link cuts the second entry. The page is kept, and shown again.
        let mut next = url.clone();
        next.set_path("/second");
        tab.load(next);
        assert!(wait_for_title(servo_test, tab, "second"));
        tab.go_back(1);
        assert!(wait_for_title(servo_test, tab, "reads"));
        reload(servo_test, tab);
        assert_eq!(
            run(servo_test, tab, "window.atStart"),
            JSValue::String("auto".into())
        );
    });
}

fn test_a_frame_loaded_again_is_not_put_where_it_was_before_it_was_left() {
    with_page("/framer", |servo_test, tab, _| {
        let frame_shows = |title: &str| {
            let script = format!(
                "frames[0].document.title === '{title}' && \
                 frames[0].document.readyState === 'complete'"
            );
            assert!(
                comes_true(servo_test, tab, &script),
                "no {title} in the frame"
            );
        };
        frame_shows("plain");
        // The first entry is said to be at 100, and then left at 300, which a frame does
        // not say.
        run(
            servo_test,
            tab,
            "frames[0].scrollTo(0, 100); frames[0].location.hash = 'r'",
        );
        tab.go_back(1);
        assert!(comes_true(
            servo_test,
            tab,
            "frames[0].location.hash === ''"
        ));
        spin_for_at_most(servo_test, Duration::from_millis(300), || true);
        run(servo_test, tab, "frames[0].scrollTo(0, 300)");
        for path in ["second", "third"] {
            run(servo_test, tab, &format!("frames[0].location = '/{path}'"));
            frame_shows(path);
        }
        tab.go_back(2);
        frame_shows("plain");
        spin_for_at_most(servo_test, Duration::from_secs(1), || true);
        assert_eq!(
            run(servo_test, tab, "frames[0].scrollY"),
            JSValue::Number(0.)
        );
    });
}

/// A long page with a place in it, at 2,000 pixels. `/manual` says that it restores its scroll
/// position itself.
fn page(path: &str) -> String {
    let script = match path {
        "/manual" => "<script>history.scrollRestoration = 'manual';</script>",
        "/reads" => "<script>window.atStart = history.scrollRestoration;</script>",
        "/framer" => "<iframe src='/plain'></iframe>",
        _ => "",
    };
    let title = path.trim_start_matches('/');
    format!(
        "<!DOCTYPE html><title>{title}</title><body style='margin: 0; height: 8000px'>{script}\
         <div id='r' style='position: absolute; top: 2000px'>place</div>"
    )
}

/// Runs `check` on a tab that shows `path`.
fn with_page(path: &str, check: impl FnOnce(&ServoTest, &WebView, &Url)) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        // Only the document next to the current entry is kept, on each side.
        preferences.session_history_max_length = 1;
        builder.opts(opts).preferences(preferences)
    });
    servo_test.set_deadline(FIRST_PAGE_LIMIT + Duration::from_secs(4));
    let (_server, url) = make_server(
        |request: HyperRequest<Incoming>,
         response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            response.headers_mut().insert(
                CONTENT_TYPE,
                HeaderValue::from_static("text/html; charset=utf-8"),
            );
            *response.body_mut() = make_body(page(request.uri().path()).into_bytes());
        },
    );
    let mut url = url.url().into_url();
    url.set_path(path);

    let delegate = Rc::new(WebViewDelegateImpl::default());
    let tab = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url.clone())
        .build();
    tab.show();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &tab, &delegate);
    check(&servo_test, &tab, &url);
}

fn run(servo_test: &ServoTest, tab: &WebView, script: &str) -> JSValue {
    evaluate_javascript(servo_test, tab.clone(), script).expect(script)
}

/// The tab comes to be at `hash`, scrolled to `place`.
#[track_caller]
fn wait_for_place(servo_test: &ServoTest, tab: &WebView, hash: &str, place: f64) {
    let script = format!("location.hash === '{hash}' && scrollY === {place}");
    if !comes_true(servo_test, tab, &script) {
        let found = run(servo_test, tab, "`${location.hash} ${scrollY}`");
        panic!("wanted {hash:?} at {place}, got {found:?}");
    }
}

/// The person turns the wheel until the page is below `beyond`. Returns where it comes to rest.
fn wheel_past(servo_test: &ServoTest, tab: &WebView, beyond: f64) -> f64 {
    let place = || match run(servo_test, tab, "scrollY") {
        JSValue::Number(place) => place,
        other => panic!("scrollY is {other:?}"),
    };
    while place() <= beyond {
        let delta = WheelDelta {
            x: 0.,
            y: -100.,
            z: 0.,
            mode: WheelMode::DeltaPixel,
        };
        let event = WheelEvent::new(
            delta,
            DevicePoint::new(250., 250.).into(),
            Default::default(),
        );
        tab.notify_input_event(InputEvent::Wheel(event));
        spin_for_at_most(servo_test, Duration::from_millis(100), || true);
    }
    let mut last = place();
    loop {
        spin_for_at_most(servo_test, Duration::from_millis(300), || true);
        let now = place();
        if now == last {
            return now;
        }
        last = now;
    }
}

fn test_back_and_forward_over_a_fragment_restore_the_scroll_position() {
    with_page("/plain", |servo_test, tab, _| {
        let before = wheel_past(servo_test, tab, 150.);
        run(
            servo_test,
            tab,
            "window.seen = []; \
             addEventListener('popstate', () => seen.push(`popstate ${scrollY}`)); \
             addEventListener('hashchange', () => seen.push(`hashchange ${scrollY}`)); \
             location.hash = 'r'",
        );
        wait_for_place(servo_test, tab, "#r", 2000.);
        let after = wheel_past(servo_test, tab, 2150.);
        run(servo_test, tab, "seen.length = 0");

        tab.go_back(1);
        wait_for_place(servo_test, tab, "", before);
        // `popstate` comes before the page is put back, and `hashchange` after.
        assert_eq!(
            run(servo_test, tab, "seen.join()"),
            JSValue::String(format!("popstate {after},hashchange {before}"))
        );
        // The place that the fragment names is the target all the same.
        tab.go_forward(1);
        wait_for_place(servo_test, tab, "#r", after);
        assert_eq!(
            run(servo_test, tab, "document.querySelector(':target')?.id"),
            JSValue::String("r".into())
        );
        tab.go_back(1);
        wait_for_place(servo_test, tab, "", before);
    });
}

fn test_back_and_forward_over_pushed_states_restore_the_scroll_position() {
    with_page("/plain", |servo_test, tab, _| {
        run(
            servo_test,
            tab,
            "scrollTo(0, 100); history.pushState(1, '', '?one'); \
             scrollTo(0, 700); history.pushState(2, '', '?two'); \
             scrollTo(0, 900)",
        );
        let wait_for_state = |state: &str, place: f64| {
            let script = format!("history.state === {state} && scrollY === {place}");
            assert!(
                comes_true(servo_test, tab, &script),
                "state {state} at {place}, got {:?}",
                run(servo_test, tab, "`${history.state} ${scrollY}`")
            );
        };
        tab.go_back(1);
        wait_for_state("1", 700.);
        tab.go_back(1);
        wait_for_state("null", 100.);
        // Over two entries at once.
        tab.go_forward(2);
        wait_for_state("2", 900.);

        // A page that builds the entry's view in `popstate` is put back on what it built.
        run(
            servo_test,
            tab,
            "document.body.style.height = '900px'; scrollTo(0, 0); \
             addEventListener('popstate', () => document.body.style.height = '8000px'); \
             history.back()",
        );
        wait_for_state("1", 700.);
    });
}

fn test_a_page_that_restores_its_own_scroll_position_is_left_alone() {
    with_page("/manual", |servo_test, tab, url| {
        run(
            servo_test,
            tab,
            "scrollTo(0, 100); location.hash = 'r'; scrollTo(0, 500)",
        );
        tab.go_back(1);
        wait_for_place(servo_test, tab, "", 500.);
        // Not to the fragment either.
        tab.go_forward(1);
        wait_for_place(servo_test, tab, "#r", 500.);

        // An entry keeps its own mode.
        run(
            servo_test,
            tab,
            "history.scrollRestoration = 'auto'; scrollTo(0, 300); \
             history.pushState(null, '', '?one'); history.scrollRestoration = 'manual'; \
             scrollTo(0, 800); history.back()",
        );
        wait_for_place(servo_test, tab, "#r", 300.);
        assert_eq!(
            run(servo_test, tab, "history.scrollRestoration"),
            JSValue::String("auto".into())
        );

        // Left for another page and loaded again.
        run(servo_test, tab, "history.scrollRestoration = 'manual'");
        for path in ["/second", "/third"] {
            let mut next = url.clone();
            next.set_path(path);
            tab.load(next);
            assert!(wait_for_title(servo_test, tab, &path[1..]));
        }
        tab.go_back(2);
        assert!(wait_for_title(servo_test, tab, "manual"));
        assert!(comes_true(
            servo_test,
            tab,
            "document.readyState === 'complete'"
        ));
        spin_for_at_most(servo_test, Duration::from_secs(1), || true);
        // The fragment of its address is where the new document goes by itself.
        assert_eq!(run(servo_test, tab, "scrollY"), JSValue::Number(2000.));
    });
}

fn test_a_page_loaded_again_restores_the_scroll_positions_of_its_entries() {
    with_page("/plain", |servo_test, tab, url| {
        run(servo_test, tab, "history.pushState(1, '', '?one')");
        for path in ["/second", "/third"] {
            let mut next = url.clone();
            next.set_path(path);
            tab.load(next);
            assert!(wait_for_title(servo_test, tab, &path[1..]));
        }
        // Only one page is kept on each side, so the first one is loaded again.
        tab.go_back(2);
        assert!(wait_for_title(servo_test, tab, "plain"));
        assert!(comes_true(servo_test, tab, "history.state === 1"));

        run(servo_test, tab, "scrollTo(0, 400)");
        tab.go_back(1);
        assert!(comes_true(servo_test, tab, "location.search === ''"));
        run(servo_test, tab, "scrollTo(0, 200)");
        tab.go_forward(1);
        assert!(comes_true(
            servo_test,
            tab,
            "history.state === 1 && scrollY === 400"
        ));
        tab.go_back(1);
        assert!(comes_true(
            servo_test,
            tab,
            "location.search === '' && scrollY === 200"
        ));
    });
}
