// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `length`, the numbered members and the names of a window are about the frames of its document
//! tree and leave out those in shadow trees (issue #1971). The numbers follow the order in which
//! the `<iframe>`s were inserted, which `moveBefore` does not change.

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{JSValue, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{comes_true, first_page_seen};

tests![
    test_frames_in_shadow_trees_are_not_counted_in_one_process,
    test_frames_in_shadow_trees_are_not_counted_in_several_processes,
];

/// The page around the frames, which are at the address after its `#`. It makes them in another
/// order than the tree's, asks itself and then its frame `a` what a window finds, moves some
/// with `moveBefore`, and asks again. Its title is what was found.
const PAGE: &str = r##"<!DOCTYPE html><body><div id=open></div><div id=closed></div><script>
const roots = {
  open: document.getElementById('open').attachShadow({mode: 'open'}),
  closed: document.getElementById('closed').attachShadow({mode: 'closed'}),
};
const frames_by_name = {};
const loads = [];
function frame(name) {
  const element = document.createElement('iframe');
  element.name = name;
  element.src = location.hash.slice(1) + '?' + name;
  loads.push(new Promise(resolve => element.onload = resolve));
  return frames_by_name[name] = element;
}
let answer = () => {};
addEventListener('message', event => answer(event.data));

function ask_frame(shadowed) {
  return new Promise(resolve => {
    let report;
    const names = [];
    answer = data => {
      if ('length' in data) report = data; else names[data.index] = data.name;
      if (report && Object.keys(names).length == report.length - report.missing) {
        resolve(`${report.length}:${Array.from(names, name => name || '?')} leaked:${report.leaked}`);
      }
    };
    frames_by_name.a.contentWindow.postMessage({shadowed}, '*');
  });
}

async function look(shadowed) {
  const name_of = found =>
    Object.keys(frames_by_name).find(name => frames_by_name[name].contentWindow === found) || '?';
  const own = Array.from({length: window.length}, (_, index) => name_of(window[index]));
  const named = Object.keys(frames_by_name).filter(name => window[name] !== undefined).sort();
  return `own ${own} past:${window[own.length]} named ${named} far ${await ask_frame(shadowed)}`;
}

(async () => {
  document.body.append(frame('b'));
  roots.open.append(frame('so'));
  roots.closed.append(frame('sc'));
  frames_by_name.b.before(frame('a'));
  // A subtree with two frames, whose first one is bound while the second is not listed yet.
  const both = document.createElement('div');
  both.append(frame('d'), frame('e'));
  frames_by_name.b.before(both);
  await Promise.all(loads);
  const seen = [await look(['so', 'sc'])];

  const body = document.body;
  body.moveBefore(frames_by_name.b, frames_by_name.a);
  roots.open.moveBefore(frames_by_name.d, null);
  body.moveBefore(frames_by_name.so, null);
  frames_by_name.e.remove();
  delete frames_by_name.e;
  seen.push(await look(['d', 'sc']));
  document.title = 'seen ' + seen.join(' | ');
})();
</script>"##;

/// A frame. It answers what it finds in its parent, and its own name when it is asked for.
const FRAME: &str = "<!DOCTYPE html><script>
addEventListener('message', event => {
  const data = event.data;
  if ('index' in data) {
    parent.postMessage({index: data.index, name: location.search.slice(1)}, '*');
    return;
  }
  const length = parent.length;
  let missing = 0;
  for (let index = 0; index <= length; index++) {
    // A page of another origin throws where there is no such frame.
    let found;
    try { found = parent[index]; } catch {}
    if (found) found.postMessage({index}, '*');
    else if (index < length) missing++;
  }
  const leaked = data.shadowed.filter(name => {
    try { return parent[name] !== undefined; } catch { return false; }
  });
  parent.postMessage({length, missing, leaked}, '*');
});
</script>";

const EXPECTED: &str = "seen \
    own b,a,d,e past:undefined named a,b,d,e far 4:b,a,d,e leaked: | \
    own b,so,a past:undefined named a,b,so far 3:b,so,a leaked:";

fn test_frames_in_shadow_trees_are_not_counted(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    let serve = |request: HyperRequest<Incoming>,
                 response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
        let body = match request.uri().path() {
            "/page" => PAGE,
            "/frame" => FRAME,
            _ => "",
        };
        response
            .headers_mut()
            .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
        *response.body_mut() = make_body(body.as_bytes().to_vec());
    };
    let (_server, url) = make_server(serve);
    let (_other_server, other_url) = make_server(serve);
    let at = |url: url::Url, host: &str| {
        let mut url = url;
        url.set_host(Some(host)).unwrap();
        url
    };
    let base = at(url.url().into_url(), "localhost");
    let frames = [
        // The page's own origin, another origin of its site, and another site, whose script
        // thread asks the constellation.
        base.join("frame").unwrap(),
        at(other_url.url().into_url(), "localhost")
            .join("frame")
            .unwrap(),
        at(url.url().into_url(), "127.0.0.1").join("frame").unwrap(),
    ];

    for frame in frames {
        let mut page = base.join("page").unwrap();
        page.set_fragment(Some(frame.as_str()));
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .url(page)
            .build();
        let done = comes_true(&servo_test, &webview, "document.title.startsWith('seen ')");
        assert!(done, "the page with the frames at {frame} saw nothing");
        first_page_seen();
        assert_eq!(
            evaluate_javascript(&servo_test, webview.clone(), "document.title"),
            Ok(JSValue::String(EXPECTED.into())),
            "frames at {frame}"
        );
    }
}

fn test_frames_in_shadow_trees_are_not_counted_in_one_process() {
    test_frames_in_shadow_trees_are_not_counted(false);
}

fn test_frames_in_shadow_trees_are_not_counted_in_several_processes() {
    test_frames_in_shadow_trees_are_not_counted(true);
}
