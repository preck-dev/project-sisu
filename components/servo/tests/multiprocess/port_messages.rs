// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Messages for a port that has not arrived yet (check 56, #728).

use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{JSValue, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};
use crate::spin_for_at_most;

tests![test_messages_for_a_port_on_its_way];

/// The page sends a port to a worker that does not take it before the page has sent everything
/// into it: first 300 pictures of 256 by 256 pixels (75 MiB), then, to further workers, 60 of
/// 1280 by 720 and 16 of 3840 by 2160 pixels, each with one message after them, and last 100 more
/// small messages than one process may have waiting.
const PAGE: &str = r#"<!doctype html><title>starting</title><script>
    const note = what => fetch(`note?${what}`);
    addEventListener("unhandledrejection", event => note(`page:rejected:${event.reason}`));
    async function send(name, number, make, after = 0) {
        const worker = new Worker(`worker.js?${name}&${number + after}`);
        const channel = new MessageChannel();
        worker.onerror = event => note(`${name}:worker-error:${event.message}`);
        worker.postMessage(null, [channel.port2]);
        for (let i = 0; i < number; i++) {
            const [value, transfer] = await make(i);
            channel.port1.postMessage(value, transfer);
        }
        // The messages are routed by tasks: the last of them has run when this one has.
        await new Promise(resolve => setTimeout(resolve, 500));
        const counted = new Promise(resolve => worker.onmessage = event => resolve(event.data));
        await fetch("sent-" + name);
        if (after) channel.port1.postMessage({ i: number });
        const result = await counted;
        note(`${name}:counted=${result}`);
        return result;
    }
    function picture(width, height) {
        return async i => {
            const pixels = new ImageData(width, height);
            pixels.data.set([i % 256, Math.floor(i / 256), 0, 255]);
            const bitmap = await createImageBitmap(pixels);
            return [{ i, bitmap }, [bitmap]];
        };
    }
    (async () => {
        const pictures = await send("pictures", 300, picture(256, 256));
        const frames = await send("frames", 60, picture(1280, 720), 1);
        const large = await send("large", 16, picture(3840, 2160), 1);
        const small = await send("small", 16 * 1024 + 100, async i => [{ i }, []]);
        document.title = `${pictures} ${frames} ${large} ${small}`;
    })();
    </script>"#;

/// Stands still until the server has heard that the page has sent, so that its port has not
/// arrived until then. Then counts what arrives, in order, until it has what the address says or
/// nothing more does.
const WORKER: &str = r#"
    const [which, expected] = location.search.slice(1).split("&");
    function sent() {
        const request = new XMLHttpRequest();
        request.open("GET", "ready-" + which, false);
        request.send();
        return request.responseText == "1";
    }
    while (!sent()) {}
    const note = what => fetch(`note?${which}:${what}`);
    onmessage = event => {
        note("port-taken");
        let count = 0;
        let inOrder = true;
        let last;
        event.ports[0].onmessage = message => {
            if (!count) note(`first=${message.data.i}`);
            inOrder &&= message.data.i == count;
            count++;
            clearTimeout(last);
            const report = () => postMessage(inOrder ? count : -count);
            if (count == expected) report();
            else last = setTimeout(report, 5000);
        };
    };
    "#;

/// What the server has heard about one of the page's sends.
#[derive(Default)]
struct Heard {
    /// The page has sent everything.
    sent: AtomicBool,
    /// The worker has asked whether it has.
    asked: AtomicBool,
    /// The worker was told that it has, and goes on to take the port.
    let_go: AtomicBool,
}

fn test_messages_for_a_port_on_its_way() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        opts.hard_fail = false;
        builder.opts(opts)
    });
    // What the page and its workers say of themselves, in the order in which it was heard.
    let notes: Arc<Mutex<Vec<String>>> = Arc::default();
    let server_notes = notes.clone();
    // After Servo: the server takes its async runtime, which only Servo may start.
    let sends: Arc<[(&str, Heard); 4]> =
        Arc::new(["pictures", "frames", "large", "small"].map(|name| (name, Heard::default())));
    let server_sends = sends.clone();
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let path = request.uri().path();
            let flag = |prefix: &str| {
                let name = path.strip_prefix(prefix)?;
                server_sends.iter().find(|(send, _)| *send == name)
            };
            let (kind, body) = if path == "/worker.js" {
                ("text/javascript", WORKER.to_owned())
            } else if path == "/note" {
                let note = request.uri().query().unwrap_or_default();
                server_notes.lock().unwrap().push(note.to_owned());
                ("text/plain", String::new())
            } else if let Some((_, send)) = flag("/ready-") {
                let sent = send.sent.load(Ordering::SeqCst);
                send.asked.store(true, Ordering::SeqCst);
                send.let_go.fetch_or(sent, Ordering::SeqCst);
                ("text/plain", u8::from(sent).to_string())
            } else if let Some((_, send)) = flag("/sent-") {
                send.sent.store(true, Ordering::SeqCst);
                ("text/plain", String::new())
            } else {
                ("text/html", PAGE.to_owned())
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(kind));
            *response.body_mut() = make_body(body.into_bytes());
        },
    );
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.url().into_url())
        .delegate(delegate.clone())
        .build();

    let start = Instant::now();
    let mut title = String::new();
    while start.elapsed() < Duration::from_secs(180) && !title.contains(' ') {
        spin_for_at_most(&servo_test, Duration::from_millis(500), || true);
        if let Ok(JSValue::String(now)) =
            evaluate_javascript(&servo_test, webview.clone(), "document.title")
        {
            title = now;
        }
    }
    // All the pictures, with the message after them, and of the small messages as many as may
    // wait.
    // This once ran into the limit above with the title still "starting" (issue #1808). The
    // server's flags and notes tell how far the page and its workers came. A send with
    // "port-taken" and no "first" got no message; one that stops short is counted short.
    let heard: Vec<String> = sends
        .iter()
        .map(|(name, send)| {
            let [sent, asked, let_go] =
                [&send.sent, &send.asked, &send.let_go].map(|flag| flag.load(Ordering::SeqCst));
            format!("{name}: sent {sent}, asked {asked}, let go {let_go}")
        })
        .collect();
    assert_eq!(
        title,
        "300 61 17 16384",
        "heard {heard:?}, notes {:?}, crashes: {}",
        notes.lock().unwrap(),
        delegate.crashes.get()
    );
    assert_eq!(delegate.crashes.get(), 0);
    drop(server);
}
