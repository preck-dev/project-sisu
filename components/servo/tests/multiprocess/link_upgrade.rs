// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `upgrade-insecure-requests` of a page holds for its links, also in a new tab (issue #1436).

use std::cell::{Cell, RefCell};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use servo::{
    CreateNewWebViewRequest, InputEvent, Key, KeyState, KeyboardEvent, LinkLoad, LoadStatus,
    MouseButton, NamedKey, WebView, WebViewBuilder, WebViewDelegate,
};
use servo_config::opts;
use url::Url;
use webrender_api::units::DevicePoint;

use crate::common::{ServoTest, click_at_point, wait_for_webview_scene_to_be_up_to_date};
use crate::{first_page_seen, page_limit, spin_for_at_most};

tests![
    test_link_upgrade_in_one_process,
    test_link_upgrade_in_several_processes,
    test_link_upgrade_private_in_one_process,
    test_link_upgrade_private_in_several_processes,
    test_link_upgrade_other_kind_in_one_process,
    test_link_upgrade_other_kind_in_several_processes,
];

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
            .delegate(Rc::new(Painter))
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

/// Only paints, for a page that a page opened.
struct Painter;

impl WebViewDelegate for Painter {
    fn notify_new_frame_ready(&self, webview: WebView) {
        webview.paint();
    }
}

/// Answers one connection and notes what came: `https` for a TLS handshake, which this server
/// cannot go on with, else `http <path>`, and `referer <path>` too if the request names one.
///
/// `/from?<csp>&<target>&<to>` has one link, over all of it: to `/to/x` of its own address
/// (`same`), of another host (`elsewhere`), or to `/return` of another host (`back`). `/return`
/// upgrades its own requests and links to `/to/x` of the first host. `/to/x` shows `/picture`.
fn answer(mut stream: TcpStream, port: u16, log: &Mutex<Vec<String>>) {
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
    let target = request.split(' ').nth(1).unwrap_or_default();
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    log.lock()
        .expect("not poisoned")
        .push(format!("http {path}"));
    if request.to_ascii_lowercase().contains("\r\nreferer:") {
        log.lock()
            .expect("not poisoned")
            .push(format!("referer {path}"));
    }

    let mut header = "";
    let parts: Vec<_> = query.split('&').collect();
    let link = match (path, &parts[..]) {
        ("/from", &[csp, target, to]) => {
            if csp == "upgrade" {
                header = "Content-Security-Policy: upgrade-insecure-requests\r\n";
            }
            let href = match to {
                "elsewhere" => format!("http://127.0.0.1:{port}/to/x"),
                "back" => format!("http://127.0.0.1:{port}/return"),
                _ => "/to/x".to_owned(),
            };
            Some((href, target.to_owned()))
        },
        ("/return", _) => {
            header = "Content-Security-Policy: upgrade-insecure-requests\r\n";
            Some((format!("http://localhost:{port}/to/x"), String::new()))
        },
        _ => None,
    };
    // The icon keeps the page from asking for one, which would be upgraded as well.
    let mut body = "<!DOCTYPE html><link rel=icon href='data:,'>".to_owned();
    if path == "/to/x" {
        body.push_str("<img src='/picture'>");
    }
    if let Some((href, target)) = link {
        body = format!(
            "{body}<a href='{href}' target='{target}' style='position:fixed;inset:0'>link</a>"
        );
    }
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
         Connection: close\r\n{header}\r\n{body}",
        body.len()
    );
}

/// A server for one case, so that nothing late from another case is noted.
fn serve() -> (u16, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("0.0.0.0:0").expect("a port");
    let port = listener.local_addr().expect("an address").port();
    let log = Arc::new(Mutex::new(Vec::new()));
    let server_log = log.clone();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let log = server_log.clone();
            thread::spawn(move || answer(stream, port, &log));
        }
    });
    (port, log)
}

#[derive(Clone, Copy)]
enum Click {
    Left,
    Middle,
    WithControl,
    /// A middle click whose link the embedder opens itself.
    Window,
}

/// With `other_kind`, the embedder opens the link in an ordinary `WebView` for a private page,
/// and in a private one for an ordinary page: nothing of the page may go with it.
fn link_upgrade(multiprocess: bool, privates: &[bool], other_kind: bool) {
    let servo_test = Rc::new(ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        builder.opts(opts)
    }));
    servo_test.set_deadline(Duration::from_secs(120));

    let delegate = Rc::new(Opener {
        servo_test: servo_test.clone(),
        window: Default::default(),
        middle_links: Default::default(),
        opened: Default::default(),
    });
    let loaded = |webview: &WebView, at: &str| {
        spin_for_at_most(&servo_test, page_limit(Duration::from_secs(10)), || {
            webview.url().is_none_or(|url| url.path() != at) ||
                webview.load_status() != LoadStatus::Complete
        });
        first_page_seen();
        wait_for_webview_scene_to_be_up_to_date(&servo_test, webview);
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

    use Click::{Left, Middle, Window, WithControl};
    let mut found = Vec::new();
    let mut expected = Vec::new();
    let same_kind = [
        ("upgrade", "", "same", Left, "https"),
        ("upgrade", "", "same", Middle, "https"),
        ("upgrade", "", "same", WithControl, "https"),
        ("upgrade", "_blank", "same", Left, "https"),
        ("upgrade", "", "same", Window, "https"),
        // Another host is not upgraded, in a new tab as in the same one, and neither is what
        // its page asks for.
        ("upgrade", "", "elsewhere", Left, "http /picture"),
        ("upgrade", "", "elsewhere", Middle, "http /picture"),
        ("upgrade", "", "elsewhere", Window, "http /picture"),
        ("", "", "same", Middle, "http /to/x"),
        ("", "", "same", Window, "http /to/x"),
        // The new tab keeps the hosts for what it loads next.
        ("upgrade", "", "back", Left, "https"),
        ("upgrade", "", "back", Middle, "https"),
        ("upgrade", "", "back", Window, "https"),
    ];
    let crossing = [("upgrade", "", "back", Window, "http /to/x")];
    let cases: &[_] = if other_kind { &crossing } else { &same_kind };
    for (&private, &(csp, target, to, click, asked)) in privates
        .iter()
        .flat_map(|private| cases.iter().map(move |case| (private, case)))
    {
        let (port, log) = serve();
        let from = Url::parse(&format!("http://localhost:{port}/from?{csp}&{target}&{to}"))
            .expect("an address");
        delegate.window.set(matches!(click, Window));
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .private(private)
            .url(from)
            .build();
        loaded(&webview, "/from");
        let button = match click {
            Middle | Window => MouseButton::Auxiliary,
            Left | WithControl => MouseButton::Primary,
        };
        if matches!(click, WithControl) {
            press_control(&webview, KeyState::Down);
        }
        click_at_point(&webview, DevicePoint::new(50., 50.), button);
        if matches!(click, WithControl) {
            press_control(&webview, KeyState::Up);
        }

        let mut tab = None;
        if matches!(click, Window) {
            spin_for_at_most(&servo_test, Duration::from_secs(10), || {
                delegate.middle_links.borrow().is_empty()
            });
            let (url, link) = delegate.middle_links.borrow_mut().pop().expect("a link");
            tab = Some(
                WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
                    .delegate(delegate.clone())
                    .private(private != other_kind)
                    .opened_by_link(link)
                    .url(url)
                    .build(),
            );
        }
        if to == "back" {
            if matches!(click, Middle) {
                spin_for_at_most(&servo_test, Duration::from_secs(10), || {
                    delegate.opened.borrow().is_empty()
                });
                tab = delegate.opened.borrow_mut().pop();
            }
            // The `WebView`s share the rendering context: a click reaches only the one shown.
            if let Some(tab) = &tab {
                webview.hide();
                tab.show();
            }
            let next = tab.as_ref().unwrap_or(&webview);
            loaded(next, "/return");
            click_at_point(next, DevicePoint::new(50., 50.), MouseButton::Primary);
        }

        // What the server was asked for by the last link; on another host, for its picture.
        let wanted = if to == "elsewhere" {
            "http /picture"
        } else {
            "http /to/x"
        };
        let last = || {
            log.lock()
                .expect("not poisoned")
                .iter()
                .find(|asked| *asked == "https" || *asked == wanted)
                .cloned()
        };
        spin_for_at_most(&servo_test, Duration::from_secs(10), || last().is_none());
        let case = (private, csp, target, to, click as u8);
        // The embedder's tab names the first page only if that page's link may say so.
        let checked = to == "back" && matches!(click, Window);
        let named = checked &&
            log.lock()
                .expect("not poisoned")
                .contains(&"referer /return".to_owned());
        found.push((case, last(), named));
        expected.push((
            case,
            Some(asked.to_owned()),
            checked && !private && !other_kind,
        ));
        delegate.opened.borrow_mut().clear();
    }

    assert_eq!(found, expected);
}

fn test_link_upgrade_in_one_process() {
    link_upgrade(false, &[false], false);
}

fn test_link_upgrade_in_several_processes() {
    link_upgrade(true, &[false], false);
}

fn test_link_upgrade_private_in_one_process() {
    link_upgrade(false, &[true], false);
}

fn test_link_upgrade_private_in_several_processes() {
    link_upgrade(true, &[true], false);
}

fn test_link_upgrade_other_kind_in_one_process() {
    link_upgrade(false, &[false, true], true);
}

fn test_link_upgrade_other_kind_in_several_processes() {
    link_upgrade(true, &[false, true], true);
}
