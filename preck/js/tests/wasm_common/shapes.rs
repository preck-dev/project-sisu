// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The shapes of module that are slow to compile, or take much memory
//! (`docs/design/boa-swap/milestone-8.md`, section 7).

use js::wasm;

use super::{Builder, I32, number};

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

/// `local.get 0, local.get 0, i32.add, local.set 0`, over and over.
fn sums(length: usize) -> Vec<u8> {
    [0x20, 0x00, 0x20, 0x00, 0x6a, 0x21, 0x00].repeat(length / 7)
}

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

/// `depth` loops inside each other, with `count` locals live across them.
fn nested_loops(depth: usize, count: usize) -> Vec<u8> {
    let mut code = set_all(count);
    for _ in 0..depth {
        code.extend([0x03, 0x40, GET, 0x00, 0x0d, 0x00]);
    }
    code.extend(std::iter::repeat_n(END, depth));
    code.extend(read_all(count));
    code
}

/// A module of one function of an `i32` with `locals` more.
fn one(locals: usize, body: &[u8]) -> Vec<u8> {
    Builder::default()
        .function_with_locals("f", &[I32], &[], locals as u32, body)
        .build()
}

/// A module of `count` such functions.
fn many(count: usize, locals: usize, body: &[u8]) -> Vec<u8> {
    let mut many = Builder::default();
    for index in 0..count {
        many = many.function_with_locals(&format!("f{index}"), &[I32], &[], locals as u32, body);
    }
    many.build()
}

/// A function of an `i32` in a module with a memory: the parameter, `piece` over and over,
/// `drop`.
fn chain(count: usize, piece: &[u8]) -> Vec<u8> {
    let body = [local(GET, 0), piece.repeat(count), vec![DROP]].concat();
    Builder::default()
        .memory(1)
        .function("f", &[I32], &[], &body)
        .build()
}

/// A function that pushes 1,000 values, has `piece` over and over, and drops them. Type 0, that
/// of the import that `call 0` calls, takes 1,000 values and gives 1,000.
fn thousand(count: usize, piece: &[u8]) -> Vec<u8> {
    let body = [
        local(GET, 0).repeat(1_000),
        piece.repeat(count),
        vec![DROP; 1_000],
    ]
    .concat();
    Builder::default()
        .import("g", &[I32; 1_000], &[I32; 1_000])
        .function("f", &[I32], &[], &body)
        .build()
}

/// As many functions with a `br_table` of 34 targets across 34 locals as a module may have
/// bytes: each is small, all together are not.
fn small_tables() -> Vec<u8> {
    let body = branch_table(34, 34);
    many(wasm::MODULE_BYTES / (body.len() + 64), 34, &body)
}

const CALL: [u8; 2] = [0x10, 0x00];
/// `block` and `loop` of type 0, each with its `end`.
const BLOCK_OF_TYPE: [u8; 3] = [0x02, 0x00, END];
const LOOP_OF_TYPE: [u8; 3] = [0x03, 0x00, END];
/// `i32.eqz`.
const EQZ: [u8; 1] = [0x45];
/// `i32.load`.
const LOAD: [u8; 3] = [0x28, 0x02, 0x00];
/// `f64.convert_i32_s`, `i32.trunc_f64_s`.
const CONVERT: [u8; 2] = [0xb7, 0xaa];
/// `local.get 0` three times, `memory.copy` of memory 0.
const COPY: [u8; 10] = [0x20, 0x00, 0x20, 0x00, 0x20, 0x00, 0xfc, 0x0a, 0x00, 0x00];

/// What compiling makes of a shape.
#[derive(Clone, Copy, PartialEq)]
pub enum Expected {
    /// Compiled, within the time of an ordinary module.
    Quick,
    /// Compiled, near the most that is accepted.
    AtTheLimit,
    /// A `RangeError`, before it is compiled.
    Refused,
}

pub use Expected::{AtTheLimit, Quick, Refused};

/// The shapes, and what becomes of each.
pub const SHAPES: [(&str, Expected); 32] = [
    ("one long body", Quick),
    ("49,999 locals live at once", Quick),
    ("100,000 nested blocks", Quick),
    ("many functions", Quick),
    ("a br_table of 700 targets across 700 locals", AtTheLimit),
    ("a br_table of 4,000 targets across 250 locals", AtTheLimit),
    ("8,000 nested loops across 250 locals", AtTheLimit),
    ("four functions near the limit", AtTheLimit),
    ("a br_table of 50,000 targets", Refused),
    ("a br_table across 10,000 live locals", Refused),
    ("many br_tables of 50,000 targets", Refused),
    ("a br_table of 1,000 targets across 1,000 locals", Refused),
    ("4,000 nested loops across 1,000 locals", Refused),
    ("a br_table of 50,000 targets in a later function", Refused),
    ("six functions near the limit", Refused),
    ("200 calls of 1,000 values", AtTheLimit),
    ("3,000 calls of 1,000 values", Refused),
    ("300 blocks of 1,000 values", AtTheLimit),
    ("1,000 blocks of 1,000 values", Refused),
    ("100 loops of 1,000 values", AtTheLimit),
    ("300 loops of 1,000 values", Refused),
    ("150,000 loads", AtTheLimit),
    ("500,000 loads", Refused),
    ("900,000 tests for zero", AtTheLimit),
    ("7,000,000 tests for zero", Refused),
    ("40,000 conversions", AtTheLimit),
    ("3,500,000 conversions", Refused),
    ("3,000 copies of memory", AtTheLimit),
    ("500 functions of 50,000 locals", AtTheLimit),
    ("10,000 functions of 50,000 locals", Refused),
    ("50,001 empty functions", Refused),
    ("small br_tables up to the cap", Refused),
];

/// The module of this name. The limit of the JavaScript interface on one body is 7,654,321
/// bytes, and on locals 50,000 with the parameters.
pub fn shape(what: &str) -> Vec<u8> {
    match what {
        "one long body" => one(0, &sums(7_654_300)),
        "49,999 locals live at once" => one(49_999, &many_locals(49_999)),
        "100,000 nested blocks" => one(0, &nested_blocks(100_000)),
        "many functions" => many(250, 0, &sums(65_000)),
        "a br_table of 700 targets across 700 locals" => one(700, &branch_table(700, 700)),
        "a br_table of 4,000 targets across 250 locals" => one(250, &branch_table(4_000, 250)),
        "8,000 nested loops across 250 locals" => one(250, &nested_loops(8_000, 250)),
        "four functions near the limit" => many(4, 700, &branch_table(700, 700)),
        "a br_table of 50,000 targets" => one(100, &branch_table(50_000, 100)),
        "a br_table across 10,000 live locals" => one(10_000, &branch_table(1_000, 10_000)),
        "many br_tables of 50,000 targets" => {
            let body = branch_table(50_000, 100);
            // Under the cap with what a function takes besides its body.
            many(wasm::MODULE_BYTES / (body.len() + 64), 100, &body)
        },
        "a br_table of 1,000 targets across 1,000 locals" => {
            one(1_000, &branch_table(1_000, 1_000))
        },
        "4,000 nested loops across 1,000 locals" => one(1_000, &nested_loops(4_000, 1_000)),
        "a br_table of 50,000 targets in a later function" => Builder::default()
            .function("a", &[], &[], &[])
            .function_with_locals("b", &[I32], &[], 100, &branch_table(50_000, 100))
            .build(),
        "six functions near the limit" => many(6, 700, &branch_table(700, 700)),
        "200 calls of 1,000 values" => thousand(200, &CALL),
        "3,000 calls of 1,000 values" => thousand(3_000, &CALL),
        "300 blocks of 1,000 values" => thousand(300, &BLOCK_OF_TYPE),
        "1,000 blocks of 1,000 values" => thousand(1_000, &BLOCK_OF_TYPE),
        "100 loops of 1,000 values" => thousand(100, &LOOP_OF_TYPE),
        "300 loops of 1,000 values" => thousand(300, &LOOP_OF_TYPE),
        "150,000 loads" => chain(150_000, &LOAD),
        "500,000 loads" => chain(500_000, &LOAD),
        "900,000 tests for zero" => chain(900_000, &EQZ),
        "7,000,000 tests for zero" => chain(7_000_000, &EQZ),
        "40,000 conversions" => chain(40_000, &CONVERT),
        "3,500,000 conversions" => chain(3_500_000, &CONVERT),
        "3,000 copies of memory" => chain(3_000, &COPY),
        "500 functions of 50,000 locals" => many(500, 49_999, &[]),
        "10,000 functions of 50,000 locals" => many(10_000, 49_999, &[]),
        "50,001 empty functions" => many(50_001, 0, &[]),
        "small br_tables up to the cap" => small_tables(),
        _ => panic!("no module {what}"),
    }
}
