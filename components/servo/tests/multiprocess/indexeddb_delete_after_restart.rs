// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `deleteDatabase()` deletes a database that nothing has opened since the browser started
//! (issue #2759).
//!
//! An engine starts once in a program, so each run of it here is a program of its own, and the
//! program that starts them keeps the server, and with it the origin.

use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{JSValue, LoadStatus, WebViewBuilder};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{first_page_seen, page_limit, spin_for_at_most};

tests![test_indexeddb_delete_after_restart];

/// What one run of the engine is to do: the name of a function of the page.
const STEP_VARIABLE: &str = "SERVO_TEST_DELETE_DATABASE_STEP";
const URL_VARIABLE: &str = "SERVO_TEST_DELETE_DATABASE_URL";
const STORAGE_VARIABLE: &str = "SERVO_TEST_DELETE_DATABASE_STORAGE";

const PAGE: &str = r#"<!DOCTYPE html><script>
function done(request) {
    return new Promise((resolve, reject) => {
        request.onsuccess = event => resolve(event);
        request.onerror = () => reject(request.error);
    });
}

function expect(what, got, wanted) {
    if (got !== wanted) {
        throw new Error(`${what}: ${got} instead of ${wanted}`);
    }
}

async function store() {
    const request = indexedDB.open('stored', 3);
    request.onupgradeneeded = () => request.result.createObjectStore('values');
    const db = (await done(request)).target.result;
    const transaction = db.transaction('values', 'readwrite');
    transaction.objectStore('values').put('private', 1);
    await new Promise(resolve => transaction.oncomplete = resolve);
    db.close();
}

async function remove() {
    // The first thing that this run of the browser asks of the database.
    let event = await done(indexedDB.deleteDatabase('stored'));
    expect('the version of the deleted database', event.oldVersion, 3);
    event = await done(indexedDB.deleteDatabase('never made'));
    expect('the version of no database', event.oldVersion, 0);
}

async function gone() {
    const db = (await done(indexedDB.open('stored'))).target.result;
    expect('the version afterwards', db.version, 1);
    expect('the stores afterwards', db.objectStoreNames.length, 0);
    db.close();
}

function run(step) {
    window.said = '';
    step().then(() => window.said = 'done', error => window.said = String(error));
}
</script>"#;

/// Run the function `step` of the page in the engine of this program.
fn run_step(url: Url, storage: PathBuf, step: &str) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.storage_directory = Some(storage);
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_indexeddb_enabled = true;
        builder.opts(opts).preferences(preferences)
    });
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url)
        .build();
    spin_for_at_most(&servo_test, page_limit(Duration::from_secs(15)), || {
        webview.load_status() != LoadStatus::Complete
    });
    first_page_seen();

    evaluate_javascript(&servo_test, webview.clone(), format!("run({step}); null"))
        .expect("the script runs");
    let mut said = Ok(JSValue::String(String::new()));
    for _ in 0..3000 {
        said = evaluate_javascript(&servo_test, webview.clone(), "window.said");
        if said != Ok(JSValue::String(String::new())) {
            break;
        }
        spin_for_at_most(&servo_test, Duration::from_millis(10), || true);
    }
    assert_eq!(said, Ok(JSValue::String("done".to_owned())), "{step}");
}

fn test_indexeddb_delete_after_restart() {
    if let Ok(step) = std::env::var(STEP_VARIABLE) {
        let url = Url::parse(&std::env::var(URL_VARIABLE).expect("the URL")).expect("a URL");
        let storage = PathBuf::from(std::env::var_os(STORAGE_VARIABLE).expect("the storage"));
        return run_step(url, storage, &step);
    }

    let storage = tempfile::tempdir().expect("A directory for the storage");
    // The server and an engine cannot be in one program: both start the async runtime.
    let (_server, url) = make_server(
        |_: HyperRequest<Incoming>, response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(PAGE.as_bytes().to_vec());
        },
    );
    let url = url.url().into_url();
    let program = std::env::current_exe().expect("The test program should know its path");
    for step in ["store", "remove", "gone"] {
        let status = Command::new(&program)
            .arg("test_indexeddb_delete_after_restart")
            .env(STEP_VARIABLE, step)
            .env(URL_VARIABLE, url.as_str())
            .env(STORAGE_VARIABLE, storage.path())
            .status()
            .expect("The test program should be able to start itself");
        assert!(status.success(), "{step} failed: {status}");
    }
}
