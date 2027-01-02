// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! An IndexedDB transaction is all or nothing: one that is aborted, whose page goes away or whose
//! browser is stopped in the middle of it leaves the database as it was (issue #2759).
//!
//! An engine starts once in a program, so each run of it here is a program of its own, and the
//! program that starts them keeps the server, and with it the origin. The runs that are to be
//! stopped in the middle are killed by that program.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{Server, make_body, make_server};
use servo::{JSValue, LoadStatus, WebViewBuilder};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{first_page_seen, page_limit, spin_for_at_most};

tests![test_indexeddb_rollback, test_indexeddb_left_by_a_link];

/// What one run of the engine is to do: the name of a function of the page.
const STEP_VARIABLE: &str = "SERVO_TEST_ROLLBACK_STEP";
const URL_VARIABLE: &str = "SERVO_TEST_ROLLBACK_URL";
const STORAGE_VARIABLE: &str = "SERVO_TEST_ROLLBACK_STORAGE";
/// The file that a run which is to be killed makes when it is in the middle of its transaction.
const MARKER_VARIABLE: &str = "SERVO_TEST_ROLLBACK_MARKER";

const PAGE: &str = r#"<!DOCTYPE html><body><script>
function done(request) {
    return new Promise((resolve, reject) => {
        request.onsuccess = () => resolve(request.result);
        request.onerror = event => {
            event.preventDefault();
            reject(request.error);
        };
    });
}

// 'complete' or 'abort', as the transaction ends.
function end(transaction) {
    return new Promise(resolve => {
        transaction.oncomplete = () => resolve('complete');
        transaction.onabort = () => resolve('abort');
    });
}

function expect(what, got, wanted) {
    got = JSON.stringify(got);
    wanted = JSON.stringify(wanted);
    if (got !== wanted) {
        throw new Error(`${what}: ${got} instead of ${wanted}`);
    }
}

const open = (version, upgrade) => {
    const request = indexedDB.open('rollback', version);
    request.onupgradeneeded = () => upgrade(request.result, request.transaction);
    return done(request);
};

const values = (db, mode) => db.transaction('values', mode).objectStore('values');

// Ask for one record after the other, so that the transaction of `store` does not commit.
function hold(store, held) {
    if (held.released) {
        return;
    }
    store.get(1).onsuccess = () => hold(store, held);
}

// More than SQLite keeps in its cache, so that some of it is in the files before the commit.
const large = () => 'x'.repeat(1 << 20);

async function store() {
    const db = await open(1, db => {
        db.createObjectStore('values', {autoIncrement: true});
        db.createObjectStore('other');
    });
    const transaction = db.transaction('values', 'readwrite');
    transaction.objectStore('values').put('old', 1);
    expect('the first transaction', await end(transaction), 'complete');
}

// Killed in here.
async function halfWrite() {
    const db = await open();
    const records = values(db, 'readwrite');
    records.put('new', 1);
    for (let i = 0; i < 12; i++) {
        records.add(large());
    }
    await done(records.count());
    hold(records, {});
}

async function afterWrite() {
    const db = await open();
    expect('the record', await done(values(db).get(1)), 'old');
    expect('the records', await done(values(db).count()), 1);
}

// Killed in here.
async function halfUpgrade() {
    await new Promise((resolve, reject) => {
        open(2, (db, transaction) => {
            db.createObjectStore('late');
            db.deleteObjectStore('other');
            const records = transaction.objectStore('values');
            records.clear().onsuccess = () => {
                resolve();
                hold(records, {});
            };
        }).catch(reject);
    });
}

async function afterUpgrade() {
    const db = await open();
    expect('the version', db.version, 1);
    expect('the stores', [...db.objectStoreNames], ['other', 'values']);
    expect('the records after the upgrade', await done(values(db).count()), 1);
}

async function aborted() {
    const db = await open();

    let transaction = db.transaction('values', 'readwrite');
    let ended = end(transaction);
    await done(transaction.objectStore('values').put('new', 1));
    await done(transaction.objectStore('values').add('second'));
    transaction.abort();
    expect('abort()', await ended, 'abort');
    expect('the record after abort()', await done(values(db).get(1)), 'old');
    expect('the records after abort()', await done(values(db).count()), 1);

    // A request that fails, and whose error nothing handles, takes the writes before it along.
    transaction = db.transaction('values', 'readwrite');
    ended = end(transaction);
    transaction.objectStore('values').put('new', 5);
    transaction.objectStore('values').add('taken', 1);
    expect('an error', await ended, 'abort');
    expect('the records after an error', await done(values(db).count()), 1);

    // The numbers that the aborted transactions took are free again.
    transaction = db.transaction('values', 'readwrite');
    ended = end(transaction);
    expect('the next key', await done(transaction.objectStore('values').add('second')), 2);
    expect('the second record', await ended, 'complete');
}

async function meanwhile() {
    const db = await open();
    const transaction = db.transaction('values', 'readwrite');
    const ended = end(transaction);
    const records = transaction.objectStore('values');
    const held = {};
    await new Promise(resolve => records.put('changed', 1).onsuccess = () => {
        hold(records, held);
        resolve();
    });

    at('reading beside');
    // Another store can be read at once, and written when this transaction has ended.
    expect('reading beside a writer',
        await done(db.transaction('other').objectStore('other').count()), 0);
    const other = db.transaction('other', 'readwrite');
    let first;
    const otherEnded = end(other).then(how => {
        first = first || 'other';
        return how;
    });
    ended.then(() => first = first || 'writer');
    other.objectStore('other').put('beside', 1);
    await new Promise(resolve => setTimeout(resolve, 200));
    at('releasing the writer');
    held.released = true;
    expect('the writer', await ended, 'complete');
    at('the one that waited');
    expect('the one that waited', await otherEnded, 'complete');
    expect('which ended first', first, 'writer');

    at('two key numbers');
    // A transaction made before the one before it has committed is given a number after
    // its numbers.
    const keys = await new Promise((resolve, reject) => {
        const first = values(db, 'readwrite').add('third');
        first.onsuccess = () => {
            const second = values(db, 'readwrite').add('fourth');
            second.onsuccess = () => resolve([first.result, second.result]);
            second.onerror = () => reject(second.error);
        };
    });
    expect('the keys of two transactions', keys, [3, 4]);
}

// For a frame: write, and neither commit nor abort.
window.leaveHalfWritten = async () => {
    const db = await open();
    const records = values(db, 'readwrite');
    await done(records.put('left behind', 1));
    hold(records, {});
};

async function pageGoesAway() {
    at('the frame');
    const frame = document.createElement('iframe');
    // With a query of its own: a frame with the address of the page around it is not loaded.
    frame.src = location.href + '?frame';
    await new Promise(resolve => {
        frame.onload = resolve;
        document.body.appendChild(frame);
    });
    at('the write of the frame');
    await frame.contentWindow.leaveHalfWritten();
    at('the next writer');
    frame.remove();

    const db = await open();
    const transaction = db.transaction('values', 'readwrite');
    const ended = end(transaction);
    expect('the record of the page that went away',
        await done(transaction.objectStore('values').get(1)), 'changed');
    transaction.objectStore('values').put('written afterwards', 1);
    expect('the next writer', await ended, 'complete');
}

// Left by a navigation in the middle of a write to `values`; the page stays in the history,
// and hears that the transaction was aborted when it comes back.
async function leaveFor(where) {
    const db = await open();
    const records = values(db, 'readwrite');
    const ended = end(records.transaction);
    await done(records.put('left behind', 1));
    hold(records, {});
    location.href = '?' + where;
    expect('the transaction of the page that was left', await ended, 'abort');
}
const leaveForOtherStore = () => leaveFor('nextOther');
const leaveForSameStore = () => leaveFor('nextSame');

// The page that the link leads to writes to the store `name`.
async function next(name) {
    at('the next page opens');
    const db = await open();
    at('the next page writes');
    const transaction = db.transaction(name, 'readwrite');
    const ended = end(transaction);
    transaction.objectStore(name).put('from the next page', 7);
    expect('the next page', await ended, 'complete');
    expect('the record of the page that was left', await done(values(db).get(1)),
        'written afterwards');
}
const nextOther = () => next('other');
const nextSame = async () => {
    await next('values');
    history.back();
    // The page that was left says how it went.
    await new Promise(() => {});
};

// Where a step is, for the message of one that stands still.
const at = where => window.at = where;

function run(step) {
    window.said = '';
    at('the start');
    step().then(() => window.said = 'done', error => window.said = String(error));
}
if (location.search === '?nextOther') run(nextOther);
if (location.search === '?nextSame') run(nextSame);
</script>"#;

/// Run the function `step` of the page in the engine of this program. With a `marker`, make that
/// file when the function is done and wait to be killed, the engine still running.
fn run_step(url: Url, storage: PathBuf, step: &str, marker: Option<PathBuf>) {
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
    for _ in 0..800 {
        said = evaluate_javascript(&servo_test, webview.clone(), "window.said");
        // Between two pages there may be no answer yet.
        if matches!(&said, Ok(JSValue::String(said)) if !said.is_empty()) {
            break;
        }
        spin_for_at_most(&servo_test, Duration::from_millis(10), || true);
    }
    let at = evaluate_javascript(&servo_test, webview.clone(), "window.at");
    assert_eq!(
        said,
        Ok(JSValue::String("done".to_owned())),
        "{step}, at {at:?}"
    );

    if let Some(marker) = marker {
        std::fs::write(marker, b"").expect("the marker");
        // The program that started this one kills it. It does not wait for ever.
        spin_for_at_most(&servo_test, Duration::from_secs(60), || true);
        std::process::exit(1);
    }
}

fn test_indexeddb_rollback() {
    let Some(engines) = engines("test_indexeddb_rollback") else {
        return;
    };
    let markers = tempfile::tempdir().expect("A directory for the markers");
    let run = |step: &str| engines.run(step);
    let kill_in =
        |step: &str| kill_at_marker(engines.command(step), step, &markers.path().join(step));

    run("store");
    kill_in("halfWrite");
    run("afterWrite");
    kill_in("halfUpgrade");
    run("afterUpgrade");
    run("aborted");
    run("meanwhile");
    run("pageGoesAway");
}

fn test_indexeddb_left_by_a_link() {
    let Some(engines) = engines("test_indexeddb_left_by_a_link") else {
        return;
    };
    // The steps before the link: each starts from what the one before it left.
    engines.run("store");
    engines.run("aborted");
    engines.run("meanwhile");
    engines.run("pageGoesAway");
    engines.run("leaveForOtherStore");
    engines.run("leaveForSameStore");
}

/// The engines of one test: the server and the storage that they share.
struct Engines {
    test: &'static str,
    url: Url,
    storage: tempfile::TempDir,
    _server: Server,
}

impl Engines {
    fn command(&self, step: &str) -> Command {
        let program = std::env::current_exe().expect("The test program should know its path");
        let mut command = Command::new(program);
        command
            .arg(self.test)
            .env(STEP_VARIABLE, step)
            .env(URL_VARIABLE, self.url.as_str())
            .env(STORAGE_VARIABLE, self.storage.path());
        command
    }

    fn run(&self, step: &str) {
        let status = self
            .command(step)
            .status()
            .expect("The test program should be able to start itself");
        assert!(status.success(), "{step} failed: {status}");
    }
}

/// In a program that `test` started for one step: run that step, and say `None`. In the
/// program of the test itself: start the server.
fn engines(test: &'static str) -> Option<Engines> {
    if let Ok(step) = std::env::var(STEP_VARIABLE) {
        let url = Url::parse(&std::env::var(URL_VARIABLE).expect("the URL")).expect("a URL");
        let storage = PathBuf::from(std::env::var_os(STORAGE_VARIABLE).expect("the storage"));
        let marker = std::env::var_os(MARKER_VARIABLE).map(PathBuf::from);
        run_step(url, storage, &step, marker);
        return None;
    }

    let storage = tempfile::tempdir().expect("A directory for the storage");
    // The server and an engine cannot be in one program: both start the async runtime.
    let (server, url) = make_server(
        |_: HyperRequest<Incoming>, response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(PAGE.as_bytes().to_vec());
        },
    );
    let url = url.url().into_url();
    Some(Engines {
        test,
        url,
        storage,
        _server: server,
    })
}

/// Start `command`, and kill it once it has made the `marker`.
fn kill_at_marker(mut command: Command, step: &str, marker: &Path) {
    let mut child = command
        .env(MARKER_VARIABLE, marker)
        .spawn()
        .expect("The test program should be able to start itself");
    let started = Instant::now();
    while !marker.exists() {
        let status = child.try_wait().expect("the state of the program");
        assert!(status.is_none(), "{step} ended by itself: {status:?}");
        if started.elapsed() > page_limit(Duration::from_secs(60)) {
            let _ = child.kill();
            panic!("{step} did not come to the middle of its transaction");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    child.kill().expect("a program to kill");
    child.wait().expect("the program ends");
}
