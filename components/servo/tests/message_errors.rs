// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A received value that cannot be read sends `messageerror`, and leaves no exception of the engine
//! to the handler or to the script that runs next (issue #2524).

use std::time::{Duration, Instant};

use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::header::{CONTENT_TYPE, HeaderValue};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{JSValue, WebViewBuilder};

use crate::common::{ServoTest, evaluate_javascript};

/// What the page and the worker share. `unreadable()` is a value that is written but cannot be read:
/// its view ends behind what the buffer held when the buffer was written. `listen` writes down, for
/// each `messageerror` of `target`, that the handler ran, and then that a later script did.
const SHARED: &str = r#"
const unreadable = () => {
  const buffer = new ArrayBuffer(4, {maxByteLength: 64});
  return {buffer, get view() { buffer.resize(32); return new Uint8Array(buffer, 16, 8); }};
};
const listen = (name, target, write) => {
  target.onmessage = () => write(`${name}: message`);
  target.onmessageerror = () => {
    try {
      new DOMException();
      write(`${name}: handler`);
      setTimeout(() => write(`${name}: next script`), 0);
    } catch (error) {
      write(`${name}: handler threw ${error}`);
    }
  };
};
"#;

const PAGE: &str = r#"<!DOCTYPE html><script src="/shared.js"></script><script>
window.log = [];
const write = (line) => log.push(line);
onerror = (message) => write(`error: ${message}`);
const worker = new Worker('/worker.js');
worker.onerror = (event) => write(`worker error: ${event.message}`);
const channel = new MessageChannel();
const sender = new BroadcastChannel('unreadable');
const receiver = new BroadcastChannel('unreadable');
// Each step sends one unreadable value, after the step before it was answered.
const steps = {
  window: () => { listen('window', window, write); postMessage(unreadable(), '*'); },
  port: () => { listen('port', channel.port2, write); channel.port1.postMessage(unreadable()); },
  broadcast: () => { listen('broadcast', receiver, write); sender.postMessage(unreadable()); },
  // The worker receives, and answers with strings, which `listen` would take for messages.
  worker: () => {
    worker.onmessage = (event) => write(event.data);
    worker.postMessage(unreadable());
  },
  // The page receives from the worker.
  page: () => { listen('page', worker, write); worker.postMessage('send'); },
};
</script>"#;

const WORKER: &str = r#"
importScripts('/shared.js');
const write = (line) => postMessage(line);
onerror = (message) => write(`error in the worker: ${message}`);
listen('worker', self, write);
onmessage = (event) => {
  if (event.data === 'send') {
    postMessage(unreadable());
  } else {
    write('worker: message');
  }
};
"#;

#[test]
fn an_unreadable_message_leaves_no_exception() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.preferences(preferences)
    });
    let (_server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let (kind, body) = match request.uri().path() {
                "/shared.js" => ("text/javascript", SHARED),
                "/worker.js" => ("text/javascript", WORKER),
                _ => ("text/html", PAGE),
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(kind));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.url().into_url())
        .build();

    let mut expected = String::new();
    for name in ["window", "port", "broadcast", "worker", "page"] {
        evaluate_javascript(
            &servo_test,
            webview.clone(),
            format!("steps.{name}(); 'sent'"),
        )
        .expect("the value is sent");
        expected += &format!("{name}: handler\n{name}: next script\n");

        let start = Instant::now();
        loop {
            let log = evaluate_javascript(&servo_test, webview.clone(), "log.join('\\n') + '\\n'");
            if log == Ok(JSValue::String(expected.clone())) {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "{log:?}, not {expected:?}"
            );
            servo_test.servo().spin_event_loop();
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
