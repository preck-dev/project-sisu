// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A page that was redirected to another origin of its site, and a `srcdoc` or `about:blank`
//! frame, speak on a `BroadcastChannel` with the other pages of their origin (issue #2031). A
//! sandboxed frame does not, and a private page speaks only with private pages.

use http::StatusCode;
use http::header::{CONTENT_TYPE, HOST, HeaderValue, LOCATION};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{WebView, WebViewBuilder};
use servo_config::opts;
use url::Url;

use crate::common::ServoTest;
use crate::wait_for_title;

tests![
    test_pages_of_an_origin_hear_each_other_in_one_process,
    test_pages_of_an_origin_hear_each_other_with_content_processes,
];

/// Its title becomes the names of the pages that heard its answer, and of a sandboxed page if it
/// hears one.
const LISTENER: &str = r#"<!doctype html><title>ready</title><script>
    const heard = [];
    const channel = new BroadcastChannel("c");
    channel.onmessage = event => {
        const [what, name] = event.data.split(" ");
        if (what == "hello" && name != "sandboxed") {
            channel.postMessage("welcome " + name);
        } else if (what != "welcome") {
            heard.push(name);
            document.title = heard.sort().join(" ");
        }
    };
    </script>"#;

/// Says hello, and says that it is done when it hears the answer: it is heard, and it hears.
const SPEAK: &str = r#"
    function speak(name) {
        const channel = window.kept = new BroadcastChannel("c");
        channel.onmessage = event => {
            if (event.data == "welcome " + name) channel.postMessage("done " + name);
        };
        channel.postMessage("hello " + name);
    }
    "#;

/// The other frames are made when the sandboxed one has spoken.
const FRAMES: &str = r#"
    function add(attributes) {
        const frame = Object.assign(document.createElement("iframe"), attributes);
        document.body.append(frame);
        return frame;
    }
    function srcdoc(name, more) {
        return "<script>" + speak + "speak('" + name + "');" + more + "<" + "/script>";
    }
    onmessage = () => {
        add({ srcdoc: srcdoc("srcdoc", "") });
        add({ src: "REDIRECT?redirected" });
        add({}).contentWindow.eval(speak + "speak('blank')");
    };
    add({ sandbox: "allow-scripts", srcdoc: srcdoc("sandboxed", "parent.postMessage('', '*')") });
    "#;

fn test_pages_of_an_origin_hear_each_other_in_one_process() {
    pages_of_an_origin_hear_each_other(false);
}

fn test_pages_of_an_origin_hear_each_other_with_content_processes() {
    pages_of_an_origin_hear_each_other(true);
}

fn pages_of_an_origin_hear_each_other(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        opts.hard_fail = false;
        builder.opts(opts)
    });
    // Two origins of one site: they differ in the port. The first server redirects to the port
    // that the path names.
    let (redirecting_server, redirecting) = make_server(
        |request: HyperRequest<Incoming>,
         response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let port = request.uri().path().trim_start_matches('/');
            let name = request.uri().query().unwrap_or_default();
            let location = format!("http://localhost:{port}/speaker?{name}");
            *response.status_mut() = StatusCode::FOUND;
            response.headers_mut().insert(
                LOCATION,
                HeaderValue::from_str(&location).expect("an address"),
            );
        },
    );
    let redirecting_port = redirecting.url().into_url().port().expect("a port");
    let (server, address) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let own_port = request
                .headers()
                .get(HOST)
                .and_then(|host| host.to_str().ok()?.rsplit(':').next())
                .expect("a host with a port");
            let body = match request.uri().path() {
                "/listener" => LISTENER.to_owned(),
                "/frames" => {
                    let redirect = format!("http://localhost:{redirecting_port}/{own_port}");
                    let frames = FRAMES.replace("REDIRECT", &redirect);
                    format!("<!doctype html><body><script>{SPEAK}{frames}</script>")
                },
                _ => format!(
                    "<!doctype html><script>{SPEAK}speak(location.search.slice(1))</script>"
                ),
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(body.into_bytes());
        },
    );
    let port = address.url().into_url().port().expect("a port");
    let open = |address: String, private: bool| -> WebView {
        WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .private(private)
            .url(Url::parse(&address).expect("an address"))
            .build()
    };
    let expect_title = |listener: &WebView, title: &str| {
        assert!(
            wait_for_title(&servo_test, listener, title),
            "waited for {title:?}, got {:?}",
            listener.page_title()
        );
    };
    let listener = format!("http://localhost:{port}/listener");
    let redirected = format!("http://localhost:{redirecting_port}/{port}");

    let ordinary = open(listener.clone(), false);
    expect_title(&ordinary, "ready");
    let private = open(listener, true);
    expect_title(&private, "ready");

    // The private window first: if the ordinary listener heard it, its title would name it.
    let _private_window = open(format!("{redirected}?private"), true);
    expect_title(&private, "private");
    let _window = open(format!("{redirected}?window"), false);
    expect_title(&ordinary, "window");
    let _frames = open(format!("http://localhost:{port}/frames"), false);
    expect_title(&ordinary, "blank redirected srcdoc window");
    expect_title(&private, "private");
    drop((server, redirecting_server));
}
