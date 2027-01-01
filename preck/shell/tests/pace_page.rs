// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of the picture clock in the engine (issue #1224): the page hears what waits of
//! the pointer before a button is pressed and before another tab comes to the front, a minimised
//! window is given no picture and its animations stand, and both go on when it is shown. A server
//! on the loopback address serves one page, which notes what it is told. The test says what the
//! screen is, so it needs no display.
//!
//! The engine starts once in a process, so this is one test.

use std::cell::Cell;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

#[path = "support/processes.rs"]
mod processes;

use dpi::PhysicalSize;
use preck_shell::engine::{Engine, PageButton};
use preck_shell::pace::Screen;
use url::Url;

const PAGE: &str = r#"<!doctype html>
<html><head><title>noting</title><style>html, body { margin: 0; height: 100% }</style><script>
var told = [];
var pictures = 0;
addEventListener('mousemove', (event) => told.push('move ' + event.clientX));
addEventListener('mousedown', (event) => told.push('down ' + event.clientX));
// Each picture changes the page, so that the engine has something to draw.
requestAnimationFrame(function next() {
  document.body.textContent = ++pictures;
  requestAnimationFrame(next);
});
</script></head><body></body></html>"#;

/// The most pictures that an animation is given in a second while the clock is held. The engine
/// has a timer of its own for a page that no picture has come for: a message to the script thread,
/// such as the test's question, sets it, and it gives one picture 20 or 30 ms later. A slow machine
/// may still deliver a few messages in that second. An animation that does not wait for the clock is
/// given dozens.
const BY_MESSAGES: u64 = 5;

/// The screen that the test says the window is on. While it is held, its next picture does not
/// come, so the clock starts none.
#[derive(Default)]
struct Fake {
    held: AtomicBool,
    hidden: AtomicBool,
}

impl Screen for Fake {
    fn rate(&self) -> Option<f64> {
        Some(100.0)
    }

    fn hidden(&self) -> bool {
        self.hidden.load(Ordering::SeqCst)
    }

    fn wait(&self) -> bool {
        while self.held.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(1));
        }
        false
    }
}

thread_local! {
    static WOKEN_HERE: Cell<u64> = const { Cell::new(0) };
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

/// Runs the engine as the window does: each picture that is ready is taken. An animating page asks
/// the clock for its next picture only when one is painted.
fn spin_for(engine: &Engine, time: Duration) {
    let started = Instant::now();
    while started.elapsed() < time {
        engine.spin();
        let _ = engine.take_frame();
        thread::sleep(Duration::from_millis(5));
    }
}

/// Runs the engine and takes no picture, so that one is left ready.
fn leave_a_frame(engine: &Engine) {
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(300) {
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

fn read(engine: &Engine, script: &str) -> String {
    engine.read(script);
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(60) {
        engine.spin();
        if let Some(text) = engine.take_read().into_iter().next() {
            return text;
        }
        thread::sleep(Duration::from_millis(5));
    }
    panic!("the page did not answer {script:?}");
}

/// What the page was told of the pointer since this was last asked.
fn told(engine: &Engine) -> Vec<String> {
    spin_for(engine, Duration::from_millis(500));
    read(engine, "told.splice(0).join()")
        .split(',')
        .filter(|told| !told.is_empty())
        .map(str::to_owned)
        .collect()
}

/// How many pictures the page's animation has been given.
fn pictures(engine: &Engine) -> u64 {
    read(engine, "String(pictures)")
        .parse()
        .expect("a number of pictures")
}

/// Holds the screen's next picture back, once the clock has come to wait for it.
fn hold(engine: &Engine, screen: &Fake) {
    screen.held.store(true, Ordering::SeqCst);
    spin_for(engine, Duration::from_millis(200));
}

fn takes_a_frame(engine: &Engine) -> bool {
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(30) {
        engine.spin();
        if engine.take_frame().is_some() {
            return true;
        }
        thread::sleep(Duration::from_millis(5));
    }
    false
}

#[test]
fn the_engine_keeps_to_the_windows_picture_clock() {
    processes::as_asked();

    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || serve(listener));
    let address = Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap();

    // Each thread counts its own wake-ups, so the test sees those that its own calls made.
    let wake = || WOKEN_HERE.set(WOKEN_HERE.get() + 1);
    let mut engine = Engine::new(wake, PhysicalSize::new(800, 600), 1.0, address.clone())
        .expect("the engine starts");
    let screen = Arc::new(Fake::default());
    engine.clock().set_screen(screen.clone());
    load(&engine);
    assert!(takes_a_frame(&engine), "no first picture");

    // The animation runs on the window's clock: with the screen's picture held back, it stands.
    let before = engine.clock().ticks();
    spin_for(&engine, Duration::from_millis(200));
    assert!(engine.clock().ticks() > before, "the clock does not run");
    hold(&engine, &screen);
    let stood = pictures(&engine);
    spin_for(&engine, Duration::from_secs(1));
    let drawn = pictures(&engine) - stood;
    assert!(
        drawn <= BY_MESSAGES,
        "not on the window's clock: {drawn} pictures"
    );
    screen.held.store(false, Ordering::SeqCst);
    told(&engine);

    // Three moves and then a press: the newest place comes before the press, and nothing of the
    // pointer after it.
    hold(&engine, &screen);
    // The first of them is given at once, and the window is woken for it before the call is
    // back: no picture of the clock is waited for (issue #2540).
    let woken = WOKEN_HERE.get();
    engine.mouse_moved(10.0, 100.0);
    assert!(
        WOKEN_HERE.get() > woken,
        "not woken for an input that was given"
    );
    engine.mouse_moved(20.0, 100.0);
    engine.mouse_moved(30.0, 100.0);
    engine.mouse_button(true, PageButton::Left, 30.0, 100.0);
    // The page takes in what it was given while the clock still stands, so that a move that
    // was not given before the press cannot take an earlier one's place in the page's queue.
    spin_for(&engine, Duration::from_millis(500));
    screen.held.store(false, Ordering::SeqCst);
    let said = told(&engine);
    let press = said.iter().position(|told| told == "down 30");
    let press = press.unwrap_or_else(|| panic!("no press: {said:?}"));
    assert_eq!(press + 1, said.len(), "after the press: {said:?}");
    assert_eq!(
        said[..press].last().map(String::as_str),
        Some("move 30"),
        "before the press: {said:?}"
    );
    engine.mouse_button(false, PageButton::Left, 30.0, 100.0);
    told(&engine);

    // Another tab: what waits was for the page that is left.
    let other = engine.open_tab(address);
    hold(&engine, &screen);
    engine.mouse_moved(40.0, 100.0);
    engine.mouse_moved(50.0, 100.0);
    engine.select_tab(other);
    screen.held.store(false, Ordering::SeqCst);
    load(&engine);
    spin_for(&engine, Duration::from_millis(300));
    engine.select_tab(0);
    let said = told(&engine);
    assert_eq!(
        said.last().map(String::as_str),
        Some("move 50"),
        "the tab that was left: {said:?}"
    );

    // Minimised: a picture that the engine has ready is not taken, and the animation stands.
    assert!(takes_a_frame(&engine), "no picture of the tab");
    leave_a_frame(&engine);
    screen.hidden.store(true, Ordering::SeqCst);
    assert!(
        engine.take_frame().is_none(),
        "a picture of a hidden window"
    );
    // The window then hides the page too, as here. Without that the script thread's own timer
    // goes on running the animation, though nothing is drawn.
    engine.set_minimised(true);
    spin_for(&engine, Duration::from_millis(200));
    let stood = pictures(&engine);
    spin_for(&engine, Duration::from_secs(1));
    // A hidden page's animation runs no callbacks, whatever messages come. One picture is let
    // through.
    let drawn = pictures(&engine) - stood;
    assert!(drawn <= 1, "pictures while hidden: {drawn} pictures");
    assert!(
        engine.take_frame().is_none(),
        "a picture of a hidden window"
    );

    // Shown: both go on.
    screen.hidden.store(false, Ordering::SeqCst);
    engine.set_minimised(false);
    assert!(takes_a_frame(&engine), "no picture after it was shown");
    spin_for(&engine, Duration::from_secs(1));
    // More than the messages alone give.
    assert!(
        pictures(&engine) > stood + BY_MESSAGES,
        "the animation does not go on"
    );
}
