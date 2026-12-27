// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The window says once that the processor draws the pages after a lost graphics card (issue
//! #1416). The only test of this module, and no other here may start the engine, which can be
//! started once in a process: so it is this test program again. It needs no display.

use std::process::Command;

use super::*;
use crate::commands::{Key, Shortcut};

const TEST: &str = "app::card_tests::the_window_says_once_that_the_processor_draws_the_pages";
const RUN: &str = "PRECK_WINDOW_CARD_RUN";

fn one_run() {
    let (mut app, _) = App::boot(Options {
        no_profile: true,
        ..Options::default()
    });
    assert!(app.engine.is_some(), "{:?}", app.problem);
    let said = |app: &App| app.status_text().as_deref() == Some(strings::PAGES_BY_PROCESSOR);
    let _ = app.pump();
    assert!(!said(&app));
    app.engine
        .as_ref()
        .expect("an engine")
        .say_pages_on_processor_for_testing();
    let _ = app.pump();
    assert!(said(&app), "{:?}", app.status_text());
    // It stays until the next key, and does not come back.
    let _ = app.pump();
    assert!(said(&app));
    let _ = app.update(Message::Key(Shortcut {
        ctrl: false,
        alt: false,
        shift: false,
        key: Key::Char('x'),
    }));
    let _ = app.pump();
    assert!(!said(&app));
}

#[test]
fn the_window_says_once_that_the_processor_draws_the_pages() {
    if std::env::var_os(RUN).is_some() {
        one_run();
        return;
    }
    let status = Command::new(std::env::current_exe().expect("this program"))
        .args(["--exact", TEST, "--nocapture"])
        .env(RUN, "1")
        .status()
        .expect("run");
    assert!(status.success());
}
