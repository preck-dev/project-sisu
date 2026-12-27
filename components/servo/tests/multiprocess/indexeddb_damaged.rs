// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A damaged IndexedDB database gives the request an error and the storage thread goes on, and a
//! value that was read is let go with its request (issue #1603).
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
    test_indexeddb_damaged_databases,
    test_indexeddb_read_values_are_let_go,
];

/// What one run of the engine is to do: the name of a function of the page.
const STEP_VARIABLE: &str = "SERVO_TEST_DAMAGED_DATABASE_STEP";
const URL_VARIABLE: &str = "SERVO_TEST_DAMAGED_DATABASE_URL";
const STORAGE_VARIABLE: &str = "SERVO_TEST_DAMAGED_DATABASE_STORAGE";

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

function open(name, version, options) {
    const request = indexedDB.open(name, version);
    request.onupgradeneeded = () => request.result.createObjectStore('values', options);
    return done(request);
}

const values = (db, mode) => db.transaction('values', mode).objectStore('values');

async function outcome(reading) {
    try {
        await reading();
    } catch (error) {
        return error.name;
    }
    return 'a value';
}

async function expect(wanted, how, reading) {
    const got = await outcome(reading);
    if (got !== wanted) {
        throw new Error(`${how}: ${got} instead of ${wanted}`);
    }
}

// A number in `depth` arrays.
function nested(depth) {
    let key = 1;
    for (let i = 0; i < depth; i++) {
        key = [key];
    }
    return key;
}

async function store() {
    // The deepest key is stored and read back, a deeper one is no key.
    let db = await open('deep');
    await done(values(db, 'readwrite').put('deep', nested(100)));
    await expect('a value', 'the deepest key', () => done(values(db).getAllKeys()));
    await expect('DataError', 'a deeper key',
        () => done(values(db, 'readwrite').put('no', nested(101))));
    db.close();
    db = await open('damaged-key');
    await done(values(db, 'readwrite').put('text', 1));
    db.close();
    db = await open('damaged-key-path', 1, {keyPath: 'id'});
    await done(values(db, 'readwrite').put({id: 1}));
    db.close();
    const indexed = indexedDB.open('damaged-index');
    indexed.onupgradeneeded = () =>
        indexed.result.createObjectStore('values', {keyPath: 'id'}).createIndex('by-name', 'name');
    db = await done(indexed);
    await done(values(db, 'readwrite').put({id: 1, name: 'one'}));
    db.close();
    db = await open('cut-off');
    for (let key = 0; key < 100; key++) {
        await done(values(db, 'readwrite').put('long '.repeat(2000), key));
    }
    db.close();
    db = await open('damaged-names');
    db.close();
    db = await open('whole');
    await done(values(db, 'readwrite').put('kept', 1));
    db.close();
}

async function readDamaged() {
    let db = await open('damaged-key');
    const range = IDBKeyRange.upperBound(10);
    await expect('DataError', 'getKey', () => done(values(db).getKey(range)));
    await expect('DataError', 'getAllKeys', () => done(values(db).getAllKeys()));
    await expect('DataError', 'a cursor', () => done(values(db).openCursor()));
    db.close();

    db = await open('damaged-key-path');
    await expect('DataError', 'get', () => done(values(db).get(1)));
    await expect('DataError', 'getAll', () => done(values(db).getAll()));
    await expect('DataError', 'count', () => done(values(db).count()));
    db.close();
    // An upgrade reads the whole schema.
    await expect('OperationError', 'an upgrade', () => open('damaged-key-path', 2));

    // Without the path of its index the script has no key path to refuse a key beside the
    // value with, so storing is refused. Reading goes on.
    db = await open('damaged-index');
    await done(values(db).get(1));
    await expect('DataError', 'put with a damaged index',
        () => done(values(db, 'readwrite').put({id: 2, name: 'two'}, 2)));
    db.close();

    await expect('OperationError', 'the names of the stores', () => open('damaged-names'));

    await expect('OperationError', 'a cut-off file', async () => {
        const cut = await open('cut-off');
        await done(values(cut).getAll());
    });

    // The thread is still there for the others.
    db = await open('whole');
    const kept = await done(values(db).get(1));
    if (kept !== 'kept') {
        throw new Error(`the whole database: ${kept}`);
    }
    await done(values(db, 'readwrite').put('more', 2));
    db.close();
}

const task = () => new Promise(resolve => setTimeout(resolve, 0));

// Collect until no more than `wanted` blobs are kept.
async function letGo(wanted, how) {
    for (let attempt = 0; attempt < 50; attempt++) {
        await TestUtils.gc();
        await task();
        if (ServoTestUtils.keptBlobCount() <= wanted) {
            return;
        }
    }
    throw new Error(`${how}: ${ServoTestUtils.keptBlobCount()} blobs kept instead of ${wanted}`);
}

// Read the two stored blobs in every way. Nothing of what was read is returned.
async function readBlobs(db, before) {
    const read = [await done(values(db).get(1)), ...await done(values(db).getAll())];
    await new Promise((resolve, reject) => {
        const request = values(db).openCursor();
        request.onerror = () => reject(request.error);
        request.onsuccess = () => {
            const cursor = request.result;
            if (cursor === null) {
                return resolve();
            }
            read.push(cursor.value);
            cursor.continue();
        };
    });
    // Each reading made a blob of its own, which is kept while the page holds it.
    const made = ServoTestUtils.keptBlobCount() - before;
    if (read.length !== 5 || made !== 5) {
        throw new Error(`${read.length} values read, ${made} blobs made`);
    }
}

async function readAndLetGo() {
    const db = await open('collected');
    await done(values(db, 'readwrite').put(new Blob(['one']), 1));
    await done(values(db, 'readwrite').put(new Blob(['two']), 2));
    for (let i = 0; i < 5; i++) {
        await TestUtils.gc();
        await task();
    }
    const before = ServoTestUtils.keptBlobCount();

    await readBlobs(db, before);
    await letGo(before, 'after the transactions');

    // A transaction that the page holds does not hold what its finished requests read.
    window.held = db.transaction('values');
    await done(window.held.objectStore('values').get(1));
    await letGo(before, 'with the transaction held');
    db.close();
}

function run(step) {
    window.said = '';
    step().then(() => window.said = 'done', error => window.said = String(error));
}
</script>"#;

/// Run the function `step` of the page in the engine of this program.
fn run_step(url: Url, storage: PathBuf, multiprocess: bool, step: &str) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        opts.storage_directory = Some(storage);
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_indexeddb_enabled = true;
        preferences.dom_servo_helpers_enabled = true;
        preferences.dom_testutils_enabled = true;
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

fn page_url() -> (net::test_util::Server, Url) {
    let (server, url) = make_server(
        |_: HyperRequest<Incoming>, response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(PAGE.as_bytes().to_vec());
        },
    );
    (server, url.url().into_url())
}

fn test_indexeddb_read_values_are_let_go() {
    in_programs_of_their_own(
        "test_indexeddb_read_values_are_let_go",
        &["readAndLetGo"],
        |_| {},
    );
}

fn test_indexeddb_damaged_databases() {
    in_programs_of_their_own(
        "test_indexeddb_damaged_databases",
        &["store", "readDamaged"],
        damage,
    );
}

/// Run each of `steps` in a program of its own, all on one storage and origin. `between` is
/// called with the storage after the first. The server and an engine cannot be in one program:
/// both start the async runtime.
fn in_programs_of_their_own(test: &str, steps: &[&str], between: fn(&Path)) {
    if let Ok(step) = std::env::var(STEP_VARIABLE) {
        let url = Url::parse(&std::env::var(URL_VARIABLE).expect("the URL")).expect("a URL");
        let storage = PathBuf::from(std::env::var_os(STORAGE_VARIABLE).expect("the storage"));
        return run_step(url, storage, false, &step);
    }

    let storage = tempfile::tempdir().expect("A directory for the storage");
    let (_server, url) = page_url();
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
        if index == 0 {
            between(storage.path());
        }
    }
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

fn damage(storage: &Path) {
    let mut found = Vec::new();
    databases(storage, &mut found);
    let mut damaged = 0;
    for path in found {
        let connection = Connection::open(&path).expect("a database");
        // Other databases than those of IndexedDB have no such table.
        let Ok(name) = connection.query_row("SELECT name FROM database", [], |row| {
            row.get::<_, String>(0)
        }) else {
            continue;
        };
        let change = |statement: &str| {
            let changed = connection.execute(statement, []).expect("a change");
            assert_eq!(changed, 1, "{statement}");
        };
        match name.as_str() {
            // No type of key starts with 1, and no kind of key path is the 7th.
            "damaged-key" => change("UPDATE object_data SET key = x'01'"),
            "damaged-key-path" => change("UPDATE object_store SET key_path = x'07'"),
            "damaged-index" => change("UPDATE object_store_index SET key_path = x'07'"),
            "damaged-names" => change("UPDATE object_store SET name = x'07'"),
            "cut-off" => {
                // What is still in the journal goes to the file first.
                connection
                    .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
                    .expect("a checkpoint");
                drop(connection);
                let file = std::fs::OpenOptions::new()
                    .write(true)
                    .open(&path)
                    .expect("the file");
                let length = file.metadata().expect("its length").len();
                assert!(length > 500_000, "{length}");
                file.set_len(length / 2).expect("a shorter file");
            },
            _ => continue,
        }
        damaged += 1;
    }
    assert_eq!(damaged, 5);
}
