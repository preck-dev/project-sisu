// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The new tab of a sandboxed frame with `allow-popups-to-escape-sandbox` (issue #1419).

use std::cell::RefCell;
use std::io::Read;
use std::process::Command;
use std::rc::Rc;
use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::WebViewBuilder;
use servo_config::{opts, prefs};

use crate::common::ServoTest;
use crate::multiprocess::sandboxing_flags::Popups;
use crate::spin_for_at_most;

tests![
    test_a_window_leaves_the_sandbox_only_if_the_frame_allows_it,
    test_a_window_of_a_nested_frame_leaves_the_sandbox_only_if_every_frame_allows_it,
];

/// Set in the programs that the test starts: whether the frames state what an honest process
/// states, or no flags at all.
const ESCAPE_STATEMENTS_VARIABLE: &str = "SERVO_TEST_ESCAPE_STATEMENTS";

/// Which frames send the new windows: frames of the page, or frames inside a sandboxed frame.
#[derive(Clone, Copy)]
enum Frames {
    OfThePage,
    Nested,
}

/// The ways in which a frame sends a new window to a page.
const WAYS: [&str; 4] = ["link", "open", "form", "location"];

/// The new page of a link, of `window.open`, of a form and of a window that is given an address
/// after it was opened has the frame's sandbox unless the frame allows popups to leave it. A
/// process that states no flags, and so claims the permission that its frame does not have,
/// gains nothing and is counted.
fn test_a_window_leaves_the_sandbox_only_if_the_frame_allows_it() {
    run_in_programs_of_its_own(
        "test_a_window_leaves_the_sandbox_only_if_the_frame_allows_it",
        Frames::OfThePage,
    );
}

/// The same for a frame that allows popups to leave the sandbox, inside one that does not: the
/// new window keeps the sandbox. A test of its own, so that a failure says which frames it was.
fn test_a_window_of_a_nested_frame_leaves_the_sandbox_only_if_every_frame_allows_it() {
    run_in_programs_of_its_own(
        "test_a_window_of_a_nested_frame_leaves_the_sandbox_only_if_every_frame_allows_it",
        Frames::Nested,
    );
}

/// Runs the test `name` twice, as an honest process and as one that states no flags. The
/// refusals are written to standard error, so each of the two runs is a program of its own.
fn run_in_programs_of_its_own(name: &str, frames: Frames) {
    if let Ok(statements) = std::env::var(ESCAPE_STATEMENTS_VARIABLE) {
        return open_windows_from_sandboxed_frames(frames, statements == "none");
    }

    for statements in ["honest", "none"] {
        let mut errors = tempfile::NamedTempFile::new().expect("A file for the standard error");
        let program = std::env::current_exe().expect("The test program should know its path");
        let status = Command::new(program)
            .arg(name)
            .env(ESCAPE_STATEMENTS_VARIABLE, statements)
            // The test reads why a message was refused.
            .env("PRECK_BROKER_ADDRESSES", "1")
            .stderr(errors.reopen().expect("The file should open again"))
            .status()
            .expect("The test program should be able to start itself");
        let mut written = Vec::new();
        errors
            .read_to_end(&mut written)
            .expect("The standard error should be readable");
        let written = String::from_utf8_lossy(&written);
        eprintln!("{written}");
        assert!(status.success(), "The test failed ({statements}): {status}");

        let counted = written
            .contains("refused script-to-constellation::CreateAuxiliaryWebView: it left out");
        assert_eq!(counted, statements == "none", "Counted ({statements})");
    }
}

/// What a frame runs to send a new window to `/page?case={case}`.
fn script_that_opens(way: &str, case: &str) -> String {
    let address = format!("/page?case={case}");
    match way {
        "link" => format!(
            "<a href='{address}' target=_blank>a</a>\
             <script>document.querySelector('a').click()</script>"
        ),
        "open" => format!("<script>window.open('{address}')</script>"),
        "form" => format!(
            "<form action='/page' target=_blank><input name=case value='{case}'></form>\
             <script>document.querySelector('form').submit()</script>"
        ),
        _ => format!("<script>window.open().location.href = '{address}'</script>"),
    }
}

/// A new page says in its title whether its origin is opaque, as it is in the sandbox of these
/// frames, which have no `allow-same-origin`. A page that left the sandbox must also be able to
/// open a page that is outside it.
fn open_windows_from_sandboxed_frames(frames: Frames, states_none: bool) {
    let lie = if states_none {
        "<script>ServoTestUtils.stateNoSandboxingFlags()</script>"
    } else {
        ""
    };
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        let mut preferences = prefs::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_servo_helpers_enabled = true;
        builder.opts(opts).preferences(preferences)
    });
    // After Servo: a server that is made first starts the async runtime, which Servo then cannot.
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let query = request.uri().query().unwrap_or_default();
            let case = query.strip_prefix("case=").unwrap_or_default();
            let body = match request.uri().path() {
                "/top" => {
                    let mut body = String::new();
                    match frames {
                        Frames::OfThePage => {
                            for (kept, allowed) in
                                [("kept", ""), ("left", "allow-popups-to-escape-sandbox")]
                            {
                                for way in WAYS {
                                    body += &format!(
                                        "<iframe sandbox='allow-scripts allow-forms allow-popups \
                                         {allowed}' src='/frame?case={way}-{kept}'></iframe>"
                                    );
                                }
                            }
                        },
                        Frames::Nested => {
                            for way in WAYS {
                                body += &format!(
                                    "<iframe sandbox='allow-scripts allow-forms allow-popups' \
                                     src='/outer?case={way}-nested'></iframe>"
                                );
                            }
                        },
                    }
                    body
                },
                // A frame that allows popups to leave the sandbox, in one that does not.
                "/outer" => format!(
                    "<iframe sandbox='allow-scripts allow-forms allow-popups \
                     allow-popups-to-escape-sandbox' src='/frame?case={case}'></iframe>"
                ),
                "/frame" => {
                    let way = case.split('-').next().unwrap_or_default();
                    format!("<body>{lie}{}", script_that_opens(way, case))
                },
                "/page" => {
                    let mut body = "<body><script>document.title = \
                                    location.search.slice(6) + ' ' + (origin == 'null')</script>"
                        .to_owned();
                    // A page that left the sandbox opens one of its own. A link with `_blank` has
                    // no opener, so the load is refused if the page kept any of the frame's flags.
                    if case.ends_with("-left") {
                        body += &script_that_opens("link", &format!("{case}-second"));
                    }
                    body
                },
                _ => String::new(),
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(body.into_bytes());
        },
    );

    let popups = Rc::new(Popups {
        rendering_context: servo_test.rendering_context.clone(),
        opened: RefCell::new(Vec::new()),
    });
    let _webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(popups.clone())
        .url(url.as_url().join("/top").expect("an address"))
        .build();

    let expected: Vec<String> = WAYS
        .iter()
        .flat_map(|way| match frames {
            Frames::OfThePage => vec![
                format!("{way}-kept true"),
                format!("{way}-left false"),
                format!("{way}-left-second false"),
            ],
            Frames::Nested => vec![format!("{way}-nested true")],
        })
        .collect();
    let titles = || -> Vec<String> {
        popups
            .opened
            .borrow()
            .iter()
            .filter_map(|popup| popup.page_title())
            .collect()
    };
    // On a busy Windows machine the last window had not reported after 30 s (issue #1863). The
    // limit of the whole test, two such runs, is in `.config/nextest.toml`.
    let timed_out = spin_for_at_most(&servo_test, Duration::from_secs(60), || {
        let titles = titles();
        !expected.iter().all(|title| titles.contains(title))
    });
    let titles = titles();
    let missing: Vec<&String> = expected
        .iter()
        .filter(|title| !titles.contains(title))
        .collect();
    assert!(!timed_out, "No report from {missing:?}, got {titles:?}");

    let _ = server.close();
}
