// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The limit of a site in IndexedDB, clearing the data of one site, and what goes when all
//! sites together keep too much (issue #2765), each with a restart in between.
//!
//! An engine starts once in a program, so each run of it here is a program of its own. The first
//! program keeps the server. Its two names, `localhost` and `127.0.0.1`, are two sites.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{
    JSValue, LoadStatus, PageKind, PermissionRequest, StorageType, WebViewBuilder, WebViewDelegate,
};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{first_page_seen, page_limit, spin_for_at_most};

tests![
    test_indexeddb_limit_and_clearing_in_one_process,
    test_indexeddb_limit_and_clearing_in_several_processes,
];

/// What one run of the engine is to do.
const STEP_VARIABLE: &str = "SERVO_TEST_IDB_LIMIT_STEP";
const URL_VARIABLE: &str = "SERVO_TEST_IDB_LIMIT_URL";
const STORAGE_VARIABLE: &str = "SERVO_TEST_IDB_LIMIT_STORAGE";

/// The limit of a site in these runs.
const LIMIT: i64 = 2 * 1024 * 1024;

/// The limit of all sites in the run that is about it.
const TOTAL: i64 = 1024 * 1024;

const PAGE: &str = r#"<!DOCTYPE html><script>
const LIMIT = 2 * 1024 * 1024;
const BIG = 'x'.repeat(200000);

function done(request) {
    return new Promise((resolve, reject) => {
        request.onsuccess = () => resolve(request.result);
        request.onerror = () => reject(request.error);
    });
}

let oldVersion = null;
function open() {
    const request = indexedDB.open('limited');
    request.onupgradeneeded = event => {
        oldVersion = event.oldVersion;
        request.result.createObjectStore('values');
    };
    return done(request);
}

const values = (db, mode) => db.transaction('values', mode).objectStore('values');

function check(holds, what) {
    if (!holds) {
        throw new Error(what);
    }
}

async function usage() {
    const estimate = await navigator.storage.estimate();
    check(estimate.quota === LIMIT, `quota ${estimate.quota}`);
    check(estimate.usage <= estimate.quota, `usage ${estimate.usage}`);
    return estimate.usage;
}

// Writes records from the key `base` until the limit, and gives how many went in.
async function fill(db, base) {
    for (let count = 0; count < 100; count++) {
        try {
            await done(values(db, 'readwrite').put(BIG, base + count));
        } catch (error) {
            check(error.name === 'QuotaExceededError', String(error));
            return count;
        }
    }
    throw new Error('no limit');
}

// The person clears while a database is being made: its request fails, once.
async function clearedInUpgrade() {
    const happened = [];
    const request = indexedDB.open('upgrading');
    request.onupgradeneeded = () => {
        request.result.onclose = () => happened.push('close');
        const store = request.result.createObjectStore('values');
        request.transaction.onabort = () => happened.push('abort');
        const again = () => {
            store.count().onsuccess = () => {
                window.ready = true;
                again();
            };
        };
        again();
    };
    await new Promise(resolve => {
        request.onsuccess = () => {
            happened.push('success');
            resolve();
        };
        request.onerror = event => {
            happened.push(request.error.name);
            event.preventDefault();
            resolve();
        };
    });
    // Time for a second answer, which must not come.
    await new Promise(resolve => setTimeout(resolve, 500));
    check(happened.sort().join() === 'AbortError,abort,close', happened.join());
}

async function fillToTheLimit() {
    const db = await open();
    const records = await fill(db, 0);
    check(records > 3 && records < 11, `${records} records`);
    check(await usage() > LIMIT / 2, 'the usage of a full site');
    // What is deleted is free again.
    await done(values(db, 'readwrite').delete(0));
    await done(values(db, 'readwrite').put(BIG, 0));
    db.close();
}

// The other site has its own limit.
async function storeOne() {
    const db = await open();
    await done(values(db, 'readwrite').put('kept', 'other'));
    check(await usage() < LIMIT / 2, 'the usage of the other site');
    db.close();
}

// After a restart the site is as full as before. The connection stays open, with a transaction
// that goes on, until the person clears.
async function fullAndOpen() {
    check(await usage() > LIMIT / 2, 'the usage after a restart');
    const db = await open();
    check(await fill(db, 100) === 0, 'room after a restart');

    const happened = [];
    const closed = new Promise(resolve => {
        db.onclose = () => {
            happened.push('close');
            resolve();
        };
    });
    const transaction = db.transaction('values', 'readwrite');
    transaction.onabort = () => happened.push('abort ' + transaction.error.name);
    transaction.oncomplete = () => happened.push('complete');
    const store = transaction.objectStore('values');
    const again = () => {
        store.count().onsuccess = () => {
            window.ready = true;
            again();
        };
    };
    again();

    await closed;
    check(happened.join() === 'abort AbortError,close', happened.join());
    let refused = 'nothing';
    try {
        db.transaction('values');
    } catch (error) {
        refused = error.name;
    }
    check(refused === 'InvalidStateError', refused);
    check(await usage() === 0, 'the usage after clearing');
}

async function gone() {
    check(await usage() === 0, 'the usage of the cleared site');
    const db = await open();
    check(oldVersion === 0, `the database is still there: ${oldVersion}`);
    check(await done(values(db).count()) === 0, 'records are left');
    db.close();
}

async function stillThere() {
    const db = await open();
    check(oldVersion === null, 'the database of the other site is gone');
    check(await done(values(db).get('other')) === 'kept', 'its record');
    db.close();
}

// Writes `count` records from the key `base`, and leaves the database open.
async function keep(base, count) {
    localStorage.setItem('kept', 'yes');
    const db = await open();
    for (let i = 0; i < count; i++) {
        const store = values(db, 'readwrite');
        const over = new Promise(resolve => store.transaction.oncomplete = resolve);
        await done(store.put(BIG, base + i));
        await over;
    }
    window.held = db;
}

// The site is in use until its last transaction is over, which the storage thread hears after
// the page's `complete` handlers have run: wait for a task, then for an answer of that thread.
async function keepAndClose() {
    await keep(0, 4);
    window.held.close();
    await new Promise(resolve => setTimeout(resolve));
    await indexedDB.databases();
}

// Writes until a write fails, which it does while nothing can be deleted to make room.
async function refusedPastTheTotal() {
    const db = await open();
    const written = await fill(db, 0);
    check(written < 4, `${written} records past the limit of all sites`);
    db.close();
}

// The site was emptied to make room: its `localStorage` went with its database.
async function emptied() {
    check(localStorage.getItem('kept') === null, 'localStorage is left');
    check(await usage() === 0, 'the usage of an emptied site');
}

async function stillKept() {
    const db = await open();
    check(await done(values(db).count()) === 4, 'the records of a site in a tab');
    check(localStorage.getItem('kept') === 'yes', 'its localStorage');
    db.close();
}

// Holds the script thread for a while: the page cannot say meanwhile that it has exited.
async function busy() {
    setTimeout(() => {
        const end = Date.now() + 3000;
        while (Date.now() < end) {}
    }, 0);
}

async function persist() {
    check(await navigator.storage.persist() === true, 'not persistent');
}

function run(step) {
    window.said = '';
    window.ready = false;
    step().then(() => window.said = 'done', error => window.said = String(error));
}
</script>"#;

/// Spins until `script` gives something other than `waiting`.
fn wait_for(
    servo_test: &ServoTest,
    webview: &servo::WebView,
    script: &str,
    waiting: &JSValue,
) -> JSValue {
    for _ in 0..3000 {
        let value = evaluate_javascript(servo_test, webview.clone(), script).expect("the script");
        if value != *waiting {
            return value;
        }
        spin_for_at_most(servo_test, Duration::from_millis(10), || true);
    }
    panic!("{script} did not change");
}

/// The person allows what a page asks for.
struct Allows;

impl WebViewDelegate for Allows {
    fn request_permission(&self, _: servo::WebView, request: PermissionRequest) {
        request.allow();
    }
}

fn open_page(servo_test: &ServoTest, url: Url) -> servo::WebView {
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(Allows))
        .url(url)
        .build();
    spin_for_at_most(servo_test, page_limit(Duration::from_secs(15)), || {
        webview.load_status() != LoadStatus::Complete
    });
    webview
}

fn run_function(servo_test: &ServoTest, webview: &servo::WebView, function: &str) {
    evaluate_javascript(
        servo_test,
        webview.clone(),
        format!("run({function}); null"),
    )
    .expect("the script runs");
}

fn expect_done(servo_test: &ServoTest, webview: &servo::WebView, function: &str) {
    let said = wait_for(
        servo_test,
        webview,
        "window.said",
        &JSValue::String(String::new()),
    );
    assert_eq!(said, JSValue::String("done".to_owned()), "{function}");
}

fn sites_with_indexeddb(servo_test: &ServoTest) -> Vec<String> {
    let manager = servo_test.servo().site_data_manager();
    let sites = manager.site_data(PageKind::Both, StorageType::IndexedDB);
    sites.iter().map(|site| site.name()).collect()
}

/// The registry of client storage, somewhere below `directory`.
fn find_registry(directory: &Path) -> Option<PathBuf> {
    for entry in std::fs::read_dir(directory).ok()?.flatten() {
        let path = entry.path();
        if path.ends_with("reg.sqlite") {
            return Some(path);
        }
        if let Some(found) = find_registry(&path) {
            return Some(found);
        }
    }
    None
}

/// Run one step in the engine of this program.
fn run_step(multiprocess: bool, step: &str) {
    let url = Url::parse(&std::env::var(URL_VARIABLE).expect("the URL")).expect("a URL");
    let mut other_url = url.clone();
    other_url.set_host(Some("127.0.0.1")).expect("a host");
    let storage = PathBuf::from(std::env::var_os(STORAGE_VARIABLE).expect("the storage"));
    let storage_kept = storage.clone();
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        opts.storage_directory = Some(storage.clone());
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_indexeddb_enabled = true;
        preferences.dom_storage_manager_api_enabled = true;
        preferences.dom_indexeddb_site_limit_bytes = LIMIT;
        if step == "evict" {
            preferences.dom_indexeddb_total_limit_bytes = TOTAL;
        }
        builder.opts(opts).preferences(preferences)
    });
    let both = vec!["127.0.0.1".to_owned(), "localhost".to_owned()];
    let run = |url: &Url, function: &str| {
        let webview = open_page(&servo_test, url.clone());
        first_page_seen();
        run_function(&servo_test, &webview, function);
        expect_done(&servo_test, &webview, function);
    };

    match step {
        "fill" => {
            let webview = open_page(&servo_test, url.clone());
            first_page_seen();
            run_function(&servo_test, &webview, "clearedInUpgrade");
            let state = wait_for(
                &servo_test,
                &webview,
                "window.said || window.ready",
                &JSValue::Boolean(false),
            );
            assert_eq!(state, JSValue::Boolean(true));
            servo_test.servo().site_data_manager().clear_site_data(
                PageKind::Both,
                &["localhost"],
                StorageType::IndexedDB,
            );
            expect_done(&servo_test, &webview, "clearedInUpgrade");
            run(&url, "fillToTheLimit");
            run(&other_url, "storeOne");
        },
        "clear" => {
            // Known from the disk, before any page has opened a database.
            assert_eq!(sites_with_indexeddb(&servo_test), both);
            let webview = open_page(&servo_test, url.clone());
            first_page_seen();
            run_function(&servo_test, &webview, "fullAndOpen");
            let state = wait_for(
                &servo_test,
                &webview,
                "window.said || window.ready",
                &JSValue::Boolean(false),
            );
            assert_eq!(state, JSValue::Boolean(true));
            servo_test.servo().site_data_manager().clear_site_data(
                PageKind::Both,
                &["localhost"],
                StorageType::IndexedDB,
            );
            assert_eq!(sites_with_indexeddb(&servo_test), ["127.0.0.1"]);
            expect_done(&servo_test, &webview, "fullAndOpen");
        },
        "look" => {
            assert_eq!(sites_with_indexeddb(&servo_test), ["127.0.0.1"]);
            // The list was answered, so the registry has started: the address of the cleared
            // site is gone from it.
            let registry = std::fs::read(find_registry(&storage_kept).expect("the registry"))
                .expect("the registry can be read");
            let holds = |text: &str| registry.windows(text.len()).any(|w| w == text.as_bytes());
            assert!(holds("http://127.0.0.1"));
            assert!(!holds("http://localhost"));
            run(&url, "gone");
            run(&other_url, "stillThere");
        },
        "evict" => {
            run(&url, "keepAndClose");
            // No write is refused for what the other site keeps: it goes, as it is closed.
            run(&other_url, "keepAndClose");
            assert_eq!(sites_with_indexeddb(&servo_test), ["127.0.0.1"]);

            let tab = open_page(&servo_test, url.clone());
            let in_tab = |function: &str| {
                run_function(&servo_test, &tab, function);
                expect_done(&servo_test, &tab, function);
            };
            in_tab("emptied");
            in_tab("keepAndClose");
            assert_eq!(sites_with_indexeddb(&servo_test), ["localhost"]);
            // A site in a tab stays, also with no database open: there is no room to make,
            // so the write fails.
            run(&other_url, "refusedPastTheTotal");
            in_tab("stillKept");
            // A closed tab keeps nothing, also before its script thread has let go of the
            // page. With one process, the other page would wait for that thread too.
            if multiprocess {
                // Not `in_tab`: its answer would come only when the thread is free again.
                run_function(&servo_test, &tab, "busy");
                std::thread::sleep(Duration::from_millis(300));
            }
            drop(tab);
            run(&other_url, "() => keep(0, 4)");
            assert_eq!(sites_with_indexeddb(&servo_test), ["127.0.0.1"]);

            // One that the person allowed to keep its data stays too, closed as it is.
            run(&other_url, "persist");
            run(&url, "refusedPastTheTotal");
            assert!(sites_with_indexeddb(&servo_test).contains(&"127.0.0.1".to_owned()));
        },
        _ => panic!("no step {step}"),
    }
}

fn limit_and_clearing(multiprocess: bool, test: &str) {
    if let Ok(step) = std::env::var(STEP_VARIABLE) {
        return run_step(multiprocess, &step);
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

    for step in ["fill", "clear", "look", "evict"] {
        let status = Command::new(&program)
            .arg(test)
            .env(STEP_VARIABLE, step)
            .env(URL_VARIABLE, url.as_str())
            .env(STORAGE_VARIABLE, storage.path())
            .status()
            .expect("The test program should be able to start itself");
        assert!(status.success(), "{step} failed: {status}");
    }
}

fn test_indexeddb_limit_and_clearing_in_one_process() {
    limit_and_clearing(false, "test_indexeddb_limit_and_clearing_in_one_process");
}

fn test_indexeddb_limit_and_clearing_in_several_processes() {
    limit_and_clearing(
        true,
        "test_indexeddb_limit_and_clearing_in_several_processes",
    );
}
