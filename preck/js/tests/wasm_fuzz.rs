// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The harnesses of the fuzz targets (`preck/js/fuzz`, `docs/design/boa-swap/fuzzing.md`) with
//! a few fixed inputs, so that they are built and tried by every change, and `write_seeds` for
//! the first inputs of the fuzzer.

#![cfg(all(
    feature = "boa",
    not(feature = "spidermonkey"),
    target_pointer_width = "64"
))]

#[path = "wasm_fuzz/bridge.rs"]
mod bridge;
#[path = "wasm_fuzz/bytes.rs"]
mod bytes;
#[path = "wasm_fuzz/module.rs"]
mod module;
mod wasm_common;

use wasm_common::{Builder, I32, call, get};

/// Inputs that are the same in every run (xorshift).
fn inputs(count: usize) -> impl Iterator<Item = Vec<u8>> {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    (0..count).map(move |_| {
        let length = 16 + (next() % 1024) as usize;
        (0..length).map(|_| (next() >> 24) as u8).collect()
    })
}

/// Pairs of modules for the target `module`.
fn module_inputs() -> Vec<Vec<u8>> {
    let plain = |name: &str| {
        Builder::default()
            .import("f", &[I32], &[I32])
            .memory(1)
            .table(2)
            .function(name, &[I32], &[I32], &[get(0), call(0)].concat())
            .export_item("memory", 2, 0)
            .custom("name", b"text")
            .build()
    };
    let start = Builder::default().import("f", &[], &[]).start(0).build();
    [
        (plain("one"), plain("one")),
        (plain("one"), plain("two")),
        (start, plain("one")),
    ]
    .into_iter()
    .map(|(first, second)| {
        let mut input = (first.len() as u16).to_le_bytes().to_vec();
        input.extend(first);
        input.extend(second);
        input
    })
    .collect()
}

/// One test, because the harness of the bridge looks at the counts of the process.
#[test]
fn the_harnesses_run() {
    for (number, input) in inputs(300).enumerate() {
        assert!(
            bridge::instantiates(&input),
            "the first instance of input {number} does not link:\n{}",
            bridge::script(&input)
        );
        boa_gc::force_collect();
        bridge::run(&input);
    }
    for input in module_inputs() {
        module::run(&input);
    }
    for input in inputs(200) {
        module::run(&input);
    }
}

/// Writes the first inputs of the fuzzer into `$WASM_FUZZ_SEEDS`.
#[test]
#[ignore = "writes files; the runner in preck/js/fuzz runs it"]
fn write_seeds() {
    let Some(directory) = std::env::var_os("WASM_FUZZ_SEEDS") else {
        return;
    };
    let directory = std::path::PathBuf::from(directory);
    for (target, seeds) in [
        ("bridge", inputs(200).collect::<Vec<_>>()),
        ("module", module_inputs()),
    ] {
        let directory = directory.join(target);
        std::fs::create_dir_all(&directory).expect("the directory can be made");
        for (number, seed) in seeds.iter().enumerate() {
            std::fs::write(directory.join(format!("seed-{number}")), seed)
                .expect("a file can be written");
        }
    }
}
