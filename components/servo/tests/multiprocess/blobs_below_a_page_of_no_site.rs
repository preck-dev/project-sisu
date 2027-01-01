// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Two frames of one site below a tab page that has no site, as one of a `data:` address, read
//! each other's `blob:` addresses: the page is one site for all that is below it (issue #2593).
//! A frame of the same site below another such page does not read them.
//!
//! Not with a page that its header sandboxes: its frames are sandboxed too, and have no origin
//! that they could share.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use http::header::{self, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server, replace_host_table};
use servo::{WebView, WebViewBuilder};
use servo_config::opts;
use url::Url;

use crate::common::ServoTest;
use crate::{page_limit, spin_for_at_most};

tests![
    test_blob_urls_below_a_tab_of_no_site_in_one_process,
    test_blob_urls_below_a_tab_of_no_site_in_several_processes,
];

/// The page of a tab, a `data:` one: one frame makes a URL, and the page hands it to the other.
/// `SERVER` stands for the server's address.
const TOP: &str = "<!DOCTYPE html><body><script>
let url, ready;
const hand = () => url && ready && frames[1].postMessage(url, '*');
onmessage = (event) => {
  if (event.data === 'ready') ready = true; else url = event.data;
  hand();
};
</script><iframe src='SERVER/make'></iframe><iframe src='SERVER/take'></iframe>";

const MAKE: &str = "<!DOCTYPE html><body><script>
parent.postMessage(URL.createObjectURL(new Blob(['x'])), '*');
</script>";

/// Reads the URL that the page sends, and says what came and from where.
const TAKE: &str = "<!DOCTYPE html><body><script>
onmessage = async (event) => {
  let text = 'refused';
  try { text = await (await fetch(event.data)).text(); } catch (error) {}
  fetch(`/seen?below-${text}-${encodeURIComponent(event.data)}`);
};
parent.postMessage('ready', '*');
</script>";

/// The page of another tab, a `data:` one too: its frame reads the URL of the query.
const OTHER: &str = "<!DOCTYPE html><body><iframe src='SERVER/read?BLOB'></iframe>";

const READ: &str = "<!DOCTYPE html><body><script>
(async () => {
  let text = 'refused';
  try { text = await (await fetch(decodeURIComponent(location.search.slice(1)))).text(); }
  catch (error) {}
  fetch(`/seen?other-${text}`);
})();
</script>";

fn blob_urls_below_a_tab_of_no_site(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    replace_host_table(HashMap::from([(
        "a.localhost".to_owned(),
        "127.0.0.1".parse().unwrap(),
    )]));
    let said = Arc::new(Mutex::new(Vec::<String>::new()));
    let received = said.clone();
    let (_server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let path = request.uri().path();
            if path == "/seen" {
                let what = request.uri().query().unwrap_or_default().to_owned();
                received.lock().unwrap().push(what);
            }
            let body = match path {
                "/make" => MAKE,
                "/take" => TAKE,
                "/read" => READ,
                _ => "",
            };
            response
                .headers_mut()
                .insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    let mut address = url.url().into_url();
    address.set_host(Some("a.localhost")).unwrap();
    let server = address.as_str().trim_end_matches('/').to_owned();
    // A tab whose page is `html`, at a `data:` address.
    let open = |html: &str| -> WebView {
        let page = format!("data:text/html,{}", html.replace("SERVER", &server));
        WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .url(Url::parse(&page).unwrap())
            .build()
    };
    // Waits for what a page says that begins with `what`, and returns the rest.
    let seen = |what: &str| -> String {
        let found = || {
            let said = said.lock().unwrap();
            said.iter()
                .find_map(|said| said.strip_prefix(what).map(str::to_owned))
        };
        let limit = page_limit(Duration::from_secs(20));
        spin_for_at_most(&servo_test, limit, || found().is_none());
        found().unwrap_or_else(|| panic!("nothing said of {what}: {:?}", said.lock().unwrap()))
    };

    let _first = open(TOP);
    let below = seen("below-");
    let (text, blob) = below.split_once('-').expect("what was read, and where");
    assert_eq!(text, "x", "a frame beside the one that made it");

    let _second = open(&OTHER.replace("BLOB", blob));
    assert_eq!(seen("other-"), "refused", "a frame below another such page");
}

fn test_blob_urls_below_a_tab_of_no_site_in_one_process() {
    blob_urls_below_a_tab_of_no_site(false);
}

fn test_blob_urls_below_a_tab_of_no_site_in_several_processes() {
    blob_urls_below_a_tab_of_no_site(true);
}
