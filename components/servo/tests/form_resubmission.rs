/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 * Copyright (c) Preck.Dev */

//! A form is sent once: nothing sends it again without the person asking (issue #926).
use std::cell::Cell;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use accesskit::{Action, ActionRequest, Role};
use servo::{
    InputEvent, JSValue, Key, KeyState, KeyboardEvent, LoadStatus, MouseButton, NamedKey, Opts,
    WebView, WebViewBuilder,
};
use servo_config::prefs::Preferences;
use url::Url;
use webrender_api::units::DevicePoint;

use crate::common::{
    ServoTest, WebViewDelegateImpl, click_at_point, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};

/// The title of the page that stands where the answer to a form was.
const NOTICE: &str = "Send the form again?";

const BODY: &str = "item=book&count=1";

/// Set by the test that lets `/nothing` answer.
static ANSWER_NOTHING: AtomicBool = AtomicBool::new(false);

/// The method, the path and the body of every request, in order.
type Requests = Arc<Mutex<Vec<(String, String, String)>>>;

/// Answers one request and notes it. `/form` has a form that is sent to the address in its
/// query. `/answer` is its answer and `/slow` an answer that takes a while. `/moved`, `/found`
/// and `/redirect` answer with 301, 302 and 303 to `/page`, and `/chain` with 303 to `/kept`,
/// which answers with 307 to `/page`. `/holder` holds `/form` in an `<iframe>`.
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

    let redirect = match path {
        "/moved" => Some(("301 Moved Permanently", "/page")),
        "/found" => Some(("302 Found", "/page")),
        "/redirect" => Some(("303 See Other", "/page")),
        "/chain" => Some(("303 See Other", "/kept")),
        "/kept" => Some(("307 Temporary Redirect", "/page")),
        _ => None,
    };
    if path == "/slow" {
        std::thread::sleep(Duration::from_secs(3));
    }
    if path == "/nothing" {
        // Held until the test has pressed the button while this load is on the way.
        while !ANSWER_NOTHING.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = write!(
            reader.get_mut(),
            "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n"
        );
        return;
    }
    let page = match path {
        "/form" => format!(
            "<!DOCTYPE html><title>form</title><form method=post action='/{query}'>\
             <input name=item value=book><input name=count value=1></form>"
        ),
        "/holder" => "<!DOCTYPE html><title>holder</title>\
                      <iframe src='/form?answer' width=600 height=400 \
                      onload='window.loaded = this.contentDocument && this.contentDocument.title' \
                      style='border:0;position:fixed;left:0;top:0'></iframe>"
            .to_owned(),
        _ if redirect.is_some() => String::new(),
        _ => format!("<!DOCTYPE html><title>{}</title>", &path[1..]),
    };
    let (status, location) = match redirect {
        Some((status, to)) => (status, format!("Location: {to}\r\n")),
        None => ("200 OK", String::new()),
    };
    let _ = write!(
        reader.get_mut(),
        "HTTP/1.1 {status}\r\n{location}Content-Type: text/html\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{page}",
        page.len()
    );
}

/// The server of this test. It goes on until the test ends.
fn form_server() -> (Url, Requests) {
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

/// With `kept` 0 no page of the history is kept, so that going back loads it again.
fn servo_test(kept: i64) -> ServoTest {
    ServoTest::new_with_builder(move |builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.session_history_max_length = kept;
        preferences.accessibility_enabled = true;
        builder.preferences(preferences)
    })
}

fn spin_for(servo_test: &ServoTest, what: &str, done: impl Fn() -> bool) {
    // Below the 20 s after which the test runner ends a test, so that this is read.
    spin_within(servo_test, Duration::from_secs(10), what, done);
}

fn spin_within(servo_test: &ServoTest, limit: Duration, what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    servo_test.spin(move || {
        assert!(start.elapsed() < limit, "gave up waiting for {what}");
        !done()
    });
}

/// Give what must not happen the time to happen.
fn spin_a_while(servo_test: &ServoTest) {
    let start = Instant::now();
    servo_test.spin(move || start.elapsed() < Duration::from_secs(2));
}

struct Tab {
    servo_test: Rc<ServoTest>,
    webview: WebView,
    delegate: Rc<WebViewDelegateImpl>,
    url: Url,
    requests: Requests,
    /// The last page waited for was the notice.
    after_notice: Cell<bool>,
}

impl Tab {
    fn showing(path: &str, kept: i64) -> Self {
        Self::showing_in(Rc::new(servo_test(kept)), path)
    }

    /// A process can start Servo once: a test with more than one tab gives it to each.
    fn showing_in(servo_test: Rc<ServoTest>, path: &str) -> Self {
        let (url, requests) = form_server();
        let delegate = Rc::new(WebViewDelegateImpl::default());
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(url.join(path).unwrap())
            .build();
        show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
        let tab = Tab {
            servo_test,
            webview,
            delegate,
            url,
            requests,
            after_notice: Cell::new(false),
        };
        tab.wait_for(path.trim_start_matches('/').split('?').next().unwrap());
        tab
    }

    /// Wait until the page with this title is the tab's page and has loaded. The title and the
    /// status are not enough: until the tab shows the new page, the status is still the old
    /// page's `Complete` (issue #1619). So the address is looked at too: it has the title as its
    /// path, and the notice stands at the address of the answer it replaces.
    ///
    /// The address does not tell that answer from the notice, and the answer's title may arrive
    /// before the answer takes the notice's place. So the page after the notice must also have
    /// started since the notice was waited for.
    fn wait_for(&self, title: &str) {
        spin_for(&self.servo_test, title, || {
            self.webview.page_title().as_deref() == Some(title) &&
                self.webview.load_status() == LoadStatus::Complete &&
                self.webview.url().is_some_and(|url| {
                    let path = &url.path()[1..];
                    match title {
                        NOTICE => matches!(path, "answer" | "slow"),
                        _ => path == title,
                    }
                }) &&
                (title == NOTICE ||
                    !self.after_notice.get() ||
                    self.delegate
                        .load_statuses
                        .borrow()
                        .contains(&LoadStatus::Started))
        });
        // Not cleared at a press: a second press may follow the start of the first one's answer.
        if title == NOTICE {
            self.delegate.load_statuses.borrow_mut().clear();
        }
        self.after_notice.set(title == NOTICE);
    }

    fn run(&self, script: &str) -> Option<JSValue> {
        evaluate_javascript(&self.servo_test, self.webview.clone(), script).ok()
    }

    fn load(&self, path: &str) {
        self.webview.load(self.url.join(path).unwrap());
    }

    /// The methods of the requests for `path`.
    fn methods(&self, path: &str) -> Vec<String> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|request| request.1 == path)
            .map(|request| request.0.clone())
            .collect()
    }

    /// The bodies of the forms that arrived, anywhere.
    fn sent(&self) -> Vec<String> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|request| request.0 == "POST")
            .map(|request| request.2.clone())
            .collect()
    }

    /// Wait until the frame of `/holder` has the page of this title and has finished loading it:
    /// a page that is left before that is replaced in the history. The `<iframe>` gets its
    /// `load` event only then.
    fn wait_for_frame(&self, title: &str) {
        spin_for(&self.servo_test, title, || {
            self.run("window.loaded") == Some(JSValue::String(title.into()))
        });
    }

    /// Wait until the `<iframe>` has had its `load` event for the notice. The notice has an
    /// origin of its own, so the page around it reads no document then. The event comes only if
    /// that page was told which document its frame has now.
    fn wait_for_notice_in_frame(&self) {
        spin_for(&self.servo_test, "the notice in the frame", || {
            self.run("window.loaded") == Some(JSValue::Null)
        });
    }

    /// The notice is shown, and the server has had the form once.
    fn assert_notice(&self, what: &str) {
        spin_for(&self.servo_test, what, || {
            self.webview.page_title().as_deref() == Some(NOTICE) || self.sent().len() > 1
        });
        spin_a_while(&self.servo_test);
        assert_eq!(self.sent(), [BODY], "{what}");
        self.wait_for(NOTICE);
        // The notice is not the site's page: it has an origin of its own.
        assert_eq!(
            self.run("self.origin"),
            Some(JSValue::String("null".into())),
            "{what}"
        );
    }

    /// Click where the button of the notice is, as a person does.
    fn press_the_button(&self) {
        // Give the notice the time to be drawn, so that the click finds the button.
        spin_a_while(&self.servo_test);
        click_at_point(
            &self.webview,
            DevicePoint::new(100., 56.),
            MouseButton::Primary,
        );
    }

    fn press_enter(&self) {
        for state in [KeyState::Down, KeyState::Up] {
            self.webview.notify_input_event(InputEvent::Keyboard(
                KeyboardEvent::from_state_and_key(state, Key::Named(NamedKey::Enter)),
            ));
        }
    }

    /// Press the button of the page as a screen reader does. Servo does not give a `<button>`
    /// a role of its own yet, so it is found as what holds the button's text.
    fn press_as_a_screen_reader(&self) {
        self.webview.set_accessibility_active(true);
        let request = std::cell::RefCell::new(None);
        spin_for(&self.servo_test, "the button in the tree", || {
            for update in self.delegate.last_accesskit_tree_updates.borrow().iter() {
                let Some((text, _)) = update.nodes.iter().find(|(_, node)| {
                    node.role() == Role::TextRun && node.value() == Some("Send the form again")
                }) else {
                    continue;
                };
                if let Some((button, _)) = update
                    .nodes
                    .iter()
                    .find(|(_, node)| node.children().contains(text))
                {
                    *request.borrow_mut() = Some(ActionRequest {
                        action: Action::Click,
                        target_tree: update.tree_id,
                        target_node: *button,
                        data: None,
                    });
                }
            }
            request.borrow().is_some()
        });
        self.servo_test
            .servo()
            .forward_accessibility_action(request.take().unwrap());
    }

    /// `/form`, the form sent, then `/away`.
    fn send_the_form_and_leave(kept: i64) -> Self {
        let tab = Tab::showing("/form?answer", kept);
        tab.run("document.forms[0].submit()");
        tab.wait_for("answer");
        tab.load("/away");
        tab.wait_for("away");
        tab
    }
}

#[test]
fn test_back_shows_a_notice_and_its_button_sends_the_form() {
    let tab = Tab::send_the_form_and_leave(0);

    tab.webview.go_back(1);
    tab.assert_notice("Back");
    assert_eq!(tab.webview.url(), Some(tab.url.join("/answer").unwrap()));

    // A script has no way to press the button.
    tab.run("document.querySelector('button').click()");
    spin_a_while(&tab.servo_test);
    assert_eq!(tab.sent(), [BODY], "a script's click");

    tab.press_the_button();
    tab.wait_for("answer");
    assert_eq!(tab.sent(), [BODY, BODY], "the button");
    // The answer took the place of the notice.
    assert_eq!(tab.run("history.length"), Some(JSValue::Number(3.)));
    assert!(tab.webview.can_go_forward());

    // And what was sent with the button is not sent again by itself either.
    tab.webview.go_forward(1);
    tab.wait_for("away");
    tab.webview.go_back(1);
    tab.wait_for(NOTICE);
    spin_a_while(&tab.servo_test);
    assert_eq!(tab.sent(), [BODY, BODY]);
}

/// Enter on the button, at once: no time for the notice to have been seen. `asked_at` is from
/// before the notice was asked for. `false` if the runner was so slow that the press may
/// count, and nothing is shown by it.
fn press_at_once(tab: &Tab, asked_at: Instant) -> bool {
    tab.wait_for(NOTICE);
    tab.run("document.querySelector('button').focus()");
    tab.delegate.input_events_handled.set(0);
    tab.press_enter();
    // The clock stops when the page has had both key events, not when they are queued.
    spin_for(&tab.servo_test, "the key to be handled", || {
        tab.delegate.input_events_handled.get() >= 2
    });
    let in_time = asked_at.elapsed() < Duration::from_millis(900);
    if !in_time {
        println!("too slow to press at once: {:?}", asked_at.elapsed());
    }
    in_time
}

#[test]
fn test_a_press_right_after_the_notice_appears_sends_nothing() {
    let tab = Tab::showing("/form?answer", 20);
    tab.run("document.forms[0].submit()");
    tab.wait_for("answer");
    let asked_at = Instant::now();
    tab.webview.reload();
    if !press_at_once(&tab, asked_at) {
        return;
    }
    spin_a_while(&tab.servo_test);
    assert_eq!(tab.sent(), [BODY], "a new notice");

    // The notice is kept, and shown again by going back to it.
    tab.load("/away");
    tab.wait_for("away");
    let asked_at = Instant::now();
    tab.webview.go_back(1);
    if !press_at_once(&tab, asked_at) {
        return;
    }
    spin_a_while(&tab.servo_test);
    assert_eq!(tab.sent(), [BODY], "a notice that is shown again");

    tab.press_enter();
    tab.wait_for("answer");
    assert_eq!(tab.sent(), [BODY, BODY]);
}

#[test]
fn test_a_press_right_after_the_tab_is_shown_again_sends_nothing() {
    let tab = Tab::send_the_form_and_leave(0);
    tab.webview.go_back(1);
    tab.assert_notice("Back");

    let visibility = |state: &str| {
        spin_for(&tab.servo_test, state, || {
            tab.run("document.visibilityState") == Some(JSValue::String(state.into()))
        });
    };
    tab.webview.hide();
    visibility("hidden");
    let asked_at = Instant::now();
    tab.webview.show();
    visibility("visible");
    if !press_at_once(&tab, asked_at) {
        return;
    }
    spin_a_while(&tab.servo_test);
    assert_eq!(tab.sent(), [BODY]);

    tab.press_enter();
    tab.wait_for("answer");
    assert_eq!(tab.sent(), [BODY, BODY]);
}

#[test]
fn test_the_embedder_is_asked_before_the_button_sends_the_form() {
    let tab = Tab::send_the_form_and_leave(0);
    tab.webview.go_back(1);
    tab.assert_notice("Back");

    let answer = tab.url.join("/answer").unwrap();
    tab.delegate.deny_navigations.set(true);
    tab.delegate.navigations.borrow_mut().clear();
    tab.press_the_button();
    spin_a_while(&tab.servo_test);
    assert_eq!(*tab.delegate.navigations.borrow(), [answer]);
    assert_eq!(tab.sent(), [BODY], "refused by the embedder");

    tab.delegate.deny_navigations.set(false);
    tab.press_the_button();
    tab.wait_for("answer");
    assert_eq!(tab.sent(), [BODY, BODY]);
}

/// A tab whose notice has just crashed: the page shown for the crash may not be there yet.
fn with_a_crashed_notice() -> Tab {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.session_history_max_length = 0;
        preferences.dom_servo_helpers_enabled = true;
        let opts = Opts {
            hard_fail: false,
            ..Default::default()
        };
        builder.preferences(preferences).opts(opts)
    });
    servo_test.servo().setup_logging();
    let tab = Tab::showing_in(Rc::new(servo_test), "/form?answer");
    tab.run("document.forms[0].submit()");
    tab.wait_for("answer");
    tab.load("/away");
    tab.wait_for("away");
    tab.webview.go_back(1);
    tab.assert_notice("Back");

    // The panic reaches the constellation through the log. The hook goes back to what it was,
    // so that a failure after the crash is printed.
    std::panic::set_hook(Box::new(|info| log::error!("{info}")));
    tab.webview
        .evaluate_javascript("ServoTestUtils.panic()", |_| {});
    // The script thread that panics reads the debug symbols for its backtrace before it tells
    // anyone. The first time in a process, that can take more than 10 s on a busy machine. The
    // test runner gives these tests longer (`.config/nextest.toml`).
    let limit = Duration::from_secs(90);
    spin_within(&tab.servo_test, limit, "the crash", || {
        tab.delegate.crashes.get() > 0
    });
    let _ = std::panic::take_hook();
    tab
}

/// The process of the notice itself crashes. Reload of the page shown for the crash brings the
/// notice back, with what its button sends.
#[test]
fn test_a_reload_after_the_notice_crashed_keeps_the_form() {
    let tab = with_a_crashed_notice();
    spin_for(&tab.servo_test, "the page shown for the crash", || {
        tab.run("document.body.textContent.includes('Servo crashed!')") ==
            Some(JSValue::Boolean(true))
    });

    tab.webview.reload();
    spin_for(&tab.servo_test, "the notice after the crash", || {
        tab.run("document.title") == Some(JSValue::String(NOTICE.into()))
    });
    tab.assert_notice("Reload after the crash");

    tab.press_the_button();
    tab.wait_for("answer");
    spin_a_while(&tab.servo_test);
    assert_eq!(tab.sent(), [BODY, BODY]);
}

/// Reload, asked for before the page shown for the crash is there, brings the notice back as
/// sandboxed as it was: it is not the site's page (issue #926).
#[test]
fn test_a_reload_at_once_after_the_notice_crashed_keeps_it_sandboxed() {
    let tab = with_a_crashed_notice();

    tab.webview.reload();
    spin_for(&tab.servo_test, "the notice after the crash", || {
        tab.run("document.title") == Some(JSValue::String(NOTICE.into()))
    });
    tab.assert_notice("Reload at once after the crash");

    tab.press_the_button();
    tab.wait_for("answer");
    spin_a_while(&tab.servo_test);
    assert_eq!(tab.sent(), [BODY, BODY]);
}

#[test]
fn test_enter_on_the_button_sends_the_form() {
    let tab = Tab::send_the_form_and_leave(0);
    tab.webview.go_back(1);
    tab.assert_notice("Back");

    // A key that a script makes up is not the person's. Servo takes a script's key only by its
    // `code`, and only Space that way: its `key` is not read.
    tab.run(
        "const button = document.querySelector('button'); button.focus(); \
         button.dispatchEvent(new KeyboardEvent('keydown', {code: 'Space', bubbles: true}))",
    );
    spin_a_while(&tab.servo_test);
    assert_eq!(tab.sent(), [BODY], "a script's key");

    tab.press_enter();
    tab.wait_for("answer");
    spin_a_while(&tab.servo_test);
    assert_eq!(tab.sent(), [BODY, BODY], "Enter");
}

#[test]
fn test_a_screen_reader_can_press_the_button() {
    let tab = Tab::send_the_form_and_leave(0);
    tab.webview.go_back(1);
    tab.assert_notice("Back");

    tab.press_as_a_screen_reader();
    tab.wait_for("answer");
    spin_a_while(&tab.servo_test);
    assert_eq!(tab.sent(), [BODY, BODY]);
}

#[test]
fn test_a_press_that_loses_to_the_persons_load_does_not_use_up_the_button() {
    // Printed if the test runner ends the test: how far it came, and when.
    let start = Instant::now();
    let reached = |step: &str| eprintln!("{step} after {:?}", start.elapsed());
    let tab = Tab::send_the_form_and_leave(0);
    tab.webview.go_back(1);
    tab.wait_for(NOTICE);
    assert_eq!(tab.sent(), [BODY]);
    reached("the notice");

    // The person asks for an address whose answer, in the end, shows nothing.
    tab.load("/nothing");
    spin_for(&tab.servo_test, "the request", || {
        !tab.methods("/nothing").is_empty()
    });
    tab.press_the_button();
    spin_a_while(&tab.servo_test);
    assert_eq!(tab.sent(), [BODY], "while the other load was on the way");
    reached("the first press");

    ANSWER_NOTHING.store(true, Ordering::SeqCst);
    spin_a_while(&tab.servo_test);
    tab.press_the_button();
    reached("the second press");
    tab.wait_for("answer");
    assert_eq!(tab.sent(), [BODY, BODY]);
}

#[test]
fn test_the_button_after_a_fragment_keeps_the_entries() {
    let tab = Tab::showing("/form?answer", 0);
    tab.run("document.forms[0].submit()");
    tab.wait_for("answer");
    tab.run("location.hash = 'part'");
    spin_for(&tab.servo_test, "the fragment", || {
        tab.webview
            .url()
            .is_some_and(|url| url.fragment() == Some("part"))
    });
    tab.webview.reload();
    tab.wait_for(NOTICE);
    tab.press_the_button();
    tab.wait_for("answer");
    tab.run("window.mark = 'sent'");
    tab.webview.go_back(1);
    spin_for(&tab.servo_test, "the entry before", || {
        tab.webview.can_go_forward()
    });
    spin_a_while(&tab.servo_test);
    assert_eq!(tab.webview.page_title().as_deref(), Some("answer"));
    assert_eq!(tab.run("window.mark"), Some(JSValue::String("sent".into())));
    assert_eq!(tab.sent(), [BODY, BODY]);
}

#[test]
fn test_no_way_through_the_history_sends_a_form_again() {
    let tab = Tab::send_the_form_and_leave(0);

    tab.run("history.back()");
    tab.assert_notice("history.back()");
    tab.webview.reload();
    tab.assert_notice("Reload of the notice");
    tab.webview.go_back(1);
    tab.wait_for("form");
    tab.webview.go_forward(1);
    tab.assert_notice("Forward");
}

#[test]
fn test_reload_of_an_answer_does_not_send_the_form_again() {
    let servo_test = Rc::new(servo_test(20));
    for way in ["", "location.reload()", "history.go(0)"] {
        let tab = Tab::showing_in(servo_test.clone(), "/form?answer");
        tab.run("document.forms[0].submit()");
        tab.wait_for("answer");
        if way.is_empty() {
            tab.webview.reload();
        } else {
            tab.run(way);
        }
        tab.assert_notice(way);
        assert_eq!(tab.methods("/answer"), ["POST"], "{way}");
        tab.press_the_button();
        tab.wait_for("answer");
        assert_eq!(tab.sent(), [BODY, BODY], "{way}");
    }
}

#[test]
fn test_a_page_after_a_redirect_is_loaded_again_without_the_form() {
    let servo_test = Rc::new(servo_test(0));
    for action in ["moved", "found", "redirect", "chain"] {
        let tab = Tab::showing_in(servo_test.clone(), &format!("/form?{action}"));
        tab.run("document.forms[0].submit()");
        tab.wait_for("page");
        // The second redirect of the chain keeps the method: after the first it is GET.
        assert_eq!(tab.methods("/page"), ["GET"], "{action}");
        tab.load("/away");
        tab.wait_for("away");
        tab.webview.go_back(1);
        tab.wait_for("page");
        assert_eq!(tab.methods("/page"), ["GET", "GET"], "{action}");
        assert_eq!(tab.sent().len(), 1, "{action}");
    }
}

#[test]
fn test_going_back_in_a_frame_does_not_send_the_form_again() {
    let tab = Tab::showing("/holder", 0);
    tab.wait_for_frame("form");
    tab.run("frames[0].document.forms[0].submit()");
    tab.wait_for_frame("answer");
    tab.run("frames[0].location.href = '/away'");
    tab.wait_for_frame("away");

    tab.webview.go_back(1);
    tab.wait_for_notice_in_frame();
    spin_a_while(&tab.servo_test);
    assert_eq!(tab.sent(), [BODY]);

    // In a frame the form is not sent again, wherever the person clicks.
    tab.press_the_button();
    spin_a_while(&tab.servo_test);
    assert_eq!(tab.sent(), [BODY]);
}

#[test]
fn test_reload_of_an_answer_in_a_frame_does_not_send_the_form_again() {
    let tab = Tab::showing("/holder", 20);
    tab.wait_for_frame("form");
    tab.run("frames[0].document.forms[0].submit()");
    tab.wait_for_frame("answer");
    tab.run("frames[0].location.reload()");
    tab.wait_for_notice_in_frame();
    spin_a_while(&tab.servo_test);
    assert_eq!(tab.sent(), [BODY]);

    // In a frame the form is not sent again, wherever the person clicks.
    tab.press_the_button();
    spin_a_while(&tab.servo_test);
    assert_eq!(tab.sent(), [BODY]);
}

#[test]
fn test_the_button_sends_the_form_once() {
    let tab = Tab::showing("/form?slow", 0);
    tab.run("document.forms[0].submit()");
    tab.wait_for("slow");
    tab.load("/away");
    tab.wait_for("away");
    tab.webview.go_back(1);
    tab.wait_for(NOTICE);

    // Pressed again while the answer is on the way.
    tab.press_the_button();
    tab.press_the_button();
    tab.wait_for("slow");
    spin_a_while(&tab.servo_test);
    assert_eq!(tab.sent(), [BODY, BODY]);
}

#[test]
fn test_a_tab_opened_at_the_address_of_an_answer_sends_no_form() {
    let tab = Tab::send_the_form_and_leave(20);
    let webview = WebViewBuilder::new(
        tab.servo_test.servo(),
        tab.servo_test.rendering_context.clone(),
    )
    .delegate(Rc::new(WebViewDelegateImpl::default()))
    .url(tab.url.join("/answer").unwrap())
    .build();
    spin_for(&tab.servo_test, "the restored tab", || {
        webview.page_title().as_deref() == Some("answer")
    });
    assert_eq!(tab.methods("/answer"), ["POST", "GET"]);
}
