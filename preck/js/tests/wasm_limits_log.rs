// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The log names each limit of `WebAssembly` that a page meets, once (issue #2120). A test file
//! of its own: what is written once per process depends on what ran before in it.

#![cfg(all(
    feature = "boa",
    not(feature = "spidermonkey"),
    target_pointer_width = "64"
))]

mod wasm_common;

use std::sync::Mutex;

use wasm_common::*;

/// The errors of the whole test program.
struct Errors(Mutex<Vec<String>>);

static ERRORS: Errors = Errors(Mutex::new(Vec::new()));

impl log::Log for Errors {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Error
    }

    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            self.0
                .lock()
                .expect("nothing panics here")
                .push(record.args().to_string());
        }
    }

    fn flush(&self) {}
}

#[test]
fn a_limit_that_is_met_is_written_to_the_log_once() {
    log::set_logger(&ERRORS).expect("no other test sets a logger");
    // As a content process of a release build: errors only.
    log::set_max_level(log::LevelFilter::Error);
    let written = || {
        let mut errors = ERRORS.0.lock().expect("nothing panics here");
        std::mem::take(&mut *errors)
    };
    let mut context = context();

    // A growth over the maximum that script named is no limit of ours.
    assert_eq!(
        eval(
            &mut context,
            "var memory = new WebAssembly.Memory({ initial: 1, maximum: 1 });
             try { memory.grow(1) } catch (e) { e.name }"
        ),
        "RangeError"
    );
    assert_eq!(written(), Vec::<String>::new());

    // 2 GiB is what a realm may have; the page catches the error, twice.
    assert_eq!(
        eval(
            &mut context,
            "var names = [];
             for (var i = 0; i < 2; i++)
                 try { new WebAssembly.Memory({ initial: 40000 }) } catch (e) { names.push(e.name) }
             names.join()"
        ),
        "RangeError,RangeError"
    );
    assert_eq!(written(), ["WebAssembly limit: bytes of memory"]);

    assert_eq!(
        eval(
            &mut context,
            "var kept = [], names = [];
             for (var i = 0; i < 2; i++)
                 try { for (;;) kept.push(new WebAssembly.Memory({ initial: 0 })) }
                 catch (e) { names.push(e.name) }
             names.join()"
        ),
        "RangeError,RangeError"
    );
    assert_eq!(
        written(),
        ["WebAssembly limit: memories, tables or globals"]
    );

    // Calls from script into WebAssembly and back, without end.
    let calls = Builder::default()
        .import("f", &[], &[])
        .function("g", &[], &[], &call(0));
    declare(&mut context, "calls", &calls);
    assert_eq!(
        eval(
            &mut context,
            "var exports = instantiate(calls, { env: { f: () => exports.g() } });
             var names = [];
             for (var i = 0; i < 2; i++)
                 try { exports.g() } catch (e) { names.push(e.name) }
             names.join()"
        ),
        "RangeError,RangeError"
    );
    assert_eq!(written(), ["WebAssembly limit: depth of calls"]);
}
