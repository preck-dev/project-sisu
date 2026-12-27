// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! With several processes, a page is given the files that a WebDriver session named and no others
//! (issue #1424).

use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{
    JSValue, LoadStatus, WebDriverCommandMsg, WebDriverScriptCommand, WebView, WebViewBuilder,
};
use servo_base::generic_channel::{GenericReceiver, channel};
use servo_base::id::BrowsingContextId;
use servo_config::opts;
use tempfile::NamedTempFile;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{first_page_seen, page_limit, spin_for_at_most};

tests![test_webdriver_upload_gives_only_the_named_files];

/// The first element of the page that `selector` matches.
pub(crate) fn element(servo_test: &ServoTest, webview: &WebView, selector: &str) -> Option<String> {
    let (sender, receiver) = channel().expect("a channel");
    command(
        servo_test,
        webview,
        WebDriverScriptCommand::FindElementsCSSSelector(selector.to_owned(), sender),
    );
    answer(servo_test, receiver)
        .expect("the elements")
        .into_iter()
        .next()
}

/// Name the file at `path` for the file input `element`, as a session does.
pub(crate) fn name_file(servo_test: &ServoTest, webview: &WebView, element: String, path: &Path) {
    let (sender, receiver) = channel().expect("a channel");
    command(
        servo_test,
        webview,
        WebDriverScriptCommand::WillSendKeys(
            element,
            path.to_str().expect("a path").to_owned(),
            false,
            sender,
        ),
    );
    // `false`: it was a file input, so no keys are to be sent.
    assert!(matches!(answer(servo_test, receiver), Ok(false)));
}

/// Run the session's `command` in the page of `webview`.
fn command(servo_test: &ServoTest, webview: &WebView, command: WebDriverScriptCommand) {
    servo_test
        .servo()
        .execute_webdriver_command(WebDriverCommandMsg::ScriptCommand(
            BrowsingContextId::from(webview.id()),
            command,
        ));
}

/// The answer to a command.
fn answer<T>(servo_test: &ServoTest, receiver: GenericReceiver<T>) -> T
where
    T: for<'de> serde::Deserialize<'de> + serde::Serialize,
{
    let start = Instant::now();
    loop {
        if let Ok(answer) = receiver.try_recv() {
            return answer;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "no answer");
        spin_for_at_most(servo_test, Duration::from_millis(10), || true);
    }
}

fn file_holding(text: &str) -> NamedTempFile {
    let mut file = NamedTempFile::new().expect("a file");
    file.write_all(text.as_bytes())
        .expect("the file is written");
    file
}

fn test_webdriver_upload_gives_only_the_named_files() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        // As `--webdriver` sets it: a page's script has `selectFiles` too.
        preferences.dom_testing_html_input_element_select_files_enabled = true;
        builder.opts(opts).preferences(preferences)
    });
    let (_server, url) = make_server(
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let body = "<!DOCTYPE html><input type=file id=own><input type=file id=named>";
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.url().into_url())
        .build();
    spin_for_at_most(&servo_test, page_limit(Duration::from_secs(15)), || {
        webview.load_status() != LoadStatus::Complete
    });
    first_page_seen();

    let secret = file_holding("not for the page");
    let honest = file_holding("for the page");

    // The page names a path itself. The session did not.
    let path = secret.path().to_str().expect("a path");
    evaluate_javascript(
        &servo_test,
        webview.clone(),
        format!("document.getElementById('own').selectFiles(['{path}'])"),
    )
    .expect("the script runs");

    // The session names a path for the other input.
    let named = element(&servo_test, &webview, "#named").expect("the input");
    name_file(&servo_test, &webview, named, honest.path());

    let count = |id: &str| {
        evaluate_javascript(
            &servo_test,
            webview.clone(),
            format!("String(document.getElementById('{id}').files?.length ?? 0)"),
        )
    };
    assert_eq!(count("named"), Ok(JSValue::String("1".to_owned())));
    evaluate_javascript(
        &servo_test,
        webview.clone(),
        "document.getElementById('named').files[0].text().then(text => window.text = text); 0",
    )
    .expect("the script runs");
    let text = || evaluate_javascript(&servo_test, webview.clone(), "String(window.text)");
    let start = Instant::now();
    while text() != Ok(JSValue::String("for the page".to_owned())) {
        assert!(start.elapsed() < Duration::from_secs(10), "{:?}", text());
        spin_for_at_most(&servo_test, Duration::from_millis(10), || true);
    }

    // The page asked first: had it been given the file, it would have it by now.
    spin_for_at_most(&servo_test, Duration::from_millis(500), || true);
    assert_eq!(count("own"), Ok(JSValue::String("0".to_owned())));
}
