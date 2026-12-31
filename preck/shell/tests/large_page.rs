// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of a room for the page that is larger than any texture (issue #2504): the page
//! is drawn smaller, is laid out as if it were not, and a click, the wheel and the places of a
//! field and of a drop-down list are where the window has them. At the start of the engine, and
//! after a change of size. A tab that the page opens is laid out like the page.
//! It needs no display.
//!
//! The engine starts once in a process, so this is one test.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

#[path = "support/processes.rs"]
mod processes;

use dpi::PhysicalSize;
use preck_shell::engine::{Engine, Frame, PageButton, PageWheel};
use url::Url;

/// Longer than the textures of any renderer that the checks have (16384, or 32768).
const LONG: u32 = 40000;

/// Blue, and red from 30000 on. The title says the page's size, where it was pressed last and how
/// far it is scrolled.
const PAGE: &str = "<!doctype html><html style=\"background:rgb(0,0,255)\"><head></head>\
    <body style=\"margin:0;height:3000px\">\
    <div style=\"position:fixed;left:30000px;top:0;width:10000px;height:3000px;\
    background:rgb(255,0,0)\"></div>\
    <input autocomplete=\"off\" style=\"position:absolute;left:20000px;top:20px;\
    width:300px;height:30px\">\
    <select style=\"position:fixed;left:24000px;top:20px;width:300px;height:30px\">\
    <option>one</option><option>two</option></select>\
    <a href=\"/\" target=\"_blank\" style=\"position:fixed;left:26000px;top:20px;\
    width:300px;height:30px\">a tab</a>\
    <script>\
    var x = 0, y = 0;\
    function show() { document.title = [innerWidth, innerHeight, x, y, scrollY].join(' '); }\
    document.addEventListener('mousedown', function (e) { x = e.clientX; y = e.clientY; show(); });\
    addEventListener('resize', show); addEventListener('scroll', show); show();\
    </script></body></html>";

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
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{PAGE}",
        PAGE.len()
    );
}

fn until<T>(engine: &Engine, what: &str, mut done: impl FnMut() -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        engine.spin();
        let page = engine.page();
        assert!(page.crashed.is_none(), "{:?}", page.crashed);
        if let Some(found) = done() {
            return found;
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "gave up waiting for {what}: title {:?}",
            page.title
        );
        thread::sleep(Duration::from_millis(10));
    }
}

/// Waits until the numbers of the title are these, but for the few pixels that are lost where
/// one pixel of the picture is more than one of the page.
fn says(engine: &Engine, what: &str, wanted: [f32; 5]) {
    until(engine, &format!("{what}, {wanted:?}"), || {
        let title = engine.page().title?;
        let numbers: Vec<f32> = title
            .split(' ')
            .map(|number| number.parse().ok())
            .collect::<Option<_>>()?;
        (numbers.len() == wanted.len() &&
            numbers
                .iter()
                .zip(wanted)
                .all(|(number, wanted)| (number - wanted).abs() <= 3.0))
        .then_some(())
    });
}

/// The colour at this part of the picture's width, in the middle of its height.
fn colour(frame: &Frame, part: f32) -> Option<[u8; 3]> {
    let column = (frame.width as f32 * part) as usize;
    let start = (frame.height as usize / 2 * frame.width as usize + column) * 4;
    let pixel = frame.rgba.as_ref()?.get(start..start + 3)?;
    Some([pixel[0], pixel[1], pixel[2]])
}

fn press(engine: &Engine, x: f32, y: f32) {
    engine.mouse_button(true, PageButton::Left, x, y);
    engine.mouse_button(false, PageButton::Left, x, y);
}

#[test]
fn a_page_larger_than_a_texture_is_shown_and_pressed_where_it_is_seen() {
    // A failed check ends the process at once: stopping the engine after a panic can wait for
    // a page for ever.
    std::panic::set_hook(Box::new(|info| {
        // Not `eprintln!`: what that writes is kept back by the test harness, and lost here.
        let _ = writeln!(std::io::stderr(), "{info}");
        std::process::exit(1);
    }));
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            thread::spawn(move || answer(stream));
        }
    });
    let address = Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap();

    processes::as_asked();
    let large = PhysicalSize::new(LONG, 100);
    let mut engine = Engine::new(|| {}, large, 1.0, address).expect("the engine starts");
    let long = LONG as f32;

    let mut scrolled = 0.0;
    for start in [true, false] {
        if !start {
            // An ordinary size, where nothing is turned into anything, and back.
            engine.resize(PhysicalSize::new(800, 100), 1.0);
            says(
                &engine,
                "the small page",
                [800.0, 100.0, 20100.0, 35.0, scrolled],
            );
            press(&engine, 700.0, 50.0);
            says(&engine, "a press", [800.0, 100.0, 700.0, 50.0, scrolled]);
            engine.resize(large, 1.0);
        }
        let before = if start { [0.0, 0.0] } else { [700.0, 50.0] };
        says(
            &engine,
            "the large page",
            [long, 100.0, before[0], before[1], scrolled],
        );
        let (width, height) = until(&engine, "the picture", || {
            let frame = engine.take_frame()?;
            (frame.width > 800 &&
                colour(&frame, 0.7) == Some([0, 0, 255]) &&
                colour(&frame, 0.8) == Some([255, 0, 0]))
            .then_some((frame.width, frame.height))
        });
        assert!(width < LONG, "{width} x {height}: not drawn smaller");
        assert_eq!(height, 100 * width / LONG);

        press(&engine, 37000.0, 50.0);
        says(&engine, "a press", [long, 100.0, 37000.0, 50.0, scrolled]);

        if start {
            // Where the system's input method is put.
            press(&engine, 20100.0, 35.0);
            says(&engine, "a press", [long, 100.0, 20100.0, 35.0, 0.0]);
            let area = until(&engine, "the field", || engine.input_area());
            assert!(
                area.x >= 19990.0 && area.x + area.width <= 20330.0,
                "{area:?}"
            );
        }

        let wheel = PageWheel::Pixels { x: 0.0, y: -100.0 };
        engine.wheel(wheel, 10000.0, 50.0);
        scrolled += 100.0;
        let last = if start {
            [20100.0, 35.0]
        } else {
            [37000.0, 50.0]
        };
        says(
            &engine,
            "the wheel",
            [long, 100.0, last[0], last[1], scrolled],
        );
    }

    // The window opens the list of a `<select>` where the page has it.
    press(&engine, 24100.0, 35.0);
    let ask = until(&engine, "the list", || engine.select_ask());
    let area = ask.area;
    for (is, wanted) in [
        (area.x, 24000.0),
        (area.y, 20.0),
        (area.width, 300.0),
        (area.height, 30.0),
    ] {
        assert!((is - wanted).abs() <= 6.0, "{area:?}");
    }
    engine.answer_select(ask.number, None, false);

    // A click on a link opens a tab, and its page has the size that this one has.
    let input = engine.mouse_button(true, PageButton::Left, 26100.0, 35.0);
    engine.give_leave(input, false);
    engine.mouse_button(false, PageButton::Left, 26100.0, 35.0);
    let (_, tab) = until(&engine, "the tab", || engine.take_new_tabs().pop());
    engine.adopt_tab(1, tab);
    engine.select_tab(1);
    says(&engine, "the page of the tab", [long, 100.0, 0.0, 0.0, 0.0]);
}
