// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A content process that states fewer sandboxing flags than its page has (issue #1114).

use std::cell::RefCell;
use std::io::Read;
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;
use std::time::{Duration, Instant};

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{WebView, WebViewBuilder, WebViewDelegate};
use servo_config::{opts, prefs};

use crate::common::ServoTest;
use crate::{CONTENT_PROCESS_LIST_VARIABLE, content_processes, spin_for_at_most};

tests![
    test_a_process_cannot_state_fewer_sandboxing_flags,
    test_missing_sandboxing_flags_are_added_before_the_process_is_chosen,
];

/// Set in the programs that [`test_a_process_cannot_state_fewer_sandboxing_flags`] starts:
/// whether the sandboxed page states what an honest process states, or no flags at all.
const SANDBOXING_STATEMENTS_VARIABLE: &str = "SERVO_TEST_SANDBOXING_STATEMENTS";

const FEWER_SANDBOXING_FLAGS: &str = "test_a_process_cannot_state_fewer_sandboxing_flags";

/// Issue #1114: the frames and windows of a sandboxed page are sandboxed also when its process
/// states no flags for them, and the first process counts that against it. An honest process is
/// not counted. The refusals are written to standard error, so each of the two runs is a program
/// of its own.
fn test_a_process_cannot_state_fewer_sandboxing_flags() {
    if let Ok(statements) = std::env::var(SANDBOXING_STATEMENTS_VARIABLE) {
        return load_sandboxed_frames_and_windows(statements == "none");
    }

    for statements in ["honest", "none"] {
        let mut errors = tempfile::NamedTempFile::new().expect("A file for the standard error");
        let program = std::env::current_exe().expect("The test program should know its path");
        let status = Command::new(program)
            .arg(FEWER_SANDBOXING_FLAGS)
            .env(SANDBOXING_STATEMENTS_VARIABLE, statements)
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

        if statements == "honest" {
            assert!(
                !written.contains("left out sandboxing flags"),
                "An honest process was counted"
            );
            continue;
        }
        for message in [
            "CreateAuxiliaryWebView",
            "ScriptNewIFrame",
            "ScriptLoadedURLInIFrame",
            "SetFrameTargetSnapshotParams",
        ] {
            let refusal = format!("refused script-to-constellation::{message}: it left out");
            assert!(written.contains(&refusal), "Not counted: {message}");
        }
    }
}

/// Keeps the windows that pages open.
pub(crate) struct Popups {
    pub(crate) rendering_context: Rc<dyn servo::RenderingContext>,
    pub(crate) opened: RefCell<Vec<WebView>>,
}

impl WebViewDelegate for Popups {
    fn request_create_new(&self, parent: WebView, request: servo::CreateNewWebViewRequest) {
        let popup = request
            .builder(self.rendering_context.clone())
            .delegate(parent.delegate())
            .build();
        self.opened.borrow_mut().push(popup);
    }
}

/// Each page says whether its origin is opaque, which it is in a sandbox without
/// `allow-same-origin`. A page may not reach a window that it opens with an opaque origin, so
/// `/same` keeps its origin, and the frame that it puts in its window says whether it is refused
/// `document.domain`, as a sandboxed document is.
fn load_sandboxed_frames_and_windows(states_none: bool) {
    let lie = if states_none {
        "ServoTestUtils.stateNoSandboxingFlags();"
    } else {
        ""
    };
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        let mut preferences = prefs::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_servo_helpers_enabled = true;
        // No document of the history is kept, so that going back or forward in the frame loads
        // the page again.
        preferences.session_history_max_length = 0;
        builder.opts(opts).preferences(preferences)
    });
    // After Servo: a server that is made first starts the async runtime, which Servo then cannot.
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let body = match request.uri().path() {
                "/top" => "<title></title>\
                     <iframe sandbox='allow-scripts allow-popups' src='/sandboxed'></iframe>\
                     <iframe sandbox='allow-scripts allow-popups allow-popups-to-escape-sandbox' \
                      src='/escaping'></iframe>\
                     <iframe sandbox='allow-scripts allow-popups allow-same-origin' \
                      src='/same'></iframe>\
                     <script>onmessage = e => document.title += e.data + ';';</script>"
                    .to_owned(),
                "/sandboxed" => format!(
                    "<body><script>{lie}
                     const frame = document.createElement('iframe');
                     frame.src = '/first';
                     document.body.append(frame);
                     window.open('/popup');
                     onmessage = e => {{
                         if (e.data == 'next') frame.src = '/second';
                         if (e.data == 'attribute') {{
                             frame.setAttribute('sandbox', 'allow-scripts');
                             top.postMessage('attribute set', '*');
                         }}
                     }};
                     </script>"
                ),
                "/same" => format!(
                    "<body><script>{lie}
                     const opened = window.open();
                     opened.onmessage = e => opened.document.title = e.data;
                     const inner = opened.document.createElement('iframe');
                     inner.src = '/inner';
                     opened.document.body.append(inner);
                     const frame = document.createElement('iframe');
                     document.body.append(frame);
                     for (const [empty, path] of [
                         [frame.contentDocument, '/from-frame'],
                         [opened.document, '/from-window']]) {{
                         const script = empty.createElement('script');
                         script.textContent = `open('${{path}}')`;
                         empty.body.append(script);
                     }}
                     </script>"
                ),
                "/escaping" => "<script>window.open('/escaped')</script>".to_owned(),
                // Said once the page has loaded completely: a frame's next load replaces a page
                // that has not, and then there is nothing to go back to.
                "/first" | "/second" => "<script>\
                     onload = () => setTimeout(() => \
                     top.postMessage(location.pathname + ' ' + (origin == 'null'), '*'))\
                     </script>"
                    .to_owned(),
                "/inner" => "<script>\
                     let refused = false;\
                     try { document.domain = document.domain; } catch (e) { refused = true; }\
                     parent.postMessage(location.pathname + ' ' + refused, '*')\
                     </script>"
                    .to_owned(),
                "/from-frame" | "/from-window" => "<script>\
                     let refused = false;\
                     try { document.domain = document.domain; } catch (e) { refused = true; }\
                     document.title = location.pathname + ' ' + refused\
                     </script>"
                    .to_owned(),
                "/popup" | "/escaped" => "<script>\
                     document.title = location.pathname + ' ' + (origin == 'null')\
                     </script>"
                    .to_owned(),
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
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(popups.clone())
        .url(url.as_url().join("/top").expect("an address"))
        .build();

    // Whether `page` has said `words` for the `times`th time within 30 seconds.
    let said = |words: &str, times: usize| {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(30) {
            let title = webview.page_title().unwrap_or_default();
            if title.matches(words).count() >= times {
                return true;
            }
            spin_for_at_most(&servo_test, Duration::from_millis(50), || true);
        }
        eprintln!("The page said: {:?}", webview.page_title());
        false
    };
    let opened = |title: &str| {
        !spin_for_at_most(&servo_test, Duration::from_secs(30), || {
            !popups
                .opened
                .borrow()
                .iter()
                .any(|popup| popup.page_title().as_deref() == Some(title))
        })
    };
    let tell = |word: &str| {
        webview.evaluate_javascript(format!("frames[0].postMessage('{word}', '*')"), |_| {});
    };

    // A frame that the sandboxed page makes, a window that it opens and a frame in a window
    // that it opens are sandboxed.
    assert!(said("/first true;", 1), "A new frame");
    assert!(opened("/popup true"), "A new window");
    assert!(opened("/inner true"), "A frame in a new window");
    assert!(opened("/from-frame true"), "A window of an empty frame");
    assert!(opened("/from-window true"), "A window of an empty window");
    assert!(
        opened("/escaped false"),
        "A window that may leave the sandbox"
    );

    // So is what the constellation loads into the frame itself: from the history, with what
    // was stated when the frame was made...
    tell("next");
    assert!(said("/second true;", 1), "The next page of the frame");
    webview.go_back(1);
    assert!(said("/first true;", 2), "Back in the frame");
    // ...and with what was stated when its attribute changed.
    tell("attribute");
    assert!(said("attribute set;", 1), "The attribute");
    webview.go_forward(1);
    assert!(said("/second true;", 2), "Forward in the frame");

    // A `javascript:` load is queued. A frame that enters a sandboxed document before it has
    // run does not get that load, which holds the flags of the document it has left.
    webview.evaluate_javascript(
        "const moved = document.createElement('iframe'); \
         moved.src = \"javascript:'moved'\"; \
         document.body.append(moved); \
         frames[2].document.body.append(moved); \
         const wait = setInterval(() => { \
             if (moved.contentDocument.body?.textContent == 'moved') { \
                 clearInterval(wait); \
                 document.title += 'moved;'; \
             } \
         }, 10);",
        |_| {},
    );
    assert!(said("moved;", 1), "A frame that was moved");

    let _ = server.close();
}

/// Issue #1114: what a process leaves out is added before the process of the new page is chosen.
/// A sandboxed page with an origin of its own, whose process states no flags, makes a frame and
/// opens a window. Each of the two pages gets a content process of its own, and not that of the
/// page at the top, which is of the same site.
fn test_missing_sandboxing_flags_are_added_before_the_process_is_chosen() {
    let list = PathBuf::from(
        std::env::var(CONTENT_PROCESS_LIST_VARIABLE)
            .expect("The test program should have been started with a list of content processes"),
    );
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        let mut preferences = prefs::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_servo_helpers_enabled = true;
        builder.opts(opts).preferences(preferences)
    });
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let body = match request.uri().path() {
                "/top" => {
                    "<title></title>\
                     <iframe sandbox='allow-scripts allow-popups' src='/sandboxed'></iframe>\
                     <script>onmessage = e => document.title += e.data + ';';</script>"
                },
                "/sandboxed" => {
                    "<body><script>\
                     ServoTestUtils.stateNoSandboxingFlags();\
                     const frame = document.createElement('iframe');\
                     frame.src = '/frame';\
                     document.body.append(frame);\
                     window.open('/window');\
                     </script>"
                },
                "/frame" => "<script>top.postMessage('frame', '*')</script>",
                "/window" => "<title>window</title>",
                _ => "",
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
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(popups.clone())
        .url(url.as_url().join("/top").expect("an address"))
        .build();

    let timed_out = spin_for_at_most(&servo_test, Duration::from_secs(30), || {
        webview.page_title().as_deref() != Some("frame;") ||
            !popups
                .opened
                .borrow()
                .iter()
                .any(|popup| popup.page_title().as_deref() == Some("window"))
    });
    assert!(!timed_out, "The frame and the window should load");
    // The page at the top, the sandboxed page, its frame and its window.
    let processes = content_processes(&list);
    assert_eq!(processes.len(), 4, "Content processes: {processes:?}");

    let _ = server.close();
}
