// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A `blob:` page has the policies that its maker had when the address was made (issue #1645).

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use http::header::{CONTENT_SECURITY_POLICY, CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_ssl_server};
use servo::{JSValue, WebView, WebViewBuilder};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};
use crate::{comes_true, spin_for_at_most};

tests![
    test_blob_policy_in_one_process,
    test_blob_policy_in_several_processes,
];

/// Answers one connection and notes what came: `https` for a TLS handshake, which this server
/// cannot go on with, else the path.
///
/// `/csp` upgrades its requests and allows no `eval`; `/plain` says nothing.
fn answer(mut stream: TcpStream, log: &Mutex<Vec<String>>) {
    let mut request = Vec::new();
    let mut buffer = [0; 1024];
    while !request.windows(4).any(|end| end == b"\r\n\r\n") {
        let Ok(read @ 1..) = stream.read(&mut buffer) else {
            return;
        };
        request.extend_from_slice(&buffer[..read]);
        // The first byte of a TLS handshake.
        if request[0] == 0x16 {
            log.lock().expect("not poisoned").push("https".to_owned());
            return;
        }
    }
    let request = String::from_utf8_lossy(&request);
    let path = request.split(' ').nth(1).unwrap_or_default();
    log.lock().expect("not poisoned").push(path.to_owned());

    let header = if path == "/csp" {
        "Content-Security-Policy: upgrade-insecure-requests; script-src 'unsafe-inline'\r\n"
    } else {
        ""
    };
    let body = "<!DOCTYPE html><link rel=icon href='data:,'>";
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
         Connection: close\r\n{header}\r\n{body}",
        body.len()
    );
}

/// A server for one case, so that nothing late from another case is noted.
fn serve() -> (u16, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("0.0.0.0:0").expect("a port");
    let port = listener.local_addr().expect("an address").port();
    let log = Arc::new(Mutex::new(Vec::new()));
    let server_log = log.clone();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let log = server_log.clone();
            thread::spawn(move || answer(stream, &log));
        }
    });
    (port, log)
}

/// A TLS server, as an upgraded page needs one for its frame. `/around` upgrades its requests;
/// its frame says nothing.
fn answer_secure(
    request: HyperRequest<Incoming>,
    response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>,
) {
    let headers = response.headers_mut();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
    let mut body = "<!DOCTYPE html><link rel=icon href='data:,'>".to_owned();
    if request.uri().path() == "/around" {
        headers.insert(
            CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("upgrade-insecure-requests"),
        );
        body.push_str("<iframe src='/plain'></iframe>");
    }
    *response.body_mut() = make_body(body.into_bytes());
}

#[derive(Clone, Copy, Debug)]
enum Case {
    /// The maker's CSP list, for a page in a tab. The tab is opened by the embedder, so nothing
    /// but the address leads from the maker to it.
    Tab,
    /// The same for a page in a frame.
    Frame,
    /// A maker that upgrades only because the page around it does.
    Around,
    /// A maker that keeps the hosts of the page before it, for where the blob's page goes.
    Hosts,
    /// The same hosts, handed on by a `blob:` page to the address that it makes.
    Again,
    /// A maker without a policy.
    Plain,
    /// A policy that the maker gets after it has made the address does not count.
    Later,
}

/// What the `blob:` page found out about `eval`, and the first thing that the server was asked
/// for by it.
fn blob_page(servo_test: &ServoTest, case: Case) -> (&'static str, Option<String>) {
    let (port, log) = serve();
    let path = match case {
        Case::Tab | Case::Frame | Case::Hosts | Case::Again => "/csp",
        Case::Around => "/around",
        Case::Plain | Case::Later => "/plain",
    };
    let build = |url: Url| {
        WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(Rc::new(WebViewDelegateImpl::default()))
            .url(url)
            .build()
    };
    let (secure, secure_url) = make_ssl_server(answer_secure);
    let around = matches!(case, Case::Around);
    let maker: WebView = build(if around {
        let secure_port = secure_url.port().expect("a port");
        Url::parse(&format!("https://localhost:{secure_port}{path}")).expect("an address")
    } else {
        Url::parse(&format!("http://localhost:{port}{path}")).expect("an address")
    });
    let loaded = if around {
        "frames[0] !== undefined && frames[0].location.pathname === '/plain' && \
         frames[0].document.readyState === 'complete' && document.readyState === 'complete'"
    } else {
        "document.readyState === 'complete'"
    };
    assert!(comes_true(servo_test, &maker, loaded), "{case:?}");
    if matches!(case, Case::Hosts | Case::Again) {
        // Another host is not upgraded, and its page keeps the first one among its hosts.
        let gone = evaluate_javascript(
            servo_test,
            maker.clone(),
            format!("location.href = 'http://127.0.0.1:{port}/csp'; true"),
        );
        assert_eq!(gone, Ok(JSValue::Boolean(true)));
        assert!(comes_true(
            servo_test,
            &maker,
            "location.hostname === '127.0.0.1' && document.readyState === 'complete'"
        ));
    }

    let next = if matches!(case, Case::Hosts | Case::Again) {
        format!("<script>location.href = 'http://localhost:{port}/next'</script>")
    } else {
        format!("<img src='http://localhost:{port}/picture'>")
    };
    let page = format!(
        "<!DOCTYPE html><link rel=icon href='data:,'><script>\
         try {{ eval('1'); document.title = 'eval' }} catch {{ document.title = 'no eval' }}\
         </script>{next}"
    );
    let maker = if matches!(case, Case::Again) {
        let made = evaluate_javascript(
            servo_test,
            maker.clone(),
            "URL.createObjectURL(new Blob(['<!DOCTYPE html>'], {type: 'text/html'}))",
        );
        let Ok(JSValue::String(address)) = made else {
            panic!("{case:?}: no first address: {made:?}");
        };
        let tab = build(Url::parse(&address).expect("a blob address"));
        assert!(comes_true(
            servo_test,
            &tab,
            "location.protocol === 'blob:' && document.readyState === 'complete'"
        ));
        tab
    } else {
        maker
    };
    log.lock().expect("not poisoned").clear();
    let window = if around { "frames[0]" } else { "window" };
    let made = evaluate_javascript(
        servo_test,
        maker.clone(),
        format!(
            "{window}.URL.createObjectURL(new {window}.Blob([{page:?}], {{type: 'text/html'}}))"
        ),
    );
    let Ok(JSValue::String(address)) = made else {
        panic!("{case:?}: no address: {made:?}");
    };
    if matches!(case, Case::Later) {
        let added = evaluate_javascript(
            servo_test,
            maker.clone(),
            "const meta = document.createElement('meta'); \
             meta.httpEquiv = 'Content-Security-Policy'; \
             meta.content = 'upgrade-insecure-requests; script-src \\'unsafe-inline\\''; \
             document.head.append(meta); true",
        );
        assert_eq!(added, Ok(JSValue::Boolean(true)));
    }

    let asked = || {
        log.lock()
            .expect("not poisoned")
            .iter()
            .find(|asked| ["https", "/picture", "/next"].contains(&asked.as_str()))
            .cloned()
    };
    let evals = if matches!(case, Case::Frame) {
        let framed = evaluate_javascript(
            servo_test,
            maker.clone(),
            format!(
                "const frame = document.createElement('iframe'); frame.src = {address:?}; \
                 document.body.append(frame); true"
            ),
        );
        assert_eq!(framed, Ok(JSValue::Boolean(true)));
        spin_for_at_most(servo_test, Duration::from_secs(10), || asked().is_none());
        evaluate_javascript(
            servo_test,
            maker.clone(),
            "document.querySelector('iframe').contentDocument.title",
        )
    } else {
        let tab = build(Url::parse(&address).expect("a blob address"));
        spin_for_at_most(servo_test, Duration::from_secs(10), || asked().is_none());
        // A page that has gone on to `/next` has no title to ask for.
        if matches!(case, Case::Hosts | Case::Again) {
            let _ = secure.close();
            return ("gone", asked());
        }
        assert!(comes_true(servo_test, &tab, "document.title !== ''"));
        evaluate_javascript(servo_test, tab, "document.title")
    };
    let evals = match evals {
        Ok(JSValue::String(title)) if title == "eval" => "eval",
        Ok(JSValue::String(title)) if title == "no eval" => "no eval",
        other => panic!("{case:?}: no title: {other:?}"),
    };
    let found = (evals, asked());
    let _ = secure.close();
    found
}

fn blob_policy(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        // The TLS server of the tests has a certificate of its own.
        opts.ignore_certificate_errors = true;
        builder.opts(opts)
    });
    servo_test.set_deadline(Duration::from_secs(120));

    let cases = [
        (Case::Tab, "no eval", "https"),
        (Case::Frame, "no eval", "https"),
        (Case::Around, "eval", "https"),
        (Case::Hosts, "gone", "https"),
        (Case::Again, "gone", "https"),
        (Case::Plain, "eval", "/picture"),
        (Case::Later, "eval", "/picture"),
    ];
    let found: Vec<_> = cases
        .iter()
        .map(|&(case, ..)| (format!("{case:?}"), blob_page(&servo_test, case)))
        .collect();
    let expected: Vec<_> = cases
        .iter()
        .map(|&(case, evals, asked)| (format!("{case:?}"), (evals, Some(asked.to_owned()))))
        .collect();
    assert_eq!(found, expected);
}

fn test_blob_policy_in_one_process() {
    blob_policy(false);
}

fn test_blob_policy_in_several_processes() {
    blob_policy(true);
}
