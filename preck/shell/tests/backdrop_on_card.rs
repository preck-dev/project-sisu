// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Where the card draws the pages, the window's engine has `backdrop-filter` (issue #2758). A
//! test of its own, because the engine starts once in a process; `find_page.rs` checks that it is
//! off where the processor draws. It needs no display and no card: Mesa's software renderer is
//! taken as a card when the card is asked for.

use std::thread;
use std::time::{Duration, Instant};

#[path = "support/processes.rs"]
mod processes;

use dpi::PhysicalSize;
use preck_shell::engine::{Engine, draw_pages_on_the_card};
use url::Url;

#[test]
fn backdrop_filter_is_on_where_the_card_draws_the_pages() {
    processes::as_asked();
    draw_pages_on_the_card(false);
    let engine = Engine::new(
        || {},
        PhysicalSize::new(800, 600),
        1.0,
        Url::parse("data:text/html,<title>Loaded</title>").unwrap(),
    )
    .expect("the engine starts");
    let started = Instant::now();
    while !engine.page().loaded || engine.page().title.as_deref() != Some("Loaded") {
        assert!(
            started.elapsed() < Duration::from_secs(90),
            "the page did not load: {:?}",
            engine.page()
        );
        engine.spin();
        thread::sleep(Duration::from_millis(10));
    }
    engine.read("String(CSS.supports('backdrop-filter', 'blur(2px)'))");
    let started = Instant::now();
    let answer = loop {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the page did not answer"
        );
        engine.spin();
        if let Some(text) = engine.take_read().into_iter().next() {
            break text;
        }
        thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(answer, "true");
}
