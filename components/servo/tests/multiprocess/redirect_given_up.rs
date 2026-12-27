// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A frame's page that is redirected to another site while the frame has asked for another load,
//! and that load gives no page either (issue #1409). Three sites of one server: the tab's page is
//! at `localhost`, the frame's at `127.0.0.1`, and the redirected one at `127.0.0.2`.

use std::cell::Cell;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use servo::{TraversalId, WebView, WebViewBuilder, WebViewDelegate};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{FIRST_PAGE_LIMIT, comes_true, spin_for_at_most, wait_for_title};

tests![
    test_a_redirect_after_the_frame_has_asked_for_another_load_leaves_nothing_pending,
    test_a_redirect_of_a_frame_that_history_loads_again_ends_the_traversal,
    test_a_load_asked_for_after_the_redirect_of_a_traversal_ends_it,
];

/// How often each name was asked for, and whether it is released.
#[derive(Default)]
struct Names(Mutex<HashMap<String, (usize, bool)>>);

impl Names {
    fn ask(&self, name: &str) -> usize {
        let mut names = self.0.lock().unwrap();
        let entry = names.entry(name.to_owned()).or_default();
        entry.0 += 1;
        entry.0
    }

    fn asked(&self, name: &str) -> bool {
        self.0
            .lock()
            .unwrap()
            .get(name)
            .is_some_and(|name| name.0 > 0)
    }

    fn release(&self, name: &str) {
        self.0.lock().unwrap().entry(name.to_owned()).or_default().1 = true;
    }

    fn wait_for_release(&self, name: &str) {
        while !self.0.lock().unwrap().get(name).is_some_and(|name| name.1) {
            thread::sleep(Duration::from_millis(10));
        }
    }
}

/// The ports of the server: `port` for `localhost` and `127.0.0.1`, `third` for `127.0.0.2`.
#[derive(Clone, Copy)]
struct Ports {
    port: u16,
    third: u16,
}

/// What the server answers to `path`: a status, a header line and the body.
fn answer(path: &str, ports: Ports, names: &Names) -> (u16, String, String) {
    let Ports { port, third } = ports;
    let html = |body: String| {
        (
            200,
            "Content-Type: text/html\r\n".to_owned(),
            format!("<!DOCTYPE html>{body}"),
        )
    };
    let redirect = || {
        names.ask("redirect");
        names.wait_for_release("redirect");
        (
            302,
            format!("Location: http://127.0.0.1:{port}/land\r\n"),
            String::new(),
        )
    };
    // A page of a frame says where it is when it is asked.
    let where_it_is = "onmessage = () => parent.postMessage(location.pathname, '*');";
    // And asks for another load when the test says so.
    let asks_again = |to: &str| {
        format!(
            "fetch('/wait/ask').then(() => {{ location.href = '{to}'; \
             setTimeout(() => fetch('/wait/asked'), 100); }});"
        )
    };
    // One that no page answers, so that the load is dropped.
    let asks_for_nothing = asks_again("/nothing");
    // The test cannot run a script in the tab while it is loading, so the tab's page asks.
    let blocks_when_told = "fetch('/wait/block').then(() => block());";
    // The page of the tab. `block` keeps its event loop from answering until the test says so.
    let tab = |frame: String, script: String| {
        html(format!(
            "<title>loading</title><body onload=\"document.title = 'loaded'\">\
             <iframe src='{frame}'></iframe><img src='/wait/gate'><script>\
             const frame = document.querySelector('iframe'); let said;\
             function block() {{ const request = new XMLHttpRequest(); \
             request.open('GET', '/wait/tab', false); request.send(); }}\
             {script}</script>"
        ))
    };
    match path {
        // The tab's page sends its frame on, and then does not answer.
        "/tab/sends-its-frame" => tab(
            format!("http://127.0.0.1:{port}/asks-for-nothing"),
            format!(
                "onmessage = (event) => {{ said = event.data; if (said === 'ready') {{ \
                 frame.src = 'http://127.0.0.2:{third}/held'; block(); }} }};"
            ),
        ),
        "/asks-for-nothing" => html(format!(
            "<script>{where_it_is} parent.postMessage('ready', '*'); {asks_for_nothing}</script>"
        )),
        "/asks" if names.ask("asks-page") == 1 => html(format!(
            "<script>{where_it_is} {}</script>",
            asks_again("/land")
        )),
        // The same page, when history loads it again.
        "/asks" => html(format!("<script>{where_it_is}</script>")),
        "/nothing" => {
            names.ask("nothing");
            (204, String::new(), String::new())
        },
        // The frame shows a page that history is to load again.
        "/tab/history" => tab(
            format!("http://127.0.0.2:{third}/once"),
            format!("onmessage = (event) => said = event.data; {blocks_when_told}"),
        ),
        // It goes on by itself once it has loaded, so that history keeps it. (The `src` of a
        // frame of another site replaces the entry.)
        "/once" if names.ask("once") == 1 => html(format!(
            "<script>onload = () => setTimeout(() => \
             location.href = 'http://127.0.0.1:{port}/asks', 100);</script>"
        )),
        "/once" | "/held" => redirect(),
        "/land" => html(format!("<title>land</title><script>{where_it_is}</script>")),
        _ => match path.strip_prefix("/wait/") {
            Some(name) => {
                names.ask(name);
                names.wait_for_release(name);
                html(String::new())
            },
            None => (404, String::new(), String::new()),
        },
    }
}

fn serve(stream: TcpStream, ports: Ports, names: &Names) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let path = line
        .split_whitespace()
        .nth(1)
        .unwrap_or_default()
        .to_owned();
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 || header == "\r\n" {
            break;
        }
    }
    let (status, headers, body) = answer(&path, ports, names);
    write!(
        reader.get_mut(),
        "HTTP/1.1 {status} x\r\n{headers}Cache-Control: no-store\r\nConnection: close\r\n\
         Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

fn start_server(names: &Arc<Names>) -> Ports {
    let listeners =
        ["127.0.0.1", "127.0.0.2"].map(|address| TcpListener::bind((address, 0)).expect("a port"));
    let [port, third] =
        [0, 1].map(|index: usize| listeners[index].local_addr().expect("an address").port());
    let ports = Ports { port, third };
    for listener in listeners {
        let names = names.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let names = names.clone();
                thread::spawn(move || {
                    let _ = serve(stream, ports, &names);
                });
            }
        });
    }
    ports
}

#[derive(Default)]
struct Delegate {
    traversal_complete: Cell<bool>,
}

impl WebViewDelegate for Delegate {
    fn notify_new_frame_ready(&self, webview: WebView) {
        webview.paint();
    }

    fn notify_traversal_complete(&self, _webview: WebView, _traversal_id: TraversalId) {
        self.traversal_complete.set(true);
    }
}

struct GivenUpTest {
    servo_test: ServoTest,
    webview: WebView,
    delegate: Rc<Delegate>,
    names: Arc<Names>,
}

impl GivenUpTest {
    fn open(path: &str) -> Self {
        let names: Arc<Names> = Arc::default();
        let ports = start_server(&names);
        let servo_test = ServoTest::new_with_builder(|builder| {
            let mut opts = opts::Opts::default();
            opts.multiprocess = true;
            let mut preferences = servo::Preferences::default();
            preferences.network_proxy_mode = "none".into();
            // No page that was left is kept, so going back loads it again.
            preferences.session_history_max_length = 0;
            builder.opts(opts).preferences(preferences)
        });
        // `nextest` ends a test after 20 seconds, without its message.
        servo_test.set_deadline(FIRST_PAGE_LIMIT + Duration::from_secs(4));
        let delegate = Rc::new(Delegate::default());
        let url = Url::parse(&format!("http://localhost:{}{path}", ports.port)).expect("a URL");
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(url)
            .build();
        Self {
            servo_test,
            webview,
            delegate,
            names,
        }
    }

    fn wait_until_asked(&self, name: &str) {
        self.servo_test.spin_for(
            || format!("a request for {name}"),
            || !self.names.asked(name),
        );
    }

    /// Time for what was sent to reach the constellation, or the page's event loop.
    fn settle(&self) {
        spin_for_at_most(&self.servo_test, Duration::from_millis(500), || true);
    }

    /// A picture of the tab is taken only when no load is on its way in it.
    fn assert_nothing_is_pending(&self) {
        let taken = Rc::new(Cell::new(false));
        self.webview.take_screenshot(None, {
            let taken = taken.clone();
            move |result| taken.set(result.is_ok())
        });
        self.servo_test
            .spin_for(|| "a picture of the tab".to_owned(), || !taken.get());
    }

    fn assert_frame_is_at(&self, path: &str) {
        let script = format!("frames[0].postMessage('where', '*'); said === '{path}'");
        assert!(
            comes_true(&self.servo_test, &self.webview, &script),
            "the frame is not at {path}: {:?}",
            evaluate_javascript(&self.servo_test, self.webview.clone(), "said")
        );
    }

    /// Let the tab's page answer, so that the load that the frame asked for is made and then
    /// dropped. The frame keeps its page, and the page around it gets its `load`.
    fn drop_the_asked_load(&self) {
        self.names.release("tab");
        self.wait_until_asked("nothing");
        self.settle();
        // A picture also waits for the page's `load` event, which the image holds back.
        self.names.release("gate");
        assert!(
            wait_for_title(&self.servo_test, &self.webview, "loaded"),
            "the page around the frame got no `load` event"
        );
        self.assert_nothing_is_pending();
    }
}

fn test_a_redirect_after_the_frame_has_asked_for_another_load_leaves_nothing_pending() {
    let test = GivenUpTest::open("/tab/sends-its-frame");
    test.wait_until_asked("redirect");
    test.wait_until_asked("tab");
    test.names.release("ask");
    test.wait_until_asked("asked");
    test.settle();
    test.names.release("redirect");
    test.settle();
    test.drop_the_asked_load();
    test.assert_frame_is_at("/asks-for-nothing");
}

/// Go back to a page of the frame that history loads again. That load is redirected, and the
/// frame's page asks for another load while the tab's page does not answer. The traversal ends
/// while the tab's page still does not answer: it waits for no page that will not come.
fn give_up_a_traversal(redirect_first: bool) {
    let test = GivenUpTest::open("/tab/history");
    test.names.release("gate");
    assert!(wait_for_title(&test.servo_test, &test.webview, "loaded"));
    // The frame's second page, which the tab's page sends it to.
    test.assert_frame_is_at("/asks");
    test.webview.go_back(1);
    test.wait_until_asked("redirect");
    test.names.release("block");
    test.wait_until_asked("tab");
    if redirect_first {
        // The tab's page is asked for the number of the page that is to follow.
        test.names.release("redirect");
        test.settle();
        test.names.release("ask");
        test.wait_until_asked("asked");
    } else {
        test.names.release("ask");
        test.wait_until_asked("asked");
        test.settle();
        test.names.release("redirect");
    }
    test.servo_test.spin_for(
        || "the end of the traversal".to_owned(),
        || !test.delegate.traversal_complete.get(),
    );
    // The history is back at the entry of the pages that are shown.
    test.settle();
    assert!(
        !test.webview.can_go_forward(),
        "the history is left where the traversal was going"
    );
    // The load that the frame asked for is made.
    test.names.release("tab");
    test.assert_frame_is_at("/land");
    test.assert_nothing_is_pending();
}

fn test_a_redirect_of_a_frame_that_history_loads_again_ends_the_traversal() {
    give_up_a_traversal(false);
}

fn test_a_load_asked_for_after_the_redirect_of_a_traversal_ends_it() {
    give_up_a_traversal(true);
}
