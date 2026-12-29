// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The errors of a module's evaluation are reported when it settles.

use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{JSValue, LoadStatus, WebView, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{first_page_seen, page_limit, spin_for_at_most};

tests![
    test_module_evaluation_errors_in_one_process,
    test_module_evaluation_errors_in_several_processes,
];

/// Collects what the page is told of. `addModule` runs a module from a script element.
const PAGE: &str = "<!DOCTYPE html><script>
window.reported = [];
window.addEventListener('error', e => {
  const error = e.error;
  reported.push('error: ' + (error && (error.name === 'Error' ? error.message : error.name)));
});
window.addEventListener('unhandledrejection', e => reported.push('unhandled: ' + e.reason));
window.addModule = (src = '/waits.mjs') => {
  const script = document.createElement('script');
  script.type = 'module';
  script.src = src;
  script.onload = () => { window.ran = true; };
  document.body.append(script);
};
</script><body>";

/// Waits until the page lets it fail.
const MODULE: &str = "await new Promise((_, reject) => {
  window.fail = () => reject(new Error('the reason'));
});";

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

/// Run the module from a script element, after an `import()` of it if `imported_first`. Nothing
/// is reported while it waits, and its failure is reported when it comes.
fn check(servo_test: &ServoTest, url: &url::Url, imported_first: bool) {
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.clone())
        .build();
    spin_for_at_most(servo_test, page_limit(Duration::from_secs(15)), || {
        webview.load_status() != LoadStatus::Complete
    });
    first_page_seen();
    let run = |script: &str| {
        evaluate_javascript(servo_test, webview.clone(), script).expect("the script runs");
    };

    if imported_first {
        run("import('/waits.mjs').catch(e => { window.caught = e.message; }); 0");
        wait_for(servo_test, &webview, "typeof window.fail", "function");
    }
    run("addModule(); 0");
    wait_for(servo_test, &webview, "String(window.ran)", "true");
    wait_for(servo_test, &webview, "typeof window.fail", "function");
    wait_for(servo_test, &webview, "reported.join()", "");

    run("fail(); 0");
    wait_for(servo_test, &webview, "reported.join()", "error: the reason");
    if imported_first {
        wait_for(servo_test, &webview, "String(window.caught)", "the reason");
    }
    // It is reported once.
    spin_for_at_most(servo_test, Duration::from_millis(200), || true);
    wait_for(servo_test, &webview, "reported.join()", "error: the reason");
}

/// A module that cannot be parsed is reported once too.
fn check_broken(servo_test: &ServoTest, url: &url::Url) {
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.clone())
        .build();
    spin_for_at_most(servo_test, page_limit(Duration::from_secs(15)), || {
        webview.load_status() != LoadStatus::Complete
    });
    evaluate_javascript(servo_test, webview.clone(), "addModule('/broken.mjs'); 0")
        .expect("the script runs");
    wait_for(
        servo_test,
        &webview,
        "reported.join()",
        "error: SyntaxError",
    );
    spin_for_at_most(servo_test, Duration::from_millis(200), || true);
    wait_for(
        servo_test,
        &webview,
        "reported.join()",
        "error: SyntaxError",
    );
}

fn test_module_evaluation_errors(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    let (_server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let (kind, body) = match request.uri().path() {
                "/waits.mjs" => ("text/javascript", MODULE),
                "/broken.mjs" => ("text/javascript", "this is not a module"),
                _ => ("text/html", PAGE),
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(kind));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    let url = url.url().into_url();

    for imported_first in [false, true] {
        check(&servo_test, &url, imported_first);
    }
    check_broken(&servo_test, &url);
}

fn test_module_evaluation_errors_in_one_process() {
    test_module_evaluation_errors(false);
}

fn test_module_evaluation_errors_in_several_processes() {
    test_module_evaluation_errors(true);
}
