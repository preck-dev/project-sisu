// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The functions of an IndexedDB index, unique indexes, and what is done with stored data of
//! another form (issue #2766).
//!
//! An engine starts once in a program, so each run of it here is a program of its own, and the
//! program that starts them keeps the server, and with it the origin.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use rusqlite::Connection;
use servo::{JSValue, LoadStatus, WebViewBuilder};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{first_page_seen, page_limit, spin_for_at_most};

tests![
    test_indexeddb_index_functions,
    test_indexeddb_data_of_another_form,
];

const STEP_VARIABLE: &str = "SERVO_TEST_INDEX_STEP";
const URL_VARIABLE: &str = "SERVO_TEST_INDEX_URL";
const STORAGE_VARIABLE: &str = "SERVO_TEST_INDEX_STORAGE";

const PAGE: &str = r#"<!DOCTYPE html><script>
function done(request) {
    return new Promise((resolve, reject) => {
        request.onsuccess = () => resolve(request.result);
        request.onerror = event => {
            event.preventDefault();
            reject(request.error);
        };
    });
}

function ended(transaction) {
    return new Promise(resolve => {
        transaction.oncomplete = () => resolve('complete');
        transaction.onabort = () => resolve(transaction.error.name);
    });
}

function open(name, version, upgrade) {
    const request = indexedDB.open(name, version);
    request.onupgradeneeded = () => upgrade?.(request.result, request.transaction);
    return done(request);
}

function same(got, wanted, how) {
    if (JSON.stringify(got) !== JSON.stringify(wanted)) {
        throw new Error(`${how}: ${JSON.stringify(got)} instead of ${JSON.stringify(wanted)}`);
    }
}

async function failure(reading) {
    try {
        await reading();
    } catch (error) {
        return error.name;
    }
    return 'nothing';
}

function walk(request) {
    return new Promise((resolve, reject) => {
        const found = [];
        request.onerror = () => reject(request.error);
        request.onsuccess = () => {
            const cursor = request.result;
            if (cursor === null) {
                return resolve(found);
            }
            found.push([cursor.key, cursor.primaryKey]);
            cursor.continue();
        };
    });
}

const store = (db, mode = 'readonly') => db.transaction('people', mode).objectStore('people');

async function functions() {
    let early;
    const db = await open('functions', 1, db => {
        const people = db.createObjectStore('people', {keyPath: 'id'});
        people.put({id: 1, name: 'bo', mail: 'bo@x', tags: ['b', 'a', 'b', {}]});
        people.put({id: 2, name: 'al', mail: 'al@x', tags: 'c'});
        // Made after records: filled from them, and usable at once.
        people.createIndex('name', 'name');
        early = done(people.index('name').get('al'));
        people.createIndex('mail', 'mail', {unique: true});
        people.createIndex('tags', 'tags', {multiEntry: true});
        people.put({id: 3, name: 'bo', mail: 'cy@x'});
    });
    same((await early).id, 2, 'get right after createIndex');

    const index = name => store(db).index(name);
    same((await done(index('name').get('bo'))).id, 1, 'get');
    same(await done(index('name').get('none')) === undefined, true, 'get of nothing');
    same(await done(index('name').getKey(IDBKeyRange.lowerBound('b'))), 1, 'getKey');
    same((await done(index('name').getAll())).map(r => r.id), [2, 1, 3], 'getAll');
    same((await done(index('name').getAll('bo', 1))).map(r => r.id), [1], 'getAll, count');
    same((await done(index('name').getAll(null, 0))).length, 3, 'getAll, count 0');
    same(await done(index('name').getAllKeys('bo')), [1, 3], 'getAllKeys');
    same(await done(index('name').count()), 3, 'count');
    same(await done(index('name').count('bo')), 2, 'count of a key');
    same(await done(index('tags').count()), 3, 'count of a multiEntry index');
    same(await done(index('tags').getAllKeys()), [1, 1, 2], 'keys of a multiEntry index');
    same(await walk(index('name').openCursor()), [['al', 2], ['bo', 1], ['bo', 3]], 'cursor');
    same(await walk(index('name').openKeyCursor(null, 'prevunique')), [['bo', 1], ['al', 2]],
        'key cursor');
    same(await failure(() => done(index('name').get(null))), 'DataError', 'get(null)');

    // A unique index refuses the second value, and nothing of the record is written.
    same(await failure(() => done(store(db, 'readwrite').add({id: 4, name: 'di', mail: 'al@x'}))),
        'ConstraintError', 'add');
    same(await failure(() => done(store(db, 'readwrite').put({id: 1, name: 'ed', mail: 'al@x'}))),
        'ConstraintError', 'put over another record');
    same(await done(store(db).count()), 3, 'records after the refusals');
    same(await done(index('name').getAllKeys()), [2, 1, 3], 'index after the refusals');
    // Its own value is no second one.
    await done(store(db, 'readwrite').put({id: 2, name: 'al', mail: 'al@x'}));
    // Deleting and clearing take the entries with them, and free the values.
    await done(store(db, 'readwrite').delete(2));
    same(await done(index('mail').getKey('al@x')) === undefined, true, 'after delete');
    await done(store(db, 'readwrite').add({id: 5, name: 'al', mail: 'al@x'}));
    const transaction = db.transaction('people', 'readwrite');
    const updated = new Promise(resolve => {
        const request = transaction.objectStore('people').index('name').openCursor('al');
        request.onsuccess = () => resolve(done(request.result.update(
            {id: 5, name: 'zed', mail: 'al@x'})));
    });
    await updated;
    same(await done(index('name').getKey('zed')), 5, 'after update through the index');
    await done(store(db, 'readwrite').clear());
    same(await done(index('name').count()), 0, 'after clear');
    db.close();

    // Records that already break a unique index abort the upgrade.
    (await open('duplicates', 1, db => {
        const people = db.createObjectStore('people', {autoIncrement: true});
        people.put({name: 'bo'});
        people.put({name: 'bo'});
    })).close();
    const request = indexedDB.open('duplicates', 2);
    let later, end;
    request.onupgradeneeded = () => {
        const people = request.transaction.objectStore('people');
        people.createIndex('name', 'name', {unique: true});
        later = failure(() => done(people.count()));
        end = ended(request.transaction);
    };
    same(await failure(() => done(request)), 'AbortError', 'the open request');
    same(await end, 'ConstraintError', 'the upgrade');
    same(await later, 'AbortError', 'a request that waited for the index');
}

async function fill() {
    for (const name of ['newer', 'older', 'engine', 'wrapper']) {
        const db = await open(name, 1, db => db.createObjectStore('people'));
        await done(store(db, 'readwrite').put('kept', 1));
        db.close();
    }
}

async function control() {
    // The record reads as it was written before its wrapper is changed.
    const db = await open('wrapper');
    same(await done(store(db).get(1)), 'kept', 'before the change');
    db.close();
}

async function read() {
    // A newer form is refused each time and stays.
    for (let i = 0; i < 2; i++) {
        same(await failure(() => open('newer')), 'OperationError', 'a newer form');
    }
    // An older form and the other engine are refused once, and the site starts anew.
    for (const name of ['older', 'engine']) {
        same(await failure(() => open(name)), 'OperationError', name);
        let upgraded = false;
        const db = await open(name, undefined, db => {
            upgraded = true;
            db.createObjectStore('people');
        });
        same([upgraded, db.version], [true, 1], `${name}, anew`);
        same(await done(store(db).count()), 0, `${name}, empty`);
        db.close();
    }
    // A value in another wrapper is not read as something else.
    const db = await open('wrapper');
    same(await failure(() => done(store(db).get(1))), 'NotReadableError', 'another wrapper');
    db.close();
}

function run(step) {
    window.said = '';
    step().then(() => window.said = 'done', error => window.said = String(error));
}
</script>"#;

fn run_step(step: &str) {
    let url = Url::parse(&std::env::var(URL_VARIABLE).expect("the URL")).expect("a URL");
    let storage = PathBuf::from(std::env::var_os(STORAGE_VARIABLE).expect("the storage"));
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

/// Run each of `steps` in a program of its own, all on one storage and origin. `between` is
/// called with the storage before the last of several.
fn in_programs_of_their_own(test: &str, steps: &[&str], between: fn(&Path)) {
    if let Ok(step) = std::env::var(STEP_VARIABLE) {
        return run_step(&step);
    }

    let storage = tempfile::tempdir().expect("A directory for the storage");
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
    for (index, step) in steps.iter().enumerate() {
        let status = Command::new(&program)
            .arg(test)
            .env(STEP_VARIABLE, step)
            .env(URL_VARIABLE, url.as_str())
            .env(STORAGE_VARIABLE, storage.path())
            .status()
            .expect("The test program should be able to start itself");
        assert!(status.success(), "{step} failed: {status}");
        if index + 2 == steps.len() {
            between(storage.path());
        }
    }
}

fn test_indexeddb_index_functions() {
    in_programs_of_their_own("test_indexeddb_index_functions", &["functions"], |_| {});
}

fn test_indexeddb_data_of_another_form() {
    in_programs_of_their_own(
        "test_indexeddb_data_of_another_form",
        &["fill", "control", "read"],
        change_the_form,
    );
}

/// The databases of the engine under `directory`.
fn databases(directory: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(directory).expect("a directory").flatten() {
        let path = entry.path();
        if path.is_dir() {
            databases(&path, found);
        } else if std::fs::read(&path).is_ok_and(|bytes| bytes.starts_with(b"SQLite format 3\0")) {
            found.push(path);
        }
    }
}

fn change_the_form(storage: &Path) {
    let mut found = Vec::new();
    databases(storage, &mut found);
    let mut changed = 0;
    for path in found {
        let connection = Connection::open(&path).expect("a database");
        // Other databases than those of IndexedDB have no such table.
        let Ok(name) = connection.query_row("SELECT name FROM database", [], |row| {
            row.get::<_, String>(0)
        }) else {
            continue;
        };
        match name.as_str() {
            "newer" => connection.execute_batch("PRAGMA user_version = 1000"),
            "older" => connection.execute_batch("PRAGMA user_version = 0"),
            "engine" => connection.execute_batch("UPDATE database SET engine = 'another'"),
            "wrapper" => {
                // The third byte of a record is the version of its wrapper. Only that byte may
                // differ afterwards, or the value inside would be unreadable by itself. It is
                // changed here: put together with `||` in SQL, the record came out a byte short.
                let mut data: Vec<u8> = connection
                    .query_row("SELECT data FROM object_data", [], |row| row.get(0))
                    .expect("the record");
                assert_eq!(data[..3], *b"PV\x01");
                data[2] = 0x7f;
                connection
                    .execute("UPDATE object_data SET data = ?1", [data])
                    .map(drop)
            },
            _ => continue,
        }
        .expect("a change");
        changed += 1;
    }
    assert_eq!(changed, 4);
}
