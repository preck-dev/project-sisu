// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A form is not sent again by itself, with the pages in content processes, which is how the
//! browser runs (issue #926). `form_resubmission.rs` has the rest, in one process.

use std::cell::{Cell, RefCell};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use servo::{
    CreateNewWebViewRequest, JSValue, LoadStatus, MouseButton, WebView, WebViewBuilder,
    WebViewDelegate, WebViewId,
};
use servo_config::opts;
use servo_config::prefs::Preferences;
use url::Url;
use webrender_api::units::DevicePoint;

use crate::common::{
    ServoTest, WebViewDelegateImpl, click_at_point, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};
use crate::{
    CONTENT_PROCESS_LIST_VARIABLE, FIRST_PAGE_LIMIT, content_processes, first_page_seen, kill,
    page_limit, spin_for_at_most, wait_for_title,
};

tests![
    test_a_form_is_sent_again_only_with_the_button,
    test_the_notice_gets_a_process_of_its_own_after_a_crash,
];

/// The title of the page that stands where the answer to a form was.
const NOTICE: &str = "Send the form again?";

const BODY: &str = "item=book";

/// The method, the path and the body of every request, in order.
type Requests = Arc<Mutex<Vec<(String, String, String)>>>;

/// Answers one request and notes it. `/form` has a form that is sent to the address in its
/// query, and `/redirect` answers with 303 to `/page`.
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
    let mut length = 0;
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).unwrap();
        if header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') &&
            name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap();
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    requests.lock().unwrap().push((
        method,
        path.to_owned(),
        String::from_utf8_lossy(&body).into_owned(),
    ));

    let page = match path {
        "/form" => format!(
            "<!DOCTYPE html><title>form</title><form method=post action='/{query}'>\
             <input name=item value=book></form>"
        ),
        "/redirect" => String::new(),
        _ => format!("<!DOCTYPE html><title>{}</title>", &path[1..]),
    };
    let (status, location) = match path {
        "/redirect" => ("303 See Other", "Location: /page\r\n"),
        _ => ("200 OK", ""),
    };
    let _ = write!(
        reader.get_mut(),
        "HTTP/1.1 {status}\r\n{location}Content-Type: text/html\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{page}",
        page.len()
    );
}

/// A server on the loopback address that answers as [`answer`] does.
fn serve() -> (Url, Requests) {
    let requests = Requests::default();
    let noted = requests.clone();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let noted = noted.clone();
            std::thread::spawn(move || answer(stream, &noted));
        }
    });
    (url, requests)
}

/// Servo with content processes, and with no page of the history kept, so that going back
/// loads it again.
fn servo_that_loads_again_on_back(hard_fail: bool) -> ServoTest {
    ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        opts.hard_fail = hard_fail;
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.session_history_max_length = 0;
        builder.opts(opts).preferences(preferences)
    })
}

fn spin_for(servo_test: &ServoTest, what: &str, done: impl Fn() -> bool) {
    let limit = page_limit(Duration::from_secs(10));
    let start = Instant::now();
    servo_test.spin(move || {
        assert!(start.elapsed() < limit, "gave up waiting for {what}");
        !done()
    });
}

fn spin_a_while(servo_test: &ServoTest) {
    let start = Instant::now();
    servo_test.spin(move || start.elapsed() < Duration::from_secs(2));
}

/// Waits until the page with this title is the tab's page and has loaded. The title and the
/// status are not enough: until the tab shows the new page, the status is still the old page's
/// `Complete` (issue #1619). So the address is looked at too: it has the title as its path, and
/// the notice stands at the address of the answer it replaces.
fn wait_for_page(servo_test: &ServoTest, webview: &WebView, title: &str) {
    spin_for(servo_test, title, || {
        webview.page_title().as_deref() == Some(title) &&
            webview.load_status() == LoadStatus::Complete &&
            webview.url().is_some_and(|url| {
                let path = &url.path()[1..];
                match title {
                    NOTICE => path == "answer",
                    _ => path == title,
                }
            })
    });
    first_page_seen();
}

/// Waits for the answer to the button of the notice, after `delegate.load_statuses` was cleared
/// with the notice shown. [`wait_for_page`] alone is not enough: the answer has the notice's
/// address, and its title may arrive while the status is still the notice's `Complete`.
fn wait_for_the_buttons_answer(
    servo_test: &ServoTest,
    webview: &WebView,
    delegate: &WebViewDelegateImpl,
) {
    spin_for(servo_test, "the start of the answer", || {
        delegate
            .load_statuses
            .borrow()
            .contains(&LoadStatus::Started)
    });
    wait_for_page(servo_test, webview, "answer");
}

/// The methods and bodies of the requests for `path`.
fn requests_for(requests: &Requests, path: &str) -> Vec<(String, String)> {
    requests
        .lock()
        .unwrap()
        .iter()
        .filter(|request| request.1 == path)
        .map(|request| (request.0.clone(), request.2.clone()))
        .collect()
}

/// Issue #926: Back to the answer of a form shows the notice, its button sends the same body,
/// and the page that a 303 led to is loaded again with `GET`.
fn test_a_form_is_sent_again_only_with_the_button() {
    let (url, requests) = serve();
    let servo_test = servo_that_loads_again_on_back(opts::Opts::default().hard_fail);
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url.join("/form?answer").unwrap())
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    let send_and_leave = |answer: &str| {
        wait_for_page(&servo_test, &webview, "form");
        let _ = evaluate_javascript(&servo_test, webview.clone(), "document.forms[0].submit()");
        wait_for_page(&servo_test, &webview, answer);
        webview.load(url.join("/away").unwrap());
        wait_for_page(&servo_test, &webview, "away");
        webview.go_back(1);
    };
    let posted = ("POST".to_owned(), BODY.to_owned());

    send_and_leave("answer");
    wait_for_page(&servo_test, &webview, NOTICE);
    delegate.load_statuses.borrow_mut().clear();
    spin_a_while(&servo_test);
    assert_eq!(requests_for(&requests, "/answer"), [posted.clone()]);

    click_at_point(&webview, DevicePoint::new(100., 56.), MouseButton::Primary);
    wait_for_the_buttons_answer(&servo_test, &webview, &delegate);
    assert_eq!(
        requests_for(&requests, "/answer"),
        [posted.clone(), posted.clone()]
    );

    // The answer's other entries are still that answer's after a reload and the button.
    let run = |script: &str| evaluate_javascript(&servo_test, webview.clone(), script);
    let _ = run("location.hash = 'part'");
    spin_for(&servo_test, "the fragment", || {
        webview
            .url()
            .is_some_and(|url| url.fragment() == Some("part"))
    });
    webview.reload();
    wait_for_page(&servo_test, &webview, NOTICE);
    delegate.load_statuses.borrow_mut().clear();
    // The button does not take a press at once.
    spin_a_while(&servo_test);
    click_at_point(&webview, DevicePoint::new(100., 56.), MouseButton::Primary);
    wait_for_the_buttons_answer(&servo_test, &webview, &delegate);
    let _ = run("window.mark = 'sent'");
    webview.go_back(1);
    spin_for(&servo_test, "the entry before", || webview.can_go_forward());
    spin_a_while(&servo_test);
    assert_eq!(webview.page_title().as_deref(), Some("answer"));
    assert_eq!(run("window.mark"), Ok(JSValue::String("sent".into())));
    assert_eq!(
        requests_for(&requests, "/answer"),
        [posted.clone(), posted.clone(), posted.clone()]
    );

    webview.load(url.join("/form?redirect").unwrap());
    send_and_leave("page");
    wait_for_page(&servo_test, &webview, "page");
    let got = ("GET".to_owned(), String::new());
    assert_eq!(requests_for(&requests, "/page"), [got.clone(), got]);
    assert_eq!(requests_for(&requests, "/redirect"), [posted]);
}

/// Keeps the windows that pages open, and which web views lost their page to a crash. The
/// web view `reload_on_crash` is reloaded on the news of its first crash.
struct Tabs {
    rendering_context: Rc<dyn servo::RenderingContext>,
    opened: RefCell<Vec<WebView>>,
    crashed: RefCell<Vec<WebViewId>>,
    reload_on_crash: Cell<Option<WebViewId>>,
}

impl WebViewDelegate for Tabs {
    fn notify_new_frame_ready(&self, webview: WebView) {
        webview.paint();
    }

    fn request_create_new(&self, parent: WebView, request: CreateNewWebViewRequest) {
        let popup = request
            .builder(self.rendering_context.clone())
            .delegate(parent.delegate())
            .build();
        self.opened.borrow_mut().push(popup);
    }

    fn notify_crashed(&self, webview: WebView, _reason: String, _backtrace: Option<String>) {
        self.crashed.borrow_mut().push(webview.id());
        if self.reload_on_crash.get() == Some(webview.id()) {
            self.reload_on_crash.set(None);
            webview.reload();
        }
    }
}

/// Issue #1720: the process of the notice ends and the notice is loaded again before the
/// page shown for the crash is there. It gets a new content process, not the one of another
/// page of the site.
fn test_the_notice_gets_a_process_of_its_own_after_a_crash() {
    let list = PathBuf::from(
        std::env::var(CONTENT_PROCESS_LIST_VARIABLE)
            .expect("The test program should have been started with a list of content processes"),
    );
    let (url, _) = serve();
    let servo_test = servo_that_loads_again_on_back(false);
    // `nextest` ends a test after 20 seconds, without its message.
    servo_test.set_deadline(FIRST_PAGE_LIMIT + Duration::from_secs(4));
    let tabs = Rc::new(Tabs {
        rendering_context: servo_test.rendering_context.clone(),
        opened: RefCell::default(),
        crashed: RefCell::default(),
        reload_on_crash: Cell::default(),
    });
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(tabs.clone())
        .url(url.join("/form?answer").unwrap())
        .build();
    wait_for_page(&servo_test, &webview, "form");

    // A second page of the site, in the group of the tab and in the process of its page.
    let _ = evaluate_javascript(&servo_test, webview.clone(), "window.open('/other'); 0");
    spin_for(&servo_test, "the window", || {
        !tabs.opened.borrow().is_empty()
    });
    let other = tabs.opened.borrow()[0].clone();
    wait_for_page(&servo_test, &other, "other");
    let processes = content_processes(&list);
    assert_eq!(processes.len(), 1, "Content processes: {processes:?}");
    let site_process = processes[0];

    let _ = evaluate_javascript(&servo_test, webview.clone(), "document.forms[0].submit()");
    wait_for_page(&servo_test, &webview, "answer");
    webview.load(url.join("/away").unwrap());
    wait_for_page(&servo_test, &webview, "away");
    webview.go_back(1);
    wait_for_page(&servo_test, &webview, NOTICE);

    let notice_process = *content_processes(&list)
        .last()
        .expect("The notice should have a content process");
    assert_ne!(notice_process, site_process);
    tabs.reload_on_crash.set(Some(webview.id()));
    kill(notice_process);
    // A script sent to the process before its loss is known is never answered.
    let crashed = tabs.clone();
    servo_test.spin(move || crashed.crashed.borrow().is_empty());
    assert!(
        wait_for_title(&servo_test, &webview, NOTICE),
        "The notice should be loaded again"
    );
    assert_eq!(
        evaluate_javascript(&servo_test, webview.clone(), "self.origin"),
        Ok(JSValue::String("null".into()))
    );

    // What shares a process is lost with it: the end of the other page's process takes that
    // page and leaves the notice.
    kill(site_process);
    let crashed = tabs.clone();
    let other_id = other.id();
    servo_test.spin(move || !crashed.crashed.borrow().contains(&other_id));
    spin_for_at_most(&servo_test, Duration::from_secs(1), || true);
    let lost = tabs.crashed.borrow();
    assert_eq!(
        lost.iter().filter(|id| **id == webview.id()).count(),
        1,
        "The notice was in the process of the other page"
    );
}
