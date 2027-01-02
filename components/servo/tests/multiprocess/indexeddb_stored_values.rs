// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A value that IndexedDB stores comes back whole (issue #1522): read more than once, after its
//! database was closed and after a restart. A record that cannot be read is an error.
//!
//! An engine starts once in a program, so each run of it here is a program of its own. The first
//! program keeps the server, and with it the origin that the values are stored for.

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
    test_indexeddb_stored_values_in_one_process,
    test_indexeddb_stored_values_in_several_processes,
    test_indexeddb_unreadable_values,
];

/// What one run of the engine is to do: the name of a function of the page.
const STEP_VARIABLE: &str = "SERVO_TEST_STORED_VALUES_STEP";
const URL_VARIABLE: &str = "SERVO_TEST_STORED_VALUES_URL";
const STORAGE_VARIABLE: &str = "SERVO_TEST_STORED_VALUES_STORAGE";

const PAGE: &str = r#"<!DOCTYPE html><script>
const PIXELS = [1, 2, 3, 255, 4, 5, 6, 255];

function image() {
    return new ImageData(new Uint8ClampedArray(PIXELS), 2, 1);
}

async function make() {
    return {
        image: image(),
        bitmap: await createImageBitmap(image()),
        blob: new Blob(['blob text'], {type: 'text/plain'}),
        file: new File(['file text'], 'a.txt', {type: 'text/plain', lastModified: 5}),
        rect: new DOMRect(1, 2, 3, 4),
    };
}

async function describe(value) {
    const canvas = document.createElement('canvas');
    canvas.width = 2;
    canvas.height = 1;
    const context = canvas.getContext('2d');
    context.drawImage(value.bitmap, 0, 0);
    return [
        value.image.width, value.image.height, value.image.data.join(),
        context.getImageData(0, 0, 2, 1).data.join(),
        value.blob.type, await value.blob.text(),
        value.file.name, value.file.lastModified, await value.file.text(),
        value.rect.x, value.rect.y, value.rect.width, value.rect.height,
    ].join('|');
}

async function isWhole(value, how) {
    const got = await describe(value);
    const wanted = await describe(await make());
    if (got !== wanted) {
        throw new Error(`${how}: ${got} instead of ${wanted}`);
    }
}

function done(request) {
    return new Promise((resolve, reject) => {
        request.onsuccess = () => resolve(request.result);
        request.onerror = () => reject(request.error);
    });
}

async function open() {
    const request = indexedDB.open('stored');
    request.onupgradeneeded = () => request.result.createObjectStore('values');
    return done(request);
}

const values = (db, mode) => db.transaction('values', mode).objectStore('values');

function throughCursor(db, query) {
    return new Promise((resolve, reject) => {
        const found = [];
        const request = values(db).openCursor(query);
        request.onerror = () => reject(request.error);
        request.onsuccess = () => {
            const cursor = request.result;
            if (cursor === null) {
                return resolve(found);
            }
            found.push(cursor.value);
            cursor.continue();
        };
    });
}

const task = () => new Promise(resolve => setTimeout(resolve, 0));

async function readBothRecords(db) {
    for (const key of ['put', 'updated']) {
        for (const how of ['first reading', 'second reading']) {
            await isWhole(await done(values(db).get(key)), `${key}, ${how}`);
        }
    }
    for (const [how, found] of [
        ['getAll', await done(values(db).getAll())],
        ['a cursor', await throughCursor(db)],
    ]) {
        if (found.length !== 2) {
            throw new Error(`${how}: ${found.length} records`);
        }
        for (const value of found) {
            await isWhole(value, how);
        }
    }
}

async function store() {
    let db = await open();
    // A value is made before its transaction, which would end while we wait for it.
    let value = await make();
    await done(values(db, 'readwrite').put(value, 'put'));
    // The other way of storing: through a cursor.
    await done(values(db, 'readwrite').put('not yet', 'updated'));
    value = await make();
    await new Promise((resolve, reject) => {
        const opened = values(db, 'readwrite').openCursor('updated');
        opened.onerror = () => reject(opened.error);
        opened.onsuccess = () => done(opened.result.update(value)).then(resolve, reject);
    });
    await readBothRecords(db);
    db.close();
    db = await open();
    await readBothRecords(db);
    db.close();
}

async function read() {
    const db = await open();
    await readBothRecords(db);
    db.close();
}

// The keys are in the order that the test damages the records in.
async function storeToDamage() {
    const db = await open();
    const whole = await make();
    const bitmap = await createImageBitmap(image());
    await done(values(db, 'readwrite').put(whole, '0 kept whole'));
    await done(values(db, 'readwrite').put(image(), '1 cut short'));
    await done(values(db, 'readwrite').put(image(), '2 without its objects'));
    await done(values(db, 'readwrite').put(bitmap, '3 pixels past the end'));
    await done(values(db, 'readwrite').put('long '.repeat(40), '4 engine bytes cut short'));
    await done(values(db, 'readwrite').put(whole.blob, '5 a blob made a slice'));
    for (const key of TRANSFERRED) {
        await done(values(db, 'readwrite').put('text', key));
    }
    db.close();
}

// Records that get a kind of transferred object, which no stored value has.
const TRANSFERRED = [
    '6 with a port',
    '7 with a transferred bitmap',
    '8 with offscreen canvases',
    '9 with transform streams',
];

async function readDamaged() {
    // An error of reading belongs to its request: the page's scripts do not get it.
    const uncaught = [];
    addEventListener('error', event => event.target === window && uncaught.push(event.message));
    const db = await open();
    for (const key of [
        '1 cut short',
        '2 without its objects',
        '3 pixels past the end',
        '4 engine bytes cut short',
        '5 a blob made a slice',
        ...TRANSFERRED,
    ]) {
        for (const [how, reading] of [
            ['get', () => done(values(db).get(key))],
            ['getAll', () => done(values(db).getAll(key))],
            ['a cursor', () => throughCursor(db, key)],
        ]) {
            let outcome = 'a value';
            try {
                await reading();
            } catch (error) {
                outcome = error.name;
            }
            if (outcome !== 'NotReadableError') {
                throw new Error(`${key}, ${how}: ${outcome}`);
            }
        }
    }
    await isWhole(await done(values(db).get('0 kept whole')), 'the record that was left alone');
    await task();
    if (uncaught.length !== 0) {
        throw new Error(`errors that no request got: ${uncaught.join()}`);
    }
    db.close();
}

function run(step) {
    window.said = '';
    step().then(() => window.said = 'done', error => window.said = String(error));
}
</script>"#;

/// Run the function `step` of the page in the engine of this program.
fn run_step(multiprocess: bool, step: &str) {
    let url = Url::parse(&std::env::var(URL_VARIABLE).expect("the URL")).expect("a URL");
    let storage = PathBuf::from(std::env::var_os(STORAGE_VARIABLE).expect("the storage"));
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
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
    for _ in 0..2000 {
        said = evaluate_javascript(&servo_test, webview.clone(), "window.said");
        if said != Ok(JSValue::String(String::new())) {
            break;
        }
        spin_for_at_most(&servo_test, Duration::from_millis(10), || true);
    }
    assert_eq!(said, Ok(JSValue::String("done".to_owned())), "{step}");
}

/// Run each of `steps` in a program of its own, all on one storage and origin. `between` is
/// called with the storage after the first.
fn in_programs_of_their_own(test: &str, steps: &[&str], between: fn(&Path)) {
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

    for (number, step) in steps.iter().enumerate() {
        let status = Command::new(&program)
            .arg(test)
            .env(STEP_VARIABLE, step)
            .env(URL_VARIABLE, url.as_str())
            .env(STORAGE_VARIABLE, storage.path())
            .status()
            .expect("The test program should be able to start itself");
        assert!(status.success(), "{step} failed: {status}");
        if number == 0 {
            between(storage.path());
        }
    }
}

fn stored_values(multiprocess: bool, test: &str) {
    match std::env::var(STEP_VARIABLE) {
        Ok(step) => run_step(multiprocess, &step),
        Err(_) => in_programs_of_their_own(test, &["store", "read"], |_| {}),
    }
}

fn test_indexeddb_stored_values_in_one_process() {
    stored_values(false, "test_indexeddb_stored_values_in_one_process");
}

fn test_indexeddb_stored_values_in_several_processes() {
    stored_values(true, "test_indexeddb_stored_values_in_several_processes");
}

fn test_indexeddb_unreadable_values() {
    match std::env::var(STEP_VARIABLE) {
        Ok(step) => run_step(false, &step),
        Err(_) => in_programs_of_their_own(
            "test_indexeddb_unreadable_values",
            &["storeToDamage", "readDamaged"],
            damage_records,
        ),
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

/// The length of what a stored record starts with.
const HEADER: usize = 4;

fn damage_records(storage: &Path) {
    let mut found = Vec::new();
    databases(storage, &mut found);
    let (connection, records) = found
        .iter()
        .find_map(|path| {
            let connection = Connection::open(path).ok()?;
            let records: Vec<(Vec<u8>, Vec<u8>)> = connection
                .prepare("SELECT key, data FROM object_data ORDER BY key")
                .ok()?
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .ok()?
                .collect::<Result<_, _>>()
                .ok()?;
            (!records.is_empty()).then_some((connection, records))
        })
        .expect("the database with the records");
    // What is written back starts as every record does: the mark, the version, the engine.
    let header = records[0].1[..HEADER].to_vec();
    assert_eq!(header[..3], *b"PV\x01");
    let records: Vec<(Vec<u8>, Vec<u8>)> = records
        .iter()
        .map(|(key, data)| (key.clone(), data[HEADER..].to_vec()))
        .collect();
    let [
        _,
        cut_short,
        without_objects,
        past_the_end,
        engine_bytes,
        slice,
        port,
        transferred_bitmap,
        offscreen_canvases,
        transform_streams,
    ] = records.as_slice()
    else {
        panic!("{} records", records.len());
    };
    let write = |key: &[u8], data: &[u8]| {
        let data = [header.as_slice(), data].concat();
        let changed = connection
            .execute(
                "UPDATE object_data SET data = ?1 WHERE key = ?2",
                (data, key),
            )
            .expect("the record is written");
        assert_eq!(changed, 1);
    };

    let (key, data) = cut_short;
    write(key, &data[..data.len() / 2]);

    // The form is that of `StructuredSerializedData`: the bytes of the script engine, with their
    // length before them, and then 16 kinds of objects that may be absent.
    let engine_part = |data: &[u8]| {
        let length_bytes = 1 + data
            .iter()
            .position(|byte| byte & 0x80 == 0)
            .expect("a length");
        let length = data[..length_bytes]
            .iter()
            .rev()
            .fold(0, |length, byte| (length << 7) | usize::from(byte & 0x7f));
        data[length_bytes..length_bytes + length].to_vec()
    };
    let without_any_object = |mut engine_bytes: Vec<u8>| {
        let mut length = engine_bytes.len();
        let mut record = Vec::new();
        while length >= 0x80 {
            record.push((length & 0x7f) as u8 | 0x80);
            length >>= 7;
        }
        record.push(length as u8);
        record.append(&mut engine_bytes);
        record.extend([0; 16]);
        record
    };

    let (key, data) = without_objects;
    write(key, &without_any_object(engine_part(data)));

    let (key, data) = engine_bytes;
    let mut cut = engine_part(data);
    cut.truncate(cut.len() - 16);
    write(key, &without_any_object(cut));

    // A record that reads well, but for one of the 16 places, which is filled.
    let with_object = |data: &[u8], place: usize, filled: &[u8]| {
        let mut record = without_any_object(engine_part(data));
        let start = record.len() - 16 + place;
        record.splice(start..start + 1, filled.iter().copied());
        record
    };
    // A map of one port, under the number (1, 1): detached, not entangled, without messages.
    let (key, data) = port;
    write(key, &with_object(data, 9, &[1, 1, 1, 1, 0, 0, 0, 1, 1]));
    // The map of the bitmaps of a stored bitmap, which is in the 12th place, as transferred ones.
    let (_, data) = past_the_end;
    // Without its objects, the record is the engine bytes and then 16 zeros.
    let engine_length = without_any_object(engine_part(data)).len() - 16;
    let after_engine_bytes = &data[engine_length..];
    let bitmaps = &after_engine_bytes[11..after_engine_bytes.len() - 4];
    assert_eq!(bitmaps.first(), Some(&1), "a map of bitmaps");
    let (key, data) = transferred_bitmap;
    write(key, &with_object(data, 12, bitmaps));
    // Empty maps of the other two kinds.
    let (key, data) = offscreen_canvases;
    write(key, &with_object(data, 13, &[1, 0]));
    let (key, data) = transform_streams;
    write(key, &with_object(data, 10, &[1, 0]));

    // The bitmap is 2 by 1 with 8 bytes of memory, of which its range is all.
    let (key, data) = past_the_end;
    let ranges: Vec<usize> = data
        .windows(13)
        .enumerate()
        .filter(|(_, bytes)| bytes.starts_with(&[2, 1, 8]) && bytes.ends_with(&[0, 8]))
        .map(|(start, _)| start + 12)
        .collect();
    let [end_of_range] = ranges.as_slice() else {
        panic!("the range of the bitmap was found {} times", ranges.len());
    };
    let mut longer = data.clone();
    longer[*end_of_range] = 127;
    write(key, &longer);

    // The blob holds its bytes: after its type the kind 1, their length and the bytes. It
    // becomes the kind 2, a slice of a blob (1, 1) that is nowhere, from its start to its end.
    let (key, data) = slice;
    let held = b"\x0atext/plain\x01\x09blob text";
    let starts: Vec<usize> = data
        .windows(held.len())
        .enumerate()
        .filter(|(_, bytes)| *bytes == held)
        .map(|(start, _)| start)
        .collect();
    let [start] = starts.as_slice() else {
        panic!("the bytes of the blob were found {} times", starts.len());
    };
    let mut sliced = data.clone();
    sliced.splice(start + 11..start + held.len(), [2, 1, 1, 0, 0]);
    write(key, &sliced);
}
