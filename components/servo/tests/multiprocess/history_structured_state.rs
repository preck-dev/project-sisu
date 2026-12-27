// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Going back and forward within a page to a `history.state` that holds more than plain data
//! (issues #1675 and #1454): after a traversal the value is there, as one of its own kind,
//! in `history.state` and in the state of `popstate`.

use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{JSValue, JavaScriptEvaluationError, LoadStatus, WebView, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{first_page_seen, page_limit, spin_for_at_most};

tests![
    test_structured_history_state_in_one_process,
    test_structured_history_state_in_several_processes,
];

/// One entry for each kind of value, between two of plain data.
const KINDS: &[(&str, &str)] = &[
    ("image", "ImageData"),
    ("bitmap", "ImageBitmap"),
    ("blob", "Blob"),
    ("file", "File"),
    ("rect", "DOMRect"),
    ("point", "DOMPoint"),
    ("matrix", "DOMMatrix"),
    ("quad", "DOMQuad"),
    ("exception", "DOMException"),
    ("quota", "QuotaExceededError"),
    #[cfg(feature = "subtlecrypto")]
    ("key", "CryptoKey"),
];

const PAGE: &str = r#"<!DOCTYPE html><script>
// A state as text, with the kind of its value: 'none' if there is no state.
window.shown = state => state == null ? 'none' :
    state.kind + ':' + (state.value == null ? 'missing' : state.value.constructor.name);
window.popped = '';
onpopstate = event => popped = shown(event.state);

async function make(kind) {
    const image = new ImageData(new Uint8ClampedArray([1, 2, 3, 255]), 1, 1);
    switch (kind) {
        case 'plain': return 'plain';
        case 'image': return image;
        case 'bitmap': return createImageBitmap(image);
        case 'blob': return new Blob(['text']);
        case 'file': return new File(['text'], 'a.txt');
        case 'rect': return new DOMRect(1, 2, 3, 4);
        case 'point': return new DOMPoint(1, 2);
        case 'matrix': return new DOMMatrix();
        case 'quad': return new DOMQuad();
        case 'exception': return new DOMException('gone', 'NotFoundError');
        case 'quota': return new QuotaExceededError('full');
        case 'key': return crypto.subtle.importKey(
            'raw', new Uint8Array([1]), {name: 'HMAC', hash: 'SHA-256'}, true, ['sign']);
    }
}

// The value is inside an object, so that plain data beside it is at stake too.
function push(kind) {
    window.said = '';
    make(kind).then(value => {
        history.pushState({kind, value}, '', '/' + kind);
        // Right after the push the value is there, as one of its own kind.
        const stored = history.state.value;
        window.said = stored.constructor === value.constructor ? 'pushed' : String(stored);
    }).catch(error => window.said = String(error));
}
</script>"#;

/// Run `script` until `done` takes what it gives, or for some seconds. Returns the last result.
fn run_until(
    servo_test: &ServoTest,
    webview: &WebView,
    script: &str,
    done: impl Fn(&Result<JSValue, JavaScriptEvaluationError>) -> bool,
) -> Result<JSValue, JavaScriptEvaluationError> {
    let mut last = evaluate_javascript(servo_test, webview.clone(), script);
    for _ in 0..1000 {
        if done(&last) {
            break;
        }
        spin_for_at_most(servo_test, Duration::from_millis(10), || true);
        last = evaluate_javascript(servo_test, webview.clone(), script);
    }
    last
}

/// Go through the entries of the page at `url`. Returns the traversals that did not show what
/// they should.
fn check(servo_test: &ServoTest, url: url::Url, window: &str) -> Vec<String> {
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url)
        .build();
    spin_for_at_most(servo_test, page_limit(Duration::from_secs(15)), || {
        webview.load_status() != LoadStatus::Complete
    });
    first_page_seen();

    let run = |script: String| {
        evaluate_javascript(
            servo_test,
            webview.clone(),
            format!("{{ const w = {window}; {script}; }} null"),
        )
        .expect("the script runs");
    };
    let wait = |script: &str, wanted: &str| {
        let script = format!("(() => {{ const w = {window}; return {script}; }})()");
        let wanted = Ok(JSValue::String(wanted.to_owned()));
        let last = run_until(servo_test, &webview, &script, |last| *last == wanted);
        assert_eq!(last, wanted, "{script}");
    };
    wait("typeof w.push", "function");

    let entries: Vec<(&str, &str)> = std::iter::once(("plain", "String"))
        .chain(KINDS.iter().copied())
        .chain([("plain", "String")])
        .collect();
    for (kind, _) in &entries {
        run(format!("w.push('{kind}')"));
        wait("String(w.said)", "pushed");
    }

    // What the page shows on an entry: its path, its state and the state of `popstate`.
    // Each traversal is noted and they are compared at the end, so that one run tells of all.
    let mut wrong = Vec::new();
    let mut arrives = |step: &str, (kind, class): (&str, &str)| {
        let state = format!("{kind}:{class}");
        let wanted = Ok(JSValue::String(format!("/{kind} {state} {state}")));
        run(format!("w.popped = ''; w.history.{step}()"));
        let script = format!(
            "(() => {{ const w = {window}; \
             return [w.location.pathname, w.shown(w.history.state), w.popped].join(' '); }})()"
        );
        let last = run_until(servo_test, &webview, &script, |last| *last == wanted);
        let line = format!("{window}: {step} to /{kind}: {last:?}");
        eprintln!("{line}");
        if last != wanted {
            wrong.push(line);
        }
    };
    // Back to the first entry and forward again, which reads each stored state twice.
    for kind in entries[..entries.len() - 1].iter().rev() {
        arrives("back", *kind);
    }
    for kind in &entries[1..] {
        arrives("forward", *kind);
    }
    wrong
}

fn test_structured_history_state(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_crypto_subtle_enabled = true;
        builder.opts(opts).preferences(preferences)
    });
    let (_server, url) = make_server(
        |request: HyperRequest<Incoming>,
         response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let body = match request.uri().path() {
                "/with-frame" => "<!DOCTYPE html><iframe src='/frame'></iframe>",
                _ => PAGE,
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    let url = url.url().into_url();

    let mut wrong = check(&servo_test, url.join("page").unwrap(), "window");
    wrong.extend(check(
        &servo_test,
        url.join("with-frame").unwrap(),
        "document.querySelector('iframe').contentWindow",
    ));
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn test_structured_history_state_in_one_process() {
    test_structured_history_state(false);
}

fn test_structured_history_state_in_several_processes() {
    test_structured_history_state(true);
}
