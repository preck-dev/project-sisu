// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A redirect to another site starts the page in another process (issue #941). The two sites are
//! one server, by its two names: `localhost` and `127.0.0.1`.

use std::cell::RefCell;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use servo::{CreateNewWebViewRequest, RenderingContext, WebView, WebViewBuilder, WebViewDelegate};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{CONTENT_PROCESS_LIST_VARIABLE, content_processes, spin_for_at_most, wait_for_title};

tests![
    test_a_redirect_to_another_site_moves_the_page_to_another_process,
    test_a_redirected_post_of_307_or_308_keeps_its_body_in_the_other_process,
    test_a_redirected_post_of_302_or_303_loses_its_body_in_the_other_process,
    test_a_post_that_became_a_get_within_the_site_stays_one_at_the_other_site,
    test_a_redirect_to_another_site_and_back_is_followed,
    test_a_page_that_was_redirected_to_another_site_is_in_the_history,
    test_a_redirect_while_history_loads_a_page_again_is_followed,
    test_a_window_that_a_page_opens_is_redirected_to_another_site,
    test_a_frame_is_redirected_to_another_site,
    test_a_form_that_posts_into_a_frame_is_redirected_to_another_site,
    test_a_frames_history_load_is_redirected_while_an_older_load_waits,
    test_a_resize_before_the_redirect_reaches_the_page_in_the_other_process,
    test_a_typed_address_that_is_redirected_leaves_the_old_pages_event_loop,
];

/// What the server remembers.
#[derive(Default)]
struct ServerState {
    /// The visits of `/once`.
    once: AtomicUsize,
    /// The requests for `/held`, which is answered when `released` is set.
    held: AtomicUsize,
    released: AtomicBool,
    /// The visits of `/twice`.
    twice: AtomicUsize,
    /// `/go` is answered when this is set.
    go: AtomicBool,
}

/// What the server answers to `target`, a path with its query: a status, the other header lines
/// and the body. `port` is its own.
fn answer(
    method: &str,
    target: &str,
    body: &str,
    port: u16,
    state: &ServerState,
) -> (u16, String, String) {
    let redirect = |status, to: &str| (status, format!("Location: {to}\r\n"), String::new());
    let other = format!("http://127.0.0.1:{port}");
    let page = |body: String| {
        (
            200,
            "Content-Type: text/html\r\n".to_owned(),
            format!("<!DOCTYPE html>{body}"),
        )
    };
    let path = target.split('?').next().unwrap_or_default();
    match path.split('/').collect::<Vec<_>>().as_slice() {
        ["", "r", status] => redirect(status.parse().unwrap_or(302), &format!("{other}/land")),
        // Within the site first, then to the other one.
        ["", "r2"] => redirect(302, &format!("http://localhost:{port}/r/307")),
        // To the other site and from there back.
        ["", "there-and-back"] => redirect(307, &format!("{other}/back")),
        ["", "back"] => redirect(307, &format!("http://localhost:{port}/land")),
        ["", "once"] => {
            if state.once.fetch_add(1, Ordering::SeqCst) == 0 {
                page("<title>once</title>".to_owned())
            } else {
                redirect(302, &format!("{other}/land"))
            }
        },
        ["", "held"] => {
            state.held.fetch_add(1, Ordering::SeqCst);
            while !state.released.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(10));
            }
            redirect(302, &format!("{other}/land"))
        },
        // Held back like `/held`, and then to a third site, on `third`.
        ["", "held-third", third] => {
            state.held.fetch_add(1, Ordering::SeqCst);
            while !state.released.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(10));
            }
            redirect(302, &format!("http://127.0.0.2:{third}/land"))
        },
        // A page that holds a frame of the other site, and can keep its own script busy until
        // the server is told to answer.
        ["", "busy"] => page(format!(
            "<title>busy</title><iframe src='{other}/twice'></iframe><script>\
             onmessage = (event) => document.title = event.data;\
             function block() {{ const request = new XMLHttpRequest();\
             request.open('GET', '/held-back', false); request.send(); }}</script>"
        )),
        ["", "held-back"] => {
            state.held.fetch_add(1, Ordering::SeqCst);
            while !state.released.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(10));
            }
            page(String::new())
        },
        // A page that goes on by itself the first time, and is redirected the second.
        ["", "twice"] => {
            if state.twice.fetch_add(1, Ordering::SeqCst) == 0 {
                page(
                    "<script>onload = () => setTimeout(() => location.href = '/asks', 100)\
                     </script>"
                        .to_owned(),
                )
            } else {
                redirect(302, &format!("http://localhost:{port}/land"))
            }
        },
        ["", "asks"] => page(
            "<script>onload = () => { parent.postMessage('asks', '*');\
             fetch('/go').then(() => location.href = '/land?asked'); };</script>"
                .to_owned(),
        ),
        ["", "go"] => {
            while !state.go.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(10));
            }
            page(String::new())
        },
        ["", "land"] => page(format!(
            "<title>landed {method} {body}</title><script>\
             if (parent !== window) parent.postMessage(location.hostname + ' ' + \
             document.title, '*');</script>"
        )),
        ["", "form", status, to] => page(format!(
            "<title>form</title><form method=post action='/r/{status}' target='{to}'>\
             <input name=a value=1></form><iframe name=frame></iframe><script>\
             onmessage = (event) => document.title = event.data;</script>"
        )),
        ["", "post", action @ ..] => page(format!(
            "<title>post</title><form method=post action='/{}'><input name=a value=1></form>",
            action.join("/")
        )),
        ["", "framed", status] => page(format!(
            "<title>framed</title><script>let said; onmessage = (event) => said = event.data;\
             </script><iframe src='/r/{status}' onload=\"setTimeout(() => \
             document.title = 'loaded ' + said, 100)\"></iframe>"
        )),
        _ => page("<title>start</title><a href='/r/302'>on</a>".to_owned()),
    }
}

fn serve(stream: TcpStream, port: u16, state: &ServerState) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut words = line.split_whitespace();
    let method = words.next().unwrap_or_default().to_owned();
    let target = words.next().unwrap_or_default().to_owned();
    let mut length = 0;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 || header == "\r\n" {
            break;
        }
        if let Some((name, value)) = header.split_once(':') &&
            name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    let body = String::from_utf8_lossy(&body).into_owned();
    let (status, headers, answer) = answer(&method, &target, &body, port, state);
    write!(
        reader.get_mut(),
        "HTTP/1.1 {status} x\r\n{headers}Cache-Control: no-store\r\nConnection: close\r\n\
         Content-Length: {}\r\n\r\n{answer}",
        answer.len()
    )
}

/// Serve `address` on a port of its own, which is returned.
fn listen(address: &str, state: &Arc<ServerState>) -> u16 {
    let listener = TcpListener::bind((address, 0)).expect("a port");
    let port = listener.local_addr().expect("an address").port();
    let state = state.clone();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let state = state.clone();
            thread::spawn(move || {
                let _ = serve(stream, port, &state);
            });
        }
    });
    port
}

/// A browser with several processes, and the server.
struct RedirectTest {
    servo_test: ServoTest,
    port: u16,
    server: Arc<ServerState>,
}

impl RedirectTest {
    fn new(history_length: Option<i64>) -> Self {
        let server = Arc::new(ServerState::default());
        let port = listen("127.0.0.1", &server);
        let servo_test = ServoTest::new_with_builder(|builder| {
            let mut opts = opts::Opts::default();
            opts.multiprocess = true;
            let mut preferences = servo::Preferences::default();
            preferences.network_proxy_mode = "none".into();
            if let Some(length) = history_length {
                preferences.session_history_max_length = length;
            }
            builder.opts(opts).preferences(preferences)
        });
        Self {
            servo_test,
            port,
            server,
        }
    }

    fn url(&self, path: &str) -> Url {
        Url::parse(&format!("http://localhost:{}{path}", self.port)).expect("an address")
    }

    fn open(&self, path: &str) -> WebView {
        WebViewBuilder::new(
            self.servo_test.servo(),
            self.servo_test.rendering_context.clone(),
        )
        .url(self.url(path))
        .build()
    }

    fn assert_title(&self, webview: &WebView, title: &str) {
        assert!(
            wait_for_title(&self.servo_test, webview, title),
            "expected {title:?}, at {:?} with title {:?}",
            webview.url(),
            evaluate_javascript(&self.servo_test, webview.clone(), "document.title")
        );
    }

    fn run(&self, webview: &WebView, script: &str) {
        evaluate_javascript(
            &self.servo_test,
            webview.clone(),
            format!("{script}; 'run'"),
        )
        .expect("the script runs");
    }

    /// Fill in nothing and send the form of the page.
    fn submit(&self, webview: &WebView) {
        self.run(webview, "document.forms[0].submit()");
    }

    fn assert_at_the_other_site(&self, webview: &WebView) {
        let host = webview
            .url()
            .and_then(|url| url.host_str().map(str::to_owned));
        assert_eq!(host.as_deref(), Some("127.0.0.1"));
    }
}

/// How many content processes have been started.
fn processes() -> usize {
    let list = PathBuf::from(
        std::env::var(CONTENT_PROCESS_LIST_VARIABLE)
            .expect("The test program should have been started with a list of processes"),
    );
    content_processes(&list).len()
}

fn test_a_redirect_to_another_site_moves_the_page_to_another_process() {
    let test = RedirectTest::new(None);
    let webview = test.open("/r/302");
    test.assert_title(&webview, "landed GET");
    test.assert_at_the_other_site(&webview);
    // The first site's process, which was given the page, and the other site's, which has it.
    assert_eq!(processes(), 2);
}

fn test_a_redirected_post_of_307_or_308_keeps_its_body_in_the_other_process() {
    let test = RedirectTest::new(None);
    for status in [307, 308] {
        let webview = test.open(&format!("/post/r/{status}"));
        test.assert_title(&webview, "post");
        test.submit(&webview);
        test.assert_title(&webview, "landed POST a=1");
        test.assert_at_the_other_site(&webview);
    }
}

fn test_a_redirected_post_of_302_or_303_loses_its_body_in_the_other_process() {
    let test = RedirectTest::new(None);
    for status in [302, 303] {
        let webview = test.open(&format!("/post/r/{status}"));
        test.assert_title(&webview, "post");
        test.submit(&webview);
        test.assert_title(&webview, "landed GET");
    }
}

fn test_a_post_that_became_a_get_within_the_site_stays_one_at_the_other_site() {
    let test = RedirectTest::new(None);
    let webview = test.open("/post/r2");
    test.assert_title(&webview, "post");
    test.submit(&webview);
    test.assert_title(&webview, "landed GET");
    test.assert_at_the_other_site(&webview);
}

fn test_a_redirect_to_another_site_and_back_is_followed() {
    let test = RedirectTest::new(None);
    let webview = test.open("/post/there-and-back");
    test.assert_title(&webview, "post");
    test.submit(&webview);
    test.assert_title(&webview, "landed POST a=1");
    assert_eq!(
        webview
            .url()
            .and_then(|url| url.host_str().map(str::to_owned)),
        Some("localhost".to_owned())
    );
}

fn test_a_page_that_was_redirected_to_another_site_is_in_the_history() {
    let test = RedirectTest::new(None);
    let webview = test.open("/start");
    test.assert_title(&webview, "start");
    test.run(&webview, "document.querySelector('a').click()");
    test.assert_title(&webview, "landed GET");
    test.assert_at_the_other_site(&webview);
    webview.go_back(1);
    test.assert_title(&webview, "start");
    webview.go_forward(1);
    test.assert_title(&webview, "landed GET");
    test.assert_at_the_other_site(&webview);
    assert_eq!(
        evaluate_javascript(&test.servo_test, webview.clone(), "history.length"),
        Ok(servo::JSValue::Number(2.0))
    );
}

fn test_a_redirect_while_history_loads_a_page_again_is_followed() {
    // No page that was left is kept, so going back loads it again.
    let test = RedirectTest::new(Some(0));
    let webview = test.open("/once");
    test.assert_title(&webview, "once");
    webview.load(test.url("/start"));
    test.assert_title(&webview, "start");
    webview.go_back(1);
    test.assert_title(&webview, "landed GET");
    test.assert_at_the_other_site(&webview);
    // The new page took the old one's place in the history, and did not add to it.
    webview.go_forward(1);
    test.assert_title(&webview, "start");
}

/// Keeps the window that a page asks for.
struct Popup {
    rendering_context: Rc<dyn RenderingContext>,
    opened: RefCell<Option<WebView>>,
}

impl WebViewDelegate for Popup {
    fn request_create_new(&self, parent_webview: WebView, request: CreateNewWebViewRequest) {
        let webview = request
            .builder(self.rendering_context.clone())
            .delegate(parent_webview.delegate())
            .build();
        self.opened.borrow_mut().replace(webview);
    }
}

fn test_a_window_that_a_page_opens_is_redirected_to_another_site() {
    let test = RedirectTest::new(None);
    let delegate = Rc::new(Popup {
        rendering_context: test.servo_test.rendering_context.clone(),
        opened: None.into(),
    });
    let opener = WebViewBuilder::new(
        test.servo_test.servo(),
        test.servo_test.rendering_context.clone(),
    )
    .delegate(delegate.clone())
    .url(test.url("/start"))
    .build();
    test.assert_title(&opener, "start");
    test.run(&opener, "window.open('/r/302')");
    let waiting = delegate.clone();
    test.servo_test
        .spin(move || waiting.opened.borrow().is_none());
    let popup = delegate.opened.borrow().clone().expect("a window");
    // Its first page is `about:blank`, so the title is waited for and not the end of a load.
    test.assert_title(&popup, "landed GET");
    test.assert_at_the_other_site(&popup);
    assert_eq!(processes(), 2);
}

/// The title of the page that holds the frame comes to be `title`.
fn assert_frame_says(test: &RedirectTest, webview: &WebView, title: &str) {
    let start = Instant::now();
    while !wait_for_title(&test.servo_test, webview, title) {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{:?}",
            evaluate_javascript(&test.servo_test, webview.clone(), "document.title")
        );
        spin_for_at_most(&test.servo_test, Duration::from_millis(100), || true);
    }
}

fn test_a_frame_is_redirected_to_another_site() {
    let test = RedirectTest::new(None);
    let webview = test.open("/framed/302");
    // The frame's `load` event, after the page of the other site has spoken.
    assert_frame_says(&test, &webview, "loaded 127.0.0.1 landed GET");
    assert_eq!(processes(), 2);
}

/// The frame has asked for a page and its parent, busy, has not answered when Back loads the
/// frame's older page again. That load is redirected to another site: it is newer than what the
/// frame asked for, and is made (issue #832).
fn test_a_frames_history_load_is_redirected_while_an_older_load_waits() {
    let test = RedirectTest::new(None);
    let webview = test.open("/busy");
    assert_frame_says(&test, &webview, "asks");
    test.run(&webview, "setTimeout(block, 0)");
    let server = test.server.clone();
    test.servo_test
        .spin(move || server.held.load(Ordering::SeqCst) < 1);

    // The frame asks for a page. Nothing tells when the constellation has heard it.
    test.server.go.store(true, Ordering::SeqCst);
    spin_for_at_most(&test.servo_test, Duration::from_millis(500), || true);
    webview.go_back(1);
    let server = test.server.clone();
    test.servo_test
        .spin(move || server.twice.load(Ordering::SeqCst) < 2);
    // Nor when it has heard of the redirect.
    spin_for_at_most(&test.servo_test, Duration::from_millis(500), || true);

    test.server.released.store(true, Ordering::SeqCst);
    assert_frame_says(&test, &webview, "localhost landed GET");
}

fn test_a_form_that_posts_into_a_frame_is_redirected_to_another_site() {
    let test = RedirectTest::new(None);
    let webview = test.open("/form/307/frame");
    test.assert_title(&webview, "form");
    test.submit(&webview);
    assert_frame_says(&test, &webview, "127.0.0.1 landed POST a=1");
}

/// Resize `webview` while the server holds back its `count`th redirect, and see that the page of
/// the other site has the new size.
fn resize_while_held(test: &RedirectTest, webview: &WebView, count: usize, width: u32) {
    let server = test.server.clone();
    test.servo_test
        .spin(move || server.held.load(Ordering::SeqCst) < count);
    webview.resize(PhysicalSize::new(width, 300));
    // The constellation hears of the resize before the redirect.
    spin_for_at_most(&test.servo_test, Duration::from_millis(500), || true);
    test.server.released.store(true, Ordering::SeqCst);
    test.assert_title(webview, "landed GET");
    assert_eq!(
        evaluate_javascript(&test.servo_test, webview.clone(), "innerWidth"),
        Ok(servo::JSValue::Number(width.into()))
    );
}

fn test_a_resize_before_the_redirect_reaches_the_page_in_the_other_process() {
    let test = RedirectTest::new(None);
    // The first page of a window: there is no browsing context yet.
    let webview = test.open("/held");
    resize_while_held(&test, &webview, 1, 320);

    // A later page: the browsing context has the size.
    test.server.released.store(false, Ordering::SeqCst);
    webview.load(test.url("/start"));
    test.assert_title(&webview, "start");
    test.run(&webview, "location.href = '/held'");
    resize_while_held(&test, &webview, 2, 340);
}

/// The person's address cuts the tab's ties (issue #871), and so it does when a redirect moves
/// the page to another process: the page is not made in an event loop of the old page's group.
fn test_a_typed_address_that_is_redirected_leaves_the_old_pages_event_loop() {
    let test = RedirectTest::new(None);
    let third = listen("127.0.0.2", &test.server);
    let delegate = Rc::new(Popup {
        rendering_context: test.servo_test.rendering_context.clone(),
        opened: None.into(),
    });
    let webview = WebViewBuilder::new(
        test.servo_test.servo(),
        test.servo_test.rendering_context.clone(),
    )
    .delegate(delegate.clone())
    .url(test.url("/start"))
    .build();
    test.assert_title(&webview, "start");
    let before = processes();

    // An address of another site, which the server holds back before it redirects.
    let mut typed = test.url(&format!("/held-third/{third}"));
    typed.set_host(Some("127.0.0.1")).expect("an address");
    webview.load(typed);
    let server = test.server.clone();
    test.servo_test
        .spin(move || server.held.load(Ordering::SeqCst) < 1);

    // Meanwhile the old page opens a window of the site that the redirect leads to.
    test.run(
        &webview,
        &format!("window.open('http://127.0.0.2:{third}/land')"),
    );
    let waiting = delegate.clone();
    test.servo_test
        .spin(move || waiting.opened.borrow().is_none());
    let popup = delegate.opened.borrow().clone().expect("a window");
    test.assert_title(&popup, "landed GET");

    test.server.released.store(true, Ordering::SeqCst);
    test.assert_title(&webview, "landed GET");
    for page in [&webview, &popup] {
        assert_eq!(
            evaluate_javascript(&test.servo_test, page.clone(), "window.opener === null"),
            Ok(servo::JSValue::Boolean(true))
        );
    }
    // The typed address's process, the window's, and one more for the page after the redirect.
    assert_eq!(processes(), before + 3);
}
