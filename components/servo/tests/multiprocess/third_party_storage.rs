// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A site that is embedded in another one does not reach the storage and the channels that it
//! has as a site of its own (issue #2390). `a.localhost` is in the address field and embeds two
//! frames of `b.localhost`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use http::header::{self, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{Server, make_body, make_server, replace_host_table};
use servo::{JSValue, PrefValue, WebView, WebViewBuilder};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{page_limit, spin_for_at_most};

tests![
    test_an_embedded_site_has_no_storage_of_its_site_in_one_process,
    test_an_embedded_site_has_no_storage_of_its_site_in_several_processes,
    test_an_excepted_site_lets_what_it_embeds_have_storage_in_one_process,
    test_an_excepted_site_lets_what_it_embeds_have_storage_in_several_processes,
    test_a_private_page_has_no_storage_inside_another_site_in_one_process,
    test_a_private_page_has_no_storage_inside_another_site_in_several_processes,
];

/// `b.localhost` as a site of its own: it keeps something of every kind, listens, and says what
/// it hears.
const OWN: &str = "<!DOCTYPE html><body><script>
const say = (what) => fetch(`/seen?${what}`);
localStorage.setItem('own', '1');
self.channel = new BroadcastChannel('c');
channel.onmessage = (event) => say(`site-heard-${event.data}`);
onstorage = (event) => say(`site-storage-${event.key}`);
(async () => {
  // Not `open`: with content processes no page is given a handle to a cache.
  await caches.has('own');
  await new Promise((done) => {
    const open = indexedDB.open('own');
    open.onupgradeneeded = () => open.result.createObjectStore('store');
    open.onsuccess = () => { open.result.close(); done(); };
  });
  await navigator.serviceWorker.register('/service.js');
  say('site-ready');
})().catch((error) => say(`site-failed-${error.name}`));
</script>";

/// The page of the tab.
const TOP: &str = "<!DOCTYPE html><body><script>
const port = location.port;
const frame = (path) => {
  const iframe = document.createElement('iframe');
  iframe.src = `http://b.localhost:${port}${path}`;
  document.body.append(iframe);
};
// The second frame listens before the first one speaks.
onmessage = () => frame('/embedded');
frame('/listener');
</script>";

/// The second frame of `b.localhost`.
const LISTENER: &str = "<!DOCTYPE html><body><script>
const say = (what) => fetch(`/seen?${what}`);
const channel = new BroadcastChannel('c');
channel.onmessage = (event) => say(`frame-heard-${event.data}`);
onstorage = (event) => say(`frame-storage-${event.key}`);
parent.postMessage('listening', '*');
</script>";

/// The first frame: every way to reach what the site has.
const EMBEDDED: &str = "<!DOCTYPE html><body><script>
const say = (what) => fetch(`/seen?${what}`);
const name = async (what) => {
  try { await what(); return 'allowed'; } catch (error) { return error.name; }
};
onstorage = (event) => say(`embedded-storage-${event.key}`);
(async () => {
  say(`local-${localStorage.getItem('own')}-${localStorage.length}`);
  localStorage.setItem('mine', '2');
  localStorage.other = '3';
  say(`kept-${localStorage.getItem('mine')}-${localStorage.length}-${localStorage.key(0)}` +
      `-${Object.keys(localStorage)}`);
  localStorage.removeItem('mine');
  say(`removed-${localStorage.getItem('mine')}-${localStorage.length}`);
  localStorage.clear();
  say(`cleared-${localStorage.length}`);
  const full = await name(() => sessionStorage.setItem('big', 'x'.repeat(6 * 1024 * 1024)));
  say(`full-${full}`);
  // A frame that this process makes itself, without asking the first one.
  localStorage.setItem('for-blank', '1');
  const blank = document.body.appendChild(document.createElement('iframe'));
  say(`blank-${blank.contentWindow.localStorage.getItem('for-blank')}`);
  say(`idb-${await name(() => indexedDB.open('own'))}`);
  say(`databases-${await name(() => indexedDB.databases())}`);
  say(`delete-${await name(() => indexedDB.deleteDatabase('own'))}`);
  say(`caches-${await name(() => caches.keys())}-${await name(() => caches.open('own'))}` +
      `-${await name(() => caches.has('own'))}-${await name(() => caches.delete('own'))}`);
  say(`estimate-${await name(() => navigator.storage.estimate())}`);
  say(`shared-${await name(() => new SharedWorker('/shared.js'))}`);
  say(`register-${await name(() => navigator.serviceWorker.register('/service.js'))}`);
  say(`registration-${await name(() => navigator.serviceWorker.getRegistration())}`);
  new Worker('/worker.js').onmessage = (event) => say(`worker-${event.data}`);
  new BroadcastChannel('c').postMessage('embedded');
})().catch((error) => say(`failed-${error.name}`));
</script>";

const WORKER: &str = "
const name = async (what) => {
  try { await what(); return 'allowed'; } catch (error) { return error.name; }
};
(async () => {
  postMessage(`${await name(() => indexedDB.open('own'))}-${await name(() => caches.keys())}`);
})();
";

struct Sites {
    _server: Server,
    url: Url,
    /// What the pages have said, in the order in which the server heard it.
    said: Arc<Mutex<Vec<String>>>,
}

impl Sites {
    fn at(&self, host: &str, path: &str) -> Url {
        let mut address = self.url.clone();
        address.set_host(Some(host)).unwrap();
        address.join(path).unwrap()
    }

    /// Waits for what a page says that begins with `what`.
    fn said(&self, servo_test: &ServoTest, what: &str) -> String {
        let found = || {
            let said = self.said.lock().unwrap();
            said.iter().find(|said| said.starts_with(what)).cloned()
        };
        let limit = page_limit(Duration::from_secs(10));
        spin_for_at_most(servo_test, limit, || found().is_none());
        found().unwrap_or_else(|| panic!("nothing said of {what}: {:?}", self.said.lock().unwrap()))
    }
}

fn start(multiprocess: bool, allowed_sites: &str, blocked: bool) -> (ServoTest, Sites) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.network_cookies_third_party_allowed_sites = allowed_sites
            .split_terminator(',')
            .map(str::to_owned)
            .collect();
        preferences.network_cookies_third_party_blocked = blocked;
        preferences.dom_indexeddb_enabled = true;
        preferences.dom_serviceworker_enabled = true;
        preferences.dom_sharedworker_enabled = true;
        preferences.dom_storage_manager_api_enabled = true;
        // So that a test can read what the process of a page holds.
        preferences.expose_servointernals_globally = true;
        builder.opts(opts).preferences(preferences)
    });
    replace_host_table(HashMap::from(
        ["a.localhost", "b.localhost"].map(|host| (host.to_owned(), "127.0.0.1".parse().unwrap())),
    ));

    let said = Arc::new(Mutex::new(Vec::new()));
    let received = said.clone();
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            if request.uri().path() == "/seen" {
                let what = request.uri().query().unwrap_or_default().to_owned();
                received.lock().unwrap().push(what);
            }
            let mut content_type = "text/html";
            let body = match request.uri().path() {
                "/own" => OWN,
                "/top" => TOP,
                "/embedded" => EMBEDDED,
                "/listener" => LISTENER,
                "/worker.js" => {
                    content_type = "text/javascript";
                    WORKER
                },
                "/service.js" | "/shared.js" => {
                    content_type = "text/javascript";
                    ""
                },
                _ => "",
            };
            response
                .headers_mut()
                .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    let sites = Sites {
        _server: server,
        url: url.url().into_url(),
        said,
    };
    (servo_test, sites)
}

/// The tab of `b.localhost` as a site of its own, which stays open.
fn own_tab(servo_test: &ServoTest, sites: &Sites) -> WebView {
    let tab = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(sites.at("b.localhost", "own"))
        .build();
    assert_eq!(sites.said(servo_test, "site-"), "site-ready");
    tab
}

fn test_an_embedded_site_has_no_storage_of_its_site(multiprocess: bool) {
    let (servo_test, sites) = start(multiprocess, "", true);
    let own = own_tab(&servo_test, &sites);
    let top = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(sites.at("a.localhost", "top"))
        .build();

    for expected in [
        "local-null-0",
        "blank-null",
        "kept-2-2-mine-mine,other",
        "removed-null-1",
        "cleared-0",
        "full-QuotaExceededError",
        "idb-SecurityError",
        "databases-SecurityError",
        "delete-SecurityError",
        "caches-SecurityError-SecurityError-SecurityError-SecurityError",
        "estimate-TypeError",
        "shared-SecurityError",
        "register-SecurityError",
        "registration-SecurityError",
        "worker-SecurityError-SecurityError",
    ] {
        let what = &expected[..=expected.find('-').unwrap()];
        assert_eq!(sites.said(&servo_test, what), expected);
    }
    // The other frame of the page hears the first one.
    assert_eq!(
        sites.said(&servo_test, "frame-heard-"),
        "frame-heard-embedded"
    );

    // The site speaks and writes. A second page of it, in a tab, is what shows that both were
    // sent out.
    let second = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(sites.at("b.localhost", "listener"))
        .build();
    evaluate_javascript(&servo_test, second.clone(), "0").unwrap();
    evaluate_javascript(
        &servo_test,
        own,
        "channel.postMessage('site'); localStorage.setItem('later', '1');",
    )
    .unwrap();
    let count = |what: &str| {
        let said = sites.said.lock().unwrap();
        said.iter().filter(|said| *said == what).count()
    };
    let limit = page_limit(Duration::from_secs(10));
    spin_for_at_most(&servo_test, limit, || {
        count("frame-heard-site") == 0 || count("frame-storage-later") == 0
    });
    // Time for what must not come.
    spin_for_at_most(&servo_test, Duration::from_secs(1), || true);
    drop(top);
    // Once each: by the second tab, not by the frame.
    assert_eq!(count("frame-heard-site"), 1);
    assert_eq!(count("frame-storage-later"), 1);
    assert_eq!(count("embedded-storage-later"), 0);
    // Nor did the site hear the embedded frame.
    assert_eq!(count("site-heard-embedded"), 0);
}

fn test_an_excepted_site_lets_what_it_embeds_have_storage(multiprocess: bool) {
    let (servo_test, sites) = start(multiprocess, "a.localhost", true);
    let _own = own_tab(&servo_test, &sites);
    let top = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(sites.at("a.localhost", "top"))
        .build();
    assert_eq!(sites.said(&servo_test, "local-"), "local-1-1");
    assert_eq!(sites.said(&servo_test, "blank-"), "blank-1");
    assert_eq!(sites.said(&servo_test, "idb-"), "idb-allowed");
    assert_eq!(sites.said(&servo_test, "worker-"), "worker-allowed-allowed");
    assert_eq!(
        sites.said(&servo_test, "site-heard-"),
        "site-heard-embedded"
    );

    // The process of a page holds no list of the excepted sites, neither from its start nor
    // from a change. With one process it is the engine's own list, which shows that the script
    // reads what is there.
    let held = |top: &WebView| {
        evaluate_javascript(
            &servo_test,
            top.clone(),
            "String(navigator.servo.getPreference('network_cookies_third_party_allowed_sites'))",
        )
    };
    let expected = |list: &str| {
        Ok(JSValue::String(
            if multiprocess { "" } else { list }.to_owned(),
        ))
    };
    assert_eq!(held(&top), expected("a.localhost"));
    servo_test.servo().set_preference(
        "network_cookies_third_party_allowed_sites",
        PrefValue::from(vec!["a.localhost".to_owned(), "c.localhost".to_owned()]),
    );
    assert_eq!(held(&top), expected("a.localhost,c.localhost"));
}

fn test_a_private_page_has_no_storage_inside_another_site(multiprocess: bool) {
    // A private page is refused whatever the person chose: the setting allows, and an ordinary
    // window made an exception.
    let (servo_test, sites) = start(multiprocess, "a.localhost", false);
    let open = |host, path| {
        WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .url(sites.at(host, path))
            .private(true)
            .build()
    };
    let _own = open("b.localhost", "own");
    assert_eq!(sites.said(&servo_test, "site-"), "site-ready");
    let _top = open("a.localhost", "top");
    assert_eq!(sites.said(&servo_test, "local-"), "local-null-0");
    assert_eq!(sites.said(&servo_test, "idb-"), "idb-SecurityError");
    // A worker's thread is not told its session; it goes by its page.
    assert_eq!(
        sites.said(&servo_test, "worker-"),
        "worker-SecurityError-SecurityError"
    );
}

fn test_a_private_page_has_no_storage_inside_another_site_in_one_process() {
    test_a_private_page_has_no_storage_inside_another_site(false);
}

fn test_a_private_page_has_no_storage_inside_another_site_in_several_processes() {
    test_a_private_page_has_no_storage_inside_another_site(true);
}

fn test_an_embedded_site_has_no_storage_of_its_site_in_one_process() {
    test_an_embedded_site_has_no_storage_of_its_site(false);
}

fn test_an_embedded_site_has_no_storage_of_its_site_in_several_processes() {
    test_an_embedded_site_has_no_storage_of_its_site(true);
}

fn test_an_excepted_site_lets_what_it_embeds_have_storage_in_one_process() {
    test_an_excepted_site_lets_what_it_embeds_have_storage(false);
}

fn test_an_excepted_site_lets_what_it_embeds_have_storage_in_several_processes() {
    test_an_excepted_site_lets_what_it_embeds_have_storage(true);
}
