// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The first process's own refusals of an embedded document (issue #2390): messages to a service
//! worker, service worker jobs and shared worker connections. The page's process refuses these
//! too, so the frame here is let through (its site is excepted), then keeps its script busy while
//! the exception is taken back: its process has not heard of that when it asks, and the first
//! process has.
//!
//! In one process the frame hears of it at once: `new SharedWorker` then throws, and nothing
//! that the script says after that statement is sent (issue #2446).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use http::header::{self, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server, replace_host_table};
use servo::{JSValue, PrefValue, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{page_limit, spin_for_at_most};

tests![test_the_first_process_refuses_an_embedded_document_the_workers_of_its_site];

const TOP: &str = "<!DOCTYPE html><body><script>
window.heard = [];
onmessage = (event) => heard.push(event.data);
const iframe = document.createElement('iframe');
iframe.src = `http://b.localhost:${location.port}/embedded`;
document.body.append(iframe);
</script>";

const EMBEDDED: &str = "<!DOCTYPE html><body><script>
const say = (what) => fetch(`/seen?${what}`);
// What is said after the exception is taken back goes to the page above, with no request.
const tell = (what) => parent.postMessage(what, '*');
const released = () => {
  const request = new XMLHttpRequest();
  request.open('GET', '/released', false);
  request.send();
  return request.responseText === 'yes';
};
const shared = (name, report) => {
  const worker = new SharedWorker('/shared.js', name);
  worker.onerror = () => report(`shared-${name}-error`);
  worker.port.onmessage = () => report(`shared-${name}-connected`);
};
(async () => {
  const registration = await navigator.serviceWorker.register('/service.js');
  const service = registration.installing || registration.waiting || registration.active;
  service.postMessage('before');
  shared('before', say);
  onmessage = () => {
    say('busy');
    while (!released()) {}
    service.postMessage('after');
    registration.unregister();
    navigator.serviceWorker.register('/service.js', {scope: '/other/'});
    shared('after', tell);
    tell('sent');
  };
  say('ready');
})().catch((error) => say(`failed-${error.name}`));
</script>";

// What it finds is read from the page, with no request.
const OWN: &str = "<!DOCTYPE html><body><script>
window.found = 'asked';
const scope = async (path) => {
  const found = await navigator.serviceWorker.getRegistration(path);
  return found ? new URL(found.scope).pathname : 'none';
};
const ask = async () => {
  const root = await navigator.serviceWorker.getRegistration('/');
  window.found = 'got';
  if (root) (root.installing || root.waiting || root.active).postMessage('own');
  const first = await scope('/');
  window.found = `got-${first}`;
  window.found = `scopes-${first}-${await scope('/other/page')}`;
};
</script>";

const SERVICE: &str = "onmessage = (event) => { fetch(`/seen?worker-got-${event.data}`); };";

const SHARED: &str = "onconnect = (event) => { event.ports[0].postMessage('connected'); };";

fn test_the_first_process_refuses_an_embedded_document_the_workers_of_its_site() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.network_cookies_third_party_allowed_sites = vec!["a.localhost".into()];
        preferences.dom_indexeddb_enabled = true;
        preferences.dom_serviceworker_enabled = true;
        preferences.dom_sharedworker_enabled = true;
        builder.opts(opts).preferences(preferences)
    });
    replace_host_table(HashMap::from(
        ["a.localhost", "b.localhost"].map(|host| (host.to_owned(), "127.0.0.1".parse().unwrap())),
    ));

    let said = Arc::new(Mutex::new(Vec::new()));
    let release = Arc::new(AtomicBool::new(false));
    let (received, released) = (said.clone(), release.clone());
    let (_server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            if request.uri().path() == "/seen" {
                let what = request.uri().query().unwrap_or_default().to_owned();
                received.lock().unwrap().push(what);
            }
            let mut content_type = "text/html";
            let body = match request.uri().path() {
                "/top" => TOP,
                "/embedded" => EMBEDDED,
                "/own" => OWN,
                // Slowly, so that the frame does not ask thousands of times while it waits.
                "/released" => {
                    std::thread::sleep(Duration::from_millis(200));
                    if released.load(Ordering::SeqCst) {
                        "yes"
                    } else {
                        ""
                    }
                },
                "/service.js" => {
                    content_type = "text/javascript";
                    SERVICE
                },
                "/shared.js" => {
                    content_type = "text/javascript";
                    SHARED
                },
                _ => "",
            };
            response
                .headers_mut()
                .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    let open = |host, path| {
        let mut address = url.url().into_url();
        address.set_host(Some(host)).unwrap();
        address.set_path(path);
        WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .url(address)
            .build()
    };
    let wait = |what: &str| {
        let found = || {
            let said = said.lock().unwrap();
            said.iter().find(|said| said.starts_with(what)).cloned()
        };
        let limit = page_limit(Duration::from_secs(20));
        spin_for_at_most(&servo_test, limit, || found().is_none());
        found().unwrap_or_else(|| panic!("nothing said of {what}: {:?}", said.lock().unwrap()))
    };

    let top = open("a.localhost", "/top");
    wait("ready");
    // What the frame may do while its site is excepted.
    wait("worker-got-before");
    wait("shared-before-connected");

    evaluate_javascript(
        &servo_test,
        top.clone(),
        "document.querySelector('iframe').contentWindow.postMessage('go', '*')",
    )
    .unwrap();
    wait("busy");
    servo_test.servo().set_preference(
        "network_cookies_third_party_allowed_sites",
        PrefValue::Array(Vec::new()),
    );
    release.store(true, Ordering::SeqCst);
    let heard = || match evaluate_javascript(&servo_test, top.clone(), "heard.sort().join()") {
        Ok(JSValue::String(heard)) => heard,
        other => panic!("{other:?}"),
    };
    let limit = page_limit(Duration::from_secs(10));
    spin_for_at_most(&servo_test, limit, || !heard().contains("shared-after-"));
    assert_eq!(heard(), "sent,shared-after-error");
    // Time for the jobs and the message to have done what they must not do.
    spin_for_at_most(&servo_test, Duration::from_secs(2), || true);

    // The site in a tab of its own: its registration is there, no other one was made, and what
    // it says to the worker arrives.
    let own = open("b.localhost", "/own");
    evaluate_javascript(&servo_test, own.clone(), "ask(); 0").unwrap();
    let found = || match evaluate_javascript(&servo_test, own.clone(), "window.found") {
        Ok(JSValue::String(found)) => found,
        other => panic!("{other:?}"),
    };
    spin_for_at_most(&servo_test, limit, || !found().starts_with("scopes-"));
    assert_eq!(found(), "scopes-/-/");
    wait("worker-got-own");
    assert!(
        !said
            .lock()
            .unwrap()
            .contains(&"worker-got-after".to_owned())
    );
}
