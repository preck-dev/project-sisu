// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of the tabs that a page asks for (issue #2490, `docs/design/ux/new-tabs.md`):
//! pages of a server of its own on the loopback address are clicked, as the window clicks them,
//! and the tabs that they ask for are taken and placed as the window does it. It needs no display.
//! With `PRECK_SHELL_TEST_MULTIPROCESS` set it runs with the pages in content processes.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

#[path = "support/processes.rs"]
mod processes;

use accesskit::{Action, ActionRequest, Role};
use dpi::PhysicalSize;
use preck_shell::engine::{Engine, PageButton};
use preck_shell::site_state::Seen;
use preck_shell::window_kind::WindowKind;
use servo::{Key, KeyState, KeyboardEvent};
use url::Url;

fn serve(listener: TcpListener) {
    let port = listener.local_addr().expect("the port").port();
    for stream in listener.incoming().flatten() {
        thread::spawn(move || answer(stream, port));
    }
}

fn answer(mut stream: TcpStream, port: u16) {
    let mut reader = BufReader::new(stream.try_clone().expect("a second handle"));
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    let target = request_line.split_whitespace().nth(1).unwrap_or("/");
    let path = target.split('?').next().unwrap_or("/").to_owned();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
    }
    let body = match path.as_str() {
        "/unasked" => page(
            "unasked",
            "",
            "document.title = window.open('/child') === null ? 'refused' : 'opened';",
        ),
        // A page whose only script is in a frame of its own site, or of another one.
        "/own-frame" => page(
            "own-frame",
            "<iframe src='/asks'></iframe>",
            "onmessage = e => document.title = e.data;",
        ),
        "/other-frame" => page(
            "other-frame",
            &format!("<iframe src='http://localhost:{port}/asks'></iframe>"),
            "onmessage = e => document.title = e.data;",
        ),
        "/asks" => page(
            "asks",
            "",
            "parent.postMessage(window.open('/child') === null ? 'refused' : 'opened', '*');",
        ),
        "/on-key" => page(
            "on-key",
            "",
            "onkeydown = () => document.title = \
             window.open('/child') === null ? 'refused' : 'opened';",
        ),
        "/link" => page("link", "<a href='/child' target='_blank'>go</a>", ""),
        "/form" => page(
            "form",
            "<form action='/child' target='_blank'><button>go</button></form>",
            "",
        ),
        "/signin-from" => page(
            "signin-from",
            "<button>go</button>",
            "onmessage = e => document.title = 'heard ' + e.data;\
             document.querySelector('button').onclick = () => window.open('/signin');",
        ),
        "/signin" => page(
            "signin",
            "",
            "opener.postMessage('signed in', '*'); window.close();",
        ),
        "/noopener" => page(
            "noopener",
            "<button>go</button>",
            "document.querySelector('button').onclick = () => {\
             const w = window.open('/child', '_blank', 'noopener');\
             document.title = w === null ? 'no handle' : 'a handle'; };",
        ),
        "/blob" => page(
            "blob",
            "<button>go</button>",
            "document.querySelector('button').onclick = () => window.open(URL.createObjectURL(\
             new Blob(['<title>preview</title>'], {type: 'text/html'})));",
        ),
        "/twice" => page(
            "twice",
            "<button>go</button>",
            "document.querySelector('button').onclick = () => {\
             const a = window.open('/child'); const b = window.open('/child');\
             document.title = (a !== null) + ' ' + (b !== null); };",
        ),
        // A frame of another site on the left half, a button of this page on the right.
        "/around" => format!(
            "<!doctype html><html><head><title>around</title><style>\
             iframe, button {{ position: fixed; top: 0; width: 50%; height: 100% }}\
             iframe {{ left: 0; border: 0 }} button {{ right: 0 }}</style></head>\
             <body><iframe src='http://localhost:{port}/inside'></iframe><button>go</button>\
             <script>const frame = document.querySelector('iframe').contentWindow;\
             document.querySelector('button').onclick = () => frame.postMessage('try', '*');\
             onmessage = e => {{ if (e.data === 'ask the page') window.open('/child');\
             else if (e.data === 'refused') {{ window.open('/child'); }}\
             else document.title = e.data; }};</script></body></html>"
        ),
        // Asks for a tab when the page around it says so, and at a click on it.
        "/inside" => page(
            "inside",
            "<button>go</button>",
            "onmessage = () => { if (window.open('/child') === null) \
             parent.postMessage('refused', '*'); else parent.postMessage('opened', '*'); };\
             document.querySelector('button').onclick = () => {\
             if (window.open('/child') === null) parent.postMessage('ask the page', '*'); };\
             onload = () => parent.postMessage('ready', '*');",
        ),
        // A frame of another site that, once clicked, asks for tabs without end.
        "/loop" => format!(
            "<!doctype html><html><head><title>loop</title><style>\
             iframe, button {{ position: fixed; top: 0; width: 50%; height: 100% }}\
             iframe {{ left: 0; border: 0 }} button {{ right: 0 }}</style></head>\
             <body><iframe src='http://localhost:{port}/looping'></iframe><button>go</button>\
             <script>document.querySelector('button').onclick = () => window.open('/child');\
             onmessage = e => document.title = e.data;</script></body></html>"
        ),
        "/looping" => page(
            "looping",
            "<button>go</button>",
            "document.querySelector('button').onclick = () =>\
             setInterval(() => window.open('/framed'), 1);\
             onload = () => parent.postMessage('looping', '*');",
        ),
        "/framed" => page("framed", "", ""),
        // Opens tabs from the choice in its list.
        "/select" => page(
            "select",
            "<select><option>one</option><option>go to</option></select>",
            "document.querySelector('select').onchange = () => {\
             const a = window.open('/child'); const b = window.open('/child');\
             document.title = (a !== null) + ' ' + (b !== null); };",
        ),
        // Asks for a tab two seconds after the press that opens its list.
        "/unchanged" => page(
            "unchanged",
            "<select><option>one</option><option>two</option></select>",
            "document.querySelector('select').onmousedown = () => setTimeout(() =>\
             document.title = window.open('/child') === null ? 'refused' : 'opened', 2000);",
        ),
        // Tries to open its list by itself, and takes away the one that a press opened.
        "/itself" => page(
            "itself",
            "<select><option>one</option><option>two</option></select>",
            "const s = document.querySelector('select');\
             s.focus(); s.click();\
             s.dispatchEvent(new MouseEvent('mousedown', {button: 0, bubbles: true}));\
             s.blur();\
             s.onmousedown = () => setTimeout(() => { s.remove();\
             document.title = window.open('/child') === null ? 'refused' : 'opened'; }, 500);",
        ),
        // A list in a frame of another site: the choice reaches that frame.
        "/select-around" => format!(
            "<!doctype html><html><head><title>select-around</title><style>\
             iframe {{ position: fixed; inset: 0; width: 100%; height: 100%; border: 0 }}\
             </style></head><body><iframe src='http://localhost:{port}/select-inside'></iframe>\
             <script>onmessage = e => document.title = e.data;</script></body></html>"
        ),
        "/select-inside" => page(
            "select-inside",
            "<select><option>one</option><option>go to</option></select>",
            "document.querySelector('select').onchange = () =>\
             parent.postMessage('asked ' + (window.open('/child') !== null), '*');\
             onload = () => parent.postMessage('ready', '*');",
        ),
        "/key" => page("key", "", "onkeyup = () => window.open('/child');"),
        "/child" => page(
            "child",
            "",
            "document.title = 'child ' + (opener === null ? 'alone' : 'opened');",
        ),
        _ => String::new(),
    };
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// A page whose one control fills the whole of it, so that a click anywhere is on it.
fn page(title: &str, body: &str, script: &str) -> String {
    format!(
        "<!doctype html><html><head><title>{title}</title><style>\
         a, button, select {{ position: fixed; inset: 0; width: 100%; height: 100%; display: block }}\
         </style></head><body>{body}<script>{script}</script></body></html>"
    )
}

/// Lets the engine work for this long.
fn work(engine: &Engine, time: Duration) {
    let started = Instant::now();
    while started.elapsed() < time {
        engine.spin();
        engine.take_frame();
        thread::sleep(Duration::from_millis(10));
    }
}

fn wait_for(engine: &Engine, what: &str, done: impl Fn(&Engine) -> bool) {
    let started = Instant::now();
    while !done(engine) {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "waiting for {what}"
        );
        work(engine, Duration::from_millis(20));
    }
}

fn title(engine: &Engine, index: usize) -> String {
    engine
        .page_of(index)
        .and_then(|page| page.title)
        .unwrap_or_default()
}

/// Loads `url` in the shown page and gives it time to be drawn, so that a click finds it.
fn show(engine: &Engine, url: Url, expected: &str) {
    engine.load(url);
    wait_for(engine, expected, |engine| {
        let page = engine.page();
        page.title.as_deref() == Some(expected) && page.loaded
    });
    work(engine, Duration::from_secs(1));
}

/// A press and a release as the window passes them on.
fn click(engine: &Engine, button: PageButton, behind: bool) {
    click_at(engine, button, behind, 100.0);
}

fn click_at(engine: &Engine, button: PageButton, behind: bool, x: f32) {
    let input = engine.mouse_button(true, button, x, 100.0);
    if button == PageButton::Left {
        engine.give_leave(input, behind);
    }
    engine.mouse_button(false, button, x, 100.0);
}

/// A press that opens the list of the shown page. Returns the number of the request.
fn open_list(engine: &Engine) -> u64 {
    click(engine, PageButton::Left, false);
    wait_for(engine, "the list", |engine| {
        engine.select_number().is_some()
    });
    engine.select_number().expect("a list")
}

/// Waits for one tab that the first page asks for, puts it second and shows it if it comes in
/// front. Says whether it did.
fn take_tab(engine: &mut Engine) -> bool {
    take_tab_of(engine, 0)
}

/// [`take_tab`] for the page of the tab `from`, which the new one comes after.
fn take_tab_of(engine: &mut Engine, from: usize) -> bool {
    let started = Instant::now();
    loop {
        work(engine, Duration::from_millis(20));
        let mut asked = engine.take_new_tabs();
        if let Some((opener, tab)) = asked.pop() {
            assert!(asked.is_empty(), "one tab");
            assert_eq!(opener, from);
            let front = tab.front;
            engine.adopt_tab(from + 1, tab);
            if front {
                engine.select_tab(from + 1);
            }
            return front;
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "no tab was asked for: {:?}",
            title(engine, from)
        );
    }
}

fn no_tab(engine: &Engine) {
    work(engine, Duration::from_secs(2));
    assert!(engine.take_new_tabs().is_empty(), "no tab is asked for");
}

/// Whether the first page was told of a refusal. It is not always the shown one.
fn blocked(engine: &Engine) -> bool {
    engine
        .take_seen_of(0)
        .iter()
        .any(|seen| matches!(seen, Seen::TabBlocked))
}

fn close_second(engine: &mut Engine) {
    engine.select_tab(0);
    assert!(engine.close_tab(1, 0));
}

#[test]
fn a_page_opens_a_tab_for_a_click_and_not_by_itself() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || serve(listener));
    let address = |name: &str| Url::parse(&format!("http://127.0.0.1:{port}/{name}")).unwrap();

    processes::as_asked();
    let mut engine = Engine::with_blocker(
        || {},
        PhysicalSize::new(800, 600),
        1.0,
        address("link"),
        None,
        None,
        false,
    )
    .expect("the engine starts");

    // Without a click: refused, and said.
    engine.take_seen();
    show(&engine, address("unasked"), "refused");
    no_tab(&engine);
    assert!(blocked(&engine));

    // A link with a target: in front, and with no opener.
    show(&engine, address("link"), "link");
    click(&engine, PageButton::Left, false);
    assert!(take_tab(&mut engine), "in front");
    wait_for(&engine, "the child", |engine| {
        title(engine, 1) == "child alone"
    });
    close_second(&mut engine);

    // With Ctrl held: behind.
    show(&engine, address("link"), "link");
    click(&engine, PageButton::Left, true);
    assert!(!take_tab(&mut engine), "behind");
    close_second(&mut engine);

    // The middle button: the window opens the link itself, and the request is not answered.
    show(&engine, address("link"), "link");
    engine.take_seen();
    click(&engine, PageButton::Middle, false);
    no_tab(&engine);
    assert!(!blocked(&engine), "nothing is said of it");
    assert_eq!(engine.take_middle_links().len(), 1);

    // A form with a target.
    show(&engine, address("form"), "form");
    click(&engine, PageButton::Left, false);
    assert!(take_tab(&mut engine));
    wait_for(&engine, "the answer to the form", |engine| {
        title(engine, 1).starts_with("child")
    });
    close_second(&mut engine);

    // A sign-in window speaks to its opener and closes itself.
    show(&engine, address("signin-from"), "signin-from");
    click(&engine, PageButton::Left, false);
    assert!(take_tab(&mut engine));
    let started = Instant::now();
    loop {
        work(&engine, Duration::from_millis(20));
        if engine.take_closed_by_page() == [1] {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(60), "it closes");
    }
    close_second(&mut engine);
    wait_for(&engine, "the word to the opener", |engine| {
        title(engine, 0) == "heard signed in"
    });

    // `noopener`.
    show(&engine, address("noopener"), "noopener");
    click(&engine, PageButton::Left, false);
    assert!(take_tab(&mut engine));
    wait_for(&engine, "the child", |engine| {
        title(engine, 1) == "child alone"
    });
    assert_eq!(title(&engine, 0), "no handle");
    close_second(&mut engine);

    // A preview at a `blob:` address.
    show(&engine, address("blob"), "blob");
    click(&engine, PageButton::Left, false);
    assert!(take_tab(&mut engine));
    wait_for(&engine, "the preview", |engine| {
        title(engine, 1) == "preview"
    });
    close_second(&mut engine);

    // One tab for each click.
    show(&engine, address("twice"), "twice");
    engine.take_seen();
    click(&engine, PageButton::Left, false);
    assert!(take_tab(&mut engine));
    wait_for(&engine, "both answers", |engine| {
        title(engine, 0) == "true false"
    });
    assert!(blocked(&engine));
    close_second(&mut engine);

    // A click beside a frame of another site is not the frame's: it is refused, and the page
    // that was clicked still has its tab.
    show(&engine, address("around"), "ready");
    engine.take_seen();
    click_at(&engine, PageButton::Left, false, 600.0);
    assert!(take_tab(&mut engine), "the page's own");
    assert!(blocked(&engine), "the frame's was refused");
    close_second(&mut engine);

    // A click in the frame is its own.
    show(&engine, address("link"), "link");
    show(&engine, address("around"), "ready");
    engine.take_seen();
    click_at(&engine, PageButton::Left, false, 100.0);
    assert!(take_tab(&mut engine), "the frame's");
    no_tab(&engine);
    assert!(!blocked(&engine));
    close_second(&mut engine);

    // A frame that was clicked once and asks without end does not get the next click that is
    // made around it, also with a request that was on its way when the click came.
    show(&engine, address("loop"), "looping");
    click_at(&engine, PageButton::Left, false, 100.0);
    assert!(take_tab(&mut engine), "the frame's one");
    close_second(&mut engine);
    work(&engine, Duration::from_millis(500));
    assert!(engine.take_new_tabs().is_empty(), "one for one click");
    click_at(&engine, PageButton::Left, false, 600.0);
    assert!(take_tab(&mut engine), "the page's own");
    wait_for(&engine, "the page's tab", |engine| {
        title(engine, 1) == "child opened"
    });
    no_tab(&engine);
    close_second(&mut engine);

    // A key that is held down is one act: its repeats do not take the leave's input away.
    show(&engine, address("key"), "key");
    let key = |state| KeyboardEvent::from_state_and_key(state, Key::Character("a".to_owned()));
    let input = engine.key(key(KeyState::Down));
    engine.give_leave(input, false);
    let mut held = key(KeyState::Down);
    held.event.repeat = true;
    engine.key(held);
    engine.key(key(KeyState::Up));
    assert!(take_tab(&mut engine), "in front");
    close_second(&mut engine);

    // A press by a screen reader is the person's act too.
    show(&engine, address("link"), "link");
    let tree = engine.start_page_tree().expect("a tree of the page");
    let mut link = None;
    let started = Instant::now();
    while link.is_none() {
        work(&engine, Duration::from_millis(20));
        for update in engine.take_tree_updates() {
            let found = update
                .nodes
                .iter()
                .find(|(_, node)| node.role() == Role::Link);
            if let Some((node, _)) = found {
                link = Some((update.tree_id, *node));
            }
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "no link in the tree of {tree:?}"
        );
    }
    let (target_tree, target_node) = link.expect("the link");
    engine.forward_page_action(ActionRequest {
        action: Action::Click,
        target_tree,
        target_node,
        data: None,
    });
    assert!(take_tab(&mut engine), "in front");
    close_second(&mut engine);

    // A choice in a list is the person's act, also long after the press that opened it: one tab.
    show(&engine, address("select"), "select");
    engine.take_seen();
    let list = open_list(&engine);
    work(&engine, Duration::from_secs(10));
    engine.answer_select(list, Some(vec![1]), false);
    assert!(take_tab(&mut engine), "in front");
    wait_for(&engine, "both answers", |engine| {
        title(engine, 0) == "true false"
    });
    assert!(blocked(&engine));
    no_tab(&engine);
    close_second(&mut engine);

    // A list that is closed without a choice, or with the entry that was chosen before, gives
    // nothing. The press is passed on without its own leave, to see only what the list gives.
    for chosen in [None, Some(vec![0])] {
        show(&engine, address("link"), "link");
        show(&engine, address("unchanged"), "unchanged");
        engine.mouse_button(true, PageButton::Left, 100.0, 100.0);
        engine.mouse_button(false, PageButton::Left, 100.0, 100.0);
        wait_for(&engine, "the list", |engine| {
            engine.select_number().is_some()
        });
        let list = engine.select_number().expect("a list");
        engine.answer_select(list, chosen, false);
        wait_for(&engine, "the refusal", |engine| {
            title(engine, 0) == "refused"
        });
        no_tab(&engine);
    }

    // A page does not open its list by itself, and one that it takes away gives nothing.
    show(&engine, address("itself"), "itself");
    assert!(engine.select_number().is_none(), "no list without a press");
    engine.mouse_button(true, PageButton::Left, 100.0, 100.0);
    engine.mouse_button(false, PageButton::Left, 100.0, 100.0);
    wait_for(&engine, "the refusal", |engine| {
        title(engine, 0) == "refused"
    });
    assert!(engine.select_number().is_none(), "the list is gone");
    no_tab(&engine);

    // The choice reaches the frame that holds the list, of another site. With Ctrl held: behind.
    show(&engine, address("select-around"), "ready");
    let list = open_list(&engine);
    work(&engine, Duration::from_secs(6));
    engine.answer_select(list, Some(vec![1]), true);
    assert!(!take_tab(&mut engine), "behind");
    wait_for(&engine, "the frame's answer", |engine| {
        title(engine, 0) == "asked true"
    });
    no_tab(&engine);
    close_second(&mut engine);

    // A site that is allowed opens without a click, behind.
    engine.set_popup_sites(&["127.0.0.1".to_owned()]);
    engine.load(address("unasked"));
    assert!(!take_tab(&mut engine), "never in front");
    wait_for(&engine, "the answer", |engine| title(engine, 0) == "opened");
    close_second(&mut engine);

    // The answer is the page's site's: its own frame has it, a frame of another site not.
    engine.load(address("own-frame"));
    assert!(!take_tab(&mut engine), "the own frame's, behind");
    wait_for(&engine, "the frame's answer", |engine| {
        title(engine, 0) == "opened"
    });
    close_second(&mut engine);
    engine.take_seen();
    show(&engine, address("other-frame"), "refused");
    no_tab(&engine);
    assert!(blocked(&engine));

    // Taking the site off the list counts at once, in a page that is open already.
    let press = |engine: &Engine| {
        let a = || Key::Character("a".to_owned());
        engine.key(KeyboardEvent::from_state_and_key(KeyState::Down, a()));
        engine.key(KeyboardEvent::from_state_and_key(KeyState::Up, a()));
    };
    show(&engine, address("on-key"), "on-key");
    press(&engine);
    assert!(!take_tab(&mut engine), "allowed");
    wait_for(&engine, "the answer", |engine| title(engine, 0) == "opened");
    close_second(&mut engine);
    show(&engine, address("on-key"), "on-key");
    engine.set_popup_sites(&[]);
    press(&engine);
    wait_for(&engine, "the refusal", |engine| {
        title(engine, 0) == "refused"
    });
    no_tab(&engine);
    engine.set_popup_sites(&["127.0.0.1".to_owned()]);

    // A private page: the answer for the site does not hold there.
    engine.set_window_kind(WindowKind::Private);
    engine.open_tab(address("unasked"));
    engine.select_tab(1);
    wait_for(&engine, "the refusal", |engine| {
        title(engine, 1) == "refused"
    });
    no_tab(&engine);

    // A tab that a click in a private page opens is private.
    show(&engine, address("link"), "link");
    click(&engine, PageButton::Left, false);
    assert!(take_tab_of(&mut engine, 1), "in front");
    assert!(engine.is_private_tab(2), "private");
    assert!(!engine.is_private_tab(0));
}
