// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `Referer` of a link, also one opened in a new tab, and `Sec-Fetch-Site` of a navigation that
//! the person made (issue #1348).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use http::StatusCode;
use http::header::{CONTENT_TYPE, HeaderValue, LOCATION, REFERER, REFERRER_POLICY};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{
    CreateNewWebViewRequest, InputEvent, Key, KeyState, KeyboardEvent, LinkLoad, LoadStatus,
    MouseButton, NamedKey, WebView, WebViewBuilder, WebViewDelegate,
};
use servo_config::opts;
use url::Url;
use webrender_api::units::DevicePoint;

use crate::common::{ServoTest, click_at_point, wait_for_webview_scene_to_be_up_to_date};
use crate::{BUSY_MACHINE_LIMIT, first_page_seen, page_limit, spin_for_at_most};

tests![
    test_link_headers_in_one_process,
    test_link_headers_in_several_processes,
];

/// The path of a request, its `Referer` and its `Sec-Fetch-Site`.
type Asked = (String, Option<String>, Option<String>);

/// Keeps the pages that a page opens. As `window` it is an embedder that opens a middle-clicked
/// link itself, as the browser's window does, and gives a page no `WebView`.
struct Opener {
    window: Cell<bool>,
    middle_links: RefCell<Vec<(Url, LinkLoad)>>,
    servo_test: Rc<ServoTest>,
    opened: RefCell<Vec<WebView>>,
}

impl WebViewDelegate for Opener {
    fn request_create_new(&self, _parent: WebView, request: CreateNewWebViewRequest) {
        if self.window.get() {
            return;
        }
        let webview = request
            .builder(self.servo_test.rendering_context.clone())
            .build();
        self.opened.borrow_mut().push(webview);
    }

    fn notify_middle_clicked_link(
        &self,
        _webview: WebView,
        url: Url,
        _document_url: Url,
        link: LinkLoad,
    ) {
        if self.window.get() {
            self.middle_links.borrow_mut().push((url, link));
        }
    }

    /// A screenshot, which the test waits for before a click, is taken only after a paint.
    fn notify_new_frame_ready(&self, webview: WebView) {
        webview.paint();
    }
}

enum Click {
    Left,
    Middle,
    WithControl,
}

/// `/from?<policy>&<rel>&<target>&<host>&<name>` has one link, over all of it, to `/to/<name>`;
/// `/redirect/<name>` leads to `/to/<name>`. If `<name>` starts with `empty-`, the link has an
/// empty `referrerpolicy`.
fn answer(
    log: &Mutex<Vec<Asked>>,
    request: HyperRequest<Incoming>,
    response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>,
) {
    let header = |name: &str| {
        request
            .headers()
            .get(name)
            .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned())
    };
    let path = request.uri().path().to_owned();
    log.lock().expect("not poisoned").push((
        path.clone(),
        header(REFERER.as_str()),
        header("sec-fetch-site"),
    ));

    let mut body = String::from("<!DOCTYPE html>");
    if path == "/from" {
        let parts: Vec<_> = request
            .uri()
            .query()
            .unwrap_or_default()
            .split('&')
            .collect();
        let [policy, rel, target, host, name] = parts[..] else {
            return;
        };
        if !policy.is_empty() {
            response.headers_mut().insert(
                REFERRER_POLICY,
                HeaderValue::from_str(policy).expect("a header value"),
            );
        }
        let origin = match header("host") {
            Some(own) if !host.is_empty() => format!("http://{}", own.replace("localhost", host)),
            _ => String::new(),
        };
        let attribute = if name.starts_with("empty-") {
            "referrerpolicy=''"
        } else {
            ""
        };
        body = format!(
            "{body}<a href='{origin}/to/{name}' rel='{rel}' target='{target}' {attribute} \
             style='position:fixed;inset:0'>link</a>"
        );
    } else if let Some(name) = path.strip_prefix("/redirect/") {
        *response.status_mut() = StatusCode::FOUND;
        response.headers_mut().insert(
            LOCATION,
            HeaderValue::from_str(&format!("/to/{name}")).expect("a header value"),
        );
    }
    response
        .headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
    *response.body_mut() = make_body(body.into_bytes());
}

fn link_headers(multiprocess: bool) {
    let servo_test = Rc::new(ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        builder.opts(opts)
    }));
    // Twenty pages and more: over 60 seconds on a busy Windows machine (issue #1795).
    servo_test.set_deadline(BUSY_MACHINE_LIMIT * 4);

    let log = Arc::new(Mutex::new(Vec::<Asked>::new()));
    let server_log = log.clone();
    let (server, url) = make_server(move |request, response| {
        answer(&server_log, request, response);
    });
    let base: Url = url.as_url().clone();
    let address = |path: &str| base.join(path).expect("an address");

    let delegate = Rc::new(Opener {
        servo_test: servo_test.clone(),
        window: Default::default(),
        middle_links: Default::default(),
        opened: Default::default(),
    });
    let open = |at: Url, private: bool| {
        WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .private(private)
            .url(at)
            .build()
    };
    let loaded = |webview: &WebView, at: &str| {
        spin_for_at_most(&servo_test, page_limit(Duration::from_secs(10)), || {
            webview.url().is_none_or(|url| url.path() != at) ||
                webview.load_status() != LoadStatus::Complete
        });
        first_page_seen();
    };
    // What the server was asked for `/to/<name>`.
    let asked = |name: &str| -> Option<(Option<String>, Option<String>)> {
        let path = format!("/to/{name}");
        let find = || {
            log.lock()
                .expect("not poisoned")
                .iter()
                .find(|asked| asked.0 == path)
                .map(|asked| (asked.1.clone(), asked.2.clone()))
        };
        spin_for_at_most(&servo_test, Duration::from_secs(10), || find().is_none());
        find()
    };
    let press_control = |webview: &WebView, state: KeyState| {
        webview.notify_input_event(InputEvent::Keyboard(KeyboardEvent::from_state_and_key(
            state,
            Key::Named(if cfg!(target_os = "macos") {
                NamedKey::Meta
            } else {
                NamedKey::Control
            }),
        )));
    };

    let mut found = Vec::new();
    let mut expected = Vec::new();
    let mut expect = |name: &'static str, referer: Option<String>, site: &str| {
        expected.push((name, Some((referer, Some(site.to_owned())))));
    };

    // Links. The page's address is the `Referer` of a request to its own origin, the origin's
    // of one to another.
    let origin = address("/").to_string();
    use Click::{Left, Middle, WithControl};
    for (name, policy, rel, target, host, private, click) in [
        ("left", "", "", "", "", false, Left),
        ("middle", "", "", "", "", false, Middle),
        ("control", "", "", "", "", false, WithControl),
        ("blank", "", "", "_blank", "", false, Left),
        ("noreferrer-middle", "", "noreferrer", "", "", false, Middle),
        (
            "noreferrer-control",
            "",
            "noreferrer",
            "",
            "",
            false,
            WithControl,
        ),
        ("policy-left", "no-referrer", "", "", "", false, Left),
        ("policy-middle", "no-referrer", "", "", "", false, Middle),
        (
            "policy-control",
            "no-referrer",
            "",
            "",
            "",
            false,
            WithControl,
        ),
        ("policy-origin", "origin", "", "", "", false, Middle),
        ("elsewhere-middle", "", "", "", "127.0.0.1", false, Middle),
        (
            "elsewhere-control",
            "",
            "",
            "",
            "127.0.0.1",
            false,
            WithControl,
        ),
        ("private-middle", "", "", "", "", true, Middle),
        ("private-control", "", "", "", "", true, WithControl),
        ("private-blank", "", "", "_blank", "", true, Left),
        (
            "private-unsafe",
            "unsafe-url",
            "",
            "",
            "127.0.0.1",
            true,
            Left,
        ),
        ("empty-left", "no-referrer", "", "", "", false, Left),
        (
            "empty-private",
            "unsafe-url",
            "",
            "",
            "127.0.0.1",
            true,
            Left,
        ),
    ] {
        let from = address(&format!("/from?{policy}&{rel}&{target}&{host}&{name}"));
        let webview = open(from.clone(), private);
        loaded(&webview, "/from");
        wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);
        let button = match click {
            Middle => MouseButton::Auxiliary,
            Left | WithControl => MouseButton::Primary,
        };
        let with_control = matches!(click, WithControl);
        if with_control {
            press_control(&webview, KeyState::Down);
        }
        click_at_point(&webview, DevicePoint::new(50., 50.), button);
        if with_control {
            press_control(&webview, KeyState::Up);
        }
        found.push((name, asked(name)));
        delegate.opened.borrow_mut().clear();
    }
    // The browser's window opens a middle-clicked link itself, by what the engine says of it.
    delegate.window.set(true);
    for (name, policy, rel, host, private) in [
        ("window", "", "", "", false),
        ("window-noreferrer", "", "noreferrer", "", false),
        ("window-policy", "no-referrer", "", "", false),
        ("window-origin", "origin", "", "", false),
        ("window-elsewhere", "", "", "127.0.0.1", false),
        ("window-private", "unsafe-url", "", "", true),
    ] {
        let from = address(&format!("/from?{policy}&{rel}&&{host}&{name}"));
        let webview = open(from, private);
        loaded(&webview, "/from");
        wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);
        click_at_point(&webview, DevicePoint::new(50., 50.), MouseButton::Auxiliary);
        spin_for_at_most(&servo_test, Duration::from_secs(10), || {
            delegate.middle_links.borrow().is_empty()
        });
        let (link_url, link) = delegate.middle_links.borrow_mut().pop().expect("a link");
        let tab = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .private(private)
            .opened_by_link(link)
            .url(link_url)
            .build();
        found.push((name, asked(name)));
        drop(tab);
    }
    delegate.window.set(false);

    let page = |name: &str, policy: &str, rest: &str| {
        Some(address(&format!("/from?{policy}&{rest}&{name}")).to_string())
    };
    expect("left", page("left", "", "&&"), "same-origin");
    expect("middle", page("middle", "", "&&"), "same-origin");
    expect("control", page("control", "", "&&"), "same-origin");
    expect("blank", page("blank", "", "&_blank&"), "same-origin");
    expect("noreferrer-middle", None, "same-origin");
    expect("noreferrer-control", None, "same-origin");
    expect("policy-left", None, "same-origin");
    expect("policy-middle", None, "same-origin");
    expect("policy-control", None, "same-origin");
    expect("policy-origin", Some(origin.clone()), "same-origin");
    expect("elsewhere-middle", Some(origin.clone()), "cross-site");
    expect("elsewhere-control", Some(origin.clone()), "cross-site");
    // A private window says nothing more than before.
    expect("private-middle", None, "cross-site");
    expect("private-control", None, "same-origin");
    expect("private-blank", None, "same-origin");
    // In the same tab the page's own policy holds there, as before.
    expect(
        "private-unsafe",
        page("private-unsafe", "unsafe-url", "&&127.0.0.1"),
        "cross-site",
    );
    // An empty `referrerpolicy` leaves it to the page too; a private window then takes only
    // what sends less than the default.
    expect("empty-left", None, "same-origin");
    expect("empty-private", Some(origin.clone()), "cross-site");

    expect("window", page("window", "", "&&"), "same-origin");
    expect("window-noreferrer", None, "same-origin");
    expect("window-policy", None, "same-origin");
    expect("window-origin", Some(origin.clone()), "same-origin");
    expect("window-elsewhere", Some(origin.clone()), "cross-site");
    expect("window-private", None, "cross-site");

    // What the person does with the browser: a tab's first page, then a typed address, a
    // bookmark or a link from another program (all three are `WebView::load`).
    let webview = open(address("/to/first"), false);
    found.push(("first", asked("first")));
    loaded(&webview, "/to/first");
    webview.load(address("/to/typed"));
    found.push(("typed", asked("typed")));
    loaded(&webview, "/to/typed");
    webview.load(address("/redirect/redirected"));
    found.push(("redirected", asked("redirected")));
    loaded(&webview, "/to/redirected");
    // The next link of such a page is the page's doing again.
    webview.load(address("/from?&&&&after"));
    loaded(&webview, "/from");
    wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);
    click_at_point(&webview, DevicePoint::new(50., 50.), MouseButton::Primary);
    found.push(("after", asked("after")));
    expect("first", None, "none");
    expect("typed", None, "none");
    expect("redirected", None, "none");
    expect("after", page("after", "", "&&"), "same-origin");

    delegate.opened.borrow_mut().clear();
    let _ = server.close();
    assert_eq!(found, expected);
}

fn test_link_headers_in_one_process() {
    link_headers(false);
}

fn test_link_headers_in_several_processes() {
    link_headers(true);
}
