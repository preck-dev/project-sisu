// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of the setting that asks websites for less motion (issue #852): what
//! `prefers-reduced-motion` answers in a page, in a frame of the same site and in a frame of
//! another, through `matchMedia` and through a style sheet, when the engine starts with the
//! setting on, when it is turned off and on again with the pages open, and in a new tab. A server
//! on the loopback address serves the pages. It needs no display.
//!
//! One engine does all of it, as a process has only one.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

#[path = "support/processes.rs"]
mod processes;

use dpi::PhysicalSize;
use preck_shell::engine::Engine;
use url::Url;

/// What a document says of itself: the two queries, the width that its style sheet gives a box,
/// how often the query changed, and what it answered while the page was read.
const SCRIPT: &str = r#"<style>#box { width: 10px; height: 10px }
@media (prefers-reduced-motion: reduce) { #box { width: 20px } }</style>
<div id="box"></div>
<script>
var query = matchMedia('(prefers-reduced-motion: reduce)');
var atStart = query.matches;
var changes = 0;
query.addEventListener('change', () => { changes += 1; });
function state() {
    return [atStart, query.matches,
            matchMedia('(prefers-reduced-motion: no-preference)').matches,
            getComputedStyle(document.getElementById('box')).width, changes].join(' ');
}
</script>"#;

fn page(path: &str, port: u16) -> String {
    if path == "/frame" {
        // A frame of another site can only tell its parent.
        return format!(
            "<!doctype html>{SCRIPT}<script>setInterval(() => \
             parent.postMessage([location.hostname, state()], '*'), 50);</script>"
        );
    }
    format!(
        "<!doctype html><title>Less motion</title>{SCRIPT}\
         <script>var told = {{}}; \
         addEventListener('message', (e) => {{ told[e.data[0]] = e.data[1]; }});</script>\
         <iframe src=\"http://127.0.0.1:{port}/frame\"></iframe>\
         <iframe src=\"http://localhost:{port}/frame\"></iframe>"
    )
}

fn answer(mut stream: TcpStream, port: u16) {
    let mut reader = BufReader::new(stream.try_clone().expect("a second handle"));
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
    }
    let path = request_line.split(' ').nth(1).unwrap_or("/");
    let body = page(path, port);
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// Runs a script in the page that is shown and answers what it said, as text.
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

/// The page and its two frames come to say `wanted`.
fn all_say(engine: &Engine, wanted: &str, when: &str) {
    let script = "typeof told === 'undefined' ? '' : \
                  [state(), told['127.0.0.1'], told['localhost']].join(' | ')";
    let wanted = [wanted; 3].join(" | ");
    let started = Instant::now();
    loop {
        let said = read(engine, script);
        if said == wanted {
            eprintln!("ok   {when}: {said}");
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "{when}: the page and its frames said {said:?}, not {wanted:?}"
        );
        engine.spin();
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn every_page_and_frame_is_told_of_less_motion_only_while_the_setting_is_on() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            thread::spawn(move || answer(stream, port));
        }
    });
    let address = Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap();

    processes::as_asked();
    let mut engine = Engine::with_blocker(
        || {},
        PhysicalSize::new(800, 600),
        1.0,
        address.clone(),
        None,
        None,
        true,
    )
    .expect("the engine starts");
    all_say(
        &engine,
        "true true false 20px 0",
        "started with the setting on",
    );

    engine.set_less_motion(false);
    all_say(
        &engine,
        "true false true 10px 1",
        "turned off, not loaded again",
    );
    engine.set_less_motion(true);
    all_say(
        &engine,
        "true true false 20px 2",
        "turned on, not loaded again",
    );
    engine.set_less_motion(false);
    all_say(&engine, "true false true 10px 3", "turned off again");

    let second = engine.open_tab(address);
    engine.select_tab(second);
    all_say(
        &engine,
        "false false true 10px 0",
        "a new tab with the setting off",
    );
    engine.set_less_motion(true);
    all_say(&engine, "false true false 20px 1", "the new tab, turned on");
    engine.select_tab(0);
    all_say(
        &engine,
        "true true false 20px 4",
        "the first tab, turned on behind",
    );

    // What the system asks (issue #1222): a smooth scroll is there at once. Without it, script
    // still has the place where the page was, as the page is only on its way.
    engine.set_less_motion(false);
    let smooth = "(document.body.style.height = '5000px', scrollTo(0, 0), \
                  scrollTo({ top: 100, behavior: 'smooth' }), String(scrollY))";
    engine.set_system_less_motion(true);
    assert_eq!(
        read(&engine, smooth),
        "100",
        "the system asks for less motion"
    );
    engine.set_system_less_motion(false);
    assert_eq!(read(&engine, smooth), "0", "the system asks for nothing");

    // Not about motion, but a process has only one engine and this test has one: the window
    // switches the FontFace API on, without which a site's page stays empty (issue #2078).
    assert_eq!(
        read(
            &engine,
            "typeof FontFace + ' ' + typeof document.fonts.load"
        ),
        "function function"
    );
}
