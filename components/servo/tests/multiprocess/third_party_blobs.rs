// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A `blob:` URL that a frame of `b.localhost` makes is its site's below the same site in the
//! address field only (issue #2390). `a.localhost` and `c.localhost` embed `b.localhost`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use http::header::{self, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{Server, make_body, make_server, replace_host_table};
use servo::{WebView, WebViewBuilder};
use servo_config::opts;
use url::Url;

use crate::common::ServoTest;
use crate::{page_limit, spin_for_at_most};

tests![
    test_blob_urls_are_apart_by_the_site_in_the_address_field_in_one_process,
    test_blob_urls_are_apart_by_the_site_in_the_address_field_in_several_processes,
    test_blob_urls_of_excepted_sites_are_their_sites_own_in_one_process,
    test_blob_urls_of_excepted_sites_are_their_sites_own_in_several_processes,
    test_private_blob_urls_are_apart_despite_exceptions_in_several_processes,
];

/// The page of a tab: a frame of `b.localhost` at the path that the query says.
const TOP: &str = "<!DOCTYPE html><body><script>
const iframe = document.createElement('iframe');
iframe.src = `http://b.localhost:${location.port}${decodeURIComponent(location.search.slice(1))}`;
document.body.append(iframe);
</script>";

/// Makes URLs in every way, reads each itself, and says the address of two of them.
const MAKE: &str = "<!DOCTYPE html><body><script>
const say = (what) => fetch(`/seen?${what}`);
const read = async (url, window = self) => {
  try { return await (await window.fetch(url)).text(); } catch (error) { return 'refused'; }
};
(async () => {
  const blob = new Blob(['made']);
  const url = URL.createObjectURL(blob);
  const slice = URL.createObjectURL(blob.slice(1));
  say(`own-${await read(url)}-${await read(slice)}`);
  const code = `fetch('${url}').then((r) => r.text()).then(postMessage, () => postMessage('refused'))`;
  const worker = new Worker(URL.createObjectURL(new Blob([code], {type: 'text/javascript'})));
  worker.onmessage = (event) => say(`worker-${event.data}`);
  const blank = document.createElement('iframe');
  document.body.append(blank);
  const inner = blank.contentWindow;
  say(`blank-${await read(inner.URL.createObjectURL(new inner.Blob(['blank'])), inner)}`);
  onmessage = (event) => say(`navigated-${event.data}`);
  const page = document.createElement('iframe');
  page.src = URL.createObjectURL(new Blob(
    [`<script>parent.postMessage('page', '*')</scr` + `ipt>`], {type: 'text/html'}));
  document.body.append(page);
  say(`url-${encodeURIComponent(url)}`);
  say(`slice-${encodeURIComponent(slice)}`);
})().catch((error) => say(`failed-${error.name}`));
</script>";

/// Reads the URL that the query names, and says under the query's name what came.
const READ: &str = "<!DOCTYPE html><body><script>
const query = new URLSearchParams(location.search);
fetch(query.get('url'))
  .then((response) => response.text(), () => 'refused')
  .then((text) => fetch(`/seen?${query.get('name')}-${text}`));
</script>";

/// Revokes the URL that the query names, and says so under the query's name.
const REVOKE: &str = "<!DOCTYPE html><body><script>
const query = new URLSearchParams(location.search);
URL.revokeObjectURL(query.get('url'));
fetch(`/seen?${query.get('name')}-done`);
</script>";

struct Sites {
    servo_test: ServoTest,
    _server: Server,
    url: Url,
    said: Arc<Mutex<Vec<String>>>,
    private: bool,
    tabs: Vec<WebView>,
}

impl Sites {
    fn start(multiprocess: bool, allowed_sites: &str, private: bool) -> Sites {
        let servo_test = ServoTest::new_with_builder(|builder| {
            let mut opts = opts::Opts::default();
            opts.multiprocess = multiprocess;
            let mut preferences = servo::Preferences::default();
            preferences.network_proxy_mode = "none".into();
            preferences.network_cookies_third_party_allowed_sites = allowed_sites
                .split_whitespace()
                .map(str::to_owned)
                .collect();
            builder.opts(opts).preferences(preferences)
        });
        replace_host_table(HashMap::from(
            ["a.localhost", "b.localhost", "c.localhost"]
                .map(|host| (host.to_owned(), "127.0.0.1".parse().unwrap())),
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
                let body = match request.uri().path() {
                    "/top" => TOP,
                    "/make" => MAKE,
                    "/read" => READ,
                    "/revoke" => REVOKE,
                    _ => "",
                };
                response
                    .headers_mut()
                    .insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html"));
                *response.body_mut() = make_body(body.as_bytes().to_vec());
            },
        );
        Sites {
            servo_test,
            _server: server,
            url: url.url().into_url(),
            said,
            private,
            tabs: Vec::new(),
        }
    }

    fn open(&mut self, host: &str, path: &str, query: Option<&str>) {
        let mut address = self.url.clone();
        address.set_host(Some(host)).unwrap();
        address.set_path(path);
        address.set_query(query);
        let tab = WebViewBuilder::new(
            self.servo_test.servo(),
            self.servo_test.rendering_context.clone(),
        )
        .url(address)
        .private(self.private)
        .build();
        self.tabs.push(tab);
    }

    /// A tab of `host`: with `b.localhost` framed, unless it is `b.localhost` itself.
    fn visit(&mut self, host: &str, path: &str) {
        if host == "b.localhost" {
            let (path, query) = path.split_once('?').unwrap_or((path, ""));
            self.open(host, path, Some(query));
        } else {
            let framed: String = url::form_urlencoded::byte_serialize(path.as_bytes()).collect();
            self.open(host, "/top", Some(&framed));
        }
    }

    /// Waits for what a page says that begins with `what`, and returns the rest.
    fn said(&self, what: &str) -> String {
        let found = || {
            let said = self.said.lock().unwrap();
            said.iter()
                .find_map(|said| said.strip_prefix(what).map(str::to_owned))
        };
        let limit = page_limit(Duration::from_secs(20));
        spin_for_at_most(&self.servo_test, limit, || found().is_none());
        found().unwrap_or_else(|| panic!("nothing said of {what}: {:?}", self.said.lock().unwrap()))
    }

    /// What a tab of `host` reads at `url`, which is still written for a query.
    fn read(&mut self, host: &str, name: &str, url: &str) -> String {
        self.visit(host, &format!("/read?name={name}&url={url}"));
        self.said(&format!("{name}-"))
    }

    /// A tab of `host` revokes `url`, and is done with it when this returns.
    fn revoke(&mut self, host: &str, name: &str, url: &str) {
        self.visit(host, &format!("/revoke?name={name}&url={url}"));
        assert_eq!(self.said(&format!("{name}-")), "done");
    }
}

fn make_in(sites: &mut Sites, host: &str) -> (String, String) {
    sites.visit(host, "/make");
    assert_eq!(sites.said("own-"), "made-ade");
    assert_eq!(sites.said("worker-"), "made");
    assert_eq!(sites.said("blank-"), "blank");
    assert_eq!(sites.said("navigated-"), "page");
    (sites.said("url-"), sites.said("slice-"))
}

fn test_blob_urls_are_apart_by_the_site_in_the_address_field(multiprocess: bool) {
    let mut sites = Sites::start(multiprocess, "", false);
    let (url, slice) = make_in(&mut sites, "a.localhost");
    // Another tab with the same site in the address field.
    assert_eq!(sites.read("a.localhost", "same", &url), "made");
    assert_eq!(sites.read("c.localhost", "other", &url), "refused");
    assert_eq!(sites.read("c.localhost", "otherslice", &slice), "refused");
    // The site in a tab of its own.
    assert_eq!(sites.read("b.localhost", "own_tab", &url), "refused");
    // Who cannot read a URL cannot revoke it.
    sites.revoke("c.localhost", "revoke_other", &url);
    sites.revoke("b.localhost", "revoke_own_tab", &url);
    assert_eq!(sites.read("a.localhost", "kept", &url), "made");
    sites.revoke("a.localhost", "revoke_same", &url);
    assert_eq!(sites.read("a.localhost", "gone", &url), "refused");
}

fn test_blob_urls_of_excepted_sites_are_their_sites_own(multiprocess: bool) {
    let mut sites = Sites::start(multiprocess, "a.localhost c.localhost", false);
    let (url, slice) = make_in(&mut sites, "a.localhost");
    assert_eq!(sites.read("c.localhost", "other", &url), "made");
    assert_eq!(sites.read("c.localhost", "otherslice", &slice), "ade");
    assert_eq!(sites.read("b.localhost", "own_tab", &url), "made");
}

fn test_private_blob_urls_are_apart_despite_exceptions_in_several_processes() {
    let mut sites = Sites::start(true, "a.localhost c.localhost", true);
    let (url, _) = make_in(&mut sites, "a.localhost");
    assert_eq!(sites.read("a.localhost", "same", &url), "made");
    assert_eq!(sites.read("c.localhost", "other", &url), "refused");
    assert_eq!(sites.read("b.localhost", "own_tab", &url), "refused");
}

fn test_blob_urls_are_apart_by_the_site_in_the_address_field_in_one_process() {
    test_blob_urls_are_apart_by_the_site_in_the_address_field(false);
}

fn test_blob_urls_are_apart_by_the_site_in_the_address_field_in_several_processes() {
    test_blob_urls_are_apart_by_the_site_in_the_address_field(true);
}

fn test_blob_urls_of_excepted_sites_are_their_sites_own_in_one_process() {
    test_blob_urls_of_excepted_sites_are_their_sites_own(false);
}

fn test_blob_urls_of_excepted_sites_are_their_sites_own_in_several_processes() {
    test_blob_urls_of_excepted_sites_are_their_sites_own(true);
}
