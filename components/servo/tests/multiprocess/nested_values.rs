// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How many values a page's script can put inside one another in what it sends to the first
//! process (issue #1482): the result of a script and a key of IndexedDB. At the most that is
//! allowed the value arrives, so it fits in a message with what is around it; one more is an
//! error of its own.

use std::rc::Rc;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{
    JSValue, JavaScriptEvaluationError, JavaScriptEvaluationResultSerializationError, Preferences,
    WebViewBuilder,
};

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};
use crate::wait_for_title;

tests![test_values_inside_one_another_up_to_the_most_allowed];

/// The most arrays inside one another in the result of a script, and in a key.
const MOST: usize = 100;

/// Stores a value under a key of `MOST` arrays inside one another and reads the key back, then
/// tries a key with one array more.
const KEYS: &str = r#"<!DOCTYPE html><title>reading</title><script>
const nested = count => {
    let value = [];
    for (let i = 1; i < count; i++) {
        value = [value];
    }
    return value;
};

const arraysIn = value => {
    let count = 0;
    for (; Array.isArray(value); value = value[0]) {
        count++;
    }
    return count;
};

const request = made => new Promise((resolve, reject) => {
    made.onsuccess = () => resolve(made.result);
    made.onerror = () => reject(made.error);
});

async function run() {
    const open = indexedDB.open('nested');
    open.onupgradeneeded = () => open.result.createObjectStore('values');
    const database = await request(open);
    const store = () => database.transaction('values', 'readwrite').objectStore('values');

    await request(store().put('value', nested(MOST)));
    const keys = await request(store().getAllKeys());
    const read = keys.map(arraysIn).join();

    let refused = 'stored';
    try {
        await request(store().put('value', nested(MOST + 1)));
    } catch (error) {
        refused = error.name;
    }
    return `${read} ${refused}`;
}

run().then(
    result => document.title = result,
    error => document.title = `error: ${error}`,
);
</script>"#;

/// A script whose result is `count` arrays inside one another. It is run more than once on one
/// page, so it declares nothing there.
fn nested_arrays(count: usize) -> String {
    format!(
        "(() => {{ let value = []; for (let i = 1; i < {count}; i++) {{ value = [value]; }} \
         return value; }})()"
    )
}

fn arrays_in(mut value: &JSValue) -> usize {
    let mut count = 0;
    while let JSValue::Array(items) = value {
        count += 1;
        match items.first() {
            Some(item) => value = item,
            None => break,
        }
    }
    count
}

fn test_values_inside_one_another_up_to_the_most_allowed() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        builder.preferences(Preferences {
            dom_indexeddb_enabled: true,
            ..Preferences::default()
        })
    });
    let page = KEYS.replace("MOST", &MOST.to_string());
    let (server, url) = make_server(
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(page.clone().into_bytes());
        },
    );

    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.join("/page").expect("a URL").into_url())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .build();
    let wanted = format!("{MOST} DataError");
    let read = wait_for_title(&servo_test, &webview, &wanted);
    let title = webview.page_title();
    assert!(read, "title: {title:?}, not {wanted:?}");

    let result = evaluate_javascript(&servo_test, webview.clone(), nested_arrays(MOST));
    assert_eq!(result.as_ref().map(arrays_in), Ok(MOST));
    assert_eq!(
        evaluate_javascript(&servo_test, webview.clone(), nested_arrays(MOST + 1)),
        Err(JavaScriptEvaluationError::SerializationError(
            JavaScriptEvaluationResultSerializationError::OtherJavaScriptError
        ))
    );
    let _ = server.close();
}
