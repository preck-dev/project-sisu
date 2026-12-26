// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How long the script's thread compiles for, and how much memory that takes, at the most: run
//! by hand, in a release build, on Linux (`docs/design/boa-swap/milestone-8.md`, section 7).
//! Each module is compiled in a process of its own, so that its peak memory is its own:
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
use wasm_common::*;

/// What the longest of these may take on the CI runner, in a release build.
const THRESHOLD: Duration = Duration::from_secs(1);

/// The most that the process may have held when it has compiled one of them, in KiB.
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

fn time(what: &str, module: &[u8]) -> Duration {
    assert!(module.len() <= wasm::MODULE_BYTES, "{what} is not accepted");
    let mut context = Context::default();
    let start = Instant::now();
    in_native_function(&mut context, |cx| wasm::compile(cx, module).map(|_| ()))
        .expect("no exception")
        .expect("compiled");
    let taken = start.elapsed();
    println!("{what}: {} bytes in {taken:?}", module.len());
    taken
}

/// `local.get 0, local.get 0, i32.add, local.set 0`, over and over.
fn sums(length: usize) -> Vec<u8> {
    [0x20, 0x00, 0x20, 0x00, 0x6a, 0x21, 0x00].repeat(length / 7)
}

/// `local.get index` or `local.set index`, for an index of any size.
fn local(opcode: u8, index: usize) -> Vec<u8> {
    let mut code = vec![opcode];
    code.extend(number(index));
    code
}

const GET: u8 = 0x20;
const SET: u8 = 0x21;
const ADD: u8 = 0x6a;
const DROP: u8 = 0x1a;
/// `block` with no result.
const BLOCK: [u8; 2] = [0x02, 0x40];
const END: u8 = 0x0b;

/// Every one of `count` locals is set from the parameter, and only then is each read: all of
/// them are live at once.
fn set_all(count: usize) -> Vec<u8> {
    (1..=count)
        .flat_map(|index| [local(GET, 0), local(GET, 0), vec![ADD], local(SET, index)].concat())
        .collect()
}

fn read_all(count: usize) -> Vec<u8> {
    let mut code = local(GET, 0);
    for index in 1..=count {
        code.extend(local(GET, index));
        code.push(ADD);
    }
    code.push(DROP);
    code
}

fn many_locals(count: usize) -> Vec<u8> {
    [set_all(count), read_all(count)].concat()
}

/// A `br_table` with one target for each of `depth` nested blocks, with `count` locals live
/// across it.
fn branch_table(depth: usize, count: usize) -> Vec<u8> {
    let mut code = set_all(count);
    code.extend(BLOCK.repeat(depth));
    code.extend(local(GET, 0));
    code.push(0x0e);
    code.extend(number(depth));
    for target in 0..depth {
        code.extend(number(target));
    }
    code.extend(number(0));
    for block in 0..depth {
        code.push(END);
        // Something happens at each place where the table lands.
        code.extend(local(GET, block % count + 1));
        code.extend(local(SET, (block + 7) % count + 1));
    }
    code.extend(read_all(count));
    code
}

fn nested_blocks(depth: usize) -> Vec<u8> {
    let mut code = Vec::new();
    for _ in 0..depth {
        code.extend(BLOCK);
        // `local.get 0, br_if 0`.
        code.extend([GET, 0x00, 0x0d, 0x00]);
    }
    code.extend(std::iter::repeat_n(END, depth));
    code
}

/// The module of this name. The limit of the JavaScript interface on one body is 7,654,321
/// bytes, and on locals 50,000 with the parameters.
fn module(what: &str) -> Vec<u8> {
    let one = |locals: usize, body: &[u8]| {
        Builder::default()
            .function_with_locals("f", &[I32], &[], locals as u32, body)
            .build()
    };
    let many = |count: usize, locals: u32, body: &[u8]| {
        let mut many = Builder::default();
        for index in 0..count {
            many = many.function_with_locals(&format!("f{index}"), &[I32], &[], locals, body);
        }
        many.build()
    };
    match what {
        "one long body" => one(0, &sums(7_654_300)),
        "49,999 locals live at once" => one(49_999, &many_locals(49_999)),
        "a br_table of 50,000 targets" => one(100, &branch_table(50_000, 100)),
        "a br_table across 10,000 live locals" => one(10_000, &branch_table(1_000, 10_000)),
        "100,000 nested blocks" => one(0, &nested_blocks(100_000)),
        "many functions" => many(250, 0, &sums(65_000)),
        "many br_tables of 50,000 targets" => {
            let body = branch_table(50_000, 100);
            // Under the cap with what a function takes besides its body.
            many(wasm::MODULE_BYTES / (body.len() + 64), 100, &body)
        },
        _ => panic!("no module {what}"),
    }
}

/// The modules, and whether each is held to the two limits. The `br_table` shapes are not: no cap
/// helps, and they are why WebAssembly is off by default until it is compiled off the script's
/// thread. Their figures are printed all the same.
const MODULES: [(&str, bool); 7] = [
    ("one long body", true),
    ("49,999 locals live at once", true),
    ("100,000 nested blocks", true),
    ("many functions", true),
    ("a br_table of 50,000 targets", false),
    ("a br_table across 10,000 live locals", false),
    ("many br_tables of 50,000 targets", false),
];

#[test]
#[ignore = "a measurement, not a check"]
fn compile_time_at_the_limits() {
    if let Ok(what) = std::env::var(ONE) {
        let taken = time(&what, &module(&what));
        println!("RESULT {} {}", taken.as_millis(), peak_memory());
        return;
    }
    let mut over = Vec::new();
    for (what, held) in MODULES {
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
        let result = output
            .split_once("RESULT ")
            .and_then(|(_, rest)| rest.lines().next()?.split_once(' '));
        let Some((millis, memory)) = result else {
            panic!("{what}: {output}{}", String::from_utf8_lossy(&child.stderr));
        };
        let taken = Duration::from_millis(millis.parse().expect("milliseconds"));
        let memory: u64 = memory.parse().expect("KiB");
        println!("{what}: {taken:?}, peak {} MiB", memory / 1024);
        if held && taken > THRESHOLD {
            over.push(format!("{what} took {taken:?}"));
        }
        // With one process, an allocation that fails in the compiler ends the browser.
        if held && memory > MEMORY_CEILING {
            over.push(format!("{what} took {} MiB", memory / 1024));
        }
    }
    assert!(over.is_empty(), "{over:?}");
}
