/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Javascript Evaluator API unit tests.
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use http::header::USER_AGENT;
use http::{HeaderName, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{JSValue, JavaScriptEvaluationError, LoadStatus, Preferences, WebViewBuilder};

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};

#[test]
fn test_evaluate_javascript_basic() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .build();

    let result = evaluate_javascript(&servo_test, webview.clone(), "undefined");
    assert_eq!(result, Ok(JSValue::Undefined));

    let result = evaluate_javascript(&servo_test, webview.clone(), "null");
    assert_eq!(result, Ok(JSValue::Null));

    let result = evaluate_javascript(&servo_test, webview.clone(), "42");
    assert_eq!(result, Ok(JSValue::Number(42.0)));

    let result = evaluate_javascript(&servo_test, webview.clone(), "3 + 4");
    assert_eq!(result, Ok(JSValue::Number(7.0)));

    let result = evaluate_javascript(&servo_test, webview.clone(), "'abc' + 'def'");
    assert_eq!(result, Ok(JSValue::String("abcdef".into())));

    let result = evaluate_javascript(&servo_test, webview.clone(), "let foo = {blah: 123}; foo");
    assert!(matches!(result, Ok(JSValue::Object(_))));
    if let Ok(JSValue::Object(values)) = result {
        assert_eq!(values.len(), 1);
        assert_eq!(values.get("blah"), Some(&JSValue::Number(123.0)));
    }

    let result = evaluate_javascript(&servo_test, webview.clone(), "[1, 2, 3, 4]");
    let expected = JSValue::Array(vec![
        JSValue::Number(1.0),
        JSValue::Number(2.0),
        JSValue::Number(3.0),
        JSValue::Number(4.0),
    ]);
    assert_eq!(result, Ok(expected));

    let result = evaluate_javascript(&servo_test, webview.clone(), "window");
    assert!(matches!(result, Ok(JSValue::Window(..))));

    let result = evaluate_javascript(&servo_test, webview.clone(), "document.body");
    assert!(matches!(result, Ok(JSValue::Element(..))));

    let result = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "document.body.attachShadow({mode: 'open'})",
    );
    assert!(matches!(result, Ok(JSValue::ShadowRoot(..))));

    let result = evaluate_javascript(&servo_test, webview.clone(), "document.body.shadowRoot");
    assert!(matches!(result, Ok(JSValue::ShadowRoot(..))));

    let result = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "document.body.innerHTML += '<iframe>'; frames[0]",
    );
    assert!(matches!(result, Ok(JSValue::Frame(..))));

    let result = evaluate_javascript(&servo_test, webview.clone(), "lettt badsyntax = 123");
    assert_eq!(result, Err(JavaScriptEvaluationError::CompilationFailure));

    let result = evaluate_javascript(&servo_test, webview.clone(), "throw new Error()");
    assert!(matches!(
        result,
        Err(JavaScriptEvaluationError::EvaluationFailure(_))
    ));
}

#[test]
fn test_evaluate_javascript_panic() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .build();

    let input = "location";
    let result = evaluate_javascript(&servo_test, webview.clone(), input);
    assert!(matches!(result, Ok(JSValue::Object(..))));
}

#[test]
fn test_user_agent_header_and_navigator_agree() {
    let servo_test = ServoTest::new();

    static MESSAGE: &'static [u8] = b"<!DOCTYPE html><p>page</p>";
    let sent = Arc::new(Mutex::new(Vec::new()));
    let sent_by_server = sent.clone();
    let handler =
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            sent_by_server
                .lock()
                .unwrap()
                .push(request.headers().get(USER_AGENT).cloned());
            *response.body_mut() = make_body(MESSAGE.to_vec());
        };
    let (server, url) = make_server(handler);

    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url.url().into_url())
        .build();
    servo_test.spin(|| webview.load_status() != LoadStatus::Complete);
    server.close();

    let result = evaluate_javascript(&servo_test, webview.clone(), "navigator.userAgent");
    let Ok(JSValue::String(navigator)) = result else {
        panic!("navigator.userAgent is not a string: {result:?}");
    };
    let sent = sent.lock().unwrap();
    assert!(!sent.is_empty());
    for header in sent.iter() {
        let header = header.as_ref().expect("a request without User-Agent");
        assert_eq!(header.to_str().expect("a readable User-Agent"), navigator);
    }
    assert_eq!(navigator, Preferences::default().user_agent);

    // The token and what `navigator` says about "Gecko" are the same claim.
    let result = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "navigator.product + '/' + navigator.productSub",
    );
    assert_eq!(result, Ok(JSValue::String("Gecko/20100101".into())));
    assert!(navigator.contains(" Gecko/20100101 "), "{navigator:?}");
}

#[test]
fn runs_in_csp_restricted() {
    let servo_test = ServoTest::new();

    static MESSAGE: &'static [u8] = b"<!DOCTYPE html><p id=\"para\">Some text here</p>";
    let handler =
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            println!("Request");
            response.headers_mut().insert(
                HeaderName::from_static("content-security-policy"),
                HeaderValue::from_static("sandbox"),
            );
            *response.body_mut() = make_body(MESSAGE.to_vec());
        };
    let (server, url) = make_server(handler);

    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url.url().into_url())
        .build();
    servo_test.spin(|| webview.url() != Some(url.url().into_url()));
    server.close();

    let result = evaluate_javascript(&servo_test, webview.clone(), "document.readyState");
    assert_eq!(result, Ok(JSValue::String("complete".into())));
}

/// A blob without a type answers with an empty `Content-Type`; as a document it must not be
/// sniffed into HTML, which would run it in the origin of the page that made it (issue #1161).
#[test]
fn test_a_blob_without_a_type_is_shown_as_text() {
    let servo_test = ServoTest::new();
    let (server, url) = make_server(
        |_: HyperRequest<Incoming>, response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            response.headers_mut().insert(
                http::header::CONTENT_TYPE,
                HeaderValue::from_static("text/html"),
            );
            *response.body_mut() = make_body(
                b"<body><script>
                    const frame = document.createElement('iframe');
                    // The empty page that a new frame holds first may tell of itself too.
                    frame.onload = () => {
                        if (frame.contentDocument.URL.startsWith('blob:'))
                            window.shown = frame.contentDocument.contentType;
                    };
                    frame.src = URL.createObjectURL(new Blob(['<p>data</p>']));
                    document.body.append(frame);
                </script>"
                    .to_vec(),
            );
        },
    );

    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url.url().into_url())
        .build();
    servo_test.spin(|| webview.load_status() != LoadStatus::Complete);

    let shown = || evaluate_javascript(&servo_test, webview.clone(), "window.shown || ''");
    servo_test.spin(|| shown() == Ok(JSValue::String(String::new())));
    server.close();
    assert_eq!(shown(), Ok(JSValue::String("text/plain".into())));
}

/// `Error.isError` is true for an object of an interface that inherits from `DOMException`
/// (Web IDL). Asked of Boa only.
#[cfg(not(feature = "spidermonkey"))]
#[test]
fn test_quota_exceeded_error_is_an_error() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .build();

    let result = evaluate_javascript(
        &servo_test,
        webview,
        "Error.isError(new QuotaExceededError())",
    );
    assert_eq!(result, Ok(JSValue::Boolean(true)));
}
