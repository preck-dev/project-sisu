// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `performance.measure` takes every name of `PerformanceTiming` as a mark (issue #2789).

use std::rc::Rc;

use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::header::{CONTENT_TYPE, HeaderValue};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{JSValue, WebViewBuilder};

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};

/// Gives the names whose measure does not agree with `performance.timing`. A name with no time
/// is an `InvalidAccessError`.
const CHECK: &str = r#"(() => {
    const timing = performance.timing;
    const wrong = [];
    let measured = 0;
    for (const name in PerformanceTiming.prototype) {
        if (name === 'toJSON') continue;
        const time = timing[name];
        try {
            const start = performance.measure('from ' + name, name).startTime;
            measured++;
            if (!time || Math.abs(start - (time - timing.navigationStart)) > 2)
                wrong.push(`${name} starts at ${start}`);
        } catch (error) {
            if (time || error.name !== 'InvalidAccessError')
                wrong.push(`${name}: ${error.name}: ${error.message}`);
        }
    }
    for (const name of ['fetchStart', 'requestStart', 'responseStart', 'domLoading'])
        if (!timing[name]) wrong.push(`${name} has no time`);
    // The names in the options of a measure.
    try {
        const between = performance.measure('between', {start: 'fetchStart', end: 'responseStart'});
        if (Math.abs(between.duration - (timing.responseStart - timing.fetchStart)) > 2)
            wrong.push(`between takes ${between.duration}`);
    } catch (error) {
        wrong.push(`between: ${error.message}`);
    }
    // A mark may not take such a name: the standard asks for a SyntaxError.
    try {
        performance.mark('fetchStart');
        wrong.push('a mark named fetchStart');
    } catch (error) {
        if (error.name !== 'SyntaxError') wrong.push(`mark: ${error.name}`);
    }
    if (measured < 10) wrong.push(`only ${measured} names measured`);
    return wrong.join('; ');
})()"#;

#[test]
fn test_measure_takes_the_names_of_performance_timing() {
    // The engine comes first: it starts the network's runtime itself.
    let servo_test = ServoTest::new();
    let (_server, url) = make_server(
        |_: HyperRequest<Incoming>, response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(b"<!DOCTYPE html><p>A page</p>".to_vec());
        },
    );
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(url.url().into_url())
        .build();

    assert_eq!(
        evaluate_javascript(&servo_test, webview, CHECK),
        Ok(JSValue::String(String::new()))
    );
}
