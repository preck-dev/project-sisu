// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of the menu of the right mouse button and of a page's file field (issue #2492,
//! `docs/design/ux/page-menu.md`): pages of a server of its own on the loopback address are
//! pressed, as the window presses them, and what they ask the window for is answered as the
//! window answers it. It needs no display. With `PRECK_SHELL_TEST_MULTIPROCESS` set it runs
//! with the pages in content processes.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

#[path = "support/processes.rs"]
mod processes;

use dpi::PhysicalSize;
use preck_shell::engine::{Engine, MenuAsk, PageButton};
use preck_shell::file_request::FileRequest;
use servo::{Code, ContextMenuAction, Key, KeyState, KeyboardEvent, Location, Modifiers, NamedKey};
use url::Url;

fn serve(listener: TcpListener) {
    for stream in listener.incoming().flatten() {
        thread::spawn(move || answer(stream));
    }
}

fn answer(mut stream: TcpStream) {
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
    // What the chosen files hold, as the title.
    let read = "document.querySelector('input').onchange = async e => {\
                const all = [];\
                for (const file of e.target.files) {\
                all.push(file.name + '=' + await file.text()); }\
                document.title = 'got ' + all.sort().join(','); };";
    let body = match path.as_str() {
        "/link" => page("link", "<a href='/child'>go</a>", ""),
        "/keeps" => page(
            "keeps",
            "<a href='/child'>go</a>",
            "oncontextmenu = e => { e.preventDefault(); document.title = 'asked'; };",
        ),
        "/field" => page("field", "<input value='words'>", ""),
        "/file" => page("file", "<input type=file accept='.txt,image/png'>", read),
        "/files" => page("files", "<input type=file multiple>", read),
        "/folder" => page("folder", "<input type=file webkitdirectory>", read),
        "/itself" => page(
            "itself",
            "<input type=file>",
            "document.querySelector('input').click(); document.title = 'tried';",
        ),
        "/child" => page("child", "", ""),
        _ => String::new(),
    };
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// A page whose one control fills the whole of it, so that a press anywhere is on it.
fn page(title: &str, body: &str, script: &str) -> String {
    format!(
        "<!doctype html><html><head><meta charset=utf-8><title>{title}</title><style>\
         a, input {{ position: fixed; inset: 0; width: 100%; height: 100%; display: block }}\
         input::file-selector-button {{ width: 100%; height: 100% }}\
         </style></head><body>{body}<script>{script}</script></body></html>"
    )
}

fn work(engine: &Engine, time: Duration) {
    let started = Instant::now();
    while started.elapsed() < time {
        engine.spin();
        engine.take_frame();
        thread::sleep(Duration::from_millis(10));
    }
}

fn wait_for<T>(engine: &Engine, what: &str, mut found: impl FnMut(&Engine) -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        work(engine, Duration::from_millis(20));
        if let Some(found) = found(engine) {
            return found;
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "waiting for {what}; the page's title is {:?}",
            engine.page().title
        );
    }
}

fn titled(engine: &Engine, expected: &str) {
    wait_for(engine, expected, |engine| {
        (engine.page().title.as_deref() == Some(expected)).then_some(())
    });
}

fn show(engine: &Engine, url: Url, expected: &str) {
    engine.load(url);
    wait_for(engine, expected, |engine| {
        let page = engine.page();
        (page.title.as_deref() == Some(expected) && page.loaded).then_some(())
    });
    work(engine, Duration::from_secs(1));
}

/// A press and a release as the window passes them on.
fn press(engine: &Engine, button: PageButton) {
    let input = engine.mouse_button(true, button, 100.0, 100.0);
    engine.give_leave(input, false);
    engine.mouse_button(false, button, 100.0, 100.0);
}

fn menu(engine: &Engine) -> MenuAsk {
    wait_for(engine, "the menu", Engine::menu_ask)
}

fn no_menu(engine: &Engine) {
    work(engine, Duration::from_secs(2));
    assert!(engine.menu_ask().is_none(), "no menu");
}

fn key(engine: &Engine, key: NamedKey, code: Code, modifiers: Modifiers, state: KeyState) {
    let input = engine.key(KeyboardEvent::new_without_event(
        state,
        Key::Named(key),
        code,
        Location::Standard,
        modifiers,
        false,
        false,
    ));
    if state == KeyState::Down {
        engine.give_leave(input, false);
    }
}

fn file_request(engine: &Engine) -> FileRequest {
    wait_for(engine, "the file request", Engine::take_file_request)
}

#[test]
fn a_page_has_the_menu_of_the_right_button_and_asks_for_files() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || serve(listener));
    let address = |name: &str| Url::parse(&format!("http://127.0.0.1:{port}/{name}")).unwrap();

    let folder = tempfile::tempdir().expect("a folder");
    let one = folder.path().join("one.txt");
    let two = folder.path().join("two.txt");
    std::fs::write(&one, "1").unwrap();
    std::fs::write(&two, "2").unwrap();

    processes::as_asked();
    let engine = Engine::with_blocker(
        || {},
        PhysicalSize::new(800, 600),
        1.0,
        address("link"),
        None,
        None,
        false,
    )
    .expect("the engine starts");

    // A link: the menu knows its address, and a choice opens it in a tab, behind.
    show(&engine, address("link"), "link");
    press(&engine, PageButton::Right);
    let asked = menu(&engine);
    assert_eq!(asked.facts.link, Some(address("child")));
    assert_eq!(asked.facts.page, Some(address("link")));
    assert_eq!(engine.select_number(), Some(asked.number));
    engine.menu_act(asked.number, ContextMenuAction::OpenLinkInNewWebView);
    let tab = wait_for(&engine, "the tab", |engine| engine.take_new_tabs().pop()).1;
    assert!(!tab.front, "behind");
    assert!(engine.menu_ask().is_none());

    // A page that has a menu of its own keeps it; with Shift the person's comes all the same.
    show(&engine, address("keeps"), "keeps");
    press(&engine, PageButton::Right);
    titled(&engine, "asked");
    no_menu(&engine);
    show(&engine, address("keeps"), "keeps");
    let shift = |state| {
        key(
            &engine,
            NamedKey::Shift,
            Code::ShiftLeft,
            Modifiers::SHIFT,
            state,
        );
    };
    shift(KeyState::Down);
    press(&engine, PageButton::Right);
    let asked = menu(&engine);
    shift(KeyState::Up);
    assert_eq!(engine.page().title.as_deref(), Some("keeps"), "not asked");
    engine.dismiss_menu(asked.number);
    assert!(engine.menu_ask().is_none());

    // The Menu key in a field, and Shift+F10.
    show(&engine, address("field"), "field");
    press(&engine, PageButton::Left);
    for (named, code, modifiers) in [
        (NamedKey::ContextMenu, Code::ContextMenu, Modifiers::empty()),
        (NamedKey::F10, Code::F10, Modifiers::SHIFT),
    ] {
        key(&engine, named, code, modifiers, KeyState::Down);
        key(&engine, named, code, modifiers, KeyState::Up);
        let asked = menu(&engine);
        assert!(asked.facts.editable, "{named:?}");
        engine.dismiss_menu(asked.number);
    }

    // A script's click opens no dialog.
    show(&engine, address("itself"), "tried");
    work(&engine, Duration::from_secs(2));
    assert!(engine.take_file_request().is_none());

    // The window has its own record of the person's presses, and the page's process has no say
    // in it: without one there is no dialog and no menu, also right after a press on the page
    // before.
    show(&engine, address("field"), "field");
    press(&engine, PageButton::Left);
    show(&engine, address("file"), "file");
    for button in [PageButton::Left, PageButton::Right] {
        engine.mouse_button(true, button, 100.0, 100.0);
        engine.mouse_button(false, button, 100.0, 100.0);
    }
    work(&engine, Duration::from_secs(2));
    assert!(engine.take_file_request().is_none(), "no dialog");
    assert!(engine.menu_ask().is_none(), "no menu");

    // One file: the page gets what was chosen.
    show(&engine, address("file"), "file");
    press(&engine, PageButton::Left);
    let asked = file_request(&engine);
    assert!(!asked.multiple && !asked.folder);
    assert_eq!(asked.kinds[..2], ["txt", "png"]);
    engine.answer_files(asked.number, Some(vec![one.clone()]));
    titled(&engine, "got one.txt=1");

    // Nothing chosen: the page keeps what it had.
    press(&engine, PageButton::Left);
    let asked = file_request(&engine);
    engine.answer_files(asked.number, None);
    work(&engine, Duration::from_secs(1));
    assert_eq!(engine.page().title.as_deref(), Some("got one.txt=1"));

    // Several.
    show(&engine, address("files"), "files");
    press(&engine, PageButton::Left);
    let asked = file_request(&engine);
    assert!(asked.multiple);
    engine.answer_files(asked.number, Some(vec![one, two]));
    titled(&engine, "got one.txt=1,two.txt=2");

    // A folder.
    show(&engine, address("folder"), "folder");
    press(&engine, PageButton::Left);
    let asked = file_request(&engine);
    assert!(asked.folder);
    engine.answer_files(asked.number, Some(vec![folder.path().to_owned()]));
    // The names alone: `webkitRelativePath` is behind the engine's setting for the entries API,
    // which is off.
    titled(&engine, "got one.txt=1,two.txt=2");
}
