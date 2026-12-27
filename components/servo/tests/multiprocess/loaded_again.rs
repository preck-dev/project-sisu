// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A page that the history no longer has is loaded again with a plain `GET`, without the first
//! request's headers, and the answer to a form only when the person asks (issue #1313): one
//! that was trimmed, more than 20 entries back, and one that was discarded, each with and
//! without a redirect. The same for a page that was ended because an address of another site
//! cut the tab's ties (issue #871).

use std::cell::RefCell;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use http::{HeaderMap, HeaderValue};
use servo::{
    CreateNewWebViewRequest, LoadStatus, MouseButton, RenderingContext, UrlRequest, WebView,
    WebViewBuilder, WebViewDelegate,
};
use servo_config::opts;
use servo_config::prefs::Preferences;
use url::Url;
use webrender_api::units::DevicePoint;

use crate::common::{
    ServoTest, WebViewDelegateImpl, click_at_point, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};

tests![
    test_a_trimmed_page_is_loaded_again,
    test_a_trimmed_answer_is_loaded_again,
    test_a_discarded_page_is_loaded_again,
    test_a_discarded_answer_is_loaded_again,
    test_a_page_left_for_another_site_is_loaded_again,
];

/// The title of the page that stands where the answer to a form was.
const NOTICE: &str = "Send the form again?";

const BODY: &str = "item=book";

/// The type that a form sends its body as.
const FORM_TYPE: &str = "application/x-www-form-urlencoded";

#[derive(Clone, Debug, PartialEq)]
struct Request {
    method: String,
    path: String,
    body: String,
    content_type: Option<String>,
    /// The header that only the embedder's first request has.
    first: Option<String>,
}

type Requests = Arc<Mutex<Vec<Request>>>;

/// Answers one request and notes it. `/form` has a form that is sent to the address in its
/// query. `/moved` answers with 303 to `/kept`, and `/gone` with 303 to `/unload`. A page at
/// `/unload` has an `unload` listener, so it is discarded as soon as it is left.
fn answer(stream: TcpStream, requests: &Requests) {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    if reader.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    let mut words = line.split(' ');
    let method = words.next().unwrap_or_default().to_owned();
    let target = words.next().unwrap_or_default().to_owned();
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    let (mut length, mut content_type, mut first) = (0, None, None);
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).unwrap_or(0) == 0 || header.trim().is_empty() {
            break;
        }
        let Some((name, value)) = header.split_once(':') else {
            continue;
        };
        match name.to_ascii_lowercase().as_str() {
            "content-length" => length = value.trim().parse().unwrap_or(0),
            "content-type" => content_type = Some(value.trim().to_owned()),
            "x-first" => first = Some(value.trim().to_owned()),
            _ => {},
        }
    }
    let mut body = vec![0; length];
    if reader.read_exact(&mut body).is_err() {
        return;
    }
    requests.lock().unwrap().push(Request {
        method,
        path: path.to_owned(),
        body: String::from_utf8_lossy(&body).into_owned(),
        content_type,
        first,
    });

    let redirect = match path {
        "/moved" => Some("/kept"),
        "/gone" => Some("/unload"),
        _ => None,
    };
    let page = match path {
        "/form" => format!(
            "<!DOCTYPE html><title>form</title><form method=post action='/{query}'>\
             <input name=item value=book></form>"
        ),
        "/unload" => {
            "<!DOCTYPE html><title>unload</title><script>onunload = () => {}</script>".to_owned()
        },
        _ if redirect.is_some() => String::new(),
        _ => format!("<!DOCTYPE html><title>{}</title>", &path[1..]),
    };
    let (status, location) = match redirect {
        Some(to) => ("303 See Other", format!("Location: {to}\r\n")),
        None => ("200 OK", String::new()),
    };
    let _ = write!(
        reader.get_mut(),
        "HTTP/1.1 {status}\r\n{location}Content-Type: text/html\r\nCache-Control: no-store\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{page}",
        page.len()
    );
}

fn server() -> (Url, Requests) {
    let requests = Requests::default();
    let noted = requests.clone();
    let listener = TcpListener::bind("127.0.0.1:0").expect("A port for the server");
    let address = listener.local_addr().expect("The address of the server");
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let noted = noted.clone();
            std::thread::spawn(move || answer(stream, &noted));
        }
    });
    let url = Url::parse(&format!("http://{address}")).expect("A valid address");
    (url, requests)
}

/// With the history length that the browser has, 20.
fn servo_test() -> ServoTest {
    ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    })
}

fn spin_a_while(servo_test: &ServoTest) {
    let start = Instant::now();
    servo_test.spin(move || start.elapsed() < Duration::from_secs(2));
}

/// Waits until the page with this title is the tab's page and has loaded. The title and the
/// status are not enough: a script tells the title straight away, and until the tab shows that
/// page the status is still the old page's `Complete`. A test that goes back then goes back
/// from the old page (issue #1619). So the address is looked at too, except for the notice,
/// which stands at the address of the answer it replaces.
fn wait_for_page(servo_test: &ServoTest, webview: &WebView, title: &str) {
    let start = Instant::now();
    let there = || {
        webview.page_title().as_deref() == Some(title) &&
            webview.load_status() == LoadStatus::Complete &&
            (title == NOTICE || webview.url().is_some_and(|url| url.path()[1..] == *title))
    };
    servo_test.spin(|| !there() && start.elapsed() < Duration::from_secs(30));
    assert!(there(), "gave up waiting for {title}");
}

fn requests_for(requests: &Requests, path: &str) -> Vec<Request> {
    requests
        .lock()
        .unwrap()
        .iter()
        .filter(|request| request.path == path)
        .cloned()
        .collect()
}

/// Waits for the server to be asked for the page a second time. After Back the old page can
/// be shown until the new one arrives, so `wait_for_page` can end on the old page, before the
/// request for the new one is there (issue #1619).
fn wait_for_second_request(servo_test: &ServoTest, requests: &Requests, path: &str) {
    let start = Instant::now();
    let there = || requests_for(requests, path).len() >= 2;
    servo_test.spin(|| !there() && start.elapsed() < Duration::from_secs(30));
    assert!(there(), "gave up waiting for the second request for {path}");
}

/// How the page under test leaves the memory.
#[derive(Clone, Copy, PartialEq)]
enum Gone {
    /// More than 20 entries are put after it.
    Trimmed,
    /// Its `unload` listener has it discarded when it is left.
    Discarded,
    /// The tab has opened another, and the person asks for an address of another site.
    Tied,
}

/// Leave the page that is shown, and go back to it.
fn leave_and_go_back(servo_test: &ServoTest, webview: &WebView, url: &Url, gone: Gone) {
    let away = match gone {
        Gone::Trimmed => 21,
        Gone::Discarded | Gone::Tied => 1,
    };
    let mut url = url.clone();
    if gone == Gone::Tied {
        // The same server under its other name is another site.
        url.set_host(Some("localhost")).expect("A host");
    }
    for number in 1..=away {
        let title = format!("away{number}");
        webview.load(url.join(&title).expect("An address"));
        wait_for_page(servo_test, webview, &title);
    }
    webview.go_back(away);
}

fn open(servo_test: &ServoTest, url: Url) -> (WebView, Rc<WebViewDelegateImpl>) {
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url)
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(servo_test, &webview, &delegate);
    (webview, delegate)
}

/// The tabs that a page opened.
#[derive(Default)]
struct Opened(RefCell<Vec<WebView>>);

/// Lets a page open a tab, which ties the two.
struct Opens {
    opened: Rc<Opened>,
    rendering_context: Rc<dyn RenderingContext>,
}

impl WebViewDelegate for Opens {
    fn notify_new_frame_ready(&self, webview: WebView) {
        webview.paint();
    }

    fn request_create_new(&self, _parent: WebView, request: CreateNewWebViewRequest) {
        let webview = request.builder(self.rendering_context.clone()).build();
        self.opened.0.borrow_mut().push(webview);
    }
}

/// A tab that can open others.
fn open_with_tabs(servo_test: &ServoTest, url: Url) -> (WebView, Rc<Opened>) {
    let opened = Rc::new(Opened::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(Opens {
            opened: opened.clone(),
            rendering_context: servo_test.rendering_context.clone(),
        }))
        .url(url)
        .build();
    (webview, opened)
}

/// The embedder asks for a page with a header of its own.
fn a_page_is_loaded_again(gone: Gone) {
    let servo_test = servo_test();
    // The address asked for, and the page that comes of it.
    let cases = match gone {
        Gone::Trimmed | Gone::Tied => [("kept", "kept"), ("moved", "kept")],
        Gone::Discarded => [("unload", "unload"), ("gone", "unload")],
    };
    for (asked, page) in cases {
        let (url, requests) = server();
        let start = url.join("start").expect("An address");
        let (webview, opened) = match gone {
            Gone::Tied => open_with_tabs(&servo_test, start),
            _ => (open(&servo_test, start).0, Rc::default()),
        };
        wait_for_page(&servo_test, &webview, "start");
        if gone == Gone::Tied {
            let _ = evaluate_javascript(&servo_test, webview.clone(), "open(''); 1");
            servo_test.spin_for(
                || "the opened tab".to_owned(),
                || opened.0.borrow().is_empty(),
            );
        }
        let mut headers = HeaderMap::new();
        headers.insert("x-first", HeaderValue::from_static("1"));
        let address = url.join(asked).expect("An address");
        webview.load_request(UrlRequest::new(address).headers(headers));
        wait_for_page(&servo_test, &webview, page);
        let path = format!("/{page}");
        assert!(requests_for(&requests, &path).len() == 1, "{asked}: first");

        leave_and_go_back(&servo_test, &webview, &url, gone);
        wait_for_second_request(&servo_test, &requests, &path);
        wait_for_page(&servo_test, &webview, page);
        let got = requests_for(&requests, &path);
        assert!(got.len() == 2, "{asked}: {got:?}");
        let plain = Request {
            method: "GET".into(),
            path,
            body: String::new(),
            content_type: None,
            first: None,
        };
        assert!(got[1] == plain, "{asked}: {:?}", got[1]);
        // The opened tab holds Servo, which must shut down before the program ends.
        opened.0.borrow_mut().clear();
    }
}

/// A form is answered: at once, so that the person is asked, or with a redirect, after which
/// the page is loaded with `GET`.
fn an_answer_is_loaded_again(gone: Gone) {
    let servo_test = servo_test();
    let (answer, moved) = match gone {
        Gone::Trimmed | Gone::Tied => (("kept", "kept"), ("moved", "kept")),
        Gone::Discarded => (("unload", "unload"), ("gone", "unload")),
    };
    for ((action, page), redirected) in [(answer, false), (moved, true)] {
        let (url, requests) = server();
        let form = url.join(&format!("form?{action}")).expect("An address");
        let (webview, _delegate) = open(&servo_test, form);
        wait_for_page(&servo_test, &webview, "form");
        let _ = evaluate_javascript(&servo_test, webview.clone(), "document.forms[0].submit()");
        wait_for_page(&servo_test, &webview, page);
        leave_and_go_back(&servo_test, &webview, &url, gone);

        let path = format!("/{page}");
        if redirected {
            wait_for_second_request(&servo_test, &requests, &path);
            wait_for_page(&servo_test, &webview, page);
            let got = requests_for(&requests, &path);
            assert!(got.len() == 2, "{action}: {got:?}");
            let plain = Request {
                method: "GET".into(),
                path,
                body: String::new(),
                content_type: None,
                first: None,
            };
            assert!(got[1] == plain, "{action}: {:?}", got[1]);
            assert!(requests_for(&requests, &format!("/{action}")).len() == 1);
        } else {
            wait_for_page(&servo_test, &webview, NOTICE);
            spin_a_while(&servo_test);
            let got = requests_for(&requests, &path);
            assert!(got.len() == 1, "{action}: sent without asking: {got:?}");

            click_at_point(&webview, DevicePoint::new(100., 56.), MouseButton::Primary);
            wait_for_page(&servo_test, &webview, page);
            let got = requests_for(&requests, &path);
            let posted = Request {
                method: "POST".into(),
                path,
                body: BODY.into(),
                content_type: Some(FORM_TYPE.into()),
                first: None,
            };
            assert!(got == [posted.clone(), posted], "{action}: {got:?}");
        }
    }
}

fn test_a_trimmed_page_is_loaded_again() {
    a_page_is_loaded_again(Gone::Trimmed);
}

fn test_a_trimmed_answer_is_loaded_again() {
    an_answer_is_loaded_again(Gone::Trimmed);
}

fn test_a_discarded_page_is_loaded_again() {
    a_page_is_loaded_again(Gone::Discarded);
}

fn test_a_discarded_answer_is_loaded_again() {
    an_answer_is_loaded_again(Gone::Discarded);
}

fn test_a_page_left_for_another_site_is_loaded_again() {
    a_page_is_loaded_again(Gone::Tied);
}
