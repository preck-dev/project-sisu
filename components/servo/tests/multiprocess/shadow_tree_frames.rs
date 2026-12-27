// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `length`, the numbered members and the names of a window are about the frames of its document
//! tree and leave out those in shadow trees (issue #1971). The numbers follow the order in which
//! the `<iframe>`s were inserted, which `moveBefore` does not change.

use std::sync::atomic::{AtomicUsize, Ordering};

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
    test_document_tree_frames_are_told_once_a_task_in_one_process,
    test_document_tree_frames_are_told_once_a_task_in_several_processes,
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

/// How often the constellation was sent the list of a page's document-tree frames, as its log
/// says. The constellation runs in the program of the test, also with several processes.
struct ListsSent(AtomicUsize);

static LISTS_SENT: ListsSent = ListsSent(AtomicUsize::new(0));

impl log::Log for ListsSent {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.target() == "constellation<script@SetDocumentTreeChildren"
    }

    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn flush(&self) {}
}

/// A page with a frame of another site, which is at the address after its `#`, 50 empty frames
/// beside it, one frame in a shadow tree, and one in a shadow tree inside an element of the
/// document tree. All are made in one task.
const BUSY_PAGE: &str = r##"<!DOCTYPE html><body><div id=host></div><div id=box><div></div></div><script>
const root = document.getElementById('host').attachShadow({mode: 'closed'});
const box = document.getElementById('box');
const inner = box.firstChild.attachShadow({mode: 'closed'});
const make = parent => parent.appendChild(document.createElement('iframe'));
const far = document.createElement('iframe');
far.src = location.hash.slice(1);
let answer = () => {};
addEventListener('message', event => answer(event.data));
/// Ask the frame of the other site what it finds as the `length` of this page.
function ask() {
  window.said = undefined;
  answer = length => window.said = length;
  far.contentWindow.postMessage('length?', '*');
}
far.onload = () => document.title = 'ready';
document.body.append(far);
const frames_here = Array.from({length: 50}, () => make(document.body));
const shadowed = make(root);
make(inner);
</script>"##;

const ASKED_FRAME: &str = "<!DOCTYPE html><script>
addEventListener('message', () => parent.postMessage(parent.length, '*'));
</script>";

fn test_document_tree_frames_are_told_once_a_task(multiprocess: bool) {
    log::set_logger(&LISTS_SENT).expect("Each test runs in its own process");
    log::set_max_level(log::LevelFilter::Trace);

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
            "/page" => BUSY_PAGE,
            "/frame" => ASKED_FRAME,
            _ => "",
        };
        response
            .headers_mut()
            .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
        *response.body_mut() = make_body(body.as_bytes().to_vec());
    };
    let (_server, url) = make_server(serve);
    let base = url.url().into_url();
    let mut page = base.join("page").unwrap();
    page.set_host(Some("localhost")).unwrap();
    let mut frame = base.join("frame").unwrap();
    frame.set_host(Some("127.0.0.1")).unwrap();
    page.set_fragment(Some(frame.as_str()));

    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(page)
        .build();
    let ready = comes_true(&servo_test, &webview, "document.title == 'ready'");
    assert!(ready, "the page did not load");
    first_page_seen();
    let lists_sent = || LISTS_SENT.0.load(Ordering::SeqCst);
    assert_eq!(lists_sent(), 1, "for all the frames of one task");

    // Run `script` as one task, and return how many lists it has made the page send. The
    // frame of the other site is asked afterwards: its question comes after the lists.
    let run = |script: &str, length: u32| {
        let before = lists_sent();
        // Forget the last step's answer in the same task as the script, which may ask only in a
        // later one.
        let task = format!("window.said = undefined; {script}");
        evaluate_javascript(&servo_test, webview.clone(), task).expect("the script runs");
        let answered = comes_true(&servo_test, &webview, "window.said !== undefined");
        assert!(
            answered,
            "the frame of the other site did not answer: {script}"
        );
        assert_eq!(
            evaluate_javascript(&servo_test, webview.clone(), "window.said"),
            Ok(JSValue::Number(length.into())),
            "{script}"
        );
        lists_sent() - before
    };

    // Moves that leave every frame in the tree it was in, and frames that are out of the
    // document tree and back within one task.
    let unchanged = run(
        "for (let i = 0; i < 1000; i++) document.body.moveBefore(frames_here[i % 50], null); \
         for (let i = 0; i < 100; i++) { \
           root.moveBefore(frames_here[0], null); \
           document.body.moveBefore(frames_here[0], null); \
           document.body.moveBefore(box, null); \
           root.moveBefore(shadowed, null); \
         } \
         ask();",
        51,
    );
    assert_eq!(unchanged, 0, "nothing has changed");

    // Many crossings in one task, after which one frame more is in the shadow tree.
    let many = run(
        "for (let i = 0; i < 199; i++) \
           (i % 2 ? document.body : root).moveBefore(frames_here[0], null); \
         setTimeout(ask);",
        50,
    );
    assert_eq!(many, 1, "one list for one task");

    // The message that the task posts must not overtake the list, however long the task goes on.
    let posted = run(
        "document.body.moveBefore(frames_here[0], null); \
         ask(); \
         for (const end = performance.now() + 1500; performance.now() < end;) {}",
        51,
    );
    assert_eq!(posted, 1, "one list before the message");
}

fn test_document_tree_frames_are_told_once_a_task_in_one_process() {
    test_document_tree_frames_are_told_once_a_task(false);
}

fn test_document_tree_frames_are_told_once_a_task_in_several_processes() {
    test_document_tree_frames_are_told_once_a_task(true);
}
