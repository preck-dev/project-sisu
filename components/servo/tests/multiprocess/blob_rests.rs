// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What was left of a `blob:` page after it got its maker's policies (issue #1769).

use std::cell::RefCell;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use servo::{
    CreateNewWebViewRequest, JSValue, RenderingContext, WebView, WebViewBuilder, WebViewDelegate,
};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{comes_true, spin_for_at_most};

tests![
    test_blob_rests_popup_comes_back_in_one_process,
    test_blob_rests_popup_comes_back_in_several_processes,
    test_blob_rests_sandboxed_frame_self_in_one_process,
    test_blob_rests_sandboxed_frame_self_in_several_processes,
    test_blob_rests_new_tab_keeps_hosts_in_one_process,
    test_blob_rests_new_tab_keeps_hosts_in_several_processes,
];

/// A GIF of one pixel.
const PICTURE: &[u8] = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff\
    !\xf9\x04\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";

/// Answers one connection and notes what came: `https` for a TLS handshake, which this server
/// cannot go on with, else the path.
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

    let (header, kind, body): (&str, &str, &[u8]) = match path {
        "/upgrading" => (
            "Content-Security-Policy: upgrade-insecure-requests\r\n",
            "text/html",
            b"<!DOCTYPE html><link rel=icon href='data:,'>",
        ),
        "/self" => (
            "Content-Security-Policy: img-src 'self'; base-uri 'self'\r\n",
            "text/html",
            b"<!DOCTYPE html><link rel=icon href='data:,'>",
        ),
        "/back" => (
            "",
            "text/html",
            b"<!DOCTYPE html><link rel=icon href='data:,'><script>history.back()</script>",
        ),
        "/picture" => ("", "image/gif", PICTURE),
        _ => (
            "",
            "text/html",
            b"<!DOCTYPE html><link rel=icon href='data:,'>",
        ),
    };
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nConnection: close\r\n{header}\r\n",
        body.len()
    );
    let _ = stream.write_all(body);
}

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

/// Makes the pop-ups that pages ask for.
struct Popups {
    rendering_context: Rc<dyn RenderingContext>,
    opened: RefCell<Vec<WebView>>,
}

impl WebViewDelegate for Popups {
    fn notify_new_frame_ready(&self, webview: WebView) {
        webview.paint();
    }

    fn request_create_new(&self, parent: WebView, request: CreateNewWebViewRequest) {
        let webview = request
            .builder(self.rendering_context.clone())
            .delegate(parent.delegate())
            .build();
        self.opened.borrow_mut().push(webview);
    }
}

/// A tab that the embedder opens on `url`, once its page is loaded.
fn tab(servo_test: &ServoTest, delegate: Rc<Popups>, url: &str) -> WebView {
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate)
        .url(Url::parse(url).expect("an address"))
        .build();
    assert!(comes_true(
        servo_test,
        &webview,
        "document.readyState === 'complete' && location.protocol === 'http:'"
    ));
    webview
}

fn run(servo_test: &ServoTest, webview: &WebView, script: &str) {
    let result = evaluate_javascript(servo_test, webview.clone(), format!("{script}; true"));
    assert_eq!(result, Ok(JSValue::Boolean(true)), "{script}");
}

fn text(servo_test: &ServoTest, webview: &WebView, script: &str) -> String {
    match evaluate_javascript(servo_test, webview.clone(), script) {
        Ok(JSValue::String(text)) => text,
        other => format!("{other:?}"),
    }
}

fn setup(multiprocess: bool) -> (ServoTest, Rc<Popups>) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        builder.opts(opts)
    });
    servo_test.set_deadline(Duration::from_secs(120));
    let delegate = Rc::new(Popups {
        rendering_context: servo_test.rendering_context.clone(),
        opened: RefCell::new(Vec::new()),
    });
    (servo_test, delegate)
}

/// `history.back()` in a pop-up comes back to a `blob:` page that listens for `beforeunload`,
/// which is why it is loaded again, and the page still has its opener.
fn popup_comes_back(multiprocess: bool) {
    let (servo_test, delegate) = setup(multiprocess);
    let (port, _log) = serve();
    let maker = tab(
        &servo_test,
        delegate.clone(),
        &format!("http://localhost:{port}/plain"),
    );
    run(
        &servo_test,
        &maker,
        "window.heard = []; addEventListener('message', event => heard.push(event.data)); \
         window.popup = window.open('/plain')",
    );
    assert!(comes_true(
        &servo_test,
        &maker,
        "popup.location.pathname === '/plain' && popup.document.readyState === 'complete'"
    ));
    let page = "<!DOCTYPE html><link rel=icon href='data:,'><script>\
                addEventListener('beforeunload', () => {}); \
                addEventListener('pageshow', () => opener.postMessage('shown', '*'))</script>";
    run(
        &servo_test,
        &maker,
        &format!(
            "window.address = URL.createObjectURL(new Blob([{page:?}], {{type: 'text/html'}})); \
             popup.location = address"
        ),
    );
    assert!(comes_true(&servo_test, &maker, "heard.length === 1"));
    // The mark is gone with the document: what comes back is loaded again.
    run(
        &servo_test,
        &maker,
        "popup.mark = true; popup.location = '/back'",
    );
    let back = comes_true(
        &servo_test,
        &maker,
        "popup.location.href === address && popup.mark === undefined && \
         popup.document.readyState === 'complete' && popup.opener === window && \
         heard.length >= 2",
    );
    let popup = delegate.opened.borrow()[0].clone();
    assert!(
        back,
        "heard {}; the pop-up shows {}, opener {}",
        text(&servo_test, &maker, "String(heard)"),
        text(&servo_test, &popup, "location.href"),
        text(&servo_test, &popup, "String(window.opener)"),
    );
    // The pop-ups hold the delegate that holds them: Servo would never be shut down.
    delegate.opened.borrow_mut().clear();
}

/// `'self'` in a policy that a sandboxed `blob:` frame takes over is its maker's origin; in a
/// policy of the frame's own it is the frame's opaque origin, which nothing matches.
fn sandboxed_frame_self(multiprocess: bool) {
    let (servo_test, delegate) = setup(multiprocess);
    let (port, _log) = serve();
    let own = format!("http://localhost:{port}");
    let other = format!("http://127.0.0.1:{port}");
    let maker = tab(&servo_test, delegate, &format!("{own}/self"));

    let mut found = Vec::new();
    for meta in [
        "",
        "<meta http-equiv=Content-Security-Policy content=\"img-src 'self'\">",
    ] {
        let image = |name: &str, origin: &str| {
            format!(
                "<img src='{origin}/picture' onload=\"say('{name} loaded')\" \
                 onerror=\"say('{name} blocked')\">"
            )
        };
        let page = format!(
            "<!DOCTYPE html><link rel=icon href='data:,'>{meta}\
             <base href='{own}/base/'>\
             <script>const say = what => parent.postMessage(what, '*'); \
             say(document.baseURI === '{own}/base/' ? 'base taken' : 'base refused')</script>\
             {}{}",
            image("own", &own),
            image("other", &other),
        );
        run(
            &servo_test,
            &maker,
            &format!(
                "window.heard = []; onmessage = event => heard.push(event.data); \
                 var frame = document.createElement('iframe'); \
                 frame.sandbox = 'allow-scripts'; \
                 frame.src = URL.createObjectURL(new Blob([{page:?}], {{type: 'text/html'}})); \
                 document.body.append(frame)"
            ),
        );
        comes_true(&servo_test, &maker, "heard.length === 3");
        found.push(text(&servo_test, &maker, "heard.sort().join()"));
    }
    assert_eq!(
        found,
        [
            "base taken,other blocked,own loaded",
            "base taken,other blocked,own blocked"
        ]
    );
}

/// The host of a page that upgrades its requests, the first page of its tab, is still upgraded
/// after the tab has gone to another host and from there back.
fn new_tab_keeps_hosts(multiprocess: bool) {
    let (servo_test, delegate) = setup(multiprocess);
    let (port, log) = serve();
    let webview = tab(
        &servo_test,
        delegate,
        &format!("http://localhost:{port}/upgrading"),
    );
    run(
        &servo_test,
        &webview,
        &format!("location.href = 'http://127.0.0.1:{port}/upgrading'"),
    );
    assert!(comes_true(
        &servo_test,
        &webview,
        "location.hostname === '127.0.0.1' && document.readyState === 'complete'"
    ));
    log.lock().expect("not poisoned").clear();
    run(
        &servo_test,
        &webview,
        &format!("location.href = 'http://localhost:{port}/next'"),
    );
    let asked = || {
        log.lock()
            .expect("not poisoned")
            .iter()
            .find(|asked| ["https", "/next"].contains(&asked.as_str()))
            .cloned()
    };
    spin_for_at_most(&servo_test, Duration::from_secs(10), || asked().is_none());
    assert_eq!(asked().as_deref(), Some("https"));
}

fn test_blob_rests_popup_comes_back_in_one_process() {
    popup_comes_back(false);
}

fn test_blob_rests_popup_comes_back_in_several_processes() {
    popup_comes_back(true);
}

fn test_blob_rests_sandboxed_frame_self_in_one_process() {
    sandboxed_frame_self(false);
}

fn test_blob_rests_sandboxed_frame_self_in_several_processes() {
    sandboxed_frame_self(true);
}

fn test_blob_rests_new_tab_keeps_hosts_in_one_process() {
    new_tab_keeps_hosts(false);
}

fn test_blob_rests_new_tab_keeps_hosts_in_several_processes() {
    new_tab_keeps_hosts(true);
}
