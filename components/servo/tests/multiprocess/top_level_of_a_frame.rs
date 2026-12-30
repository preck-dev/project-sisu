// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A frame's top-level origin is set when its document is made. What it is can be read from
//! `showPicker()`: a document of another origin than the top is refused with a `SecurityError`,
//! any other only for the missing click (`NotAllowedError`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{Server, make_body, make_server, replace_host_table};
use servo::WebViewBuilder;
use servo_config::opts;
use url::Url;

use crate::common::ServoTest;
use crate::{page_limit, spin_for_at_most};

tests![
    test_frames_of_every_kind_have_the_top_level_of_their_page_in_one_process,
    test_frames_of_every_kind_have_the_top_level_of_their_page_in_several_processes,
];

/// Defines `ask()`, what `showPicker()` says in this document.
const ASK: &str = "const ask = (where = document) => {
  const input = where.body.appendChild(where.createElement('input'));
  try { input.showPicker(); } catch (error) { return error.name; }
  return 'none';
};";

/// One frame of each kind. Each sends what `showPicker()` says in it.
const KINDS: &str = "<!DOCTYPE html><body><script>
const port = location.port;
const script = (kind) => `<body><script>
  const input = document.body.appendChild(document.createElement('input'));
  let said = 'none';
  try { input.showPicker(); } catch (error) { said = error.name; }
  navigator.sendBeacon('http://a.test:${port}/seen?${kind}-' + said);
<\\/script>`;
const frame = (set) => {
  const iframe = document.createElement('iframe');
  set(iframe);
  document.body.append(iframe);
  return iframe;
};
const blank = frame(() => {}).contentDocument;
blank.write(script('blank'));
blank.close();
frame((f) => f.srcdoc = script('srcdoc'));
frame((f) => f.src = URL.createObjectURL(new Blob([script('blob')], {type: 'text/html'})));
frame((f) => f.src = '/kind?same');
frame((f) => { f.referrerPolicy = 'no-referrer'; f.src = '/kind?noreferrer'; });
frame((f) => f.src = '/kind?sandbox');
frame((f) => f.src = `http://c.test:${port}/kind?cross`);
frame((f) => f.src = `http://c.test:${port}/nested`);
frame((f) => { f.referrerPolicy = 'no-referrer'; f.src = `http://c.test:${port}/between`; });
</script>";

/// Pages of `a.test` and `c.test`, and what they have sent to `/seen`.
struct Pages {
    _server: Server,
    url: Url,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Pages {
    fn at(&self, host: &str, path: &str) -> Url {
        let mut address = self.url.clone();
        address.set_host(Some(host)).unwrap();
        address.join(path).unwrap()
    }

    fn wait(&self, servo_test: &ServoTest, count: usize, what: &str) -> Vec<String> {
        let found = || {
            let mut found: Vec<_> = self
                .seen
                .lock()
                .unwrap()
                .iter()
                .filter(|said| said.starts_with(what))
                .cloned()
                .collect();
            found.sort();
            found
        };
        let limit = page_limit(Duration::from_secs(30));
        spin_for_at_most(servo_test, limit, || found().len() < count);
        assert_eq!(
            found().len(),
            count,
            "{what}: {:?}",
            self.seen.lock().unwrap()
        );
        found()
    }
}

fn start(multiprocess: bool) -> (ServoTest, Pages) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    replace_host_table(HashMap::from(
        ["a.test", "c.test"].map(|host| (host.to_owned(), "127.0.0.1".parse().unwrap())),
    ));

    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let received = seen.clone();
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let path = request.uri().path();
            let query = request.uri().query().unwrap_or_default();
            let port = request.headers()["host"].to_str().unwrap();
            let port = port.rsplit(':').next().unwrap();
            let page =
                |script: &str| format!("<!DOCTYPE html><body><script>{ASK}{script}</script>");
            let body = match path {
                "/kinds" => KINDS.to_owned(),
                "/kind" => page(&format!(
                    "navigator.sendBeacon(`http://a.test:{port}/seen?{query}-${{ask()}}`);
                    if ('{query}' === 'same') {{
                      const made = document.implementation.createHTMLDocument();
                      navigator.sendBeacon('/seen?made-' + ask(made));
                    }}"
                )),
                // A frame of `a.test` again, below one of `c.test`.
                "/between" => {
                    format!("<!DOCTYPE html><iframe src='http://a.test:{port}/kind?deep'></iframe>")
                },
                "/nested" => format!(
                    "<!DOCTYPE html><iframe srcdoc=\"<body><script>{ASK}
                    navigator.sendBeacon('http://a.test:{port}/seen?nested-' + ask());
                    </script>\"></iframe>"
                ),
                "/seen" => {
                    received.lock().unwrap().push(query.to_owned());
                    String::new()
                },
                _ => String::new(),
            };
            let headers = response.headers_mut();
            headers.insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            if query == "sandbox" {
                headers.insert(
                    "content-security-policy",
                    HeaderValue::from_static("sandbox allow-scripts"),
                );
            }
            *response.body_mut() = make_body(body.into_bytes());
        },
    );
    let url = url.url().into_url();
    let pages = Pages {
        _server: server,
        url,
        seen,
    };
    (servo_test, pages)
}

fn test_frames_of_every_kind_have_the_top_level_of_their_page(multiprocess: bool) {
    let (servo_test, pages) = start(multiprocess);
    let _tab = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(pages.at("a.test", "kinds"))
        .build();
    let mut said = Vec::new();
    for kind in [
        "blank",
        "blob",
        "cross",
        "deep",
        "made",
        "nested",
        "noreferrer",
        "same",
        "sandbox",
        "srcdoc",
    ] {
        said.extend(pages.wait(&servo_test, 1, &format!("{kind}-")));
    }
    assert_eq!(
        said,
        [
            "blank-NotAllowedError",
            "blob-NotAllowedError",
            "cross-SecurityError",
            "deep-NotAllowedError",
            "made-NotAllowedError",
            "nested-SecurityError",
            "noreferrer-NotAllowedError",
            "same-NotAllowedError",
            "sandbox-SecurityError",
            "srcdoc-NotAllowedError",
        ]
    );
}

fn test_frames_of_every_kind_have_the_top_level_of_their_page_in_one_process() {
    test_frames_of_every_kind_have_the_top_level_of_their_page(false);
}

fn test_frames_of_every_kind_have_the_top_level_of_their_page_in_several_processes() {
    test_frames_of_every_kind_have_the_top_level_of_their_page(true);
}
