// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A port that is sent on several times at once between a page, a frame and a worker arrives, and
//! its messages in order, whatever order the answers about its transfers come in (#1760).

use std::rc::Rc;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::WebViewBuilder;
use servo_config::opts;

use crate::common::{ServoTest, WebViewDelegateImpl};
use crate::wait_for_title;

tests![
    test_a_port_passed_to_and_fro_arrives_in_one_process,
    test_a_port_passed_to_and_fro_arrives_in_several_processes,
    test_a_port_sent_on_while_its_request_waits_arrives,
    test_what_a_waiting_page_took_in_stays_first,
    test_a_port_sent_on_by_a_worker_that_closes_arrives_in_one_process,
    test_a_port_sent_on_by_a_worker_that_closes_arrives_in_several_processes,
    test_a_frame_with_no_port_left_gives_back_what_it_is_sent,
];

/// What the page, the frame and the worker share. A message with a port names those that are to
/// hold it, one after the other: `route[at]` is next. The holder sends it on in the task that it
/// got it in, in the next one, or a little later. The last one reads it.
const STEP: &str = r#"
    function step(port, hop) {
        if (hop.at == hop.route.length) return read(port);
        const wait = (hop.at + hop.round) % 3;
        if (!wait) return hand(port, hop);
        setTimeout(() => hand(port, hop), wait == 1 ? 0 : 20);
    }
    function arrived(event) {
        const hop = event.data;
        if (hop.route[hop.at] != me) return hand(event.ports[0], hop);
        step(event.ports[0], { route: hop.route, at: hop.at + 1, round: hop.round });
    }
    function read(port) {
        const got = [];
        port.onmessage = message => {
            if (message.data == "end") return report(got.join());
            got.push(message.data);
            if (got.length == 10) report("half");
        };
    }
    "#;

/// The page keeps one end of each channel, posts five messages before it sends the other end off
/// and five right after, and five more once the last holder has had those. The frame is of another
/// site.
const PAGE: &str = r#"<!doctype html><title>starting</title>
    <iframe></iframe>
    <script src="step.js"></script>
    <script>
    const me = "page";
    const rounds = 30;
    const expected = [...Array(15).keys()].join();
    const routes = [
        ["page", "page", "page", "frame"],
        ["frame", "frame", "page", "worker"],
        ["worker", "worker", "page", "page"],
        ["page", "frame", "worker", "page", "worker", "frame", "page", "page", "worker"],
    ];
    const frame = document.querySelector("iframe");
    const worker = new Worker("worker.js");
    let round = 0;
    let wrong = 0;
    let first;
    let kept;
    let next = 0;
    function post(count) {
        while (count--) kept.postMessage(next++);
    }
    function report(text) {
        if (text == "half") {
            post(5);
            return kept.postMessage("end");
        }
        if (text != expected && !wrong++) first = "round " + round + ": " + text;
        if (++round == rounds) document.title = "done " + wrong + (wrong ? " " + first : "");
        else start();
    }
    function hand(port, hop) {
        const to = hop.route[hop.at];
        if (to == "page") postMessage(hop, "*", [port]);
        else if (to == "frame") frame.contentWindow.postMessage(hop, "*", [port]);
        else worker.postMessage(hop, [port]);
    }
    function start() {
        const channel = new MessageChannel();
        kept = channel.port1;
        next = 0;
        post(5);
        hand(channel.port2, { route: routes[round % routes.length], at: 0, round });
        post(5);
    }
    function hears(event) {
        if (event.ports.length) arrived(event);
        else report(event.data);
    }
    onmessage = hears;
    worker.onmessage = hears;
    frame.onload = start;
    frame.src = location.origin.replace("localhost", "127.0.0.1") + "/frame.html";
    </script>"#;

const FRAME: &str = r#"<!doctype html><script src="step.js"></script><script>
    const me = "frame";
    function report(text) {
        parent.postMessage(text, "*");
    }
    function hand(port, hop) {
        (hop.route[hop.at] == me ? window : parent).postMessage(hop, "*", [port]);
    }
    onmessage = arrived;
    </script>"#;

const WORKER: &str = r#"
    importScripts("step.js");
    const me = "worker";
    const own = new MessageChannel();
    own.port2.onmessage = arrived;
    function report(text) {
        postMessage(text);
    }
    function hand(port, hop) {
        if (hop.route[hop.at] == me) own.port1.postMessage(hop, [port]);
        else postMessage(hop, [port]);
    }
    onmessage = arrived;
    "#;

/// The page sends the port on before it has had its completion, and then stays busy. The frame
/// asks for the port meanwhile, so that its request waits for the page's answer, sends the port
/// on to itself, and asks again: it has to be told that the first request gets no completion.
const BUSY_PAGE: &str = r#"<!doctype html><title>starting</title>
    <iframe></iframe>
    <script>
    const frame = document.querySelector("iframe");
    let held;
    onmessage = event => {
        if (event.ports.length) {
            held = event.ports[0];
            // Runs after the task that asks for the port, and before its completion.
            postMessage("on", "*");
        } else if (event.data == "on") {
            frame.contentWindow.postMessage("port", "*", [held]);
            const end = performance.now() + 1000;
            while (performance.now() < end);
        } else {
            document.title = event.data;
        }
    };
    frame.onload = () => {
        const channel = new MessageChannel();
        window.kept = channel.port1;
        kept.postMessage(0);
        postMessage("port", "*", [channel.port2]);
        kept.postMessage(1);
    };
    frame.src = location.origin.replace("localhost", "127.0.0.1") + "/busy-frame.html";
    </script>"#;

const BUSY_FRAME: &str = r#"<!doctype html><script>
    // A port of its own, so that it keeps its router, and with it what it has asked for.
    const own = new MessageChannel();
    let held;
    let passes = 0;
    const got = [];
    onmessage = event => {
        if (event.data == "on") return postMessage("port", "*", [held]);
        held = event.ports[0];
        if (!passes++) return postMessage("on", "*");
        held.onmessage = message => {
            got.push(message.data);
            if (got.length == 2) parent.postMessage("done " + got.join(), "*");
        };
    };
    </script>"#;

/// The page gets the port and, before its completion, posts "L" to it from the other end, which
/// it holds too; then posts "U" and sends the port on.
const LOCAL_PAGE: &str = r#"<!doctype html><title>starting</title><script>
    const channel = new MessageChannel();
    const kept = channel.port1;
    let held;
    let passes = 0;
    onmessage = event => {
        if (event.data == "on") {
            kept.postMessage("U");
            postMessage("port", "*", [held]);
            return;
        }
        held = event.ports[0];
        if (!passes++) {
            kept.postMessage("L");
            postMessage("on", "*");
            return;
        }
        const got = [];
        held.onmessage = message => {
            got.push(message.data);
            if (got.length == 2) document.title = "got " + got.join();
        };
    };
    postMessage("port", "*", [channel.port2]);
    </script>"#;

/// A worker sends the port back before it has had its completion, and closes.
const CLOSING_PAGE: &str = r#"<!doctype html><title>starting</title><script>
    const worker = new Worker("closing.js");
    const channel = new MessageChannel();
    worker.onmessage = event => {
        event.ports[0].onmessage = message => { document.title = "got " + message.data; };
        channel.port1.postMessage("after");
    };
    worker.postMessage("port", [channel.port2]);
    </script>"#;

const CLOSING_WORKER: &str = r#"
    const own = new MessageChannel();
    let held;
    own.port2.onmessage = () => { postMessage("port", [held]); close(); };
    onmessage = event => { held = event.ports[0]; own.port1.postMessage("go"); };
    "#;

/// The frame has no port but the one that it is given. It sends it back before it has had its
/// completion, and has to give back what it is sent after that.
const EMPTY_PAGE: &str = r#"<!doctype html><title>starting</title>
    <iframe></iframe>
    <script>
    const frame = document.querySelector("iframe");
    onmessage = event => {
        const got = [];
        event.ports[0].onmessage = message => {
            got.push(message.data);
            if (got.length == 2) document.title = "got " + got.join();
        };
    };
    frame.onload = () => {
        const channel = new MessageChannel();
        window.kept = channel.port1;
        kept.postMessage(0);
        frame.contentWindow.postMessage("port", "*", [channel.port2]);
        kept.postMessage(1);
    };
    frame.src = "/empty-frame.html";
    </script>"#;

const EMPTY_FRAME: &str = r#"<!doctype html><script>
    let held;
    onmessage = event => {
        if (event.data == "on") return parent.postMessage("port", "*", [held]);
        held = event.ports[0];
        postMessage("on", "*");
    };
    </script>"#;

fn pass_a_port_to_and_fro(multiprocess: bool, path: &str, title: &str) {
    let servo_test = ServoTest::new_with_builder(move |builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        opts.hard_fail = false;
        builder.opts(opts)
    });
    let (server, url) = make_server(
        |request: HyperRequest<Incoming>,
         response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let (kind, body) = match request.uri().path() {
                "/step.js" => ("text/javascript", STEP),
                "/worker.js" => ("text/javascript", WORKER),
                "/local.html" => ("text/html", LOCAL_PAGE),
                "/closing.html" => ("text/html", CLOSING_PAGE),
                "/closing.js" => ("text/javascript", CLOSING_WORKER),
                "/empty.html" => ("text/html", EMPTY_PAGE),
                "/empty-frame.html" => ("text/html", EMPTY_FRAME),
                "/frame.html" => ("text/html", FRAME),
                "/busy.html" => ("text/html", BUSY_PAGE),
                "/busy-frame.html" => ("text/html", BUSY_FRAME),
                _ => ("text/html", PAGE),
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(kind));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.url().into_url().join(path).expect("a path"))
        .delegate(delegate.clone())
        .build();

    assert!(
        wait_for_title(&servo_test, &webview, title),
        "got {:?}",
        webview.page_title()
    );
    assert_eq!(delegate.crashes.get(), 0);
    drop(server);
}

fn test_a_port_passed_to_and_fro_arrives_in_one_process() {
    pass_a_port_to_and_fro(false, "/", "done 0");
}

fn test_a_port_passed_to_and_fro_arrives_in_several_processes() {
    pass_a_port_to_and_fro(true, "/", "done 0");
}

fn test_a_port_sent_on_while_its_request_waits_arrives() {
    pass_a_port_to_and_fro(true, "/busy.html", "done 0,1");
}

fn test_what_a_waiting_page_took_in_stays_first() {
    pass_a_port_to_and_fro(true, "/local.html", "got L,U");
}

fn test_a_frame_with_no_port_left_gives_back_what_it_is_sent() {
    pass_a_port_to_and_fro(true, "/empty.html", "got 0,1");
}

fn test_a_port_sent_on_by_a_worker_that_closes_arrives_in_one_process() {
    pass_a_port_to_and_fro(false, "/closing.html", "got after");
}

fn test_a_port_sent_on_by_a_worker_that_closes_arrives_in_several_processes() {
    pass_a_port_to_and_fro(true, "/closing.html", "got after");
}
