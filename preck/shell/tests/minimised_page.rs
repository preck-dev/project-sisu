// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of a minimised window (issue #990): the page that is shown is told that it is
//! hidden and keeps its size, no tab is shown while the window is minimised, and the page is told
//! that it is visible when the window comes back. A server on the loopback address serves one
//! page, which notes what it is told. It needs no display.
//!
//! It is also the test of the screen wake lock in the window (issue #1152): the screen is kept on
//! while the shown page holds a lock, and only then. A delegate that counts stands for the system.
//!
//! And it is the test of the window's focus (issue #2581), with one window and with two.
//!
//! The engine starts once in a process, so this is one test.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[path = "support/processes.rs"]
mod processes;

use dpi::PhysicalSize;
use preck_shell::engine::Engine;
use preck_shell::window_kind::WindowKind;
use servo::{WakeLockDelegate, WakeLockType};
use url::Url;

const PAGE: &str = r#"<!doctype html>
<html><head><title>noting</title><script>
var told = [];
document.addEventListener('visibilitychange', () => told.push(document.visibilityState));
addEventListener('resize', () => told.push('resize ' + innerWidth + 'x' + innerHeight));
var born = document.hasFocus();
var heard = [];
addEventListener('focus', () => heard.push('focus'));
addEventListener('blur', () => heard.push('blur'));
</script></head><body><input id="field"></body></html>"#;

/// What the page says of itself: whether it is visible, its size, and what it was told since
/// this was last asked.
const SAY: &str = "document.visibilityState + ' ' + innerWidth + 'x' + innerHeight + ' [' + \
                   told.splice(0).join() + ']'";

/// Whether the page has the focus, which element of it has the keyboard, and the `focus` and
/// `blur` that its window got since this was last asked.
const FOCUS: &str = "document.hasFocus() + ' ' + document.activeElement.id + ' [' + \
                     heard.splice(0).join() + ']'";

/// What the engine asked of the system, in order.
#[derive(Clone, Default)]
struct System(Arc<Mutex<Vec<&'static str>>>);

impl System {
    fn asked(&self) -> String {
        self.0.lock().unwrap().join(" ")
    }
}

impl WakeLockDelegate for System {
    fn acquire(&self, _: WakeLockType) -> Result<(), Box<dyn std::error::Error>> {
        self.0.lock().unwrap().push("on");
        Ok(())
    }

    fn release(&self, _: WakeLockType) -> Result<(), Box<dyn std::error::Error>> {
        self.0.lock().unwrap().push("off");
        Ok(())
    }
}

/// Waits until the system has been asked `expected`. A request for a permission that comes
/// meanwhile is allowed, as the window allows one for a wake lock.
fn wait_for_system(engine: &Engine, system: &System, expected: &str) {
    let started = Instant::now();
    while system.asked() != expected {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the system was asked {:?}, not {expected:?}",
            system.asked()
        );
        engine.spin();
        for ask in engine.take_permission_asks() {
            ask.allow();
        }
        thread::sleep(Duration::from_millis(5));
    }
}

/// The page in front asks for a lock.
fn lock(engine: &Engine) {
    engine.read("navigator.wakeLock.request('screen').then(() => {}); 'asked'");
    let started = Instant::now();
    loop {
        engine.spin();
        for ask in engine.take_permission_asks() {
            ask.allow();
        }
        if !engine.take_read().is_empty() {
            return;
        }
        assert!(started.elapsed() < Duration::from_secs(60), "no answer");
        thread::sleep(Duration::from_millis(5));
    }
}

fn serve(listener: TcpListener) {
    for stream in listener.incoming().flatten() {
        thread::spawn(move || answer(stream));
    }
}

fn answer(mut stream: TcpStream) {
    let mut reader = BufReader::new(stream.try_clone().expect("a second handle"));
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
    }
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{PAGE}",
        PAGE.len()
    );
}

fn spin_for(engine: &Engine, time: Duration) {
    let started = Instant::now();
    while started.elapsed() < time {
        engine.spin();
        thread::sleep(Duration::from_millis(5));
    }
}

fn load(engine: &Engine) {
    let started = Instant::now();
    while !(engine.page().loaded && engine.page().title.as_deref() == Some("noting")) {
        assert!(
            started.elapsed() < Duration::from_secs(90),
            "not loaded: {:?}",
            engine.page()
        );
        spin_for(engine, Duration::from_millis(50));
    }
}

/// What the page in front says, after it has had time to be told.
fn say(engine: &Engine) -> String {
    read(engine, SAY)
}

/// What `script` gives in the page in front, after it has had time to be told.
fn read(engine: &Engine, script: &str) -> String {
    spin_for(engine, Duration::from_millis(500));
    engine.read(script);
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(60) {
        engine.spin();
        if let Some(text) = engine.take_read().into_iter().next() {
            return text;
        }
        thread::sleep(Duration::from_millis(5));
    }
    panic!("the page did not answer");
}

#[test]
fn a_page_in_a_minimised_window_is_hidden_and_keeps_its_size() {
    processes::as_asked();

    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || serve(listener));
    let address = Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap();

    let system = System::default();
    let mut engine = Engine::with_keeper(
        || {},
        PhysicalSize::new(800, 600),
        1.0,
        address.clone(),
        None,
        false,
        Some(Box::new(system.clone())),
    )
    .expect("the engine starts");
    load(&engine);
    // What the page was told while it loaded does not count.
    say(&engine);
    assert_eq!(say(&engine), "visible 800x600 []");

    engine.set_minimised(true);
    assert_eq!(say(&engine), "hidden 800x600 [hidden]");
    engine.set_minimised(true);
    assert_eq!(say(&engine), "hidden 800x600 []");

    // Another tab that comes to the front is not shown either.
    let other = engine.open_tab(address.clone());
    engine.select_tab(other);
    load(&engine);
    let said = say(&engine);
    assert!(said.starts_with("hidden 800x600 "), "another tab: {said}");
    // Nor is the one that comes to the front because the shown one is closed.
    assert!(engine.close_tab(other, 0));
    assert_eq!(say(&engine), "hidden 800x600 []");

    engine.set_minimised(false);
    assert_eq!(say(&engine), "visible 800x600 [visible]");
    engine.set_minimised(false);
    assert_eq!(say(&engine), "visible 800x600 []");

    // The screen is kept on for the shown page, and no longer once the window is minimised.
    assert_eq!(system.asked(), "");
    lock(&engine);
    wait_for_system(&engine, &system, "on");
    engine.set_minimised(true);
    wait_for_system(&engine, &system, "on off");
    engine.set_minimised(false);
    lock(&engine);
    wait_for_system(&engine, &system, "on off on");
    // Nor once another tab is in front.
    let other = engine.open_tab(address.clone());
    engine.select_tab(other);
    wait_for_system(&engine, &system, "on off on off");

    focus_of_windows(&mut engine, address);
}

/// The focus of the window (issue #2581): the shown page of the window in front has it, and no
/// other page. The calls are those that the window makes for what the system says.
fn focus_of_windows(engine: &mut Engine, address: Url) {
    load(engine);
    read(engine, "document.getElementById('field').focus(); 'done'");
    read(engine, FOCUS);
    assert_eq!(read(engine, FOCUS), "true field []");

    // Another program comes to the front, and goes again.
    engine.set_window_focused(false);
    assert_eq!(read(engine, FOCUS), "false field [blur]");
    engine.set_window_focused(false);
    assert_eq!(read(engine, FOCUS), "false field []");
    engine.set_window_focused(true);
    assert_eq!(read(engine, FOCUS), "true field [focus]");

    // With the keyboard in the address line, the page is not told that it has it.
    engine.set_has_keyboard(false);
    assert_eq!(read(engine, FOCUS), "false field [blur]");
    engine.set_window_focused(false);
    engine.set_window_focused(true);
    assert_eq!(read(engine, FOCUS), "false field []");
    engine.set_has_keyboard(true);
    assert_eq!(read(engine, FOCUS), "true field [focus]");

    // A tab that was never in front has no focus, and none is given to it by showing it in a
    // window that has none.
    let behind = engine.open_tab(address.clone());
    let started = Instant::now();
    while !engine.page_of(behind).is_some_and(|page| page.loaded) {
        assert!(started.elapsed() < Duration::from_secs(90), "not loaded");
        spin_for(engine, Duration::from_millis(50));
    }
    engine.set_window_focused(false);
    engine.select_tab(behind);
    load(engine);
    assert_eq!(read(engine, "String(born)"), "false");
    assert_eq!(read(engine, FOCUS), "false  []");

    // Minimised, and back without the focus: still none. Then the focus comes.
    engine.set_minimised(true);
    assert_eq!(read(engine, FOCUS), "false  []");
    engine.set_minimised(false);
    assert_eq!(read(engine, FOCUS), "false  []");
    engine.set_window_focused(true);
    assert_eq!(read(engine, FOCUS), "true  [focus]");

    // Two windows: only the one in front has a page with the focus.
    let second = engine
        .another_window(
            PhysicalSize::new(800, 600),
            1.0,
            address,
            WindowKind::Ordinary,
        )
        .expect("a second window");
    engine.set_window_focused(false);
    load(&second);
    read(&second, FOCUS);
    assert_eq!(read(&second, FOCUS), "true  []");
    assert_eq!(read(engine, FOCUS), "false  [blur]");
    second.set_window_focused(false);
    engine.set_window_focused(true);
    assert_eq!(read(&second, FOCUS), "false  [blur]");
    assert_eq!(read(engine, FOCUS), "true  [focus]");
}
