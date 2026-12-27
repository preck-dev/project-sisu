// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A page with very many IndexedDB requests at once is not left waiting (issue #1628): with
//! several processes, each request beyond what the first process holds gets an error.

use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{JSValue, LoadStatus, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{first_page_seen, page_limit, spin_for_at_most};

tests![test_indexeddb_many_requests_at_once];

const PAGE: &str = r#"<!DOCTYPE html><script>
// Well over what the first process holds for one content process, and no more: the debug
// builds of CI are slow with many transactions.
const MANY = 1000;

function open() {
    return new Promise((resolve, reject) => {
        const request = indexedDB.open('many');
        request.onupgradeneeded = () => request.result.createObjectStore('values');
        request.onsuccess = () => resolve(request.result);
        request.onerror = () => reject(request.error);
    });
}

// Resolves when the transaction has ended, with how.
const ended = transaction => new Promise(resolve => {
    transaction.oncomplete = () => resolve('complete');
    transaction.onabort = () => resolve('abort');
});

// Resolves with 'success' or the name of the error, when the request has been answered.
function answered(request, keep) {
    return new Promise(resolve => {
        request.onsuccess = () => resolve('success');
        request.onerror = event => {
            if (keep) {
                event.preventDefault();
            }
            resolve(request.error.name);
        };
    });
}

function check(condition, what) {
    if (!condition) {
        throw new Error(what);
    }
}

// A transaction that stays alive until `stop` is called, so that the requests of later ones
// that write the same store are all under way at once.
function blocker(db) {
    const transaction = db.transaction('values', 'readwrite');
    const store = transaction.objectStore('values');
    let stopped = false;
    const next = () => {
        if (!stopped) {
            const request = store.get('blocker');
            request.onsuccess = next;
            request.onerror = event => {
                event.preventDefault();
                stopped = true;
            };
        }
    };
    next();
    return () => stopped = true;
}

async function oneTransaction(db, keep) {
    const stop = blocker(db);
    const transaction = db.transaction('values', 'readwrite');
    const end = ended(transaction);
    const store = transaction.objectStore('values');
    const answers = [];
    for (let i = 0; i < MANY; i++) {
        const answer = answered(store.put(i, i), keep);
        // The first error is for a request over the bound: the others are all made by then.
        answer.then(how => how !== 'success' && stop());
        answers.push(answer);
    }
    const all = await Promise.all(answers);
    const successes = all.filter(how => how === 'success').length;
    const refused = all.filter(how => how === 'QuotaExceededError').length;
    const aborted = all.filter(how => how === 'AbortError').length;
    check(successes + refused + aborted === MANY, `answers: ${[...new Set(all)]}`);
    check(refused > 0, 'none was over the bound');
    return [await end, successes, aborted];
}

async function manyTransactions(db) {
    const stop = blocker(db);
    const answers = [];
    const ends = [];
    for (let i = 0; i < MANY; i++) {
        const transaction = db.transaction('values', 'readwrite');
        ends.push(ended(transaction));
        const answer = answered(transaction.objectStore('values').get(i), false);
        answer.then(how => how !== 'success' && stop());
        answers.push(answer);
    }
    await Promise.all(answers);
    await Promise.all(ends);
}

function count(db) {
    return new Promise((resolve, reject) => {
        const request = db.transaction('values').objectStore('values').count();
        request.onsuccess = () => resolve(request.result);
        request.onerror = () => reject(request.error);
    });
}

async function run() {
    const db = await open();

    // The page goes on after an error: the others are stored.
    const [kept, stored] = await oneTransaction(db, true);
    check(kept === 'complete', `the errors were handled, and the transaction: ${kept}`);
    check(stored > 0, 'none was stored');
    check(await count(db) === stored, `${await count(db)} stored, ${stored} successes`);

    // It does not handle the error: the transaction ends, and the requests that the storage
    // thread had not run are answered too.
    const [unkept, , aborted] = await oneTransaction(db, false);
    check(unkept === 'abort', `the transaction: ${unkept}`);
    check(aborted > 0, 'no request was waiting when the transaction was aborted');

    await manyTransactions(db);

    // And the database can be used as before.
    check(await count(db) >= stored, 'the database is gone');
}

window.said = '';
run().then(() => window.said = 'done', error => window.said = String(error));
</script>"#;

fn test_indexeddb_many_requests_at_once() {
    let storage = tempfile::tempdir().expect("A directory for the storage");
    let directory = storage.path().to_path_buf();
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        opts.storage_directory = Some(directory);
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_indexeddb_enabled = true;
        builder.opts(opts).preferences(preferences)
    });
    // After the engine: it starts the async runtime, which the server then uses.
    let (_server, url) = make_server(
        |_: HyperRequest<Incoming>, response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(PAGE.as_bytes().to_vec());
        },
    );
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.url().into_url())
        .build();
    spin_for_at_most(&servo_test, page_limit(Duration::from_secs(15)), || {
        webview.load_status() != LoadStatus::Complete
    });
    first_page_seen();

    let mut said = Ok(JSValue::String(String::new()));
    for _ in 0..6000 {
        said = evaluate_javascript(&servo_test, webview.clone(), "window.said");
        if said != Ok(JSValue::String(String::new())) {
            break;
        }
        spin_for_at_most(&servo_test, Duration::from_millis(10), || true);
    }
    assert_eq!(said, Ok(JSValue::String("done".to_owned())));
}
