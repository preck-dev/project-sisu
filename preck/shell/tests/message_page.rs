// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of when a site's message boxes are counted anew (rule PM6 of
//! `docs/design/ux/page-messages.md`, issue #2557): a load by the person that brings no new
//! document, to an address that answers 204 or 205, leaves a stopped site stopped. A server on
//! the loopback address serves the pages. It needs no display.
//!
//! The engine starts once in a process, so this is one test.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

#[path = "support/processes.rs"]
mod processes;

use dpi::PhysicalSize;
use preck_shell::engine::Engine;
use preck_shell::page_message::Shown;
use url::Url;

/// How long one step may take.
const STEP: Duration = Duration::from_secs(60);

/// Asks twice, and goes on to another document by itself when the server answers `/go`.
const ASKING: &str = r#"<!doctype html>
<html><head><title>asking</title></head><body><script>
fetch('/go' + location.search).then(() => { location.href = '/next'; });
alert('one');
alert('two');
document.title = 'ready';
</script></body></html>"#;

/// Asks once, as the document that the page made by itself.
const NEXT: &str = r#"<!doctype html>
<html><head><title>coming</title></head><body><script>
alert('three');
document.title = 'next';
</script></body></html>"#;

/// The answers to `/go` that the test lets the server give: those up to this number.
static LET_GO: AtomicUsize = AtomicUsize::new(0);
/// How many loads that bring no document the server has answered.
static NOTHING: AtomicUsize = AtomicUsize::new(0);

fn serve(listener: TcpListener) {
    for stream in listener.incoming().flatten() {
        thread::spawn(move || answer(stream));
    }
}

fn answer(mut stream: TcpStream) {
    let mut reader = BufReader::new(stream.try_clone().expect("a second handle"));
    let mut request = String::new();
    if reader.read_line(&mut request).unwrap_or(0) == 0 {
        return;
    }
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
    }
    let path = request.split_whitespace().nth(1).unwrap_or("/");
    let (status, body) = if let Some(number) = path.strip_prefix("/go?") {
        let number: usize = number.parse().expect("a number");
        let started = Instant::now();
        while LET_GO.load(Ordering::SeqCst) < number && started.elapsed() < STEP * 4 {
            thread::sleep(Duration::from_millis(10));
        }
        ("200 OK", "")
    } else if path == "/204" {
        ("204 No Content", "")
    } else if path == "/205" {
        ("205 Reset Content", "")
    } else if path.starts_with("/asking") {
        ("200 OK", ASKING)
    } else if path == "/next" {
        ("200 OK", NEXT)
    } else {
        ("200 OK", "")
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    if path == "/204" || path == "/205" {
        NOTHING.fetch_add(1, Ordering::SeqCst);
    }
}

fn spin_until(engine: &Engine, what: &str, mut done: impl FnMut() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(
            started.elapsed() < STEP,
            "no {what}: {:?}, {:?}",
            engine.page(),
            engine.page_message()
        );
        engine.spin();
        thread::sleep(Duration::from_millis(5));
    }
}

/// The box that the page waits for, once it has one.
fn box_of(engine: &Engine, text: &str) -> Shown {
    let mut shown = None;
    spin_until(engine, text, || {
        shown = engine.page_message().filter(|shown| shown.text == text);
        shown.is_some()
    });
    shown.expect("the box")
}

/// Loads the asking page as the person does, finds that its site may ask (again), and stops it.
fn load_and_stop(engine: &Engine, address: Url) {
    engine.load(address);
    let one = box_of(engine, "one");
    assert!(!one.offer, "the counts did not start again");
    engine.answer_page_message(one.number, true);
    let two = box_of(engine, "two");
    assert!(two.offer);
    engine.set_page_message(two.number, "", true);
    engine.answer_page_message(two.number, true);
    spin_until(engine, "ready page", || {
        engine.page().title.as_deref() == Some("ready")
    });
}

#[test]
fn only_a_new_document_of_the_persons_load_starts_the_counts_again() {
    processes::as_asked();

    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || serve(listener));
    let address =
        |path: &str| Url::parse(&format!("http://127.0.0.1:{port}{path}")).expect("an address");

    let engine = Engine::new(|| {}, PhysicalSize::new(800, 600), 1.0, address("/blank"))
        .expect("the engine starts");
    spin_until(&engine, "first page", || engine.page().loaded);

    for (round, nothing) in ["/204", "/205"].into_iter().enumerate() {
        let round = round + 1;
        load_and_stop(&engine, address(&format!("/asking?{round}")));

        let answered = NOTHING.load(Ordering::SeqCst);
        engine.load(address(nothing));
        spin_until(&engine, "answer with no document", || {
            NOTHING.load(Ordering::SeqCst) > answered && engine.pending_url().is_none()
        });
        // What the engine says of the end of the load has been heard.
        let heard = Instant::now();
        spin_until(&engine, "quiet", || {
            heard.elapsed() > Duration::from_millis(500)
        });
        LET_GO.store(round, Ordering::SeqCst);

        // The document that the page makes by itself shows no box.
        spin_until(&engine, "next page", || {
            let shown = engine.page_message();
            assert!(
                shown.is_none(),
                "after {nothing} the stopped site shows a box: {shown:?}"
            );
            engine.page().title.as_deref() == Some("next")
        });
    }

    // The window loads an address with a place in the shown page as a new document, so its
    // counts start again.
    load_and_stop(&engine, address("/asking?3"));
    load_and_stop(&engine, address("/asking?3#place"));

    // And so does a reload.
    engine.reload();
    let one = box_of(&engine, "one");
    assert!(!one.offer);
    engine.answer_page_message(one.number, false);
}
