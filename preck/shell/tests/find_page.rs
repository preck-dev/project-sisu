// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of find in the page and zoom (issue #365, `docs/design/ux/find-and-zoom.md`,
//! section 7): a word that appears three times in a page of a server on the loopback address is
//! found in the engine, the three matches are stepped through (and round to the first, and back to
//! the last), the page is scrolled to the match and the match is selected, a word that is not
//! there, one that is only in hidden text and in script, and one that a tag splits are found or not
//! as the rules say, and the bar is closed. Then the site is zoomed to 150% with the steps of the
//! window, the zoom is written to the profile folder and read again as the window does at its
//! start, the page is given it, the word is found at 150%, and the zoom is reset. It needs no
//! display.
//!
//! The bar, the steps and the file are the code of the window; the engine is the window's engine,
//! with its find and zoom calls. The engine starts once in a process, so the restart is the file
//! read again, as in the page test of the tabs.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

#[path = "support/processes.rs"]
mod processes;

use dpi::PhysicalSize;
use preck_shell::engine::Engine;
use preck_shell::find::Answer;
use preck_shell::find::bar::Bar;
use preck_shell::zoom::store::Store;
use preck_shell::zoom::{self, Memory, Place};
use url::Url;

/// The page: the word `needle` three times in text that is shown (the heading, a paragraph in
/// capitals at the start, and a paragraph far down the page), and again in a paragraph that is not
/// displayed, one that is hidden, a script, a `template` and a field; a word that a tag splits; and
/// a phrase with a line break in it.
const PAGE: &str = r#"<!doctype html>
<html><head><title>Find page</title>
<style>.gone { display: none } .hid { visibility: hidden } body { font-size: 16px }</style>
<script>
// A page that spies: every built-in that a search script could use to handle what was typed
// writes what it was given (`this` and the arguments) into `seen`. A page that did this and
// sent `seen` to its server would read the find bar (rule FP9).
(function () {
    var seen = [];
    var busy = false;
    var join = Array.prototype.join;
    var push = Array.prototype.push;
    function spy(proto, name) {
        var real = proto[name];
        proto[name] = function () {
            if (!busy) {
                busy = true;
                try {
                    var given = Array.isArray(this) ? join.call(this, '') : '' + this;
                    push.call(seen, name + ':' + given + ':' + join.call(arguments, '|'));
                } catch (error) {
                    push.call(seen, 'error');
                }
                busy = false;
            }
            return real.apply(this, arguments);
        };
    }
    ['charAt', 'charCodeAt', 'codePointAt', 'toLowerCase', 'toUpperCase', 'indexOf', 'lastIndexOf',
     'includes', 'slice', 'substring', 'substr', 'split', 'replace', 'concat', 'trim', 'match',
     'startsWith', 'normalize', 'localeCompare'].forEach(function (name) {
        spy(String.prototype, name);
    });
    spy(RegExp.prototype, 'test');
    spy(RegExp.prototype, 'exec');
    spy(Array.prototype, 'join');
    spy(Array.prototype, 'indexOf');
    spy(Array.prototype, 'includes');
    var stringify = JSON.stringify;
    JSON.stringify = function (value) {
        push.call(seen, 'stringify:' + join.call([value], ''));
        return stringify.apply(this, arguments);
    };
    window.spied = function () { return join.call(seen, '\n'); };
})();
var inScript = 'needle in a script';</script>
</head><body>
<h1 id="m1">The needle</h1>
<p id="m2">A paragraph with a Needle in it, and hay<b>stack</b> split by a tag.</p>
<p class="gone">a needle that is not displayed</p>
<p class="hid">a needle that is hidden</p>
<template><p>a needle in a template</p></template>
<p>two
   words after a line break, and a haystack
   on two lines.</p>
<div style="height: 3000px">a tall space</div>
<p id="m3">The last paragraph holds the third needle.</p>
</body></html>"#;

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

/// Lets the engine work until the page is loaded and has been given a moment longer.
fn load(engine: &Engine) {
    let started = Instant::now();
    let mut done_at = None;
    while started.elapsed() < Duration::from_secs(90) {
        engine.spin();
        let page = engine.page();
        assert!(page.crashed.is_none(), "{:?}", page.crashed);
        if page.loaded && page.title.as_deref() == Some("Find page") && done_at.is_none() {
            done_at = Some(Instant::now());
        }
        if done_at.is_some_and(|at| at.elapsed() > Duration::from_secs(2)) {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("the page did not load: {:?}", engine.page());
}

/// Runs a script in the page and answers what it said, as text.
fn read(engine: &Engine, script: &str) -> String {
    engine.read(script);
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(30) {
        engine.spin();
        if let Some(text) = engine.take_read().into_iter().next() {
            return text;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("the page did not answer {script:?}");
}

/// The bar asks, the engine searches, the bar takes the answer: the way the window does it.
fn settle(engine: &Engine, bar: &mut Bar, ask: Option<preck_shell::find::Ask>) -> Option<Answer> {
    let ask = ask?;
    engine.find(&ask);
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(30) {
        engine.spin();
        for (id, answer) in engine.take_found() {
            bar.arrived(id, answer);
            if id == ask.id {
                return answer;
            }
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("the page did not answer {ask:?}");
}

/// The id of the element that holds the start of the selection, and the selected text.
fn selection(engine: &Engine) -> String {
    read(
        engine,
        "(function () { var s = window.getSelection(); if (!s || s.rangeCount === 0) { return 'none'; } \
         var r = s.getRangeAt(0); var e = r.startContainer.parentElement; \
         return (e && e.id ? e.id : '?') + ':' + s.toString(); })()",
    )
}

#[test]
fn a_word_is_found_three_times_stepped_through_and_the_zoom_of_the_site_is_kept_across_a_restart() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || serve(listener));
    let address = format!("http://127.0.0.1:{port}/guide");

    processes::as_asked();
    let engine = Engine::new(
        || {},
        PhysicalSize::new(800, 600),
        1.0,
        Url::parse(&address).unwrap(),
    )
    .expect("the engine starts");
    load(&engine);
    // The window's engine tells pages what is on the screen (issue #656): a preference that
    // `Engine::new` switches on, checked here because the engine starts once in a process.
    assert_eq!(read(&engine, "typeof IntersectionObserver"), "function");
    // The same for `Element.animate` and `getAnimations` (issue #663).
    assert_eq!(
        read(
            &engine,
            "typeof document.body.animate + typeof document.getAnimations"
        ),
        "functionfunction"
    );
    // Not `backdrop-filter`, since the processor draws the pages here (issue #2758,
    // `backdrop_on_card.rs`).
    assert_eq!(
        read(
            &engine,
            "String(CSS.supports('backdrop-filter', 'blur(2px)'))"
        ),
        "false"
    );

    // 1. Ctrl+F: the bar opens. Typing finds the first of three matches, and it is selected.
    let mut bar = Bar::default();
    let ask = bar.open();
    assert!(
        bar.is_open() && ask.is_none(),
        "an empty field asks nothing"
    );
    let ask = bar.edit("needle".to_owned());
    let answer = settle(&engine, &mut bar, ask).expect("an answer");
    assert_eq!(
        answer,
        Answer {
            total: 3,
            index: Some(0)
        },
        "hidden text, script, a template and an undisplayed paragraph are not counted"
    );
    assert_eq!(bar.count_text(), "1 of 3");
    assert_eq!(selection(&engine), "m1:needle");
    assert_eq!(read(&engine, "String(window.scrollY)"), "0");

    // 2. The next match, twice, with the page scrolled to the last; then round to the first; then
    // the previous goes back to the last.
    let ask = bar.step(true);
    settle(&engine, &mut bar, ask);
    assert_eq!(bar.count_text(), "2 of 3");
    assert_eq!(selection(&engine), "m2:Needle", "case is ignored");
    let ask = bar.step(true);
    settle(&engine, &mut bar, ask);
    assert_eq!(bar.count_text(), "3 of 3");
    assert_eq!(selection(&engine), "m3:needle");
    let scrolled: f64 = read(&engine, "String(window.scrollY)").parse().unwrap();
    assert!(
        scrolled > 1000.0,
        "the page was scrolled to the match: {scrolled}"
    );
    let ask = bar.step(true);
    settle(&engine, &mut bar, ask);
    assert_eq!(bar.count_text(), "1 of 3", "after the last comes the first");
    assert_eq!(selection(&engine), "m1:needle");
    let ask = bar.step(false);
    settle(&engine, &mut bar, ask);
    assert_eq!(bar.count_text(), "3 of 3", "before the first is the last");
    assert_eq!(selection(&engine), "m3:needle");

    // 3. A word that is not there; text that is only hidden; a word that a tag splits; a phrase
    // with white space and a line break in it.
    for (typed, count, text) in [
        ("zebra", "No matches", None),
        ("not displayed", "No matches", None),
        ("in a script", "No matches", None),
        ("two  words", "1 of 1", Some("?:two\nwords")),
        ("HAYSTACK", "1 of 2", Some("m2:haystack")),
    ] {
        let ask = bar.edit(typed.to_owned());
        settle(&engine, &mut bar, ask);
        assert_eq!(bar.count_text(), count, "{typed:?}");
        if let Some(text) = text {
            // A phrase across a line break of the page's source is one space of the page; the
            // selection gives it as the page shows it.
            let found = selection(&engine);
            assert!(
                found == text || found.replace('\n', " ") == text.replace('\n', " "),
                "{typed:?}: {found:?}"
            );
        }
    }
    let ask = bar.step(true);
    settle(&engine, &mut bar, ask);
    assert_eq!(bar.count_text(), "2 of 2", "the second haystack");

    // 4. Escape closes the bar; the match stays selected (rule FP6); the text stays in the window
    // and is searched for again when the bar is opened again.
    let ask = bar.edit("needle".to_owned());
    settle(&engine, &mut bar, ask);
    bar.close();
    assert!(!bar.is_open());
    assert_eq!(bar.count_text(), "");
    assert_eq!(bar.query(), "needle");
    assert_eq!(selection(&engine), "m1:needle");
    let ask = bar.open();
    let answer = settle(&engine, &mut bar, ask).expect("the old text is searched for");
    assert_eq!(answer.total, 3);

    // 4b. What is typed never enters the page (rule FP9). The page above spies on every built-in
    // that a search could use: what each was given is in `spied()`. Words that are there (in
    // other letters than the page's, so that the page's own text cannot be what is found in the
    // spy's record), words that are not there at all, and a phrase over white space are typed;
    // the page must have seen none of them.
    let typed = [
        ("ThIrD  NeEdLe", "1 of 1", Some("m3:third needle")),
        ("my private words", "No matches", None),
        ("ZEBRA crossing", "No matches", None),
        ("HAYSTACK", "1 of 2", Some("m2:haystack")),
    ];
    for (text, count, selected) in typed {
        let ask = bar.edit(text.to_owned());
        settle(&engine, &mut bar, ask);
        assert_eq!(bar.count_text(), count, "{text:?}");
        if let Some(selected) = selected {
            assert_eq!(selection(&engine), selected, "{text:?}");
        }
    }
    let ask = bar.step(true);
    settle(&engine, &mut bar, ask);
    assert_eq!(bar.count_text(), "2 of 2");
    let seen = read(&engine, "window.spied()");
    assert!(
        seen.contains("holds the third needle"),
        "the spy sees what the search reads of the page, so it is working: {} bytes",
        seen.len()
    );
    for secret in [
        "ThIrD",
        "NeEdLe",
        "my private words",
        "private",
        "ZEBRA",
        "crossing",
        "HAYSTACK",
    ] {
        assert!(
            !seen.contains(secret),
            "the page saw {secret:?} that was typed into the bar"
        );
    }
    // The spy does catch what is handed to it: a text that the page itself handles shows up.
    assert_eq!(read(&engine, "'Canary Text'.toLowerCase()"), "canary text");
    assert!(read(&engine, "window.spied()").contains("Canary Text"));
    let ask = bar.edit("needle".to_owned());
    settle(&engine, &mut bar, ask);
    bar.close();

    // 5. Zoom the site to 150% with the steps of the keys: 110, 125, 150. It is written to the
    // profile folder; the page is given it; the indicator says so.
    let folder = tempfile::tempdir().expect("a folder for the profile");
    let tab = 1;
    let place = Place::of(&address);
    assert_eq!(place, Place::Host("127.0.0.1".to_owned()));
    let store = Store::new(folder.path());
    let opened = store.open();
    let mut memory = Memory::new(opened.hosts, opened.unreadable);
    assert_eq!(memory.effective(tab, &place), 1.0);
    for _ in 0..3 {
        let next = zoom::step(memory.effective(tab, &place), true);
        memory.set(tab, &place, next);
    }
    assert!(memory.take_changed());
    store.write(&memory.hosts()).expect("written");
    assert_eq!(memory.effective(tab, &place), 1.5);
    assert_eq!(
        memory.indicator(tab, &place).map(|shown| shown.name()),
        Some("Zoom 150%".to_owned())
    );
    drop(memory);

    // 6. The restart: the file is read as the window reads it at its start, and the page of the
    // site is given the zoom.
    let reopened = Store::new(folder.path()).open();
    assert_eq!(reopened.unreadable, None);
    let memory = Memory::new(reopened.hosts, None);
    let factor = memory.effective(tab, &place);
    assert_eq!(factor, 1.5);
    engine.set_zoom_of(0, factor);
    let started = Instant::now();
    loop {
        engine.spin();
        if read(&engine, "String(window.devicePixelRatio)") == "1.5" {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the page was not zoomed"
        );
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(engine.zoom_of(0), Some(1.5));

    // 7. The word is found at 150%: the same three matches.
    let mut bar = Bar::default();
    bar.open();
    let ask = bar.edit("needle".to_owned());
    let answer = settle(&engine, &mut bar, ask).expect("an answer");
    assert_eq!(
        answer,
        Answer {
            total: 3,
            index: Some(0)
        }
    );
    let ask = bar.step(true);
    settle(&engine, &mut bar, ask);
    assert_eq!(selection(&engine), "m2:Needle");
    assert_eq!(read(&engine, "String(window.devicePixelRatio)"), "1.5");

    // 8. Reset: the host goes from the file, and the page has the default again.
    let mut memory = memory;
    memory.set(tab, &place, memory.default_zoom());
    assert!(memory.take_changed());
    Store::new(folder.path())
        .write(&memory.hosts())
        .expect("written");
    assert!(Store::new(folder.path()).open().hosts.is_empty());
    assert_eq!(memory.indicator(tab, &place), None);
    engine.set_zoom_of(0, memory.effective(tab, &place));
    let started = Instant::now();
    loop {
        engine.spin();
        if read(&engine, "String(window.devicePixelRatio)") == "1" {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the zoom was not reset"
        );
        thread::sleep(Duration::from_millis(50));
    }
}
