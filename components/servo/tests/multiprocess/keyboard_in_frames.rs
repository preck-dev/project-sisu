// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Who may move the keyboard into a frame (issue #2521, `docs/design/third-party.md`).
//! `a.localhost` is in the address field and frames `b.localhost`, `c.localhost` and itself. A
//! key is pressed after each move, and the page hears which document got it. The `https` case
//! has `localhost` in the address field instead.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use http::header::{self, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{Server, make_body, make_server, make_ssl_server, replace_host_table};
use servo::{
    InputEvent, JSValue, Key, KeyState, KeyboardEvent, MouseButton, NamedKey, WebView,
    WebViewBuilder,
};
use servo_config::opts;
use url::Url;

use crate::common::{
    ServoTest, WebViewDelegateImpl, click_at_point, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};
use crate::{page_limit, spin_for_at_most};

tests![
    test_a_frame_of_another_site_does_not_take_the_keyboard_in_one_process,
    test_a_frame_of_another_site_does_not_take_the_keyboard_in_several_processes,
    test_the_page_hands_the_keyboard_to_a_frame_in_one_process,
    test_the_page_hands_the_keyboard_to_a_frame_in_several_processes,
    test_a_frame_that_was_clicked_takes_the_keyboard_in_one_process,
    test_a_frame_that_was_clicked_takes_the_keyboard_in_several_processes,
    test_a_frame_that_is_not_shown_gets_no_keyboard_in_one_process,
    test_a_frame_that_is_not_shown_gets_no_keyboard_in_several_processes,
    test_the_page_focuses_an_https_frame_of_its_host_in_one_process,
    test_the_page_focuses_an_https_frame_of_its_host_in_several_processes,
    test_a_frame_that_its_header_sandboxes_is_of_no_site_in_one_process,
    test_a_frame_that_its_header_sandboxes_is_of_no_site_in_several_processes,
];

/// The page of the tab. `run` moves the focus and then hears from a frame, which it can only once
/// the constellation has had what the move sent.
const TOP: &str = "<!DOCTYPE html><body style='margin:0'><input id=own><script>
const port = location.port;
window.log = [];
onmessage = (event) => log.push(event.data);
onkeydown = (event) => log.push(`top:${event.key}`);
for (const [name, host, left] of [['other', 'b', 0], ['third', 'c', 200], ['same', 'a', 400]]) {
  const frame = document.createElement('iframe');
  frame.id = frame.name = name;
  frame.style = `position:fixed;top:100px;left:${left}px;width:180px;height:100px;border:0`;
  frame.src = `http://${host}.localhost:${port}/frame?${name}`;
  document.body.append(frame);
}
</script>";

/// A frame. It does what the page tells it to and says where a key press arrived.
const FRAME: &str = "<!DOCTYPE html><body><input id=field><script>
const name = location.search.slice(1);
const say = (what) => top.postMessage(what, '*');
onkeydown = (event) => say(`${name}:${event.key}`);
onmessage = (event) => {
  if (event.data === 'take') field.focus();
  if (event.data === 'window') window.focus();
  if (event.data === 'push') top.frames[1].focus();
  if (event.data === 'again') location.search = '?again';
  if (event.data === 'ask') say(`${name} focus ${document.hasFocus()}`);
  say(`${name} did ${event.data}`);
};
field.onfocus = () => say(`${name} field`);
onclick = () => say(`${name} clicked`);
say(`${name} ready`);
if (name === 'again') field.focus();
</script>";

/// A frame of the page's own site that holds one of another.
const MID: &str = "<!DOCTYPE html><body><script>
const frame = document.createElement('iframe');
frame.src = `http://b.localhost:${location.port}/frame?inner`;
document.body.append(frame);
</script>";

struct Tab {
    servo_test: ServoTest,
    webview: WebView,
    /// The same host over `https`: another origin and another site, in one script thread.
    secure: Url,
    _servers: [Server; 2],
}

fn serve(
    request: HyperRequest<Incoming>,
    response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>,
) {
    let body = match request.uri().path() {
        "/top" => TOP,
        "/mid" => MID,
        "/frame" | "/sandboxed" => FRAME,
        _ => "",
    };
    // The document has an opaque origin, which the frame element around it does not say.
    if request.uri().path() == "/sandboxed" {
        response.headers_mut().insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("sandbox allow-scripts"),
        );
    }
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html"));
    *response.body_mut() = make_body(body.as_bytes().to_vec());
}

impl Tab {
    /// `host` is the one in the address field. For a frame from the `https` server it has to be
    /// `localhost`: that server listens on IPv6 only on Windows, so a name that the table below
    /// sends to 127.0.0.1 does not reach it.
    fn new(multiprocess: bool, host: &str) -> Self {
        let servo_test = ServoTest::new_with_builder(|builder| {
            let mut opts = opts::Opts::default();
            opts.multiprocess = multiprocess;
            opts.ignore_certificate_errors = true;
            let mut preferences = servo::Preferences::default();
            preferences.network_proxy_mode = "none".into();
            builder.opts(opts).preferences(preferences)
        });
        replace_host_table(HashMap::from(
            ["a.localhost", "b.localhost", "c.localhost"]
                .map(|host| (host.to_owned(), "127.0.0.1".parse().unwrap())),
        ));
        let (server, url) = make_server(serve);
        let (secure_server, secure_url) = make_ssl_server(serve);
        let on_host = |url: Url| {
            let mut url = url;
            url.set_host(Some(host)).unwrap();
            url
        };
        let address = on_host(url.url().into_url());
        let mut secure = on_host(secure_url.url().into_url());
        secure.set_scheme("https").unwrap();
        let delegate = Rc::new(WebViewDelegateImpl::default());
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(address.join("top").unwrap())
            .build();
        let tab = Tab {
            servo_test,
            webview,
            secure,
            _servers: [server, secure_server],
        };
        for name in ["other", "third", "same"] {
            tab.hear(&format!("{name} ready"));
        }
        show_webview_and_wait_for_rendering_to_be_ready(&tab.servo_test, &tab.webview, &delegate);
        tab
    }

    fn run(&self, script: &str) -> JSValue {
        evaluate_javascript(&self.servo_test, self.webview.clone(), script)
            .expect("the script did not run")
    }

    /// Waits for a line of the log that begins with `start` and takes it out of the log.
    fn hear(&self, start: &str) {
        let script = format!("window.log?.find((line) => line.startsWith('{start}')) ?? null");
        let heard = RefCell::new(None);
        let limit = page_limit(Duration::from_secs(10));
        spin_for_at_most(&self.servo_test, limit, || {
            if let JSValue::String(line) = self.run(&script) {
                *heard.borrow_mut() = Some(line);
            }
            heard.borrow().is_none()
        });
        assert!(
            heard.borrow().is_some(),
            "nothing said of {start}: {:?}",
            self.run("window.log")
        );
        self.run(&format!(
            "log.splice(log.findIndex((line) => line.startsWith('{start}')), 1)"
        ));
    }

    /// Tells the frame `name` to do `what` and waits until it has.
    fn tell(&self, name: &str, what: &str) {
        self.run(&format!("frames.{name}.postMessage('{what}', '*')"));
        self.hear(&format!("{name} did {what}"));
    }

    /// Adds the frame `name` with the address `path` and waits until `ready` has said so and
    /// the frame has loaded.
    fn add_frame(&self, name: &str, path: &str, ready: &str) {
        self.run(&format!(
            "const added = document.createElement('iframe'); added.name = '{name}'; \
             added.onload = () => log.push('{name} loaded'); \
             added.src = '{path}'; document.body.append(added)"
        ));
        self.hear(&format!("{ready} ready"));
        self.hear(&format!("{name} loaded"));
    }

    /// The page takes the keyboard back.
    fn take_back(&self) {
        self.run("own.focus()");
        self.tell("third", "nothing");
    }

    /// Presses Tab and waits until the field of the frame `name` has the focus.
    fn tab_to(&self, name: &str) {
        self.run("log.length = 0");
        self.webview
            .notify_input_event(InputEvent::Keyboard(KeyboardEvent::from_state_and_key(
                KeyState::Down,
                Key::Named(NamedKey::Tab),
            )));
        self.hear(&format!("{name} field"));
    }

    /// Presses `key` and gives the name of the document that got it.
    fn press(&self, key: &str) -> String {
        self.webview
            .notify_input_event(InputEvent::Keyboard(KeyboardEvent::from_state_and_key(
                KeyState::Down,
                Key::Character(key.to_owned()),
            )));
        let limit = page_limit(Duration::from_secs(10));
        let got = RefCell::new(None);
        spin_for_at_most(&self.servo_test, limit, || {
            let script = format!(
                "window.log.find((line) => line.endsWith(':{key}'))?.split(':')[0] ?? null"
            );
            if let JSValue::String(name) = self.run(&script) {
                *got.borrow_mut() = Some(name);
            }
            got.borrow().is_none()
        });
        got.into_inner()
            .unwrap_or_else(|| panic!("no document got {key}"))
    }
}

fn a_frame_of_another_site_does_not_take_the_keyboard(multiprocess: bool) {
    let tab = Tab::new(multiprocess, "a.localhost");
    tab.take_back();

    tab.tell("other", "take");
    assert_eq!(tab.press("q"), "top", "a field of the frame took it");
    // Nor is the frame left to believe that it has it.
    tab.tell("other", "ask");
    tab.hear("other focus false");
    tab.tell("other", "window");
    assert_eq!(tab.press("r"), "top", "the frame's window took it");
    tab.tell("other", "push");
    assert_eq!(tab.press("s"), "top", "the frame gave it to another");

    // A frame of the page's own site takes it, as before.
    tab.tell("same", "take");
    assert_eq!(tab.press("t"), "same");
}

fn the_page_hands_the_keyboard_to_a_frame(multiprocess: bool) {
    let tab = Tab::new(multiprocess, "a.localhost");
    tab.take_back();

    // The frame's window, which the page reaches only through the constellation. First, while
    // nobody has used the frame.
    tab.run("frames.third.focus()");
    tab.tell("third", "nothing");
    assert_eq!(tab.press("x"), "third");
    tab.take_back();

    // The frame element. The frame may then move it among its own fields, also after it has
    // gone to another document.
    tab.run("document.getElementById('other').focus()");
    tab.tell("other", "nothing");
    assert_eq!(tab.press("u"), "other");
    tab.tell("other", "take");
    assert_eq!(tab.press("v"), "other");
    tab.tell("other", "again");
    tab.hear("again ready");
    assert_eq!(tab.press("w"), "again");

    // The Tab key: into a frame, and from it over the page into the next one.
    tab.take_back();
    tab.tab_to("again");
    assert_eq!(tab.press("m"), "again");
    tab.tab_to("third");
    assert_eq!(tab.press("n"), "third");
}

fn a_frame_that_was_clicked_takes_the_keyboard(multiprocess: bool) {
    let tab = Tab::new(multiprocess, "a.localhost");
    click_at_point(
        &tab.webview,
        webrender_api::units::DevicePoint::new(90., 180.),
        MouseButton::Primary,
    );
    // The click has moved the keyboard by now: its focus steps run before its `click` event.
    tab.hear("other clicked");
    assert_eq!(
        tab.press("y"),
        "other",
        "the click did not move the keyboard"
    );

    tab.take_back();
    assert_eq!(tab.press("z"), "top");
    tab.tell("other", "take");
    assert_eq!(tab.press("k"), "other");
}

fn a_frame_that_is_not_shown_gets_no_keyboard(multiprocess: bool) {
    let tab = Tab::new(multiprocess, "a.localhost");
    // Loaded by a form: the history keeps such a document with its frames when it is left.
    tab.run(
        "const mid = document.createElement('iframe'); mid.name = 'mid'; \
         document.body.append(mid); mid.onload = () => log.push('mid loaded'); \
         const form = document.createElement('form'); form.method = 'post'; \
         form.action = '/mid'; form.target = 'mid'; document.body.append(form); \
         form.submit()",
    );
    tab.hear("inner ready");
    tab.hear("mid loaded");
    // The page keeps a handle to the inner frame, whose document goes into the history.
    let entries = tab.run("history.length");
    tab.run("window.kept = frames.mid.frames[0]; frames.mid.location = '/frame?next'");
    tab.hear("next ready");
    assert_ne!(
        tab.run("history.length"),
        entries,
        "no entry in the history"
    );
    tab.take_back();

    tab.run("kept.focus()");
    tab.tell("third", "nothing");
    assert_eq!(tab.press("q"), "top");
}

fn the_page_focuses_an_https_frame_of_its_host(multiprocess: bool) {
    let tab = Tab::new(multiprocess, "localhost");
    let address = tab.secure.join("frame?secure").unwrap();
    tab.add_frame("secure", address.as_str(), "secure");
    tab.take_back();

    tab.run("frames.secure.focus()");
    tab.tell("secure", "nothing");
    assert_eq!(tab.press("j"), "secure");
}

/// Its address is of the page's own site.
fn a_frame_that_its_header_sandboxes_is_of_no_site(multiprocess: bool) {
    let tab = Tab::new(multiprocess, "a.localhost");
    tab.add_frame("sandboxed", "/sandboxed?sandboxed", "sandboxed");
    tab.take_back();

    tab.tell("sandboxed", "take");
    assert_eq!(tab.press("q"), "top", "a field of the frame took it");
    tab.tell("sandboxed", "push");
    assert_eq!(tab.press("r"), "top", "the frame gave it to another");

    // The page hands it over, as to a frame of another site.
    tab.run("frames.sandboxed.focus()");
    tab.tell("sandboxed", "nothing");
    assert_eq!(tab.press("s"), "sandboxed");
}

fn test_a_frame_that_its_header_sandboxes_is_of_no_site_in_one_process() {
    a_frame_that_its_header_sandboxes_is_of_no_site(false);
}

fn test_a_frame_that_its_header_sandboxes_is_of_no_site_in_several_processes() {
    a_frame_that_its_header_sandboxes_is_of_no_site(true);
}

fn test_a_frame_that_is_not_shown_gets_no_keyboard_in_one_process() {
    a_frame_that_is_not_shown_gets_no_keyboard(false);
}

fn test_a_frame_that_is_not_shown_gets_no_keyboard_in_several_processes() {
    a_frame_that_is_not_shown_gets_no_keyboard(true);
}

fn test_the_page_focuses_an_https_frame_of_its_host_in_one_process() {
    the_page_focuses_an_https_frame_of_its_host(false);
}

fn test_the_page_focuses_an_https_frame_of_its_host_in_several_processes() {
    the_page_focuses_an_https_frame_of_its_host(true);
}

fn test_a_frame_of_another_site_does_not_take_the_keyboard_in_one_process() {
    a_frame_of_another_site_does_not_take_the_keyboard(false);
}

fn test_a_frame_of_another_site_does_not_take_the_keyboard_in_several_processes() {
    a_frame_of_another_site_does_not_take_the_keyboard(true);
}

fn test_the_page_hands_the_keyboard_to_a_frame_in_one_process() {
    the_page_hands_the_keyboard_to_a_frame(false);
}

fn test_the_page_hands_the_keyboard_to_a_frame_in_several_processes() {
    the_page_hands_the_keyboard_to_a_frame(true);
}

fn test_a_frame_that_was_clicked_takes_the_keyboard_in_one_process() {
    a_frame_that_was_clicked_takes_the_keyboard(false);
}

fn test_a_frame_that_was_clicked_takes_the_keyboard_in_several_processes() {
    a_frame_that_was_clicked_takes_the_keyboard(true);
}
