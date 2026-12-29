// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The `load` event of an `<iframe>` comes before what the page queues after it has heard from
//! the frame's `load` (issue #2289).

use servo::WebViewBuilder;
use servo_config::opts;
use url::Url;

use crate::common::ServoTest;
use crate::wait_for_title;

tests![
    test_iframe_load_before_later_tasks_in_one_process,
    test_iframe_load_before_later_tasks_in_several_processes,
];

/// Twenty frames, one after the other. Each says from its own `load` handler that it has loaded,
/// and the page then posts a message to itself: the `load` of the `<iframe>` must have run when
/// that one comes.
const PAGE: &str = "<!DOCTYPE html><title>loading</title><body><script>\
let done = 0, late = 0, loaded = false;\
function next() {\
  if (done == 20) { document.title = 'late ' + late; return; }\
  loaded = false;\
  const frame = document.createElement('iframe');\
  frame.onload = () => loaded = true;\
  frame.srcdoc = '<script>onload = () => parent.postMessage(\"frame\", \"*\")</' + 'script>';\
  document.body.replaceChildren(frame);\
}\
onmessage = e => {\
  if (e.data == 'frame') { postMessage('later', '*'); return; }\
  if (!loaded) late++;\
  done++;\
  next();\
};\
next();\
</script>";

fn iframe_load_before_later_tasks(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        builder.opts(opts)
    });
    let address = Url::parse(&format!("data:text/html,{PAGE}")).expect("an address");
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(address)
        .build();
    assert!(wait_for_title(&servo_test, &webview, "late 0"));
}

fn test_iframe_load_before_later_tasks_in_one_process() {
    iframe_load_before_later_tasks(false);
}

fn test_iframe_load_before_later_tasks_in_several_processes() {
    iframe_load_before_later_tasks(true);
}
