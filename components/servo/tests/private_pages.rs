// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a private page and an ordinary page of one site can tell each other: nothing
//! (`docs/design/ux/windows.md`, PV2). Each test sends or stores on one side, finds nothing on
//! the other, and finds it on the same side, so that a page that does nothing does not pass.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::rc::Rc;
use std::sync::mpsc::TryRecvError;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use http::header::{CACHE_CONTROL, CONTENT_TYPE, HeaderValue, SET_COOKIE};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{Server, make_body, make_server};
use servo::{
    CookieSource, CreateNewWebViewRequest, DownloadEvent, DownloadFetch, FetchedDownload, JSValue,
    LoadStatus, Opts, PageKind, RenderingContext, SiteDataManager, StorageType, WebView,
    WebViewBuilder, WebViewDelegate,
};
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};

const PRIVATE: bool = true;
const ORDINARY: bool = false;

/// Both orders: what is done on the first side must not reach the second.
const BOTH_WAYS: [(bool, bool); 2] = [(PRIVATE, ORDINARY), (ORDINARY, PRIVATE)];

fn servo_test() -> ServoTest {
    servo_test_with(|_| ())
}

fn servo_test_with(change: fn(&mut servo::Preferences)) -> ServoTest {
    ServoTest::new_with_builder(move |builder| {
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        // Off by default. What is on by default in a later build must be apart already.
        preferences.dom_indexeddb_enabled = true;
        preferences.dom_serviceworker_enabled = true;
        preferences.dom_storage_manager_api_enabled = true;
        change(&mut preferences);
        builder.preferences(preferences)
    })
}

fn server() -> (Server, Url) {
    let (server, url) = make_server(
        |request: HyperRequest<Incoming>,
         response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let (content_type, body) = if request.uri().path() == "/worker.js" {
                (
                    "text/javascript",
                    "self.addEventListener('install', () => {});",
                )
            } else {
                ("text/html", "<!DOCTYPE html><title>page</title>")
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    (server, url.url().into_url())
}

struct Page<'a> {
    servo_test: &'a ServoTest,
    webview: WebView,
    delegate: Rc<WebViewDelegateImpl>,
}

impl<'a> Page<'a> {
    fn open(servo_test: &'a ServoTest, url: &Url, private: bool) -> Self {
        let delegate = Rc::new(WebViewDelegateImpl::default());
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .private(private)
            .url(url.clone())
            .build();
        let load = delegate.clone();
        spin(servo_test, "the page to load", || {
            load.load_status_changed.get()
        });
        Self {
            servo_test,
            webview,
            delegate,
        }
    }

    fn string(&self, script: &str) -> String {
        match evaluate_javascript(self.servo_test, self.webview.clone(), script) {
            Ok(JSValue::String(value)) => value,
            other => panic!("{script} gave {other:?}"),
        }
    }

    fn run(&self, script: &str) {
        self.string(&format!("{script}; 'run'"));
    }

    /// Run the body of an async function in the page and return the string that it returns.
    fn await_string(&self, body: &str) -> String {
        self.run(&format!(
            "window.result = undefined; (async () => {{ {body} }})().then(
                 value => window.result = String(value),
                 error => window.result = 'error: ' + error)"
        ));
        self.wait_for("window.result !== undefined");
        self.string("window.result")
    }

    fn wait_for(&self, condition: &str) {
        let script = format!("String(Boolean({condition}))");
        spin(self.servo_test, condition, || {
            self.string(&script) == "true"
        });
    }
}

impl Drop for Page<'_> {
    fn drop(&mut self) {
        self.delegate.reset();
    }
}

fn spin(servo_test: &ServoTest, what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "gave up waiting for {what}"
        );
        servo_test.servo().spin_event_loop();
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn test_broadcast_channel() {
    let servo_test = servo_test();
    let (_server, url) = server();
    let pages: Vec<_> = [ORDINARY, ORDINARY, PRIVATE, PRIVATE]
        .into_iter()
        .map(|private| Page::open(&servo_test, &url, private))
        .collect();
    let [ordinary_sender, ordinary, private_sender, private] = &pages[..] else {
        unreachable!();
    };
    for page in [ordinary, private] {
        page.run(
            "window.heard = [];
             window.channel = new BroadcastChannel('c');
             channel.onmessage = event => heard.push(event.data)",
        );
    }

    private_sender.run("new BroadcastChannel('c').postMessage('private')");
    private.wait_for("heard.length >= 1");
    ordinary_sender.run("new BroadcastChannel('c').postMessage('ordinary')");
    ordinary.wait_for("heard.includes('ordinary')");
    private_sender.run("new BroadcastChannel('c').postMessage('private again')");
    private.wait_for("heard.includes('private again')");

    assert_eq!(ordinary.string("heard.join()"), "ordinary");
    assert_eq!(private.string("heard.join()"), "private,private again");
}

#[test]
fn test_storage_events() {
    let servo_test = servo_test();
    let (_server, url) = server();
    let pages: Vec<_> = [ORDINARY, ORDINARY, PRIVATE, PRIVATE]
        .into_iter()
        .map(|private| Page::open(&servo_test, &url, private))
        .collect();
    let [ordinary_writer, ordinary, private_writer, private] = &pages[..] else {
        unreachable!();
    };
    for page in [ordinary, private] {
        page.run(
            "window.heard = [];
             addEventListener('storage', event => heard.push(event.newValue))",
        );
    }

    private_writer.run("localStorage.setItem('k', 'private')");
    private.wait_for("heard.length >= 1");
    ordinary_writer.run("localStorage.setItem('k', 'ordinary')");
    ordinary.wait_for("heard.includes('ordinary')");

    assert_eq!(ordinary.string("heard.join()"), "ordinary");
    assert_eq!(private.string("heard.join()"), "private");
}

#[test]
fn test_blob_urls() {
    let servo_test = servo_test();
    let (_server, url) = server();
    for (from, to) in BOTH_WAYS {
        let maker = Page::open(&servo_test, &url, from);
        let same_kind = Page::open(&servo_test, &url, from);
        let other_kind = Page::open(&servo_test, &url, to);
        let blob = maker.string("URL.createObjectURL(new Blob(['secret']))");
        let read = format!("return await (await fetch('{blob}')).text()");

        assert!(
            other_kind.await_string(&read).starts_with("error: "),
            "a page of the other kind read the blob (private maker: {from})"
        );
        // Nor may it take the address away.
        other_kind.run(&format!("URL.revokeObjectURL('{blob}')"));
        assert_eq!(same_kind.await_string(&read), "secret");
        assert_eq!(maker.await_string(&read), "secret");
    }
}

#[test]
fn test_service_workers() {
    let servo_test = servo_test();
    let (_server, url) = server();
    for (from, to) in BOTH_WAYS {
        // A path for each round, so that one round's registration is not the other's.
        let url = url
            .join(if from { "/private/" } else { "/ordinary/" })
            .unwrap();
        let registrant = Page::open(&servo_test, &url, from);
        let same_kind = Page::open(&servo_test, &url, from);
        let other_kind = Page::open(&servo_test, &url, to);
        assert_eq!(
            registrant.await_string(&format!(
                "await navigator.serviceWorker.register('/worker.js', {{ scope: '{}' }});
                 return 'registered'",
                url.path()
            )),
            "registered"
        );
        let find = "const found = await navigator.serviceWorker.getRegistration();
                    return found ? 'found' : 'none'";

        assert_eq!(same_kind.await_string(find), "found", "private: {from}");
        assert_eq!(other_kind.await_string(find), "none", "private: {from}");
        // Asking started the manager of the other kind. It did not take this one's place.
        assert_eq!(registrant.await_string(find), "found", "private: {from}");
    }
}

/// Opens the database `db`, and returns the names of its object stores.
const STORE_NAMES: &str = "
    const request = indexedDB.open('db');
    const db = await new Promise((resolve, reject) => {
        request.onsuccess = () => resolve(request.result);
        request.onerror = () => reject(request.error);
    });
    const names = Array.from(db.objectStoreNames).join();
    db.close();
    return names";

/// Creates the database `db` with a store and a large value in it.
const WRITE: &str = "
    const request = indexedDB.open('db');
    request.onupgradeneeded = () => {
        request.result.createObjectStore('secret').put('x'.repeat(100000), 'key');
    };
    const db = await new Promise((resolve, reject) => {
        request.onsuccess = () => resolve(request.result);
        request.onerror = () => reject(request.error);
    });
    db.close();
    return 'written'";

const READ_LENGTH: &str = "
    const request = indexedDB.open('db');
    const db = await new Promise((resolve, reject) => {
        request.onsuccess = () => resolve(request.result);
        request.onerror = () => reject(request.error);
    });
    const get = db.transaction('secret').objectStore('secret').get('key');
    const value = await new Promise((resolve, reject) => {
        get.onsuccess = () => resolve(get.result);
        get.onerror = () => reject(get.error);
    });
    db.close();
    return value.length";

#[test]
fn test_indexed_db() {
    let servo_test = servo_test();
    let (_server, url) = server();
    for (from, to) in BOTH_WAYS {
        let url = url
            .join(if from { "/private" } else { "/ordinary" })
            .unwrap();
        // Another origin for each round: another server.
        let (_server, origin) = server();
        let url = origin.join(url.path()).unwrap();
        let writer = Page::open(&servo_test, &url, from);
        let other_kind = Page::open(&servo_test, &url, to);
        assert_eq!(writer.await_string(WRITE), "written");

        assert_eq!(other_kind.await_string(STORE_NAMES), "", "private: {from}");
        // Read by a second page of the same kind, after every connection was closed.
        let same_kind = Page::open(&servo_test, &url, from);
        assert_eq!(
            same_kind.await_string(READ_LENGTH),
            "100000",
            "private: {from}"
        );
        // A private page's database has a size too: a page must not tell the two apart.
        let usage: u64 = same_kind
            .await_string("return (await navigator.storage.estimate()).usage")
            .parse()
            .expect("a number of bytes");
        assert!(usage >= 100000, "usage {usage}, private: {from}");
        // Deleting a database works, and it is gone.
        assert_eq!(
            same_kind.await_string(
                "await new Promise((resolve, reject) => {
                     const request = indexedDB.deleteDatabase('db');
                     request.onsuccess = resolve;
                     request.onerror = () => reject(request.error);
                 });
                 return 'deleted'"
            ),
            "deleted"
        );
        assert_eq!(writer.await_string(STORE_NAMES), "", "private: {from}");
    }
}

fn entries(directory: &Path, found: &mut BTreeSet<String>) {
    for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
        found.insert(entry.path().display().to_string());
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            entries(&entry.path(), found);
        }
    }
}

/// A private page stores all that it can, and no file or directory appears under the folders
/// that the engine writes to. A file that is made and removed again is not seen here; `strace`
/// sees it, between the two marks (`mkdir` of a path that cannot be made).
#[test]
fn test_private_page_creates_no_file() {
    let root = std::env::temp_dir().join(format!("private-pages-{}", std::process::id()));
    for name in ["storage", "cache", "tmp"] {
        std::fs::create_dir_all(root.join(name)).unwrap();
    }
    // The engine's temporary folders. `nextest`, which `mach` uses, runs each test in a
    // process of its own, and no other thread of this one runs yet.
    #[expect(unsafe_code)]
    unsafe {
        std::env::set_var("TMPDIR", root.join("tmp"));
    }
    let opts = Opts {
        storage_directory: Some(root.join("storage")),
        cache_directory: Some(root.join("cache")),
        ..Default::default()
    };
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_indexeddb_enabled = true;
        preferences.dom_serviceworker_enabled = true;
        preferences.dom_storage_manager_api_enabled = true;
        builder.opts(opts).preferences(preferences)
    });
    let (_server, url) = server();
    // An ordinary page first, so that what the engine makes for any page is there.
    let _ordinary = Page::open(&servo_test, &url, ORDINARY);
    let mut before = BTreeSet::new();
    entries(&root, &mut before);
    let _ = std::fs::create_dir("/nonexistent/private-page-begins");

    let page = Page::open(&servo_test, &url, PRIVATE);
    assert_eq!(page.await_string(WRITE), "written");
    assert_eq!(
        page.await_string(
            "document.cookie = 'a=b; max-age=1000';
             localStorage.setItem('k', 'v');
             sessionStorage.setItem('k', 'v');
             await caches.open('c');
             await fetch(URL.createObjectURL(new Blob(['secret'])));
             new BroadcastChannel('c').postMessage('m');
             await navigator.serviceWorker.register('/worker.js');
             await navigator.storage.estimate();
             return 'stored'"
        ),
        "stored"
    );

    let _ = std::fs::create_dir("/nonexistent/private-page-ends");
    let mut after = BTreeSet::new();
    entries(&root, &mut after);
    let made: Vec<_> = after.difference(&before).collect();
    assert!(made.is_empty(), "the private page made {made:?}");
    drop(page);
    let _ = std::fs::remove_dir_all(&root);
}

fn recording_server() -> (Server, Url, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let record = seen.clone();
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let path = request.uri().to_string();
            let cookie = request
                .headers()
                .get("cookie")
                .and_then(|value| value.to_str().ok())
                .unwrap_or("-")
                .to_owned();
            let (content_type, body) = if path.contains("worker-") {
                let name = if path.contains("worker-private") {
                    "private"
                } else {
                    "ordinary"
                };
                (
                    "text/javascript",
                    format!(
                        "self.addEventListener('message', event => {{
                             fetch('/heard/{name}/' + event.data, {{credentials: 'include'}});
                         }});"
                    ),
                )
            } else {
                ("text/html", "<!DOCTYPE html><title>page</title>".to_owned())
            };
            record
                .lock()
                .unwrap()
                .push(format!("{path} cookie={cookie}"));
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
            *response.body_mut() = make_body(body.into_bytes());
        },
    );
    (server, url.url().into_url(), seen)
}

/// Both kinds register a worker for one scope; a message reaches the sender's kind only, and
/// the worker's own requests carry the cookies of its kind.
#[test]
fn test_service_worker_messages() {
    let servo_test = servo_test();
    let (_server, url, seen) = recording_server();
    let ordinary = Page::open(&servo_test, &url, ORDINARY);
    let private = Page::open(&servo_test, &url, PRIVATE);
    for (page, name) in [(&ordinary, "ordinary"), (&private, "private")] {
        page.run(&format!("document.cookie = 'kind={name}'"));
        assert_eq!(
            page.await_string(&format!(
                "window.reg = await navigator.serviceWorker.register('/worker-{name}.js',
                     {{ scope: '/' }});
                 return 'registered'"
            )),
            "registered"
        );
    }
    for (page, name) in [(&private, "private"), (&ordinary, "ordinary")] {
        page.wait_for("reg.active || reg.waiting || reg.installing");
        page.run(&format!(
            "(reg.active || reg.waiting || reg.installing).postMessage('from-{name}')"
        ));
        spin(&servo_test, "the worker to hear", || {
            seen.lock()
                .unwrap()
                .iter()
                .any(|line| line.contains(&format!("/from-{name}")))
        });
    }
    let heard: Vec<String> = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|line| line.contains("/heard/"))
        .cloned()
        .collect();
    assert_eq!(
        heard,
        [
            "/heard/private/from-private cookie=kind=private",
            "/heard/ordinary/from-ordinary cookie=kind=ordinary"
        ]
    );
}

/// A page that holds a frame of another server, and asks it to store and to read. The frame is
/// inside a frame of the page's own, so that the kind is handed down twice.
const ADD_FRAME: &str = "
    const outer = document.createElement('iframe');
    outer.srcdoc = '<p></p>';
    await new Promise(resolve => { outer.onload = resolve; document.body.append(outer); });
    window.frame = outer.contentDocument.createElement('iframe');
    frame.src = url;
    await new Promise(resolve => {
        frame.onload = resolve;
        outer.contentDocument.body.append(frame);
    });
    window.ask = (page, value) => new Promise(resolve => {
        const timer = setInterval(() => frame.contentWindow.postMessage(value, '*'), 20);
        const hear = event => {
            const [from, stored] = event.data.split('|');
            if (from !== page || (value !== null && stored !== value)) {
                return;
            }
            clearInterval(timer);
            removeEventListener('message', hear);
            resolve(stored);
        };
        addEventListener('message', hear);
    });
    return 'added'";

/// The frame tells the top page its address's query and the number that `/number` has for it, once
/// when it is loaded and once for each message. The server counts its answers and lets them be
/// kept, so frames that share an HTTP cache tell the same number. (A frame of another site keeps
/// no storage in a private page, whatever the settings say.)
fn frame_server() -> (Server, Url) {
    let asked = std::sync::atomic::AtomicUsize::new(0);
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            if request.uri().path() == "/number" {
                let number = asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                response
                    .headers_mut()
                    .insert(CACHE_CONTROL, HeaderValue::from_static("max-age=3600"));
                *response.body_mut() = make_body(number.to_string().into_bytes());
                return;
            }
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(
                b"<!DOCTYPE html><script>
                  const number = fetch('/number', {cache: 'force-cache'}).then(r => r.text());
                  const tell = async () =>
                      top.postMessage(location.search + '|' + await number, '*');
                  addEventListener('message', tell);
                  tell();
                  </script>"
                    .to_vec(),
            );
        },
    );
    // Another host than the page's `localhost`: a frame of the same host would run in the
    // page's own process, whatever kind the constellation gave it.
    let mut url = url.url().into_url();
    url.set_host(Some("127.0.0.1")).unwrap();
    (server, url)
}

/// A frame has the kind of the page that holds it, also when history brings it back.
#[test]
fn test_frames() {
    // One step of history is kept, so that going back makes the frame's page anew.
    let servo_test = servo_test_with(|preferences| preferences.session_history_max_length = 1);
    let (_server, url) = server();
    for (from, to) in BOTH_WAYS {
        // Another frame origin for each round: another server.
        let (_frame_server, frame_url) = frame_server();
        let add = format!("const url = '{frame_url}'; {ADD_FRAME}");
        let writer = Page::open(&servo_test, &url, from);
        let same_kind = Page::open(&servo_test, &url, from);
        let other_kind = Page::open(&servo_test, &url, to);
        let read = "return ask('', null)";
        // The writer's frame asks first, so that its kind's cache holds the number 1.
        assert_eq!(writer.await_string(&add), "added");
        assert_eq!(writer.await_string(read), "1", "private: {from}");
        for page in [&same_kind, &other_kind] {
            assert_eq!(page.await_string(&add), "added");
        }
        assert_eq!(other_kind.await_string(read), "2", "private: {from}");
        assert_eq!(same_kind.await_string(read), "1", "private: {from}");

        // Two more pages in the frame, then back to the first, which was given up. They are on
        // the page's own host, so that the first page's process ends and going back needs a
        // new one, of the kind that history hands it.
        let mut elsewhere = frame_url.clone();
        elsewhere.set_host(Some("localhost")).unwrap();
        for query in ["?second", "?third"] {
            writer.run(&format!("frame.src = '{elsewhere}{query}'"));
            // Another origin than the first page's, whose number is not kept for it.
            assert_ne!(
                writer.await_string(&format!("return ask('{query}', null)")),
                "1"
            );
        }
        // The frame that history brings back speaks on its own, so that the test does not send
        // to it through `frame.contentWindow`, where it got no answer after changing processes.
        writer.run(
            "window.back = new Promise(resolve => addEventListener('message', event => {
                 const [from, number] = event.data.split('|');
                 if (from === '') resolve(number);
             }));
             history.go(-2)",
        );
        assert_eq!(
            writer.await_string("return await back"),
            "1",
            "private: {from}"
        );
        assert_eq!(other_kind.await_string(read), "2", "private: {from}");
    }
}

/// A server that notes the path of each request and lets the browser keep every answer.
fn counting_server() -> (Server, Url, Arc<Mutex<Vec<String>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let record = seen.clone();
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            record.lock().unwrap().push(request.uri().path().to_owned());
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            response
                .headers_mut()
                .insert(CACHE_CONTROL, HeaderValue::from_static("max-age=3600"));
            *response.body_mut() = make_body(b"<!DOCTYPE html><title>page</title>".to_vec());
        },
    );
    (server, url.url().into_url(), seen)
}

fn requests(seen: &Mutex<Vec<String>>, path: &str) -> usize {
    seen.lock()
        .unwrap()
        .iter()
        .filter(|seen| *seen == path)
        .count()
}

/// A cookie, a file in the HTTP cache, a cache of the Cache API and `localStorage`.
#[test]
fn test_cookies_cached_files_and_local_storage() {
    let servo_test = servo_test();
    for (from, to) in BOTH_WAYS {
        // Another origin for each round: another server.
        let (_server, url, seen) = counting_server();
        let writer = Page::open(&servo_test, &url, from);
        let same_kind = Page::open(&servo_test, &url, from);
        let other_kind = Page::open(&servo_test, &url, to);
        let fetch = "await (await fetch('/file')).text(); return 'fetched'";

        assert_eq!(
            writer.await_string(
                "document.cookie = 'secret=1; max-age=1000';
                 localStorage.setItem('secret', '1');
                 await caches.open('secret');
                 return 'stored'"
            ),
            "stored"
        );
        assert_eq!(writer.await_string(fetch), "fetched");

        // `Cache` cannot hold files yet (it has no `put`), so the cache's name is what can leak.
        let stored = "return [document.cookie, localStorage.getItem('secret'),
                              await caches.has('secret'),
                              (await caches.keys()).join()].join()";
        assert_eq!(
            other_kind.await_string(stored),
            ",,false,",
            "private: {from}"
        );
        assert_eq!(
            same_kind.await_string(stored),
            "secret=1,1,true,secret",
            "private: {from}"
        );

        assert_eq!(same_kind.await_string(fetch), "fetched");
        assert_eq!(requests(&seen, "/file"), 1, "private: {from}");
        assert_eq!(other_kind.await_string(fetch), "fetched");
        assert_eq!(requests(&seen, "/file"), 2, "private: {from}");
        // Cookies do not heed the port, so the next round's server would be sent this one.
        writer.run("document.cookie = 'secret=1; max-age=0'");
    }
}

/// Wait until the page's document is the one at `url` and has loaded. While one document
/// replaces another, a script is refused.
fn wait_for_document(servo_test: &ServoTest, webview: &WebView, url: &Url) {
    let script = format!("location.href === '{url}' && document.readyState === 'complete'");
    spin(servo_test, url.as_str(), || {
        evaluate_javascript(servo_test, webview.clone(), &script) == Ok(JSValue::Boolean(true))
    });
}

/// Keeps the pages that a page opens.
#[derive(Default)]
struct OpenerDelegate {
    loaded: Cell<bool>,
    opened: RefCell<Vec<(WebView, Rc<WebViewDelegateImpl>)>>,
    rendering_context: RefCell<Option<Rc<dyn RenderingContext>>>,
    private: Cell<bool>,
    crashes: Cell<u32>,
}

impl WebViewDelegate for OpenerDelegate {
    fn notify_crashed(&self, _webview: WebView, _reason: String, _backtrace: Option<String>) {
        self.crashes.set(self.crashes.get() + 1);
    }

    fn notify_load_status_changed(&self, _webview: WebView, status: LoadStatus) {
        if status == LoadStatus::Complete {
            self.loaded.set(true);
        }
    }

    fn request_create_new(&self, _parent: WebView, request: CreateNewWebViewRequest) {
        let delegate = Rc::new(WebViewDelegateImpl::default());
        let webview = request
            .builder(self.rendering_context.borrow().clone().unwrap())
            .delegate(delegate.clone())
            // What the embedder says here is not listened to.
            .private(self.private.get())
            .build();
        self.opened.borrow_mut().push((webview, delegate));
    }
}

/// A page that a page opened has its opener's kind, also once it has left the opener's process.
#[test]
fn test_opened_pages() {
    let servo_test = servo_test();
    for (from, to) in BOTH_WAYS {
        let (_server, url) = server();
        let delegate = Rc::new(OpenerDelegate::default());
        *delegate.rendering_context.borrow_mut() = Some(servo_test.rendering_context.clone());
        delegate.private.set(to);
        let opener = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .private(from)
            .url(url.clone())
            .build();
        spin(&servo_test, "the opener to load", || delegate.loaded.get());
        evaluate_javascript(
            &servo_test,
            opener.clone(),
            "localStorage.setItem('k', 'secret'); window.open(location.href); null",
        )
        .unwrap();
        spin(&servo_test, "the opened page", || {
            !delegate.opened.borrow().is_empty()
        });
        let opened = delegate.opened.borrow()[0].0.clone();
        // A new page is complete once while it is still the empty one that it starts as, so
        // wait until the document at the address says that it is complete.
        wait_for_document(&servo_test, &opened, &url);
        let read = "String(localStorage.getItem('k'))";
        assert_eq!(
            evaluate_javascript(&servo_test, opened.clone(), read),
            Ok(JSValue::String("secret".into())),
            "private: {from}"
        );
        let other_kind = Page::open(&servo_test, &url, to);
        assert_eq!(other_kind.string(read), "null", "private: {from}");

        // Until here it ran beside its opener. A page of another host gets an event loop of
        // its own, whose kind is the one that was noted for the opened page.
        let mut elsewhere = url.clone();
        elsewhere.set_host(Some("127.0.0.1")).unwrap();
        let same_kind = Page::open(&servo_test, &elsewhere, from);
        same_kind.run("localStorage.setItem('k', 'there')");
        opened.load(elsewhere.clone());
        wait_for_document(&servo_test, &opened, &elsewhere);
        assert_eq!(
            evaluate_javascript(&servo_test, opened, read),
            Ok(JSValue::String("there".into())),
            "private: {from}"
        );
    }
}

/// A browser in which a page can crash itself with `ServoTestUtils.panic()`.
fn crashing_servo_test(change: fn(&mut servo::Preferences)) -> ServoTest {
    let servo_test = ServoTest::new_with_builder(move |builder| {
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_servo_helpers_enabled = true;
        change(&mut preferences);
        let opts = Opts {
            hard_fail: false,
            ..Default::default()
        };
        builder.preferences(preferences).opts(opts)
    });
    servo_test.servo().setup_logging();
    // The panic reaches the constellation through the log.
    std::panic::set_hook(Box::new(|info| log::error!("{info}")));
    servo_test
}

/// The page that replaces a crashed one has its kind, and so has what is loaded after it.
#[test]
fn test_crashed_page() {
    // A crash page is of no site, so while the network is kept apart by site it shares a cache
    // with no page. Without that, its requests show which kind's cache it uses.
    let servo_test = crashing_servo_test(|preferences| preferences.network_apart_enabled = false);

    for (from, to) in BOTH_WAYS {
        let (_server, url, seen) = counting_server();
        let page = Page::open(&servo_test, &url, from);
        let other_kind = Page::open(&servo_test, &url, to);
        // Each kind keeps a file of its own in its HTTP cache.
        for (page, path) in [(&page, "/mine"), (&other_kind, "/theirs")] {
            assert_eq!(
                page.await_string(&format!(
                    "localStorage.setItem('k', '{path}');
                     await (await fetch('{path}')).text();
                     return 'kept'"
                )),
                "kept"
            );
        }

        page.delegate.load_status_changed.set(false);
        page.webview
            .evaluate_javascript("ServoTestUtils.panic()", |_| {});
        spin(&servo_test, "the crash page", || {
            page.delegate.crashes.get() == 1 && page.delegate.load_status_changed.get()
        });

        // The crash page has no origin, so it cannot read what its kind has stored. It can ask
        // for a file, and the server sees whether the cache of its kind held it.
        for path in ["mine", "theirs"] {
            let address = url.join(path).unwrap();
            assert_eq!(
                page.await_string(&format!(
                    "await fetch('{address}', {{ mode: 'no-cors' }}); return 'fetched'"
                )),
                "fetched"
            );
        }
        assert_eq!(requests(&seen, "/mine"), 1, "private: {from}");
        assert_eq!(requests(&seen, "/theirs"), 2, "private: {from}");

        page.delegate.load_status_changed.set(false);
        page.webview.load(url.clone());
        spin(&servo_test, "the page after the crash", || {
            page.delegate.load_status_changed.get()
        });
        assert_eq!(
            page.string("String(localStorage.getItem('k'))"),
            "/mine",
            "private: {from}"
        );
    }
}

/// The page that replaces a crashed one is sandboxed, and so it runs apart from the other pages
/// of its site, also when history brings it back.
#[test]
fn test_crashed_page_from_history() {
    // One step of history is kept, so that going back two makes the page anew.
    let servo_test = crashing_servo_test(|preferences| preferences.session_history_max_length = 1);
    let (_server, url) = server();
    let delegate = Rc::new(OpenerDelegate::default());
    *delegate.rendering_context.borrow_mut() = Some(servo_test.rendering_context.clone());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url.clone())
        .build();
    let loaded = |what: &str| {
        spin(&servo_test, what, || delegate.loaded.get());
        delegate.loaded.set(false);
    };
    loaded("the first page");

    webview.evaluate_javascript("ServoTestUtils.panic()", |_| {});
    spin(&servo_test, "the crash", || delegate.crashes.get() == 1);
    loaded("the crash page");

    for path in ["second", "third"] {
        webview.load(url.join(path).unwrap());
        loaded(path);
    }
    webview.go_back(1);
    spin(&servo_test, "the second page again", || {
        webview.url() == url.join("second").ok()
    });

    // A window that this page opens runs beside it.
    evaluate_javascript(
        &servo_test,
        webview.clone(),
        "window.open(location.href); null",
    )
    .unwrap();
    spin(&servo_test, "the opened page", || {
        !delegate.opened.borrow().is_empty()
    });
    let (opened, _) = delegate.opened.borrow()[0].clone();
    // A new window first holds `about:blank`, which has loaded too. A script that runs there
    // is gone with it, so this waits for the page itself.
    spin(&servo_test, "the opened page to load", || {
        matches!(
            evaluate_javascript(
                &servo_test,
                opened.clone(),
                "location.href !== 'about:blank' && document.readyState === 'complete'",
            ),
            Ok(JSValue::Boolean(true))
        )
    });
    // How long the tab takes to answer while the opened page is busy.
    let answer_time = || {
        evaluate_javascript(
            &servo_test,
            opened.clone(),
            "setTimeout(() => {
                 const end = Date.now() + 5000;
                 while (Date.now() < end) {}
             }, 0); null",
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let start = Instant::now();
        evaluate_javascript(&servo_test, webview.clone(), "null").unwrap();
        start.elapsed()
    };
    let waited = answer_time();
    assert!(waited > Duration::from_secs(3), "waited {waited:?}");

    delegate.loaded.set(false);
    webview.go_back(1);
    loaded("the crash page from the history");
    assert_eq!(webview.url(), Some(url.clone()));
    let waited = answer_time();
    assert!(waited < Duration::from_secs(3), "waited {waited:?}");
}

/// A new service worker is activated when the pages of its origin and its kind have heard of
/// it. A page of the other kind is not told, so one that is busy does not hold it back.
///
/// One test for each pair of kinds: more rounds in one take longer than a test may.
fn service_worker_install_waits_for_its_kind_only(from: bool, busy_kind: bool) {
    let servo_test = servo_test();
    let (_server, url) = server();
    let registrant = Page::open(&servo_test, &url, from);
    let busy = Page::open(&servo_test, &url, busy_kind);
    busy.run(
        "setTimeout(() => {
             const end = Date.now() + 5000;
             while (Date.now() < end) {}
         }, 0)",
    );
    std::thread::sleep(Duration::from_millis(200));
    let start = Instant::now();
    assert_eq!(
        registrant.await_string(
            "const reg = await navigator.serviceWorker.register('/worker.js');
             window.worker = reg.installing || reg.waiting || reg.active;
             return 'registered'"
        ),
        "registered"
    );
    registrant.wait_for("worker.state === 'activated'");
    let waited = start.elapsed();
    // The same kind waits, which shows that the busy page is one that would be told.
    assert_eq!(
        waited > Duration::from_secs(3),
        busy_kind == from,
        "private: {from}, busy page private: {busy_kind}, waited {waited:?}"
    );
    // Let the busy page finish before the test ends.
    assert_eq!(busy.string("'done'"), "done");
}

/// A page of the origin that is still loading has no global yet. It answers all the same, so the
/// new service worker is activated while it loads.
#[test]
fn test_service_worker_install_beside_a_page_that_is_loading() {
    let servo_test = servo_test();
    let listener = TcpListener::bind("127.0.0.1:0").expect("A listener");
    let port = listener
        .local_addr()
        .expect("The listener's address")
        .port();
    let (asked, slow_page_asked) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        // Never answered, and open until the test ends.
        let mut held = Vec::new();
        for mut stream in listener.incoming().flatten() {
            let mut request = [0; 4096];
            let length = stream.read(&mut request).unwrap_or(0);
            let request = &request[..length];
            if request.starts_with(b"GET /slow ") {
                held.push(stream);
                let _ = asked.send(());
                continue;
            }
            let (content_type, body) = if request.starts_with(b"GET /worker.js ") {
                (
                    "text/javascript",
                    "self.addEventListener('install', () => {});",
                )
            } else {
                ("text/html", "<!DOCTYPE html><title>page</title>")
            };
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nConnection: close\r\n\
                 Content-Length: {}\r\n\r\n{body}",
                body.len()
            );
        }
    });
    let url = Url::parse(&format!("http://localhost:{port}/")).expect("A URL");
    let registrant = Page::open(&servo_test, &url, ORDINARY);
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let _loading = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url.join("/slow").expect("A URL"))
        .build();
    spin(&servo_test, "the slow page to be asked for", || {
        slow_page_asked.try_recv().is_ok()
    });

    assert_eq!(
        registrant.await_string(
            "const reg = await navigator.serviceWorker.register('/worker.js');
             window.worker = reg.installing || reg.waiting || reg.active;
             return 'registered'"
        ),
        "registered"
    );
    registrant.wait_for("worker.state === 'activated'");
    delegate.reset();
}

#[test]
fn test_service_worker_install_of_a_private_page_beside_an_ordinary_one() {
    service_worker_install_waits_for_its_kind_only(true, false);
}

#[test]
fn test_service_worker_install_of_a_private_page_beside_a_private_one() {
    service_worker_install_waits_for_its_kind_only(true, true);
}

#[test]
fn test_service_worker_install_of_an_ordinary_page_beside_a_private_one() {
    service_worker_install_waits_for_its_kind_only(false, true);
}

#[test]
fn test_service_worker_install_of_an_ordinary_page_beside_an_ordinary_one() {
    service_worker_install_waits_for_its_kind_only(false, false);
}

// The end of a private session (`docs/design/ux/windows.md`, PV4 and PV5): when the last private
// page is closed, the private set is empty for the next one, and nothing that is still under way
// writes into it or into the ordinary set.

/// What a private page is asked to keep, each kind of thing that the engine stores.
const KEEP: &str = "
    document.cookie = 'kept=private; max-age=1000';
    localStorage.setItem('kept', 'private');
    await caches.open('kept');
    await (await fetch('/file')).text();
    await navigator.serviceWorker.register('/worker.js');
    return 'kept'";

/// The same things, read back.
const KEPT: &str = "
    const registration = await navigator.serviceWorker.getRegistration();
    const databases = await new Promise((resolve, reject) => {
        const request = indexedDB.open('db');
        request.onsuccess = () => {
            resolve(Array.from(request.result.objectStoreNames).join());
            request.result.close();
        };
        request.onerror = () => reject(request.error);
    });
    return [document.cookie, localStorage.getItem('kept'), await caches.has('kept'),
            databases, Boolean(registration)].join()";

const NOTHING: &str = ",,false,,false";

/// A cookie, `localStorage`, a cache of the Cache API, IndexedDB, a file in the HTTP cache and a
/// service worker registration stay while one private page is open, and are gone once none is.
/// The ordinary ones stay.
#[test]
fn test_end_of_private_session() {
    let servo_test = servo_test();
    let (_server, url, seen) = counting_server();
    let ordinary = Page::open(&servo_test, &url, ORDINARY);
    assert_eq!(
        ordinary.await_string("localStorage.setItem('kept', 'ordinary'); return 'kept'"),
        "kept"
    );

    // Twice: the threads made for the second session are ended too.
    for round in 1..=2 {
        let first = Page::open(&servo_test, &url, PRIVATE);
        assert_eq!(first.await_string(KEPT), NOTHING, "round {round}");
        // Version 2: the read above has made the database, without the store, at version 1.
        let write = WRITE.replace("open('db')", "open('db', 2)");
        assert_eq!(first.await_string(&write), "written");
        assert_eq!(first.await_string(KEEP), "kept");
        let second = Page::open(&servo_test, &url, PRIVATE);

        drop(first);
        assert_eq!(
            second.await_string(KEPT),
            "kept=private,private,true,secret,true",
            "round {round}: another private page is open"
        );
        let requests_before = requests(&seen, "/file");
        assert_eq!(
            second.await_string("await (await fetch('/file')).text(); return 'fetched'"),
            "fetched"
        );
        assert_eq!(requests(&seen, "/file"), requests_before, "round {round}");

        drop(second);
        let next = Page::open(&servo_test, &url, PRIVATE);
        assert_eq!(next.await_string(KEPT), NOTHING, "round {round}");
        assert_eq!(
            next.await_string("await (await fetch('/file')).text(); return 'fetched'"),
            "fetched"
        );
        assert_eq!(
            requests(&seen, "/file"),
            requests_before + 1,
            "round {round}: the next session asks for the file again"
        );
        drop(next);
    }
    assert_eq!(ordinary.string("localStorage.getItem('kept')"), "ordinary");
}

/// What a page of `private` kind keeps, for the calls of the embedder to find and to clear.
fn keep_for_the_embedder(page: &Page, private: bool) {
    let name = if private { "private" } else { "ordinary" };
    assert_eq!(
        page.await_string(&format!(
            "document.cookie = '{name}=1; max-age=1000';
             localStorage.setItem('k', '1');
             sessionStorage.setItem('k', '1');
             await (await fetch('/{name}')).text();
             return 'kept'"
        )),
        "kept"
    );
}

/// What [`keep_for_the_embedder`] stores that the list of sites names: nothing of IndexedDB.
fn kept_by_the_pages() -> StorageType {
    StorageType::all() - StorageType::IndexedDB
}

/// The kinds of data listed for `kind`, and the cached files and cookies.
fn listed(servo_test: &ServoTest, url: &Url, kind: PageKind) -> (StorageType, usize, Vec<String>) {
    let site_data = servo_test.servo().site_data_manager();
    let types = site_data
        .site_data(kind, StorageType::all())
        .iter()
        .fold(StorageType::empty(), |all, site| all | site.storage_types());
    let cached = servo_test
        .servo()
        .network_manager()
        .cache_entries(kind)
        .len();
    let mut cookies: Vec<String> = site_data
        .cookies_for_url(kind, url.clone(), CookieSource::HTTP)
        .iter()
        .map(|cookie| cookie.name().to_owned())
        .collect();
    cookies.sort();
    (types, cached, cookies)
}

/// Clearing one kind leaves the other alone, and so does listing it.
#[test]
fn test_clearing_one_kind_leaves_the_other() {
    let servo_test = servo_test();
    for (cleared, left, left_name) in [
        (PageKind::Private, PageKind::Ordinary, "ordinary"),
        (PageKind::Ordinary, PageKind::Private, "private"),
    ] {
        // Another server for each round, so that nothing is in a cache from the last one.
        let (_server, url, _) = counting_server();
        let ordinary = Page::open(&servo_test, &url, ORDINARY);
        let private = Page::open(&servo_test, &url, PRIVATE);
        keep_for_the_embedder(&ordinary, false);
        keep_for_the_embedder(&private, true);

        let site_data = servo_test.servo().site_data_manager();
        let network = servo_test.servo().network_manager();
        let done = Rc::new(Cell::new(false));
        let noted = done.clone();
        site_data.clear_session_cookies(cleared, Some(Box::new(move || noted.set(true))));
        spin(&servo_test, "the session cookies to be cleared", || {
            done.get()
        });
        done.set(false);
        let noted = done.clone();
        site_data.clear_cookies(cleared, Some(Box::new(move || noted.set(true))));
        spin(&servo_test, "the cookies to be cleared", || done.get());
        let sites: Vec<String> = site_data
            .site_data(PageKind::Both, StorageType::all())
            .iter()
            .map(|site| site.name())
            .collect();
        let sites: Vec<&str> = sites.iter().map(String::as_str).collect();
        site_data.clear_site_data(cleared, &sites, StorageType::Local | StorageType::Session);
        network.clear_cache(cleared);

        assert_eq!(
            listed(&servo_test, &url, cleared),
            (StorageType::empty(), 0, vec![]),
            "cleared: {cleared:?}"
        );
        let (types, cached, cookies) = listed(&servo_test, &url, left);
        assert_eq!(types, kept_by_the_pages(), "left: {left:?}");
        assert!(cached > 0, "left: {left:?}");
        assert!(
            cookies.contains(&left_name.to_owned()),
            "left: {left:?}, {cookies:?}"
        );
        site_data.clear_cookies(PageKind::Both, None);
        site_data.clear_site_data(
            PageKind::Both,
            &sites,
            StorageType::Local | StorageType::Session,
        );
        network.clear_cache(PageKind::Both);
    }
}

/// Listing and clearing site data as a private session ends: every call returns, every
/// callback is called, and the ordinary data stays.
#[test]
fn test_site_data_listed_and_cleared_as_a_private_session_ends() {
    let servo_test = servo_test();
    let (_server, url, _) = counting_server();
    let ordinary = Page::open(&servo_test, &url, ORDINARY);
    keep_for_the_embedder(&ordinary, false);
    let site_data = servo_test.servo().site_data_manager();
    let network = servo_test.servo().network_manager();
    let done = Rc::new(Cell::new(0));
    let mut asked = 0;

    for _ in 0..3 {
        let private = Page::open(&servo_test, &url, PRIVATE);
        keep_for_the_embedder(&private, true);
        let session = network.private_session();
        drop(private);
        // The constellation ends the session on its own thread, while these calls are made.
        let start = Instant::now();
        let mut ended = None;
        let after = Duration::from_millis(200);
        while ended.is_none_or(|ended: Instant| ended.elapsed() < after) {
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "the session did not end"
            );
            listed(&servo_test, &url, PageKind::Private);
            site_data.clear_site_data(PageKind::Private, &["localhost"], StorageType::all());
            network.clear_cache(PageKind::Private);
            site_data.clear_cookies(PageKind::Private, None);
            site_data.clear_session_cookies(PageKind::Private, None);
            for clear in [
                SiteDataManager::clear_cookies,
                SiteDataManager::clear_session_cookies,
            ] {
                let noted = done.clone();
                clear(
                    site_data,
                    PageKind::Private,
                    Some(Box::new(move || noted.set(noted.get() + 1))),
                );
                asked += 1;
            }
            servo_test.servo().spin_event_loop();
            if ended.is_none() && network.private_session() != session {
                ended = Some(Instant::now());
            }
        }
    }
    spin(&servo_test, "every callback", || done.get() == asked);

    let (types, cached, cookies) = listed(&servo_test, &url, PageKind::Ordinary);
    assert_eq!(types, kept_by_the_pages());
    assert!(cached > 0);
    assert_eq!(cookies, ["ordinary"]);
}

/// A private page that is busy when its session ends runs on, and then writes and asks. Nothing
/// of it reaches the next private session or ordinary pages, and no request reaches the server.
#[test]
fn test_late_writes_of_an_ended_private_session() {
    let servo_test = servo_test();
    let (_server, url, seen) = counting_server();
    let old = Page::open(&servo_test, &url, PRIVATE);
    old.run(
        "setTimeout(() => {
             const url = URL.createObjectURL(new Blob(['x']));
             const end = Date.now() + 3000;
             while (Date.now() < end) {}
             localStorage.setItem('late', '1');
             document.cookie = 'late=1; max-age=1000';
             new BroadcastChannel('late').postMessage('late');
             fetch('/late', {keepalive: true});
             new SharedWorker(url);
         }, 0)",
    );
    std::thread::sleep(Duration::from_millis(200));
    drop(old);

    let next = Page::open(&servo_test, &url, PRIVATE);
    let ordinary = Page::open(&servo_test, &url, ORDINARY);
    for page in [&next, &ordinary] {
        page.run(
            "window.heard = 0;
             window.channel = new BroadcastChannel('late');
             channel.onmessage = () => heard++",
        );
    }
    let start = Instant::now();
    spin(&servo_test, "the old script to end", || {
        start.elapsed() > Duration::from_secs(5)
    });
    for page in [&next, &ordinary] {
        assert_eq!(
            page.string("[localStorage.getItem('late'), document.cookie, heard].join()"),
            ",,0"
        );
    }
    assert_eq!(requests(&seen, "/late"), 0);
    // Ordinary pages can still fetch after what the old script did.
    assert_eq!(
        ordinary.await_string("return (await fetch('/alive')).status"),
        "200"
    );
}

/// What the server of [`holding_server`] noted: each request as `path cookie=...`, and
/// `closed path` when the browser closed the connection that last asked for `path`.
type Noted = Arc<Mutex<Vec<String>>>;

/// A server that shows what the browser does with a connection. `/stall-headers` is never
/// answered, `/stall-body` sends the first bytes only, `/ws` is a WebSocket, and every other
/// path is a page on a connection that is kept.
fn holding_server() -> (Url, Noted) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let noted: Noted = Default::default();
    let record = noted.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let record = record.clone();
            std::thread::spawn(move || hold(stream, &record));
        }
    });
    (url, noted)
}

fn hold(mut stream: TcpStream, noted: &Mutex<Vec<String>>) {
    let mut last = String::new();
    let mut buffer = [0; 8192];
    loop {
        // The request line and headers, peeked first so that a WebSocket's can be left for it.
        let Ok(length) = stream.peek(&mut buffer) else {
            break;
        };
        if length == 0 {
            break;
        }
        let head = String::from_utf8_lossy(&buffer[..length]).into_owned();
        let Some(end) = head.find("\r\n\r\n") else {
            std::thread::sleep(Duration::from_millis(5));
            continue;
        };
        let path = head.split(' ').nth(1).unwrap_or_default().to_owned();
        let cookie = head
            .lines()
            .find_map(|line| {
                line.strip_prefix("cookie: ")
                    .or(line.strip_prefix("Cookie: "))
            })
            .unwrap_or("-");
        noted
            .lock()
            .unwrap()
            .push(format!("{path} cookie={cookie}"));
        last = path;
        if last == "/ws" {
            let Ok(mut socket) = tungstenite::accept(stream) else {
                return;
            };
            while socket.read().is_ok() {}
            noted.lock().unwrap().push(format!("closed {last}"));
            return;
        }
        if stream.read_exact(&mut buffer[..end + 4]).is_err() {
            break;
        }
        let answer = match last.as_str() {
            "/stall-headers" => "",
            "/stall-body" => {
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 100\r\n\r\nfirst"
            },
            _ => {
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 15\r\n\r\n<!DOCTYPE html>"
            },
        };
        if stream.write_all(answer.as_bytes()).is_err() {
            break;
        }
    }
    noted.lock().unwrap().push(format!("closed {last}"));
}

fn wait_for_line(servo_test: &ServoTest, noted: &Mutex<Vec<String>>, start: &str) {
    spin(servo_test, start, || {
        noted
            .lock()
            .unwrap()
            .iter()
            .any(|line| line.starts_with(start))
    });
}

/// Requests under way are cancelled, also ones that outlive their page (`keepalive`) and ones
/// whose server is silent, and connections that are kept for later are closed.
#[test]
fn test_requests_of_an_ended_private_session() {
    let servo_test = servo_test();
    let (url, noted) = holding_server();
    // Nothing of the page's own is left on this connection but the pool's.
    let page = Page::open(&servo_test, &url, PRIVATE);
    page.run(
        "fetch('/stall-headers', {keepalive: true});
         fetch('/stall-body', {keepalive: true})",
    );
    wait_for_line(&servo_test, &noted, "/stall-headers");
    wait_for_line(&servo_test, &noted, "/stall-body");
    assert_eq!(
        page.await_string("await (await fetch('/kept')).text(); return 'ok'"),
        "ok"
    );
    drop(page);
    for path in ["/stall-headers", "/stall-body", "/kept"] {
        wait_for_line(&servo_test, &noted, &format!("closed {path}"));
    }
}

/// An open WebSocket is closed also when its page is busy and cannot close it itself.
#[test]
fn test_web_socket_of_an_ended_private_session() {
    let servo_test = servo_test();
    let (url, noted) = holding_server();
    let page = Page::open(&servo_test, &url, PRIVATE);
    page.run(
        "window.socket = new WebSocket('/ws');
         socket.onopen = () => setTimeout(() => {
             const end = Date.now() + 8000;
             while (Date.now() < end) {}
         }, 0)",
    );
    wait_for_line(&servo_test, &noted, "/ws");
    std::thread::sleep(Duration::from_millis(500));
    servo_test.servo().spin_event_loop();
    let start = Instant::now();
    drop(page);
    wait_for_line(&servo_test, &noted, "closed /ws");
    assert!(
        start.elapsed() < Duration::from_secs(4),
        "closed after {:?}, when the page was done",
        start.elapsed()
    );
    // Let the busy page finish before the test ends.
    std::thread::sleep(Duration::from_secs(8).saturating_sub(start.elapsed()));
}

/// The next event of a download, or `None` if it ended without saying how.
fn next_event(servo_test: &ServoTest, download: &FetchedDownload) -> Option<DownloadEvent> {
    let received = RefCell::new(None);
    spin(servo_test, "the download", || {
        match download.events.try_recv() {
            Ok(event) => {
                *received.borrow_mut() = Some(Some(event));
                true
            },
            Err(TryRecvError::Disconnected) => {
                *received.borrow_mut() = Some(None);
                true
            },
            Err(TryRecvError::Empty) => false,
        }
    });
    received.into_inner().unwrap()
}

/// A download that the embedder asks for has the cookies of its kind, and a private one that is
/// still running is cancelled when the session ends (PV5).
#[test]
fn test_downloads_of_a_private_session() {
    let servo_test = servo_test();
    let (url, noted) = holding_server();
    let ordinary = Page::open(&servo_test, &url, ORDINARY);
    ordinary.run("document.cookie = 'kind=ordinary; max-age=1000'");
    // The same host and port, so the two would see each other's cookie if they shared a set.
    let private = Page::open(&servo_test, &url, PRIVATE);
    private.run("document.cookie = 'kind=private; max-age=1000'");

    let download = |private: bool| {
        let events = servo_test
            .servo()
            .network_manager()
            .fetch_download(DownloadFetch {
                url: url.join("/stall-body").unwrap(),
                private_session: private
                    .then(|| servo_test.servo().network_manager().private_session()),
                referrer: None,
                from_byte: None,
                validator: None,
            })
            .unwrap();
        assert!(matches!(
            next_event(&servo_test, &events),
            Some(DownloadEvent::Answer(..))
        ));
        assert!(matches!(
            next_event(&servo_test, &events),
            Some(DownloadEvent::Chunk(..))
        ));
        events
    };
    let ordinary_events = download(ORDINARY);
    let private_events = download(PRIVATE);
    let asked: Vec<String> = noted
        .lock()
        .unwrap()
        .iter()
        .filter(|line| line.starts_with("/stall-body"))
        .cloned()
        .collect();
    assert_eq!(
        asked,
        [
            "/stall-body cookie=kind=ordinary",
            "/stall-body cookie=kind=private"
        ]
    );

    drop(private);
    assert!(
        matches!(
            next_event(&servo_test, &private_events),
            Some(DownloadEvent::Failed(..))
        ),
        "the private download was not stopped"
    );
    wait_for_line(&servo_test, &noted, "closed /stall-body");
    assert!(matches!(
        ordinary_events.events.try_recv(),
        Err(TryRecvError::Empty)
    ));
}

/// A server whose pages set a cookie, with a service worker at `/worker.js` and a shared worker
/// at `/shared.js`. The shared worker answers each connection with the number of connections it
/// has had and whether it could fetch.
fn session_server() -> (Server, Url, Arc<Mutex<Vec<String>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let record = seen.clone();
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            record.lock().unwrap().push(request.uri().path().to_owned());
            let (content_type, body) = match request.uri().path() {
                "/worker.js" => ("text/javascript", ""),
                "/shared.js" => (
                    "text/javascript",
                    "let count = 0;
                     onconnect = async event => {
                         count++;
                         let got;
                         try { got = (await (await fetch('/from-worker')).text()).length > 0; }
                         catch (error) { got = String(error); }
                         event.ports[0].postMessage(count + ',' + got);
                     };",
                ),
                _ => ("text/html", "<!DOCTYPE html><title>page</title>"),
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
            if request.uri().path() == "/file" {
                response.headers_mut().insert(
                    SET_COOKIE,
                    HeaderValue::from_static("download=1; max-age=1000"),
                );
            }
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    (server, url.url().into_url(), seen)
}

/// A private download keeps the session that it began in: once that has ended it cannot be
/// asked for again, and nothing of it reaches the next session.
#[test]
fn test_download_of_an_ended_private_session() {
    let servo_test = servo_test();
    let (_server, url, seen) = session_server();
    let download = |session| {
        let events = servo_test
            .servo()
            .network_manager()
            .fetch_download(DownloadFetch {
                url: url.join("/file").unwrap(),
                private_session: Some(session),
                referrer: None,
                from_byte: None,
                validator: None,
            })
            .unwrap();
        loop {
            match next_event(&servo_test, &events) {
                Some(DownloadEvent::Done) => return true,
                Some(DownloadEvent::Failed(..)) => return false,
                Some(..) => {},
                None => panic!("the download did not end"),
            }
        }
    };

    let first = Page::open(&servo_test, &url, PRIVATE);
    let session = servo_test.servo().network_manager().private_session();
    assert!(download(session), "while the session lasts");
    assert_eq!(first.string("document.cookie"), "download=1");
    drop(first);
    // The close goes through the constellation, which counts the sessions.
    spin(&servo_test, "the private session to end", || {
        servo_test.servo().network_manager().private_session() != session
    });
    assert!(!download(session), "after the session");
    assert_eq!(requests(&seen, "/file"), 1);

    let next = Page::open(&servo_test, &url, PRIVATE);
    assert_eq!(next.string("document.cookie"), "");
}

/// Shared workers end with their session: the next one gets a new one, which can fetch.
#[test]
fn test_shared_worker_of_the_next_private_session() {
    const ASK: &str = "
        const worker = new SharedWorker('/shared.js');
        return await new Promise((resolve, reject) => {
            worker.onerror = () => reject('worker error');
            worker.port.onmessage = event => resolve(event.data);
        })";
    let servo_test = servo_test();
    let (_server, url, _seen) = session_server();
    for round in 1..=3 {
        let page = Page::open(&servo_test, &url, PRIVATE);
        assert_eq!(page.await_string(ASK), "1,true", "round {round}");
    }
}

/// A shared worker that asked to outlive its page does not outlive the private session.
#[test]
fn test_shared_worker_with_extended_lifetime_ends_with_its_private_session() {
    const ASK: &str = "
        const worker = new SharedWorker('/shared.js', {extendedLifetime: true});
        return await new Promise((resolve, reject) => {
            worker.onerror = () => reject('worker error');
            worker.port.onmessage = event => resolve(event.data);
        })";
    let servo_test = servo_test();
    let (_server, url, _seen) = session_server();
    // What the option does: while the session lasts, the worker outlives the page.
    let other = Page::open(&servo_test, &url, PRIVATE);
    let page = Page::open(&servo_test, &url, PRIVATE);
    assert_eq!(page.await_string(ASK), "1,true");
    drop(page);
    let page = Page::open(&servo_test, &url, PRIVATE);
    assert_eq!(page.await_string(ASK), "2,true");
    drop(page);
    drop(other);

    let next = Page::open(&servo_test, &url, PRIVATE);
    assert_eq!(next.await_string(ASK), "1,true");
}

/// A service worker registration ends with its session.
#[test]
fn test_service_worker_of_the_next_private_session() {
    const FIND: &str = "const found = await navigator.serviceWorker.getRegistration();
                        return found ? 'found' : 'none'";
    let servo_test = servo_test();
    let (_server, url, _seen) = session_server();
    for round in 1..=2 {
        let page = Page::open(&servo_test, &url, PRIVATE);
        assert_eq!(page.await_string(FIND), "none", "round {round}");
        assert_eq!(
            page.await_string(
                "await navigator.serviceWorker.register('/worker.js'); return 'registered'"
            ),
            "registered"
        );
        assert_eq!(page.await_string(FIND), "found", "round {round}");
    }
}

/// The network and storage threads of ended private sessions end.
#[cfg(target_os = "linux")]
#[test]
fn test_threads_of_ended_private_sessions_end() {
    // The kernel keeps the first 15 bytes of a name.
    let count = || {
        std::fs::read_dir("/proc/self/task")
            .unwrap()
            .filter_map(|task| std::fs::read_to_string(task.unwrap().path().join("comm")).ok())
            .filter(|name| {
                [
                    "ResourceManager",
                    "WebStorageManag",
                    "IndexedDBManage",
                    "CacheStorageThr",
                    "ClientStorageTh",
                ]
                .contains(&name.trim())
            })
            .count()
    };
    let servo_test = servo_test();
    let (_server, url, _seen) = session_server();
    let _ordinary = Page::open(&servo_test, &url, ORDINARY);
    let session = || drop(Page::open(&servo_test, &url, PRIVATE));
    session();
    session();
    let idle = |time: Duration| {
        let start = Instant::now();
        spin(&servo_test, "a while", || start.elapsed() > time);
    };
    idle(Duration::from_secs(3));
    let before = count();
    assert!(before > 0, "no thread was found by its name");
    for _ in 0..5 {
        session();
    }
    spin(&servo_test, "the threads of ended sessions to end", || {
        count() <= before
    });
}
