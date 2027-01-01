// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of what script animations cost a page (issue #663): an animation that has
//! ended, is paused, or has no end and is not shown asks for no rendering updates, so that the
//! processor can sleep; and an element that is made, animated and removed can be collected. A
//! server on the loopback address serves an empty page, and the test runs scripts in it. It
//! needs no display.
//!
//! Every case is measured and printed; the test fails at the end if one was wrong.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

#[path = "support/processes.rs"]
mod processes;

use dpi::PhysicalSize;
use preck_shell::engine::Engine;
use url::Url;

const PAGE: &str = r#"<!doctype html>
<html><head><title>Animating page</title>
<style>div { width: 100px; height: 10px } .gone { display: none }
@keyframes slide { from { margin-left: 0 } to { margin-left: 100px } }
.slides { animation: slide 100s linear }</style>
<script>
function make(className) {
    var element = document.createElement('div');
    element.className = className || '';
    document.body.appendChild(element);
    return element;
}
// What a case starts, so that it can be canceled after it, in the document or not.
var made = [];
function keep(animation) {
    made.push(animation);
    return animation;
}
function endless(element) {
    return keep(element.animate(
        { width: ['100px', '300px'] }, { duration: 1000, iterations: Infinity }));
}
</script>
</head><body></body></html>"#;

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

fn spin_for(engine: &Engine, time: Duration) {
    let started = Instant::now();
    while started.elapsed() < time {
        engine.spin();
        thread::sleep(Duration::from_millis(5));
    }
}

/// How long the test waits for something that the page is to do, long enough for a busy machine.
const PATIENCE: Duration = Duration::from_secs(60);

/// Spins until `done` says yes, and answers whether it did within [`PATIENCE`].
fn wait_until(engine: &Engine, mut done: impl FnMut() -> bool) -> bool {
    let started = Instant::now();
    while started.elapsed() < PATIENCE {
        if done() {
            return true;
        }
        spin_for(engine, Duration::from_millis(50));
    }
    false
}

/// Runs a script in the page and answers what it said, as text.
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

/// Whether the page stops asking for rendering updates, and stays so.
fn comes_to_rest(engine: &Engine) -> bool {
    comes_to_rest_within(engine, PATIENCE)
}

fn comes_to_rest_within(engine: &Engine, limit: Duration) -> bool {
    let started = Instant::now();
    let mut still_since = Instant::now();
    while started.elapsed() < limit {
        engine.spin();
        if engine.animating() {
            still_since = Instant::now();
        } else if still_since.elapsed() > Duration::from_millis(700) {
            return true;
        }
        thread::sleep(Duration::from_millis(5));
    }
    false
}

#[derive(Default)]
struct Report(Vec<String>);

impl Report {
    fn check(&mut self, ok: bool, what: String) {
        eprintln!("{} {what}", if ok { "ok  " } else { "FAIL" });
        if !ok {
            self.0.push(what);
        }
    }

    /// Runs `script`, which starts from an empty page at rest, and looks whether the page comes
    /// to rest again; then takes everything away.
    fn rests(&mut self, engine: &Engine, name: &str, script: &str, wanted: bool) {
        read(
            engine,
            &format!("(function () {{ {script}; return ''; }})()"),
        );
        let rests = if wanted {
            comes_to_rest(engine)
        } else {
            // A busy machine may take a while to ask for the first update. From then on the
            // page is watched for five seconds.
            !wait_until(engine, || engine.animating()) ||
                comes_to_rest_within(engine, Duration::from_secs(5))
        };
        self.check(rests == wanted, format!("{name}: comes to rest: {rests}"));
        read(
            engine,
            "(function () { document.getAnimations().forEach((a) => a.cancel()); \
             made.forEach((a) => a.cancel()); made = []; \
             document.body.replaceChildren(); return ''; })()",
        );
        comes_to_rest(engine);
    }
}

#[test]
fn a_page_where_nothing_moves_asks_for_no_updates_and_removed_elements_are_let_go() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || serve(listener));
    let address = format!("http://127.0.0.1:{port}/");

    processes::as_asked();
    let engine = Engine::new(
        || {},
        PhysicalSize::new(800, 600),
        1.0,
        Url::parse(&address).unwrap(),
    )
    .expect("the engine starts");
    let started = Instant::now();
    while !(engine.page().loaded && engine.page().title.as_deref() == Some("Animating page")) {
        assert!(
            started.elapsed() < Duration::from_secs(90),
            "not loaded: {:?}",
            engine.page()
        );
        spin_for(&engine, Duration::from_millis(50));
    }
    let mut report = Report::default();
    assert!(comes_to_rest(&engine), "the empty page does not rest");

    // The control: the measurement sees an animation that moves.
    report.rests(&engine, "shown and endless", "endless(make())", false);
    report.rests(
        &engine,
        "not displayed and endless",
        "endless(make('gone'))",
        true,
    );
    report.rests(
        &engine,
        "removed and endless",
        "var e = make(); endless(e); e.offsetWidth; setTimeout(() => e.remove(), 100)",
        true,
    );
    report.rests(
        &engine,
        "never added and endless",
        "endless(document.createElement('div'))",
        true,
    );
    report.rests(
        &engine,
        "play() without a timeline",
        "keep(new Animation(new KeyframeEffect(make(), { width: ['1px', '2px'] }, 1000), null)).play()",
        true,
    );
    report.rests(&engine, "paused", "endless(make()).pause()", true);
    report.rests(
        &engine,
        "ended with a fill",
        "make().animate({ width: ['1px', '2px'] }, { duration: 100, fill: 'forwards' })",
        true,
    );
    report.rests(
        &engine,
        "a CSS animation on a shown element",
        "make('slides')",
        false,
    );

    // The elements inside an inline SVG have no boxes of their own.
    for (name, drawing, wanted) in [
        ("a shown drawing", "<svg><rect/></svg>", false),
        (
            "a hidden drawing",
            "<svg style=\"display:none\"><rect/></svg>",
            true,
        ),
        (
            "a hidden group",
            "<svg><g style=\"display:none\"><rect/></g></svg>",
            true,
        ),
    ] {
        report.rests(
            &engine,
            &format!("endless on a shape in {name}"),
            &format!("var d = make(); d.innerHTML = '{drawing}'; endless(d.querySelector('rect'))"),
            wanted,
        );
    }

    // Hidden, the page rests; shown again, the animation goes on.
    read(
        &engine,
        "(function () { window.e = make('gone'); window.a = endless(e); made = []; return ''; })()",
    );
    let rests = comes_to_rest(&engine);
    report.check(rests, format!("hidden: comes to rest: {rests}"));
    read(&engine, "(function () { e.className = ''; return ''; })()");
    // It goes on if the width leaves its first value and then changes once more, while the
    // page asks for updates.
    let (mut first, mut second) = (String::from("100px"), String::from("100px"));
    let goes_on = wait_until(&engine, || {
        second = read(&engine, "getComputedStyle(e).width");
        if first == "100px" {
            first.clone_from(&second);
            return false;
        }
        second != first && engine.animating()
    });
    report.check(
        goes_on,
        format!(
            "shown again: animating {}, widths {first} and {second}",
            engine.animating()
        ),
    );
    read(
        &engine,
        "(function () { a.cancel(); e.remove(); return ''; })()",
    );
    comes_to_rest(&engine);

    // A CSS animation that the style drops rejects `finished` without waiting for another
    // cause. The style finds that out in the layout, after the animations were updated.
    read(
        &engine,
        "(function () { window.e = make('slides'); window.said = ''; window.dropped = 0; \
         var a = e.getAnimations()[0]; a.pause(); \
         a.finished.catch((error) => \
           document.title = said = error.name + ' ' + Math.round(performance.now() - dropped)); \
         setTimeout(() => { dropped = performance.now(); e.className = ''; }, 1000); \
         return ''; })()",
    );
    // Nothing is asked of the page until it has spoken by its title, so that no question of the
    // test wakes it.
    wait_until(&engine, || {
        engine
            .page()
            .title
            .as_deref()
            .is_some_and(|title| title.starts_with("AbortError"))
    });
    let said = read(&engine, "said");
    let soon = said
        .strip_prefix("AbortError ")
        .and_then(|waited| waited.parse::<u32>().ok())
        .is_some_and(|waited| waited < 5000);
    report.check(
        soon,
        format!("canceled CSS animation on a still page: rejected with, after ms: {said:?}"),
    );
    read(&engine, "(function () { e.remove(); return ''; })()");
    comes_to_rest(&engine);

    // Elements that are made, animated and removed are collected. Those without an animation
    // show that the collection ran.
    read(
        &engine,
        "(function () { window.refs = { plain: [], endless: [], filled: [] }; \
         window.all = []; \
         for (var i = 0; i < 200; i++) { \
           var plain = make(), moving = make(), filled = make(); \
           moving.animate({ width: ['1px', '2px'] }, { duration: 1000, iterations: Infinity }); \
           filled.animate({ width: ['1px', '2px'] }, { duration: 1, fill: 'forwards' }); \
           refs.plain.push(new WeakRef(plain)); \
           refs.endless.push(new WeakRef(moving)); \
           refs.filled.push(new WeakRef(filled)); \
         } return ''; })()",
    );
    spin_for(&engine, Duration::from_millis(500));
    read(
        &engine,
        "(function () { document.body.replaceChildren(); return ''; })()",
    );
    spin_for(&engine, Duration::from_millis(500));
    let count = "(function () { \
        for (var i = 0, keep = []; i < 300; i++) { keep.push(new ArrayBuffer(1 << 20)); } \
        for (var j = 0; j < 200; j++) { new Array(50000).fill({}); } \
        return ['plain', 'endless', 'filled'] \
            .map((k) => refs[k].filter((r) => r.deref()).length).join(' '); })()";
    let started = Instant::now();
    let mut alive: Vec<usize>;
    loop {
        alive = read(&engine, count)
            .split(' ')
            .map(|number| number.parse().expect("a number"))
            .collect();
        if alive.iter().all(|&number| number < 20) || started.elapsed() > Duration::from_secs(60) {
            break;
        }
        spin_for(&engine, Duration::from_millis(100));
    }
    report.check(
        alive[0] < 20,
        format!(
            "alive of 200 removed elements without an animation: {}",
            alive[0]
        ),
    );
    report.check(
        alive[1] < 20,
        format!(
            "alive of 200 removed elements with an endless animation: {}",
            alive[1]
        ),
    );
    report.check(
        alive[2] < 20,
        format!(
            "alive of 200 removed elements with a filled animation: {}",
            alive[2]
        ),
    );

    // A thousand filled animations on one element do not stay.
    read(
        &engine,
        "(function () { window.e = make(); window.replaced = []; \
         for (var i = 1; i <= 1000; i++) { \
           var a = e.animate({ width: i + 'px' }, { duration: 1000, fill: 'forwards' }); \
           a.finish(); \
           replaced.push(new WeakRef(a)); \
         } a = null; return ''; })()",
    );
    let mut left = String::new();
    wait_until(&engine, || {
        left = read(
            &engine,
            "e.getAnimations().length + ' ' + getComputedStyle(e).width",
        );
        left == "1 1000px"
    });
    let rests = comes_to_rest(&engine);
    report.check(
        rests && left == "1 1000px",
        format!("1000 filled animations: left and width {left:?}, comes to rest: {rests}"),
    );

    // Those that were replaced are collected: their memory does not stay either (issue #849).
    let count = "(function () { \
        for (var i = 0, keep = []; i < 300; i++) { keep.push(new ArrayBuffer(1 << 20)); } \
        for (var j = 0; j < 200; j++) { new Array(50000).fill({}); } \
        return String(replaced.filter((r) => r.deref()).length); })()";
    let started = Instant::now();
    let mut alive: usize;
    loop {
        alive = read(&engine, count).parse().expect("a number");
        if alive < 20 || started.elapsed() > Duration::from_secs(60) {
            break;
        }
        spin_for(&engine, Duration::from_millis(100));
    }
    report.check(
        alive < 20,
        format!("alive of 1000 filled animations, all but one replaced: {alive}"),
    );
    read(&engine, "(function () { e.remove(); return ''; })()");
    comes_to_rest(&engine);
    how_the_time_grows(&engine, &mut report);

    assert!(report.0.is_empty(), "{:#?}", report.0);
}

/// The number of animations in the small and the large case of [`how_the_time_grows`], and how
/// much longer the large one may take. Time in line with the number is a ratio of 8 or less, time
/// with its square one of up to 64. A ratio does not depend on the speed of the machine.
const FEW: u32 = 100;
const MANY: u32 = 800;
const RATIO: f64 = 11.;
/// The limit for the ten rendering updates. The small case takes no longer than the updates
/// are apart, so time in line with the number gives a ratio near 1, and the square one of 10
/// or more.
const RATIO_OF_UPDATES: f64 = 5.;

/// Issue #1043: the work of a frame grows in line with the number of animations. Each animation
/// is on an element of its own.
fn how_the_time_grows(engine: &Engine, report: &mut Report) {
    // Sets up `n` paused animations, and leaves in `once` what is measured.
    let seek_one = "for (var i = 0; i < n; i++) endless(make()).pause(); \
        window.once = () => { \
          for (var j = 1; j <= 10; j++) { \
            made[0].currentTime = j; getComputedStyle(made[0].effect.target).width; } }";
    // A page that seeks all of them in one frame, as one that follows scrolling does.
    let seek_all = "for (var i = 0; i < n; i++) endless(make()).pause(); \
        window.step = 0; \
        window.once = () => { \
          for (var j = 0; j < 3; j++) { \
            step++; made.forEach((a) => a.currentTime = step); \
            getComputedStyle(made[0].effect.target).width; } }";
    for (name, script) in [("seek one", seek_one), ("seek all", seek_all)] {
        let time = |n: u32| -> f64 {
            read(
                engine,
                &format!("(function () {{ var n = {n}; {script}; once(); return ''; }})()"),
            );
            let took = read(
                engine,
                "(function () { var best = Infinity; \
                 for (var k = 0; k < 3; k++) { \
                   var start = performance.now(); once(); \
                   best = Math.min(best, performance.now() - start); } \
                 return String(best); })()",
            );
            clear(engine);
            took.parse().expect("a time")
        };
        let (few, many) = in_turns(name, RATIO, time);
        report.check(
            many < few * RATIO,
            format!("{name}: {FEW} animations take {few} ms, {MANY} take {many} ms"),
        );
    }

    // Rendering updates, with animations that have ended and fill, beside one that runs.
    let time = |n: u32| -> f64 {
        read(
            engine,
            &format!(
                "(function () {{ for (var i = 0; i < {n}; i++) \
                   keep(make().animate({{ width: ['1px', '2px'] }}, \
                     {{ duration: 1, fill: 'forwards' }})); \
                 endless(make()); return ''; }})()"
            ),
        );
        spin_for(engine, Duration::from_millis(500));
        read(
            engine,
            "(function () { window.took = ''; var frames = 0, start; \
             function frame() { \
               if (frames == 2) start = performance.now(); \
               if (frames++ == 12) { took = String(performance.now() - start); return; } \
               requestAnimationFrame(frame); } \
             requestAnimationFrame(frame); return ''; })()",
        );
        let started = Instant::now();
        let took = loop {
            let took = read(engine, "took");
            if !took.is_empty() {
                break took;
            }
            assert!(started.elapsed() < Duration::from_secs(120), "no frames");
            spin_for(engine, Duration::from_millis(100));
        };
        clear(engine);
        took.parse().expect("a time")
    };
    let (few, many) = in_turns("ten frames", RATIO_OF_UPDATES, time);
    report.check(
        many < few * RATIO_OF_UPDATES,
        format!("ten frames: {FEW} filled animations take {few} ms, {MANY} take {many} ms"),
    );

    // Those of one element still work in the order they were made, between those of others.
    let widths = read(
        engine,
        "(function () { var e = [make(), make(), make()]; \
         e.forEach((x) => keep(x.animate({ width: ['10px', '10px'] }, \
           { duration: 1000, fill: 'forwards' }))); \
         e.forEach((x) => keep(x.animate({ width: ['5px', '5px'] }, \
           { duration: 1000, fill: 'forwards', composite: 'add' }))); \
         return e.map((x) => getComputedStyle(x).width).join(' '); })()",
    );
    report.check(
        widths == "15px 15px 15px",
        format!("two animations on each of three elements: widths {widths:?}"),
    );
    clear(engine);
}

/// The times that `time` gives for [`FEW`] and for [`MANY`] animations, the best of three for
/// each. The two are measured in turns, so that a machine that gets slower or faster meanwhile
/// does so for both. A pair that is not within `ratio` is measured once more, and the second
/// pair counts (issue #2694).
fn in_turns(name: &str, ratio: f64, mut time: impl FnMut(u32) -> f64) -> (f64, f64) {
    let mut pair = || {
        (0..3).fold((f64::INFINITY, f64::INFINITY), |(few, many), _| {
            (few.min(time(FEW)), many.min(time(MANY)))
        })
    };
    let (few, many) = pair();
    if many < few * ratio {
        return (few, many);
    }
    eprintln!("again {name}: {FEW} animations take {few} ms, {MANY} take {many} ms");
    pair()
}

/// Takes all animations and elements away.
fn clear(engine: &Engine) {
    read(
        engine,
        "(function () { made.forEach((a) => a.cancel()); made = []; \
         document.body.replaceChildren(); return ''; })()",
    );
    comes_to_rest(engine);
}
