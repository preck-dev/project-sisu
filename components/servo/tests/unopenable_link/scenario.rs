// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Links whose address a new tab cannot have (issue #1344): a middle click, Ctrl+click and
//! "Open Link in New View" ask for no new `WebView`, and nothing ends. The test with one process
//! and the test with several both run this.
//!
//! What other browsers do, by their source (December 2026): for a `javascript:` link, Chrome does
//! nothing on a middle click or Ctrl+click (`FrameLoader::StartNavigation`), and Firefox does
//! nothing either (`ClickHandlerParent`, preference
//! `browser.link.alternative_click.block_javascript`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{
    ContextMenu, ContextMenuAction, CreateNewWebViewRequest, EmbedderControl, InputEvent, JSValue,
    Key, KeyState, KeyboardEvent, LoadStatus, MouseButton, NamedKey, RenderingContext, WebView,
    WebViewBuilder, WebViewDelegate,
};
use webrender_api::units::DevicePoint;

use crate::common::{ServoTest, click_at_point, evaluate_javascript};

const PAGE: &str = "<!DOCTYPE html><body style='margin:0'>\
    <style>a { display: block; width: 200px; height: 40px }</style>\
    <a href=\"javascript:void (document.title = 'ran')\">script</a>\
    <a href='about:srcdoc'>the text of a frame</a>\
    <a href=''>empty</a>\
    <a id='blob' href=''>of another origin</a>\
    <script>\
    window.clicks = 0;\
    for (const type of ['click', 'auxclick', 'contextmenu'])\
        addEventListener(type, () => window.clicks++);\
    </script>";

/// The middle of each link of [`PAGE`].
const SCRIPT: f32 = 20.0;
const SRCDOC: f32 = 60.0;
const EMPTY: f32 = 100.0;
const BLOB: f32 = 140.0;

struct Delegate {
    rendering_context: Rc<dyn RenderingContext>,
    opened: RefCell<Vec<WebView>>,
    menu: RefCell<Option<ContextMenu>>,
    crashes: Cell<usize>,
}

impl WebViewDelegate for Delegate {
    fn notify_new_frame_ready(&self, webview: WebView) {
        webview.paint();
    }

    fn request_create_new(&self, parent_webview: WebView, request: CreateNewWebViewRequest) {
        let webview = request
            .builder(self.rendering_context.clone())
            .delegate(parent_webview.delegate())
            .build();
        self.opened.borrow_mut().push(webview);
    }

    fn show_embedder_control(&self, _: WebView, control: EmbedderControl) {
        if let EmbedderControl::ContextMenu(menu) = control {
            self.menu.borrow_mut().replace(menu);
        }
    }

    fn notify_crashed(&self, _: WebView, _: String, _: Option<String>) {
        self.crashes.set(self.crashes.get() + 1);
    }
}

fn page_server(body: &'static str) -> (net::test_util::Server, url::Url) {
    let (server, url) = make_server(
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            response.headers_mut().insert(
                http::header::CONTENT_TYPE,
                http::header::HeaderValue::from_static("text/html"),
            );
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    (server, url.as_url().clone())
}

/// Wait until `webview` is laid out, so that a click finds what is there.
fn wait_for_picture(servo_test: &ServoTest, webview: &WebView) {
    servo_test.spin_for(
        || "the page to load".to_owned(),
        || webview.load_status() != LoadStatus::Complete,
    );
    let pictured = Rc::new(Cell::new(false));
    webview.take_screenshot(None, {
        let pictured = pictured.clone();
        move |result| pictured.set(result.is_ok())
    });
    servo_test.spin_for(|| "a picture of the page".to_owned(), || !pictured.get());
}

fn clicks(servo_test: &ServoTest, webview: &WebView) -> f64 {
    match evaluate_javascript(servo_test, webview.clone(), "window.clicks") {
        Ok(JSValue::Number(clicks)) => clicks,
        other => panic!("no count of clicks: {other:?}"),
    }
}

/// Click, and wait until the page has heard of it. What the click does by itself is done in the
/// same task, so it is done when a script runs again.
fn click(servo_test: &ServoTest, webview: &WebView, y: f32, button: MouseButton) {
    let before = clicks(servo_test, webview);
    click_at_point(webview, DevicePoint::new(50.0, y), button);
    servo_test.spin_for(
        || format!("the page to hear of a click at {y}"),
        || clicks(servo_test, webview) == before,
    );
}

fn control_key(webview: &WebView, state: KeyState) {
    let key = if cfg!(target_os = "macos") {
        NamedKey::Meta
    } else {
        NamedKey::Control
    };
    webview.notify_input_event(InputEvent::Keyboard(KeyboardEvent::from_state_and_key(
        state,
        Key::Named(key),
    )));
}

fn assert_nothing_happened(
    servo_test: &ServoTest,
    webview: &WebView,
    delegate: &Delegate,
    what: &str,
) {
    assert_eq!(
        evaluate_javascript(servo_test, webview.clone(), "document.title"),
        Ok(JSValue::String(String::new())),
        "{what}"
    );
    assert_eq!(delegate.opened.borrow().len(), 0, "{what}");
    assert_eq!(delegate.crashes.get(), 0, "{what}");
}

pub(crate) fn links_that_a_new_tab_cannot_have(servo_test: ServoTest, deadline: Duration) {
    // Below the time after which the test runner ends the test without a word.
    servo_test.set_deadline(deadline);
    let (server, url) = page_server(PAGE);
    let (other_server, other_url) = page_server("<!DOCTYPE html>");
    let delegate = Rc::new(Delegate {
        rendering_context: servo_test.rendering_context.clone(),
        opened: Default::default(),
        menu: Default::default(),
        crashes: Default::default(),
    });
    let new_webview = |url: url::Url| {
        WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .url(url)
            .delegate(delegate.clone())
            .build()
    };

    // A blob of the other origin, for as long as its page lives.
    let other = new_webview(other_url);
    let Ok(JSValue::String(blob)) = evaluate_javascript(
        &servo_test,
        other.clone(),
        "URL.createObjectURL(new Blob(['<title>blob</title>'], {type: 'text/html'}))",
    ) else {
        panic!("no address of a blob");
    };
    // All tabs here share one rendering context: a click can find a tab that is shown above the
    // page, and the page then never hears of it.
    other.hide();

    let webview = new_webview(url.clone());
    wait_for_picture(&servo_test, &webview);
    evaluate_javascript(
        &servo_test,
        webview.clone(),
        format!("document.getElementById('blob').href = '{blob}'"),
    )
    .expect("the address of the blob should be set");

    for (y, address) in [(SCRIPT, "javascript:"), (SRCDOC, "about:srcdoc")] {
        click(&servo_test, &webview, y, MouseButton::Auxiliary);
        assert_nothing_happened(
            &servo_test,
            &webview,
            &delegate,
            &format!("middle, {address}"),
        );

        control_key(&webview, KeyState::Down);
        click(&servo_test, &webview, y, MouseButton::Primary);
        control_key(&webview, KeyState::Up);
        assert_nothing_happened(
            &servo_test,
            &webview,
            &delegate,
            &format!("Ctrl, {address}"),
        );

        click(&servo_test, &webview, y, MouseButton::Secondary);
        servo_test.spin_for(
            || "a context menu".to_owned(),
            || delegate.menu.borrow().is_none(),
        );
        let menu = delegate.menu.borrow_mut().take().expect("a context menu");
        menu.select(ContextMenuAction::OpenLinkInNewWebView);
        assert_nothing_happened(
            &servo_test,
            &webview,
            &delegate,
            &format!("menu, {address}"),
        );
    }

    // The other two are addresses that a new tab can be asked for.
    let blob = url::Url::parse(&blob).expect("the address of the blob should be one");
    for (y, address, tabs) in [(EMPTY, url, 1), (BLOB, blob, 2)] {
        click(&servo_test, &webview, y, MouseButton::Auxiliary);
        servo_test.spin_for(
            || format!("tab {tabs}"),
            || delegate.opened.borrow().len() < tabs,
        );
        let opened = delegate.opened.borrow()[tabs - 1].clone();
        // The empty page that a new tab starts with is complete too, so the address is waited
        // for as well.
        servo_test.spin_for(
            || format!("tab {tabs} to load {address}, it shows {:?}", opened.url()),
            || {
                opened.url().as_ref() != Some(&address) ||
                    opened.load_status() != LoadStatus::Complete
            },
        );
        println!(
            "tab {tabs}: {:?}",
            evaluate_javascript(
                &servo_test,
                opened.clone(),
                "document.title + ' ' + location"
            )
        );
        // Out of the way of the next click.
        opened.hide();
        wait_for_picture(&servo_test, &webview);
    }
    assert_eq!(delegate.crashes.get(), 0);

    delegate.opened.borrow_mut().clear();
    let _ = server.close();
    let _ = other_server.close();
}
