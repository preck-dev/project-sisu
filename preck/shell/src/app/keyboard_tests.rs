// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Where the keyboard is after the address field has been used (issue #2607). A server on the
//! loopback address serves pages with a field that a script of the page chooses, and holds one of
//! them back until the test lets it go.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::process::Command as Process;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iced::keyboard::{Event, Key, Location, Modifiers, key};

use super::*;
use crate::start_page::StartPage;

const RUN: &str = "PRECK_SHELL_KEYBOARD_RUN";

/// What the page in front says of itself: its title, whether it has the focus, and what its
/// field holds.
const SAY: &str = "document.title + ' ' + document.hasFocus() + ' [' + \
                   (document.getElementById('f')?.value ?? '') + '] ' + document.activeElement.tagName";

/// The pages that the server holds back until this is `true`.
type Gate = Arc<Mutex<bool>>;

fn answer(mut stream: TcpStream, gate: Gate) {
    let mut reader = BufReader::new(stream.try_clone().expect("a second handle"));
    let mut request = String::new();
    let _ = reader.read_line(&mut request);
    let mut line = String::new();
    while reader.read_line(&mut line).unwrap_or(0) > 0 && !line.trim().is_empty() {
        line.clear();
    }
    let path = request.split_whitespace().nth(1).unwrap_or("/").to_owned();
    if path.starts_with("/slow") {
        while !*gate.lock().unwrap() {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    if path.starts_with("/nothing") {
        let _ = write!(
            stream,
            "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n"
        );
        return;
    }
    let name = path.trim_start_matches('/');
    let page = format!(
        "<!doctype html><title>{name}</title><input id=\"f\"><p id=\"end\">end</p>\
         <script>document.getElementById('f').focus(); window.seen = ''; \
         window.up = ''; addEventListener('keydown', e => seen += e.key + ' ', true); \
         addEventListener('keyup', e => up += e.key + ' ', true)</script>"
    );
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{page}",
        page.len()
    );
}

fn spin(app: &mut App, time: Duration) {
    let started = Instant::now();
    while started.elapsed() < time {
        let _ = app.update(Message::Wake);
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn wait_for(app: &mut App, what: &str, done: impl Fn(&App) -> bool) {
    let started = Instant::now();
    while !done(app) {
        assert!(started.elapsed() < Duration::from_secs(60), "{what}");
        spin(app, Duration::from_millis(10));
    }
}

fn engine(app: &App) -> &Engine {
    app.engine.as_ref().expect("an engine")
}

fn loaded(app: &mut App, title: &str) {
    wait_for(app, title, |app| {
        let page = engine(app).page();
        page.loaded && page.title.as_deref() == Some(title) && !engine(app).awaits_document()
    });
    spin(app, Duration::from_millis(300));
}

fn say(app: &mut App) -> String {
    ask(app, SAY)
}

/// The keys that the page in front was given the press of since the last time of asking.
fn seen(app: &mut App) -> String {
    ask(
        app,
        "(() => { const s = window.seen; window.seen = ''; return s; })()",
    )
}

fn ask(app: &mut App, script: &str) -> String {
    spin(app, Duration::from_millis(300));
    let _ = engine(app).take_read();
    engine(app).read(script);
    let started = Instant::now();
    loop {
        if let Some(text) = engine(app).take_read().into_iter().next() {
            return text;
        }
        assert!(started.elapsed() < Duration::from_secs(60), "no answer");
        spin(app, Duration::from_millis(5));
    }
}

/// A key is pressed or let go, as the window hears of it for the page.
fn page_key(app: &mut App, key: Key, code: key::Code, pressed: bool, repeat: bool) {
    let physical_key = key::Physical::Code(code);
    let text = match &key {
        Key::Character(text) if pressed => Some(text.clone()),
        _ => None,
    };
    let event = if pressed {
        Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key,
            location: Location::Standard,
            modifiers: Modifiers::empty(),
            text,
            repeat,
        }
    } else {
        Event::KeyReleased {
            key: key.clone(),
            modified_key: key,
            physical_key,
            location: Location::Standard,
            modifiers: Modifiers::empty(),
        }
    };
    let _ = app.update(Message::PageKey(event));
}

/// A key is pressed and let go.
fn tap(app: &mut App, key: Key, code: key::Code) {
    page_key(app, key.clone(), code, true, false);
    page_key(app, key, code, false, false);
}

fn type_letter(app: &mut App, letter: &str) {
    tap(app, Key::Character(letter.into()), key::Code::KeyA);
}

/// The address is typed in the field and sent with Enter, which the page hears of too.
fn enter(app: &mut App, address: &str) {
    let _ = app.run(Command::FocusAddress);
    let _ = app.update(Message::AddressEdited(address.to_owned()));
    let _ = app.update(Message::Command(Command::GoToAddress));
    tap(app, Key::Named(key::Named::Enter), key::Code::Enter);
}

/// Escape is pressed as the window reads it; the page hears of the same press afterwards.
fn escape_down(app: &mut App, repeat: bool) {
    let _ = app.update(Message::Key(crate::commands::Shortcut {
        ctrl: false,
        alt: false,
        shift: false,
        key: crate::commands::Key::Escape,
    }));
    let key = Key::Named(key::Named::Escape);
    page_key(app, key, key::Code::Escape, true, repeat);
}

fn escape_up(app: &mut App) {
    let key = Key::Named(key::Named::Escape);
    page_key(app, key, key::Code::Escape, false, false);
}

fn escape(app: &mut App) {
    escape_down(app, false);
    escape_up(app);
}

/// A window that shows the page `old`, with the server that serves it.
fn start() -> (App, String, Gate, tempfile::TempDir) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
    let server = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let gate = Gate::default();
    let held = gate.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let gate = held.clone();
            std::thread::spawn(move || answer(stream, gate));
        }
    });

    let folder = tempfile::tempdir().expect("a folder");
    let options = Options {
        profile: Some(folder.path().to_owned()),
        address: Some(format!("{server}/old")),
        ..Options::default()
    };
    let (app, _) = App::boot_as(options, WindowKind::Ordinary);
    assert!(app.engine.is_some(), "{:?}", app.problem);
    (app, server, gate, folder)
}

fn one_run() {
    let (mut app, server, gate, _folder) = start();

    // A window that the system opens without the keyboard does not count as focused.
    loaded(&mut app, "old");
    let _ = app.update(Message::Opened(window::Id::unique()));
    assert!(!app.focused);
    assert_eq!(say(&mut app), "old false [] INPUT");
    let _ = app.update(Message::WindowFocused);
    assert!(app.focused);
    assert_eq!(say(&mut app), "old true [] INPUT");
    // What is typed in the page reaches its field.
    type_letter(&mut app, "x");
    assert_eq!(say(&mut app), "old true [x] INPUT");
    // One that the system has already given the keyboard keeps it.
    let _ = app.update(Message::Opened(window::Id::unique()));
    assert!(app.focused);

    // Enter: the keyboard is in the page, and what is typed while the next one is on its way
    // does not go into a field of the old one.
    let _ = seen(&mut app);
    enter(&mut app, &format!("{server}/slow"));
    assert_eq!(app.focus, Focus::Page);
    assert_eq!(app.access_state().focus, Focus::Page);
    spin(&mut app, Duration::from_millis(300));
    type_letter(&mut app, "a");
    assert_eq!(say(&mut app), "old false [x] INPUT");
    assert_eq!(seen(&mut app), "");
    *gate.lock().unwrap() = true;
    loaded(&mut app, "slow");
    type_letter(&mut app, "b");
    assert_eq!(say(&mut app), "slow true [b] INPUT");

    // Escape with nothing to put back and nothing to stop leaves the field for the page; with
    // an edited address it puts that back first.
    let _ = app.run(Command::FocusAddress);
    let _ = app.update(Message::AddressEdited("half".to_owned()));
    escape(&mut app);
    escape(&mut app);
    assert_eq!(app.focus, Focus::Address);
    // That press, held down and repeated, is not the page's; the next one is.
    let _ = seen(&mut app);
    escape_down(&mut app, false);
    assert_eq!(app.focus, Focus::Page);
    escape_down(&mut app, true);
    escape_up(&mut app);
    assert_eq!(seen(&mut app), "");
    escape(&mut app);
    assert_eq!(seen(&mut app), "Escape ");

    // The same with another key that the person gave Cancel.
    app.loaded
        .borrow_mut()
        .profile
        .keys
        .insert(Command::Cancel.name().to_owned(), vec!["F9".to_owned()]);
    let _ = app.run(Command::FocusAddress);
    let f9 = Key::Named(key::Named::F9);
    let _ = app.update(Message::Chord("F9".to_owned()));
    assert_eq!(app.focus, Focus::Page);
    tap(&mut app, f9.clone(), key::Code::F9);
    assert_eq!(seen(&mut app), "");
    tap(&mut app, f9, key::Code::F9);
    assert_eq!(seen(&mut app), "F9 ");
    app.loaded
        .borrow_mut()
        .profile
        .keys
        .remove(Command::Cancel.name());

    // Escape while the next page is on its way stops it, and the old one has the keyboard.
    *gate.lock().unwrap() = false;
    enter(&mut app, &format!("{server}/slower"));
    spin(&mut app, Duration::from_millis(300));
    assert!(engine(&app).awaits_document());
    let _ = seen(&mut app);
    escape(&mut app);
    assert!(!engine(&app).awaits_document());
    assert!(say(&mut app).starts_with("slow true "));
    assert_eq!(seen(&mut app), "");
    *gate.lock().unwrap() = true;

    // A click on the old page means that page.
    *gate.lock().unwrap() = false;
    enter(&mut app, &format!("{server}/slowest"));
    let _ = app.page_event(PageEvent::Button {
        button: iced::mouse::Button::Left,
        pressed: true,
        point: iced::Point::ORIGIN,
    });
    assert!(!engine(&app).awaits_document());
    *gate.lock().unwrap() = true;
    loaded(&mut app, "slowest");

    // So does a person who goes back to the address field.
    *gate.lock().unwrap() = false;
    enter(&mut app, &format!("{server}/slow-again"));
    let _ = app.run(Command::FocusAddress);
    assert!(!engine(&app).awaits_document());
    *gate.lock().unwrap() = true;
    loaded(&mut app, "slow-again");
    enter(&mut app, &format!("{server}/slowest"));
    loaded(&mut app, "slowest");

    // A typed place within the page shown is loaded anew: the old page waits like any other.
    *gate.lock().unwrap() = false;
    let _ = seen(&mut app);
    enter(&mut app, &format!("{server}/slowest#end"));
    spin(&mut app, Duration::from_millis(300));
    assert!(engine(&app).awaits_document());
    type_letter(&mut app, "q");
    assert_eq!(say(&mut app), "slowest false [] INPUT");
    assert_eq!(seen(&mut app), "");
    *gate.lock().unwrap() = true;
    loaded(&mut app, "slowest");
    // Where in the page it is, is the page's affair: a place named in the address can take it.
    assert!(say(&mut app).starts_with("slowest true "));

    // Addresses that bring no new document do not keep the keyboard from the page.
    enter(&mut app, &format!("{server}/nothing"));
    wait_for(&mut app, "no content", |app| !engine(app).awaits_document());
    assert!(say(&mut app).starts_with("slowest true "));
    enter(&mut app, "about:blank");
    wait_for(&mut app, "a blank page", |app| {
        !engine(app).awaits_document()
    });

    // An address that cannot be loaded: the page that says so has the keyboard.
    let closed = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    enter(&mut app, &format!("http://{closed}/"));
    wait_for(&mut app, "the failure", |app| {
        app.ours().is_some() && !engine(app).awaits_document()
    });
    spin(&mut app, Duration::from_millis(300));
    // The keyboard is on that page: on its first button.
    assert_eq!(app.focus, Focus::Stop(0));
    // One that is refused stays in the field, with what is wrong with it.
    enter(&mut app, "mailto:someone@example.org");
    assert_eq!(app.focus, Focus::Address);

    // A search and a suggestion. The search goes to a proxy that is not there.
    enter(&mut app, "two words");
    assert_eq!(app.focus, Focus::Page);
    enter(&mut app, &format!("{server}/old"));
    loaded(&mut app, "old");
    let _ = app.run(Command::FocusAddress);
    let _ = app.update(Message::AddressEdited("slow".to_owned()));
    let _ = app.move_suggestion(true);
    assert!(
        app.suggestions
            .as_ref()
            .is_some_and(|panel| panel.chosen().is_some())
    );
    let _ = app.update(Message::Command(Command::GoToAddress));
    assert_eq!(app.focus, Focus::Page);

    // A page of the window's own has the keyboard too.
    enter(&mut app, strings::settings::ADDRESS);
    assert_eq!(app.focus, Focus::Page);

    // A new tab has the keyboard in the address field, and Escape leaves it there.
    let _ = app.run(Command::NewTab);
    assert!(matches!(
        app.tabs.active().content,
        Content::Start(StartPage::NewTab)
    ));
    assert_eq!(app.focus, Focus::Address);
    escape(&mut app);
    assert_eq!(app.focus, Focus::Address);
    enter(&mut app, &format!("{server}/first"));
    assert_eq!(app.focus, Focus::Page);
    loaded(&mut app, "first");
    type_letter(&mut app, "c");
    assert_eq!(say(&mut app), "first true [c] INPUT");
}

/// The keys that the page in front was given the release of.
fn let_go(app: &mut App) -> String {
    ask(
        app,
        "(() => { const s = window.up; window.up = ''; return s; })()",
    )
}

/// Enter goes down, or repeats, as the window hears of it from each of its listeners.
fn enter_down(app: &mut App, repeat: bool) {
    let _ = app.update(Message::Key(crate::commands::Shortcut {
        ctrl: false,
        alt: false,
        shift: false,
        key: crate::commands::Key::Enter,
    }));
    let _ = app.update(Message::Chord("Enter".to_owned()));
    let key = Key::Named(key::Named::Enter);
    page_key(app, key, key::Code::Enter, true, repeat);
}

fn enter_up(app: &mut App) {
    let key = Key::Named(key::Named::Enter);
    page_key(app, key, key::Code::Enter, false, false);
}

/// Enter in the address field, as a person presses it: the field says so first, then the window
/// hears of the press, which repeats while the key is held, and of the release.
fn press_enter(app: &mut App) {
    let _ = app.update(Message::AddressSubmitted);
    enter_down(app, false);
    enter_down(app, true);
    enter_up(app);
}

fn a_switch_to_tab() {
    let (mut app, _server, _gate, _folder) = start();
    loaded(&mut app, "old");
    let _ = app.update(Message::WindowFocused);
    let old = app.tabs.active().id;
    let _ = seen(&mut app);
    let _ = let_go(&mut app);

    let _ = app.run(Command::NewTab);
    let _ = app.update(Message::AddressEdited("old".to_owned()));
    for _ in 0..10 {
        let chosen = app.suggestions.as_ref().and_then(|panel| panel.chosen());
        if chosen.is_some_and(|row| row.tab == Some(old)) {
            break;
        }
        let _ = app.move_suggestion(true);
    }
    press_enter(&mut app);
    assert_eq!(app.tabs.active().id, old);
    assert_eq!(app.focus, Focus::Page);
    assert_eq!(seen(&mut app), "");
    assert_eq!(let_go(&mut app), "");
    // The next press is the page's.
    tap(&mut app, Key::Named(key::Named::Enter), key::Code::Enter);
    assert_eq!(seen(&mut app), "Enter ");
    assert_eq!(let_go(&mut app), "Enter ");
}

fn settings_in_another_tab() {
    let (mut app, _server, _gate, _folder) = start();
    loaded(&mut app, "old");
    let _ = app.update(Message::WindowFocused);
    let old = app.tabs.active().id;
    let _ = app.run(Command::NewTab);
    enter(&mut app, strings::settings::ADDRESS);
    let settings = app.tabs.active().id;
    let place = app.tabs.place_of(old).expect("the first tab");
    let _ = app.show_tab(place);
    // A row that shows whether it was pressed has the keyboard of the page of settings.
    let page = app.settings.as_mut().expect("the page of settings");
    page.focus = SettingsStop::Filter;
    assert!(!page.leaves);

    let _ = app.run(Command::FocusAddress);
    let _ = app.update(Message::AddressEdited(
        strings::settings::ADDRESS.to_owned(),
    ));
    // Looked at after the press and after its repeat: two presses of this row undo each other.
    let _ = app.update(Message::AddressSubmitted);
    enter_down(&mut app, false);
    assert_eq!(app.tabs.active().id, settings);
    assert!(!app.settings.as_ref().expect("still there").leaves);
    enter_down(&mut app, true);
    assert!(!app.settings.as_ref().expect("still there").leaves);
    enter_up(&mut app);
    // The next press is the row's.
    enter_down(&mut app, false);
    enter_up(&mut app);
    assert!(app.settings.as_ref().expect("still there").leaves);
}

fn a_release_that_never_comes() {
    let (mut app, _server, _gate, _folder) = start();
    loaded(&mut app, "old");
    let _ = app.update(Message::WindowFocused);
    let _ = seen(&mut app);

    // Escape leaves the field for the page, and the window loses the focus while it is held.
    let _ = app.run(Command::FocusAddress);
    escape_down(&mut app, false);
    assert_eq!(app.focus, Focus::Page);
    let _ = app.update(Message::WindowUnfocused);
    let _ = app.update(Message::WindowFocused);
    escape(&mut app);
    assert_eq!(seen(&mut app), "Escape ");

    // The same after an Escape that closed a drop-down list.
    app.select_took = Some(crate::commands::Shortcut {
        ctrl: false,
        alt: false,
        shift: false,
        key: crate::commands::Key::Escape,
    });
    let _ = app.update(Message::WindowUnfocused);
    let _ = app.update(Message::WindowFocused);
    escape(&mut app);
    assert_eq!(seen(&mut app), "Escape ");
}

/// A press or a release as the window's one listener sends it.
fn heard(app: &mut App, key: key::Named, code: key::Code, pressed: bool) {
    let key = Key::Named(key);
    let physical_key = key::Physical::Code(code);
    let event = if pressed {
        Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key,
            location: Location::Standard,
            modifiers: Modifiers::empty(),
            text: None,
            repeat: false,
        }
    } else {
        Event::KeyReleased {
            key: key.clone(),
            modified_key: key,
            physical_key,
            location: Location::Standard,
            modifiers: Modifiers::empty(),
        }
    };
    let _ = app.update(Message::Keyboard(event));
}

/// The release follows the press at once, as when both waited for a busy window.
fn a_release_right_behind_its_press() {
    let (mut app, _server, _gate, _folder) = start();
    loaded(&mut app, "old");
    let _ = app.update(Message::WindowFocused);
    let old = app.tabs.active().id;
    let _ = app.run(Command::NewTab);
    enter(&mut app, strings::settings::ADDRESS);
    let settings = app.tabs.active().id;
    let place = app.tabs.place_of(old).expect("the first tab");
    let _ = app.show_tab(place);
    let page = app.settings.as_mut().expect("the page of settings");
    page.focus = SettingsStop::Filter;

    let enter_key = |app: &mut App| {
        heard(app, key::Named::Enter, key::Code::Enter, true);
        heard(app, key::Named::Enter, key::Code::Enter, false);
    };
    let _ = app.run(Command::FocusAddress);
    let _ = app.update(Message::AddressEdited(
        strings::settings::ADDRESS.to_owned(),
    ));
    // What was said before is over when the address is sent.
    app.downloads_said = Some("a.zip finished".to_owned());
    let _ = app.update(Message::AddressSubmitted);
    assert_eq!(app.downloads_said, None);
    enter_key(&mut app);
    assert_eq!(app.tabs.active().id, settings);
    assert!(!app.settings.as_ref().expect("still there").leaves);
    // The next press is the row's.
    enter_key(&mut app);
    assert!(app.settings.as_ref().expect("still there").leaves);

    let place = app.tabs.place_of(old).expect("the first tab");
    let _ = app.show_tab(place);
    let _ = seen(&mut app);
    let escape_key = |app: &mut App| {
        heard(app, key::Named::Escape, key::Code::Escape, true);
        heard(app, key::Named::Escape, key::Code::Escape, false);
    };
    let _ = app.run(Command::FocusAddress);
    escape_key(&mut app);
    assert_eq!(app.focus, Focus::Page);
    assert_eq!(seen(&mut app), "");
    escape_key(&mut app);
    assert_eq!(seen(&mut app), "Escape ");
}

/// The engine is one for each process, so each test runs in one of its own. What would leave
/// this computer goes to a port where nothing listens.
fn alone(test: &str, run: fn()) {
    if std::env::var_os(RUN).is_some() {
        run();
        return;
    }
    let status = Process::new(std::env::current_exe().expect("this program"))
        .args([
            "--exact",
            &format!("app::keyboard_tests::{test}"),
            "--nocapture",
        ])
        .env(RUN, "1")
        .env("http_proxy", "http://127.0.0.1:9")
        .env("https_proxy", "http://127.0.0.1:9")
        .env("no_proxy", "127.0.0.1")
        .status()
        .expect("started");
    assert!(status.success(), "the run failed");
}

#[test]
fn the_keyboard_follows_a_typed_address_into_the_page() {
    alone(
        "the_keyboard_follows_a_typed_address_into_the_page",
        one_run,
    );
}

#[test]
fn enter_that_switches_to_a_tab_is_not_given_to_its_page() {
    alone(
        "enter_that_switches_to_a_tab_is_not_given_to_its_page",
        a_switch_to_tab,
    );
}

#[test]
fn enter_that_brings_settings_forward_presses_nothing_there() {
    alone(
        "enter_that_brings_settings_forward_presses_nothing_there",
        settings_in_another_tab,
    );
}

#[test]
fn a_release_that_waited_with_its_press_is_heard_after_it() {
    alone(
        "a_release_that_waited_with_its_press_is_heard_after_it",
        a_release_right_behind_its_press,
    );
}

#[test]
fn a_key_whose_release_never_comes_is_not_missed_the_next_time() {
    alone(
        "a_key_whose_release_never_comes_is_not_missed_the_next_time",
        a_release_that_never_comes,
    );
}
