// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A page that was redirected to another origin of its site, and a `srcdoc` or `about:blank`
//! frame, are told of changes in the `localStorage` of their origin, and tell of theirs (issue
//! #2037). A page of another origin and a sandboxed frame are not, and a private page shares its
//! storage with private pages only.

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
    test_pages_of_an_origin_are_told_of_its_storage_in_one_process,
    test_pages_of_an_origin_are_told_of_its_storage_with_content_processes,
];

/// Its title becomes the names of the pages that were told of its answer, and "quiet" if a page
/// that has no part in this storage was told of something, or told of something.
const LISTENER: &str = r#"<!doctype html><title>ready</title><script>
    const heard = [];
    addEventListener("storage", event => {
        const [what, name] = event.key.split(" ");
        if (what == "hello" && name != "quiet") {
            localStorage.setItem("welcome " + name, "1");
        } else if (what != "welcome") {
            heard.push(name);
            document.title = heard.sort().join(" ");
        }
    });
    </script>"#;

/// Says hello, and says that it is done when it is told of the answer.
const SPEAK: &str = r#"
    function speak(name) {
        window.addEventListener("storage", event => {
            if (event.key == "welcome " + name) localStorage.setItem("done " + name, "1");
        });
        localStorage.setItem("hello " + name, "1");
    }
    "#;

/// A frame that has no part in the storage of the page that embeds it.
const QUIET: &str = r#"<!doctype html><script>
    addEventListener("storage", () => parent.postMessage("told", "*"));
    try { localStorage.setItem("hello quiet", "1"); } catch (error) {}
    parent.postMessage("ready", "*");
    </script>"#;

/// The other frames are made when both quiet ones listen. `/away` leads to another origin.
const FRAMES: &str = r#"
    function add(attributes) {
        const frame = Object.assign(document.createElement("iframe"), attributes);
        document.body.append(frame);
        return frame;
    }
    let quiet = 0;
    onmessage = event => {
        if (event.data == "told") {
            localStorage.setItem("done quiet", "1");
        } else if (++quiet == 2) {
            add({ srcdoc: "<script>" + speak + "speak('srcdoc');<" + "/script>" });
            add({ src: "REDIRECT?redirected" });
            add({}).contentWindow.eval(speak + "speak('blank')");
            // Not the frame's first page: that one is `about:blank` whatever the fragment says.
            const frame = add({ src: "/empty" });
            frame.onload = () => {
                frame.onload = () => frame.contentWindow.eval(speak + "speak('fragment')");
                frame.src = "about:blank#a";
            };
        }
    };
    add({ sandbox: "allow-scripts", src: "/quiet" });
    add({ src: "/away" });
    "#;

fn test_pages_of_an_origin_are_told_of_its_storage_in_one_process() {
    pages_of_an_origin_are_told_of_its_storage(false);
}

fn test_pages_of_an_origin_are_told_of_its_storage_with_content_processes() {
    pages_of_an_origin_are_told_of_its_storage(true);
}

fn redirect(response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>, location: &str) {
    *response.status_mut() = StatusCode::FOUND;
    response.headers_mut().insert(
        LOCATION,
        HeaderValue::from_str(location).expect("an address"),
    );
}

fn answer(response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>, page: String) {
    response
        .headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
    *response.body_mut() = make_body(page.into_bytes());
}

fn pages_of_an_origin_are_told_of_its_storage(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        opts.hard_fail = false;
        builder.opts(opts)
    });
    // Two origins of one site: they differ in the port. The other server has a quiet page, and
    // redirects to the port that the path names.
    let (other_server, other) = make_server(
        |request: HyperRequest<Incoming>,
         response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            if request.uri().path() == "/quiet" {
                return answer(response, QUIET.to_owned());
            }
            let port = request.uri().path().trim_start_matches('/');
            let name = request.uri().query().unwrap_or_default();
            redirect(response, &format!("http://localhost:{port}/speaker?{name}"));
        },
    );
    let other_port = other.url().into_url().port().expect("a port");
    let (server, address) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let own_port = request
                .headers()
                .get(HOST)
                .and_then(|host| host.to_str().ok()?.rsplit(':').next())
                .expect("a host with a port");
            let page = match request.uri().path() {
                "/listener" => LISTENER.to_owned(),
                "/quiet" => QUIET.to_owned(),
                "/empty" => "<!doctype html>".to_owned(),
                "/away" => {
                    return redirect(response, &format!("http://localhost:{other_port}/quiet"));
                },
                "/frames" => {
                    let redirected = format!("http://localhost:{other_port}/{own_port}");
                    let frames = FRAMES.replace("REDIRECT", &redirected);
                    format!("<!doctype html><body><script>{SPEAK}{frames}</script>")
                },
                _ => format!(
                    "<!doctype html><script>{SPEAK}speak(location.search.slice(1))</script>"
                ),
            };
            answer(response, page);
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
    let redirected = format!("http://localhost:{other_port}/{port}");

    let ordinary = open(listener.clone(), false);
    expect_title(&ordinary, "ready");
    let private = open(listener, true);
    expect_title(&private, "ready");

    // The private window first: if the ordinary listener were told of it, its title would name it.
    let _private_window = open(format!("{redirected}?private"), true);
    expect_title(&private, "private");
    let _window = open(format!("{redirected}?window"), false);
    expect_title(&ordinary, "window");
    let _frames = open(format!("http://localhost:{port}/frames"), false);
    expect_title(&ordinary, "blank fragment redirected srcdoc window");
    // One more, so that what a quiet frame was told of before has reached the listener too.
    let _last = open(format!("{redirected}?last"), false);
    expect_title(&ordinary, "blank fragment last redirected srcdoc window");
    expect_title(&private, "private");
    drop((server, other_server));
}
