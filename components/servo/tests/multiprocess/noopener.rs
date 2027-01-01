// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A tab that is opened with `noopener` has no tie to its opener after any load (issue #2463).

use std::cell::RefCell;
use std::rc::Rc;

use http::header::{CONTENT_TYPE, HeaderValue, LOCATION};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse, StatusCode};
use net::test_util::{make_body, make_server};
use servo::{JSValue, WebViewBuilder};
use servo_config::{opts, prefs};

use crate::comes_true;
use crate::common::{ServoTest, evaluate_javascript};
use crate::multiprocess::sandboxing_flags::Popups;

tests![
    test_a_tab_opened_with_noopener_stays_without_an_opener_in_one_process,
    test_a_tab_opened_with_noopener_stays_without_an_opener_in_several_processes,
    test_closed_noopener_tabs_are_forgotten_by_their_opener_in_one_process,
    test_closed_noopener_tabs_are_forgotten_by_their_opener_in_several_processes,
];

/// How the first page opens the new tab. `opener` is the one that keeps the tie.
const CASES: [&str; 6] = ["noopener", "noreferrer", "blank", "form", "open", "opener"];

fn test_a_tab_opened_with_noopener_stays_without_an_opener_in_one_process() {
    open_tabs_and_load_in_them(false);
}

fn test_a_tab_opened_with_noopener_stays_without_an_opener_in_several_processes() {
    open_tabs_and_load_in_them(true);
}

fn test_closed_noopener_tabs_are_forgotten_by_their_opener_in_one_process() {
    close_tabs_and_count_in_the_opener(false);
}

fn test_closed_noopener_tabs_are_forgotten_by_their_opener_in_several_processes() {
    close_tabs_and_count_in_the_opener(true);
}

fn close_tabs_and_count_in_the_opener(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = prefs::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_servo_helpers_enabled = true;
        builder.opts(opts).preferences(preferences)
    });
    // After Servo: a server that is made first starts the async runtime, which Servo then cannot.
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let body = match request.uri().path() {
                "/opener" => "<body><a href='/loaded' target=_blank>a</a>",
                _ => "<body>loaded",
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    let popups = Rc::new(Popups {
        rendering_context: servo_test.rendering_context.clone(),
        opened: RefCell::new(Vec::new()),
    });
    let opener = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(popups.clone())
        .url(url.as_url().join("/opener").expect("an address"))
        .build();
    assert!(comes_true(
        &servo_test,
        &opener,
        "document.readyState === 'complete'"
    ));
    let answer = |script: &str| evaluate_javascript(&servo_test, opener.clone(), script.to_owned());
    let before = answer("window.before = ServoTestUtils.windowProxyCount(); true");
    assert_eq!(before, Ok(JSValue::Boolean(true)));
    for _ in 0..3 {
        let clicked = answer("document.querySelector('a').click(); true");
        assert_eq!(clicked, Ok(JSValue::Boolean(true)));
        servo_test.spin(|| popups.opened.borrow().is_empty());
        let tab = popups.opened.borrow()[0].clone();
        assert!(comes_true(
            &servo_test,
            &tab,
            "location.pathname === '/loaded' && document.readyState === 'complete'"
        ));
        // The last handle of the tab goes: the embedder closes it.
        drop(tab);
        popups.opened.borrow_mut().clear();
    }
    let forgotten = comes_true(
        &servo_test,
        &opener,
        "ServoTestUtils.windowProxyCount() === window.before",
    );
    assert!(
        forgotten,
        "the opener still keeps closed tabs: {:?}",
        answer("[window.before, ServoTestUtils.windowProxyCount()].join()")
    );
    let _ = server.close();
}

/// The first page of `case`, which opens `/tab` in a new tab named `tab-{case}` if it can name it.
fn first_page(case: &str) -> String {
    let address = format!("/tab?case={case}");
    let opens = match case {
        "noopener" | "noreferrer" => format!(
            "<a href='{address}' target=_blank rel={case}>a</a>\
             <script>document.querySelector('a').click()</script>"
        ),
        "blank" => format!(
            "<a href='{address}' target=_blank>a</a>\
             <script>document.querySelector('a').click()</script>"
        ),
        "form" => format!(
            "<form action='/tab' target=_blank><input name=case value='{case}'></form>\
             <script>document.querySelector('form').submit()</script>"
        ),
        // The name is looked up at once, while the tab is still blank.
        "open" => format!(
            "<script>window.open('{address}', 'tab-{case}', 'noopener');\
             const early = window.open('', 'tab-{case}');\
             window.foundEarly = early.location.href !== 'about:blank' || early.name === 'x';\
             </script>"
        ),
        _ => format!("<script>window.open('{address}')</script>"),
    };
    format!("<body><script>window.name = 'first-{case}'</script>{opens}")
}

/// Whether `window.open('', name)` in the page finds a tab that was there, not a new blank one.
fn finds(name: &str) -> String {
    format!(
        "(() => {{ const found = window.open('', '{name}');\
         try {{ if (found.location.href !== 'about:blank') return true; }}\
         catch (error) {{ return true; }}\
         found.close(); return false; }})()"
    )
}

fn open_tabs_and_load_in_them(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = prefs::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    // After Servo: a server that is made first starts the async runtime, which Servo then cannot.
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let query = request.uri().query().unwrap_or_default();
            let case = query
                .strip_prefix("case=")
                .unwrap_or_default()
                .split('&')
                .next()
                .unwrap_or_default();
            let body = match request.uri().path() {
                "/first" => first_page(case),
                "/tab" => format!(
                    "<body><script>window.nameAtStart = window.name;\
                     window.name = 'tab-{case}'</script>"
                ),
                "/redirect" => {
                    let target = format!("/tab?case={case}&at=redirected");
                    *response.status_mut() = StatusCode::FOUND;
                    response.headers_mut().insert(
                        LOCATION,
                        HeaderValue::from_str(&target).expect("a header value"),
                    );
                    String::new()
                },
                _ => String::new(),
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(body.into_bytes());
        },
    );
    let here = url.as_url().clone();
    let mut other_site = here.clone();
    other_site
        .set_host(Some("127.0.0.1"))
        .expect("a second name for the server");

    let popups = Rc::new(Popups {
        rendering_context: servo_test.rendering_context.clone(),
        opened: RefCell::new(Vec::new()),
    });
    let mut failures = Vec::new();
    for case in CASES {
        let tied = case == "opener";
        popups.opened.borrow_mut().clear();
        let first = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(popups.clone())
            .url(
                here.join(&format!("/first?case={case}"))
                    .expect("an address"),
            )
            .build();
        servo_test.spin(|| popups.opened.borrow().is_empty());
        let tab = popups.opened.borrow()[0].clone();

        let address = |base: &url::Url, rest: &str| {
            base.join(&format!("/tab?case={case}{rest}"))
                .expect("an address")
                .to_string()
        };
        let other = address(&other_site, "&at=other");
        let redirected = address(&here, "&at=redirected");
        // What the tab is told to do, and where it then is.
        let steps = [
            ("the first load", String::new(), address(&here, "")),
            (
                "a reload",
                "window.stale = true; location.reload()".to_owned(),
                address(&here, ""),
            ),
            (
                "a redirect",
                format!("location.href = '/redirect?case={case}'"),
                redirected.clone(),
            ),
            (
                "a load of another site",
                format!("location.href = '{other}'"),
                other.clone(),
            ),
            ("going back", "history.back()".to_owned(), redirected),
            ("going forward", "history.forward()".to_owned(), other),
        ];
        for (step, script, there) in steps {
            if !script.is_empty() {
                let _ = evaluate_javascript(&servo_test, tab.clone(), script);
            }
            let arrived = format!(
                "location.href === '{there}' && !window.stale && \
                 window.name === 'tab-{case}' && document.readyState === 'complete'"
            );
            if !comes_true(&servo_test, &tab, &arrived) {
                failures.push(format!("{case}, {step}: the tab did not get there"));
                break;
            }
            let answer = |webview: &servo::WebView, script: &str| {
                evaluate_javascript(&servo_test, webview.clone(), script)
            };
            let no_opener = answer(&tab, "window.opener === null");
            if no_opener != Ok(JSValue::Boolean(!tied)) {
                failures.push(format!(
                    "{case}, {step}: window.opener === null: {no_opener:?}"
                ));
            }
            // The one case that opens the tab under a name: its first page has it.
            if case == "open" && step == "the first load" {
                let name = answer(&tab, "window.nameAtStart");
                if name != Ok(JSValue::String(format!("tab-{case}"))) {
                    failures.push(format!("{case}: the name of the first page: {name:?}"));
                }
            }
            if tied {
                continue;
            }
            for (who, webview, name) in [
                ("the tab finds the first", &tab, format!("first-{case}")),
                ("the first finds the tab", &first, format!("tab-{case}")),
            ] {
                let found = answer(webview, &finds(&name));
                if found != Ok(JSValue::Boolean(false)) {
                    failures.push(format!("{case}, {step}: {who} by name: {found:?}"));
                }
            }
        }
        // With more than one entry in its history, a window is closed by script only because a
        // page opened it.
        if !tied {
            let closed =
                evaluate_javascript(&servo_test, tab.clone(), "window.close(); window.closed");
            if closed != Ok(JSValue::Boolean(true)) {
                failures.push(format!("{case}: window.close(): {closed:?}"));
            }
        }
        if case == "open" {
            let early = evaluate_javascript(&servo_test, first.clone(), "window.foundEarly");
            if early != Ok(JSValue::Boolean(false)) {
                failures.push(format!("{case}: found by name while blank: {early:?}"));
            }
        }
    }
    let _ = server.close();
    // The tabs hold the delegate that holds them: Servo would never be shut down.
    popups.opened.borrow_mut().clear();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
