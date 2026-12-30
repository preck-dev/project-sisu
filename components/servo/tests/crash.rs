/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Crash handling API unit tests.
use std::panic::PanicHookInfo;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use euclid::default::Point2D;
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::header::{self, HeaderValue};
use hyper::{Request as HyperRequest, Response as HyperResponse, StatusCode};
use log::error;
use net::test_util::{make_body, make_server};
use servo::{DeviceIntRect, DevicePoint, JSValue, MouseButton, Opts, WebView, WebViewBuilder};
use servo_config::prefs::Preferences;
use url::Url;

use crate::common::{
    ServoTest, WebViewDelegateImpl, click_at_point, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready, wait_for_webview_scene_to_be_up_to_date,
};

/// A test with pages that can panic, in a single process that goes on after it.
fn servo_that_survives_a_panic() -> ServoTest {
    servo_that_survives_a_panic_with(Preferences::default())
}

fn servo_that_survives_a_panic_with(mut preferences: Preferences) -> ServoTest {
    preferences.dom_servo_helpers_enabled = true;
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = Opts::default();
        opts.hard_fail = false;
        builder.preferences(preferences).opts(opts)
    });

    servo_test.servo().setup_logging();

    // This is necessary for the panic to be communicated to different parts of Servo.
    std::panic::set_hook(Box::new(|info: &PanicHookInfo| {
        let panic_message = match info.payload().downcast_ref::<&'static str>() {
            Some(string) => *string,
            None => match info.payload().downcast_ref::<String>() {
                Some(string) => &**string,
                None => "Box<Any>",
            },
        };
        error!("{panic_message}");
    }));
    servo_test
}

fn titled(title: &str) -> Url {
    Url::parse(&format!("data:text/html,<title>{title}</title>")).unwrap()
}

/// Waits until a page that has loaded since the last [`crash`] says that its title is `title`.
fn wait_until_shown(servo_test: &ServoTest, webview: &WebView, title: &str) {
    wait_until_said(servo_test, webview, "document.title", title);
}

/// As [`wait_until_shown`], for what `expression` says in that page.
fn wait_until_said(servo_test: &ServoTest, webview: &WebView, expression: &str, expected: &str) {
    // Later than the check below, so that a page that never says so is reported with what it said.
    servo_test.set_deadline(Duration::from_secs(60));
    let started = Instant::now();
    let script = format!("window.marked ? 'the old page' : {expression}");
    loop {
        let said = evaluate_javascript(servo_test, webview.clone(), &script);
        if said == Ok(JSValue::String(expected.into())) {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "{expression} did not become {expected:?}, the last answer was {said:?}"
        );
        servo_test.servo().spin_event_loop();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// As [`wait_until_said`], after Back or Forward to the entry of a page that a crash took.
/// What is asked for right after a crash usually takes the lost page's place, and the history
/// then loads the lost page again. But the crash page can be there first, on a busy machine,
/// and nothing here can hold it back. Then it has that entry, and its reload brings the lost page
/// back. `expected` is in the address of the lost page, after `GET ` if it starts with that.
fn wait_until_said_again(
    servo_test: &ServoTest,
    webview: &WebView,
    expression: &str,
    expected: &str,
) {
    let address = expected.trim_start_matches("GET ");
    // Another page's crash page may be shown until the Back is done: a reload would end it. The
    // mark keeps the answers that follow from asking for a second reload.
    let expression = format!(
        "!document.body?.textContent.includes('Servo crashed!') ? {expression} \
         : !location.href.includes('{address}') ? 'another crash page' \
         : (window.marked = true, location.reload(), 'the crash page')"
    );
    wait_until_said(servo_test, webview, &expression, expected);
}

/// As [`wait_until_said_again`], for the title of the page.
fn wait_until_shown_again(servo_test: &ServoTest, webview: &WebView, title: &str) {
    wait_until_said_again(servo_test, webview, "document.title", title);
}

/// Ends the script thread of the page, and returns as soon as the embedder is told. The crash
/// page is usually not there yet, but it can be: see [`wait_until_said_again`].
fn crash(servo_test: &ServoTest, webview: &WebView, delegate: &Rc<WebViewDelegateImpl>) {
    // The thread that panics reads the debug symbols for its backtrace before it tells anyone.
    // The first time in a process, that took more than 30 s on a busy machine.
    servo_test.set_deadline(Duration::from_secs(90));
    let told = delegate.crashes.get();
    let _ = evaluate_javascript(
        servo_test,
        webview.clone(),
        "window.marked = true; setTimeout(() => ServoTestUtils.panic(), 0);",
    );
    servo_test.spin(|| delegate.crashes.get() == told);
}

/// Issue #1155: what is asked for right after a crash, before the crash page is there, is done.
#[test]
fn test_a_request_right_after_a_crash_is_not_lost() {
    let servo_test = servo_that_survives_a_panic();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(titled("start"))
        .delegate(delegate.clone())
        .build();
    wait_until_shown(&servo_test, &webview, "start");

    for round in 0..50 {
        let title = format!("address{round}");
        crash(&servo_test, &webview, &delegate);
        webview.load(titled(&title));
        wait_until_shown(&servo_test, &webview, &title);
    }

    crash(&servo_test, &webview, &delegate);
    webview.reload();
    wait_until_shown(&servo_test, &webview, "address49");

    crash(&servo_test, &webview, &delegate);
    webview.go_back(1);
    wait_until_shown_again(&servo_test, &webview, "address48");
    webview.go_forward(1);
    wait_until_shown_again(&servo_test, &webview, "address49");

    // The page that was lost is in the history behind the address that took its place.
    crash(&servo_test, &webview, &delegate);
    webview.load(titled("after"));
    wait_until_shown(&servo_test, &webview, "after");
    webview.go_back(1);
    wait_until_shown_again(&servo_test, &webview, "address49");
}

/// Issue #1155: a page that a form brought is loaded again with `GET`, also after a redirect.
#[test]
fn test_a_form_is_not_sent_again_after_a_crash() {
    let servo_test = servo_that_survives_a_panic();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let log = requests.clone();
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let said = format!("{} {}", request.method(), request.uri().path());
            log.lock().unwrap().push(said.clone());
            if request.uri().path() == "/post" {
                *response.status_mut() = StatusCode::SEE_OTHER;
                response
                    .headers_mut()
                    .insert(header::LOCATION, HeaderValue::from_static("/sent"));
                return;
            }
            let body = format!(
                "<title>{said}</title><form method=post action=/post><input name=a value=b></form>"
            );
            *response.body_mut() = make_body(body.into_bytes());
        },
    );
    let address = |path: &str| url.url().join(path).unwrap().into_url();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(address("/form"))
        .delegate(delegate.clone())
        .build();
    let send_the_form = || {
        wait_until_shown(&servo_test, &webview, "GET /form");
        let _ = evaluate_javascript(&servo_test, webview.clone(), "document.forms[0].submit()");
        wait_until_shown(&servo_test, &webview, "GET /sent");
    };
    send_the_form();

    crash(&servo_test, &webview, &delegate);
    webview.reload();
    wait_until_shown(&servo_test, &webview, "GET /sent");

    // The page that a form brought is lost while it is shown, and gone back to.
    webview.go_back(1);
    send_the_form();
    crash(&servo_test, &webview, &delegate);
    webview.load(address("/other"));
    wait_until_shown(&servo_test, &webview, "GET /other");
    webview.go_back(1);
    wait_until_shown_again(&servo_test, &webview, "GET /sent");

    // The same for one that is lost while it is in the history.
    webview.go_back(1);
    send_the_form();
    webview.load(address("/other"));
    wait_until_shown(&servo_test, &webview, "GET /other");
    crash(&servo_test, &webview, &delegate);
    webview.go_back(1);
    wait_until_shown(&servo_test, &webview, "GET /sent");

    let requests = requests.lock().unwrap();
    let sent = requests.iter().filter(|said| *said == "POST /post").count();
    assert_eq!(sent, 3, "each form is sent once: {requests:?}");
    server.close();
}

/// Issue #1155: Back and Forward between entries that the lost page made itself.
#[test]
fn test_back_within_a_page_right_after_a_crash() {
    let servo_test = servo_that_survives_a_panic();
    let (server, url) = make_server(
        |request: HyperRequest<Incoming>,
         response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let body = format!("<title>{}</title>", request.uri().path());
            *response.body_mut() = make_body(body.into_bytes());
        },
    );
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.url().join("/first").unwrap().into_url())
        .delegate(delegate.clone())
        .build();
    wait_until_shown(&servo_test, &webview, "/first");
    let pushed = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "history.pushState(null, '', '/second'); history.pushState(null, '', '/third'); 'done'",
    );
    assert_eq!(pushed, Ok(JSValue::String("done".into())));
    // A crash page has the address of the page that was lost, so its path alone says nothing.
    let shows =
        |path: &str| wait_until_said_again(&servo_test, &webview, "location.pathname", path);
    shows("/third");

    crash(&servo_test, &webview, &delegate);
    webview.go_back(1);
    shows("/second");

    crash(&servo_test, &webview, &delegate);
    webview.go_back(1);
    webview.go_forward(1);
    shows("/second");

    // The second Back takes the place of what the first one asked for.
    webview.go_forward(1);
    shows("/third");
    crash(&servo_test, &webview, &delegate);
    webview.go_back(1);
    webview.go_back(1);
    shows("/first");
    webview.go_forward(1);
    shows("/second");

    // So does Reload, which loads the page that is shown: the one before Back.
    crash(&servo_test, &webview, &delegate);
    webview.go_back(1);
    webview.reload();
    shows("/second");
    webview.go_back(1);
    shows("/first");
    server.close();
}

/// Starts the compile of a module of about 6 MB, which a helper thread of the engine ends after
/// the panic in the same task has ended the page's thread.
const PANIC_WHILE_A_MODULE_IS_COMPILED: &str = r#"
    window.marked = true;
    const leb = n => {
        const out = [];
        do { const b = n & 127; n >>>= 7; out.push(n ? b | 128 : b); } while (n);
        return out;
    };
    const body = [0];
    for (let i = 0; i < 500; i++) body.push(0x41, 0, 0x1a);
    body.push(0x0b);
    const one = [...leb(body.length), ...body];
    const count = 4000;
    const code = new Uint8Array(leb(count).length + count * one.length);
    code.set(leb(count));
    for (let i = 0; i < count; i++) code.set(one, leb(count).length + i * one.length);
    const head = [0, 97, 115, 109, 1, 0, 0, 0, 1, 4, 1, 0x60, 0, 0,
        3, ...leb(leb(count).length + count), ...leb(count), ...new Array(count).fill(0),
        10, ...leb(code.length)];
    const bytes = new Uint8Array(head.length + code.length);
    bytes.set(head);
    bytes.set(code, head.length);
    setTimeout(() => {
        WebAssembly.compile(bytes);
        ServoTestUtils.panicWithAnUnfinishedObject();
    }, 0);
"#;

/// Issue #1816: the thread of a page that panics in a method takes down that page alone, also
/// when the panic left an object that must not be finalized. Twenty times, in one process. The
/// first time, a task of the page is still running on a helper thread.
#[test]
fn test_a_panic_with_an_unfinished_object_takes_down_the_page_alone() {
    let mut preferences = Preferences::default();
    // More than the rounds: past the limit the object would be finalized.
    preferences.js_panicked_runtimes_left_max = 32;
    let servo_test = servo_that_survives_a_panic_with(preferences);
    let other = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(titled("other"))
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .build();
    wait_until_shown(&servo_test, &other, "other");

    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(titled("start"))
        .delegate(delegate.clone())
        .build();
    wait_until_shown(&servo_test, &webview, "start");

    for round in 0..20 {
        let told = delegate.crashes.get();
        let script = if round == 0 {
            PANIC_WHILE_A_MODULE_IS_COMPILED
        } else {
            "window.marked = true; \
             setTimeout(() => ServoTestUtils.panicWithAnUnfinishedObject(), 0);"
        };
        let _ = evaluate_javascript(&servo_test, webview.clone(), script);
        // As in `crash`: the first round reads the debug symbols.
        servo_test.set_deadline(Duration::from_secs(90));
        servo_test.spin(|| delegate.crashes.get() == told);
        wait_until_said(
            &servo_test,
            &webview,
            "String(document.body?.textContent.includes('Servo crashed!'))",
            "true",
        );
        wait_until_shown(&servo_test, &other, "other");

        let title = format!("again{round}");
        webview.load(titled(&title));
        wait_until_shown(&servo_test, &webview, &title);
    }
}

/// Issue #1816: only so many runtimes are left. Past the limit, a thread that panics destroys its
/// runtime, and what it held is given back.
#[cfg(feature = "spidermonkey")]
#[test]
fn test_no_more_runtimes_are_left_than_the_limit() {
    let mut preferences = Preferences::default();
    preferences.js_panicked_runtimes_left_max = 1;
    let servo_test = servo_that_survives_a_panic_with(preferences);
    let other = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(titled("other"))
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .build();
    wait_until_shown(&servo_test, &other, "other");

    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(titled("start"))
        .delegate(delegate.clone())
        .build();
    wait_until_shown(&servo_test, &webview, "start");

    let runtimes = "ServoTestUtils.panickedRuntimes()";
    wait_until_said(&servo_test, &other, runtimes, "0,0");
    for (title, expected) in [("again", "1,0"), ("once-more", "1,1")] {
        crash(&servo_test, &webview, &delegate);
        wait_until_said(&servo_test, &other, runtimes, expected);
        webview.load(titled(title));
        wait_until_shown(&servo_test, &webview, title);
    }
}

#[test]
fn test_crash_in_webview() {
    let servo_test = servo_that_survives_a_panic();

    let url = Url::parse(
        "data:text/html,<button style='width: 500px; height: 500px' \
         onclick='ServoTestUtils.panic()'>crash</button>",
    )
    .unwrap();

    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url)
        .delegate(delegate.clone())
        .build();

    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    click_at_point(
        &webview,
        DevicePoint::new(100.0, 100.0),
        MouseButton::Primary,
    );

    let delegate_clone = delegate.clone();
    servo_test.spin(move || delegate_clone.crashes.get() == 0);

    assert_eq!(
        delegate.crashes.get(),
        1,
        "A forced crash triggers only a single crash notification"
    );

    webview.resize(PhysicalSize::new(300, 300));
    wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);

    let image = webview
        .rendering_context()
        .read_to_image(DeviceIntRect::new(
            Point2D::origin().cast_unit(),
            Point2D::new(300, 300).cast_unit(),
        ))
        .expect("Should be able to read image");

    let first_pixel = image.pixels().next().expect("Should always have pixels");
    assert!(
        image.pixels().any(|pixel| pixel != first_pixel),
        "The image should not be a solid color"
    )
}
