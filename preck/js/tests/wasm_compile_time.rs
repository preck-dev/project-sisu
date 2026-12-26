// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How long compiling takes, and how much memory, at the most: run by hand, in a release build,
//! on Linux (`docs/design/boa-swap/milestone-8.md`, section 7). Each module is compiled in a
//! process of its own, so that its peak memory is its own:
//!
//! `cargo test --release -p preck-js --no-default-features --features boa --test
//! wasm_compile_time -- --ignored --nocapture`

#![cfg(all(
    feature = "boa",
    not(feature = "spidermonkey"),
    target_pointer_width = "64"
))]

mod wasm_common;

use std::process::Command;
use std::time::{Duration, Instant};

use boa_engine::Context;
use js::context::in_native_function;
use js::wasm;
use wasm_common::shapes::{AtTheLimit, Quick, Refused, SHAPES, shape};

/// What compiling an ordinary module, or refusing one, may take on the CI runner.
const QUICK: Duration = Duration::from_secs(1);

/// What compiling a module near the most that is accepted may take there.
const SLOWEST: Duration = Duration::from_secs(60);

/// The most that the process may have held when it has compiled or refused one, in KiB.
const MEMORY_CEILING: u64 = 512 * 1024;

/// Set in a child process to the name of the one module that it compiles.
const ONE: &str = "PRECK_WASM_COMPILE_ONE";

/// The most that this process has held, in KiB.
fn peak_memory() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            let line = status
                .lines()
                .find_map(|line| line.strip_prefix("VmHWM:"))?;
            line.trim().strip_suffix(" kB")?.parse().ok()
        })
        .expect("Linux says what the process has held")
}

#[test]
#[ignore = "a measurement, not a check"]
fn compile_time_at_the_limits() {
    if let Ok(what) = std::env::var(ONE) {
        let module = shape(&what);
        let mut context = Context::default();
        let start = Instant::now();
        let compiled =
            in_native_function(&mut context, |cx| wasm::compile(cx, &module).map(|_| ()));
        let taken = start.elapsed();
        let outcome = match compiled {
            Ok(_) => "compiled".to_owned(),
            Err(error) => error.to_string().replace(' ', "_"),
        };
        println!("{what}: {} bytes", module.len());
        println!("RESULT {} {} {outcome}", taken.as_millis(), peak_memory());
        return;
    }
    let mut over = Vec::new();
    for (what, expected) in SHAPES {
        let child = Command::new(std::env::current_exe().expect("this test's program"))
            .args([
                "compile_time_at_the_limits",
                "--exact",
                "--ignored",
                "--nocapture",
            ])
            .env(ONE, what)
            .output()
            .expect("the test's program runs");
        let output = String::from_utf8_lossy(&child.stdout);
        let mut result = output
            .split_once("RESULT ")
            .and_then(|(_, rest)| rest.lines().next())
            .unwrap_or_default()
            .split(' ');
        let (Some(millis), Some(memory), Some(outcome)) =
            (result.next(), result.next(), result.next())
        else {
            panic!("{what}: {output}{}", String::from_utf8_lossy(&child.stderr));
        };
        let taken = Duration::from_millis(millis.parse().expect("milliseconds"));
        let memory: u64 = memory.parse().expect("KiB");
        println!("{what}: {taken:?}, peak {} MiB, {outcome}", memory / 1024);
        let as_expected = match expected {
            Refused => outcome.starts_with("RangeError"),
            Quick | AtTheLimit => outcome == "compiled",
        };
        if !as_expected {
            over.push(format!("{what}: {outcome}"));
        }
        let longest = if expected == AtTheLimit {
            SLOWEST
        } else {
            QUICK
        };
        if taken > longest {
            over.push(format!("{what} took {taken:?}"));
        }
        // With one process, an allocation that fails in the compiler ends the browser.
        if memory > MEMORY_CEILING {
            over.push(format!("{what} took {} MiB", memory / 1024));
        }
    }
    assert!(over.is_empty(), "{over:?}");
}
