// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The shapes of module that are slow to compile, or take much memory
//! (`docs/design/boa-swap/milestone-8.md`, section 7).

use super::builder::{Builder, I32, number};

/// The largest module that the browser has compiled: `js::MODULE_BYTES`.
const MODULE_BYTES: usize = 16 * 1024 * 1024;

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
        .table(1)
        .function("f", &[I32], &[], &body)
        .build()
}

/// `functions` exported functions, each of which calls an import that takes and gives `values`
/// values `count` times: the code of each stays until all are compiled.
fn calls(functions: usize, count: usize, values: usize) -> Vec<u8> {
    let params = vec![I32; values];
    let body = [
        local(GET, 0).repeat(values),
        CALL.repeat(count),
        vec![DROP; values],
    ]
    .concat();
    let mut module = Builder::default().import("g", &params, &params);
    for index in 0..functions {
        module = module.function(&format!("f{index}"), &[I32], &[], &body);
    }
    module.build()
}

fn vector(items: &[Vec<u8>]) -> Vec<u8> {
    [number(items.len()), items.concat()].concat()
}

/// A module of these sections, each with its number.
fn module(sections: &[(u8, Vec<u8>)]) -> Vec<u8> {
    let mut module = b"\0asm\x01\0\0\0".to_vec();
    for (id, body) in sections {
        module.push(*id);
        module.extend(number(body.len()));
        module.extend(body);
    }
    module
}

const TYPES: u8 = 1;
const IMPORTS: u8 = 2;
const FUNCTIONS: u8 = 3;
const TABLES: u8 = 4;
const MEMORIES: u8 = 5;
const GLOBALS: u8 = 6;
const ELEMENTS: u8 = 9;
const CODE: u8 = 10;
const DATA: u8 = 11;
const TAGS: u8 = 13;

/// A function type that takes and gives half of `values` each. The first parameters are `i64`
/// by the bits of `variant`, so that two variants are two types.
fn signature(variant: usize, values: usize) -> Vec<u8> {
    let half = values / 2;
    let params = (0..half)
        .map(|bit| {
            if bit < 20 && variant >> bit & 1 == 1 {
                0x7e
            } else {
                I32
            }
        })
        .collect();
    [
        vec![0x60],
        number(half),
        params,
        number(half),
        vec![I32; half],
    ]
    .concat()
}

/// `count` different types of `values` values, and nothing else.
fn types(count: usize, values: usize) -> Vec<u8> {
    let types: Vec<_> = (0..count)
        .map(|variant| signature(variant, values))
        .collect();
    module(&[(TYPES, vector(&types))])
}

/// The code of a function: no locals, `body`, `end`.
fn code(body: &[u8]) -> Vec<u8> {
    [number(body.len() + 2), vec![0x00], body.to_vec(), vec![END]].concat()
}

/// `count` functions of `values` values that trap, all named by a declared element segment.
fn named(count: usize, values: usize) -> Vec<u8> {
    let names: Vec<_> = (0..count).map(number).collect();
    let segment = [vec![0x03, 0x00], vector(&names)].concat();
    module(&[
        (TYPES, vector(&[signature(0, values)])),
        (FUNCTIONS, vector(&vec![vec![0x00]; count])),
        (ELEMENTS, vector(&[segment])),
        (CODE, vector(&vec![code(&[0x00]); count])),
    ])
}

/// `count` functions of an `i32` that are not exported, each with `locals` more.
fn unexported(count: usize, locals: usize, body: &[u8]) -> Vec<u8> {
    let declared = if locals == 0 {
        vec![0x00]
    } else {
        [vec![0x01], number(locals), vec![I32]].concat()
    };
    let function = [declared, body.to_vec(), vec![END]].concat();
    let function = [number(function.len()), function].concat();
    module(&[
        (TYPES, vector(&[vec![0x60, 0x01, I32, 0x00]])),
        (FUNCTIONS, vector(&vec![vec![0x00]; count])),
        (CODE, vector(&vec![function; count])),
    ])
}

/// As many functions with a `br_table` of 34 targets across 34 locals as a module may have
/// bytes: each is small, all together are not.
fn small_tables() -> Vec<u8> {
    let body = branch_table(34, 34);
    unexported(MODULE_BYTES / (body.len() + 64), 34, &body)
}

/// `global.get 0, end`: an offset that only the instance knows.
const FROM_GLOBAL: [u8; 3] = [0x23, 0x00, END];
/// `i32.const 0, end`.
const AT_ZERO: [u8; 3] = [0x41, 0x00, END];

/// The import of a global `i32`, `env.g`.
fn imported_global() -> (u8, Vec<u8>) {
    (IMPORTS, vector(&[b"\x03env\x01g\x03\x7f\x00".to_vec()]))
}

/// A module with a table of `length` functions and these element segments, and the one
/// function that they name.
fn with_elements(tables: usize, length: usize, segments: &[Vec<u8>]) -> Vec<u8> {
    let table = [vec![0x70, 0x00], number(length)].concat();
    module(&[
        (TYPES, vector(&[vec![0x60, 0x00, 0x00]])),
        imported_global(),
        (FUNCTIONS, vector(&[vec![0x00]])),
        (TABLES, vector(&vec![table; tables])),
        (ELEMENTS, vector(segments)),
        (CODE, vector(&[code(&[])])),
    ])
}

/// An active segment of `count` elements at `offset`.
fn elements(offset: &[u8], count: usize) -> Vec<u8> {
    let segment = [
        vec![0x00],
        offset.to_vec(),
        number(count),
        vec![0x00; count],
    ]
    .concat();
    with_elements(1, count, &[segment])
}

fn passive_elements(count: usize) -> Vec<u8> {
    let segment = [vec![0x01, 0x00], number(count), vec![0x00; count]].concat();
    with_elements(0, 0, &[segment])
}

/// `count` tables of 1,000,000 elements, each with its last one set.
fn table_images(count: usize) -> Vec<u8> {
    let segments: Vec<_> = (0..count)
        .map(|table| {
            [
                vec![0x02],
                number(table),
                // `i32.const 999_999, end`, the kind of the elements, one element.
                vec![0x41, 0xbf, 0x84, 0x3d, END, 0x00, 0x01, 0x00],
            ]
            .concat()
        })
        .collect();
    with_elements(count, 1_000_000, &segments)
}

/// A memory of one page with `count` data segments of one byte at `offset`.
fn data_segments(count: usize, offset: &[u8]) -> Vec<u8> {
    let segment = [vec![0x00], offset.to_vec(), vec![0x01, 0x07]].concat();
    module(&[
        imported_global(),
        (MEMORIES, vector(&[vec![0x00, 0x01]])),
        (DATA, vector(&vec![segment; count])),
    ])
}

/// `count` memories of 16 MiB, each with a byte at its start and one at its end.
fn memory_images(count: usize) -> Vec<u8> {
    let data: Vec<_> = (0..count)
        .flat_map(|memory| {
            // `i32.const 0` and `i32.const 16_777_214`: a byte less than 16 MiB, so that
            // each memory is made into an image.
            let offsets: [&[u8]; 2] = [&[0x41, 0x00], &[0x41, 0xfe, 0xff, 0xff, 0x07]];
            offsets.map(|offset| {
                [
                    vec![0x02],
                    number(memory),
                    offset.to_vec(),
                    vec![END, 0x01, 0x07],
                ]
                .concat()
            })
        })
        .collect();
    module(&[
        (MEMORIES, vector(&vec![vec![0x00, 0x80, 0x02]; count])),
        (DATA, vector(&data)),
    ])
}

/// `i32.const value, end`.
fn at(value: usize) -> Vec<u8> {
    let mut code = vec![0x41];
    let mut rest = value;
    // Signed: the last byte's bit of the sign stays clear.
    while rest >= 0x40 {
        code.push(rest as u8 | 0x80);
        rest >>= 7;
    }
    code.extend([rest as u8, END]);
    code
}

/// A data segment of `bytes` in `memory` at `offset`.
fn segment(memory: usize, offset: usize, bytes: &[u8]) -> Vec<u8> {
    [
        vec![0x02],
        number(memory),
        at(offset),
        number(bytes.len()),
        bytes.to_vec(),
    ]
    .concat()
}

/// A memory of 16 MiB with `count` segments of one byte, spread from its first byte to its
/// last: no image, and each segment is copied by the function that starts an instance.
fn spread_segments(count: usize) -> Vec<u8> {
    let data: Vec<_> = (0..count)
        .map(|place| segment(0, place * ((16 << 20) - 1) / (count - 1), &[7]))
        .collect();
    module(&[
        (MEMORIES, vector(&[vec![0x00, 0x80, 0x02]])),
        (DATA, vector(&data)),
    ])
}

/// A memory whose image is more than 16 MiB and mostly data, beside `sparse` memories with a
/// byte at each end of 16 MiB: Wasmtime makes all the images.
fn image_beside_sparse(sparse: usize) -> Vec<u8> {
    let mut data = vec![segment(0, 0, &vec![7; 9 << 20]), segment(0, 17 << 20, &[7])];
    for memory in 1..=sparse {
        data.push(segment(memory, 0, &[7]));
        data.push(segment(memory, (16 << 20) - 2, &[7]));
    }
    let mut memories = vec![vec![0x00, 0x80, 0x04]];
    memories.extend(vec![vec![0x00, 0x80, 0x02]; sparse]);
    module(&[(MEMORIES, vector(&memories)), (DATA, vector(&data))])
}

/// A global whose initial value is a sum of `terms` of another global.
fn long_expression(terms: usize) -> Vec<u8> {
    let global = [
        vec![I32, 0x00, 0x23, 0x00],
        [0x23, 0x00, ADD].repeat(terms),
        vec![END],
    ]
    .concat();
    module(&[imported_global(), (GLOBALS, vector(&[global]))])
}

/// `local.get 0`, `if` of type 0, `end`.
const IF_OF_TYPE: [u8; 5] = [0x20, 0x00, 0x04, 0x00, END];
/// `local.get 0`, `call_indirect` of type 0 in table 0.
const INDIRECT_CALL: [u8; 5] = [0x20, 0x00, 0x11, 0x00, 0x00];

const CALL: [u8; 2] = [0x10, 0x00];
/// `block` and `loop` of type 0, each with its `end`.
const BLOCK_OF_TYPE: [u8; 3] = [0x02, 0x00, END];
const LOOP_OF_TYPE: [u8; 3] = [0x03, 0x00, END];
/// `i32.eqz`.
const EQZ: [u8; 1] = [0x45];
/// A module of one function of an `externref`, with `body` as its locals and instructions,
/// and with `elements` as its element segments.
fn of_externref(body: Vec<u8>, elements: &[Vec<u8>]) -> Vec<u8> {
    let kind = vec![0x60, 1, 0x6f, 0];
    let mut sections = vec![(TYPES, vector(&[kind])), (FUNCTIONS, vector(&[vec![0x00]]))];
    if !elements.is_empty() {
        sections.push((ELEMENTS, vector(elements)));
    }
    sections.push((CODE, vector(&[[number(body.len()), body].concat()])));
    module(&sections)
}

/// `local.get 0`, `call 0`: the function calls itself.
const CALL_WITH_REFERENCE: [u8; 4] = [0x20, 0x00, 0x10, 0x00];

/// `count` references alive across `calls` calls.
fn references(count: usize, calls: usize) -> Vec<u8> {
    let body = [
        // One run of locals of `externref`.
        [vec![0x01], number(count), vec![0x6f]].concat(),
        (1..=count)
            .flat_map(|index| [local(GET, 0), local(SET, index)].concat())
            .collect(),
        CALL_WITH_REFERENCE.repeat(calls),
        (1..=count)
            .flat_map(|index| [local(GET, index), vec![DROP]].concat())
            .collect(),
        vec![END],
    ]
    .concat();
    of_externref(body, &[])
}

/// `count` results of calls stay on the operand stack, each under an `i32`, across `calls`
/// more calls that take and give that number. All of them are results of the function.
fn references_under_a_number(count: usize, calls: usize) -> Vec<u8> {
    let results = [vec![0x6f; count], vec![I32]].concat();
    let types = [
        [vec![0x60, 1, I32], number(results.len()), results].concat(),
        // `g`: a number to a reference and a number.
        vec![0x60, 1, I32, 2, 0x6f, I32],
        // `h`: a number to a number.
        vec![0x60, 1, I32, 1, I32],
    ];
    let body = [
        vec![0x00],
        local(GET, 0),
        [0x10, 0x01].repeat(count),
        [0x10, 0x02].repeat(calls),
        vec![END],
    ]
    .concat();
    let functions = [
        [number(body.len()), body].concat(),
        // `ref.null extern`, `local.get 0`.
        code(&[0xd0, 0x6f, 0x20, 0x00]),
        code(&[0x20, 0x00]),
    ];
    module(&[
        (TYPES, vector(&types)),
        (FUNCTIONS, vector(&[vec![0x00], vec![0x01], vec![0x02]])),
        (CODE, vector(&functions)),
    ])
}

/// `count` locals of `externref`, each declared in a run of its own and never written, are
/// read only after `middle`: all of them are alive all through it.
fn unwritten_across(count: usize, middle: Vec<u8>, elements: &[Vec<u8>]) -> Vec<u8> {
    let body = [
        number(count),
        [0x01, 0x6f].repeat(count),
        middle,
        (1..=count)
            .flat_map(|index| [local(GET, index), vec![DROP]].concat())
            .collect(),
        vec![END],
    ]
    .concat();
    of_externref(body, elements)
}

/// `count` references alive across `drops` of `elem.drop` of a passive segment.
fn references_at_elem_drop(count: usize, drops: usize) -> Vec<u8> {
    let passive = vec![0x01, 0x00, 0x00];
    unwritten_across(count, [0xfc, 0x0d, 0x00].repeat(drops), &[passive])
}

/// `count` references alive across `times` of `ref.func 0`, which a declared segment allows.
fn references_at_ref_func(count: usize, times: usize) -> Vec<u8> {
    let declared = vec![0x03, 0x00, 0x01, 0x00];
    unwritten_across(count, [0xd2, 0x00, DROP].repeat(times), &[declared])
}

/// A module of one tag of 1,000 values of the type `value` and one function, with the types
/// `() -> ()` for the function and `() -> 1,000 values` for a block that catches.
fn with_tag(value: u8, function: Vec<u8>) -> Vec<u8> {
    let types = [
        vec![0x60, 0, 0],
        [vec![0x60], number(1_000), vec![value; 1_000], vec![0]].concat(),
        [vec![0x60, 0], number(1_000), vec![value; 1_000]].concat(),
    ];
    module(&[
        (TYPES, vector(&types)),
        (FUNCTIONS, vector(&[vec![0x00]])),
        (TAGS, vector(&[vec![0x00, 0x01]])),
        (CODE, vector(&[[number(function.len()), function].concat()])),
    ])
}

/// `tables` of `try_table` around a call, each with `clauses` of `catch` of a tag of 1,000
/// values: every clause reads every value of the exception.
fn catches(value: u8, tables: usize, clauses: usize) -> Vec<u8> {
    // `try_table`, its `catch 0 0`, `call 0`, `end`.
    let table = [
        vec![0x1f, 0x40],
        number(clauses),
        [0x00, 0x00, 0x00].repeat(clauses),
        vec![0x10, 0x00, END],
    ]
    .concat();
    let body = [
        // No locals, `block` of the type 2.
        vec![0x00, 0x02, 0x02],
        table.repeat(tables),
        // `unreachable`, `end` of the block.
        vec![0x00, END],
        vec![DROP; 1_000],
        vec![END],
    ]
    .concat();
    with_tag(value, body)
}

/// `count` of `throw` of a tag of 1,000 `externref`, each in a block that may be left.
fn throws(count: usize) -> Vec<u8> {
    let throw = [
        BLOCK.to_vec(),
        // `i32.const 0`, `br_if 0`.
        vec![0x41, 0x00, 0x0d, 0x00],
        // `ref.null extern`.
        [0xd0, 0x6f].repeat(1_000),
        // `throw 0`, `end`.
        vec![0x08, 0x00, END],
    ]
    .concat();
    with_tag(0x6f, [vec![0x00], throw.repeat(count), vec![END]].concat())
}

/// `i32.load`.
const LOAD: [u8; 3] = [0x28, 0x02, 0x00];
/// `f64.convert_i32_s`, `i32.trunc_f64_s`.
const CONVERT: [u8; 2] = [0xb7, 0xaa];
/// `local.get 0` three times, `memory.copy` of memory 0.
const COPY: [u8; 10] = [0x20, 0x00, 0x20, 0x00, 0x20, 0x00, 0xfc, 0x0a, 0x00, 0x00];

/// The names of the shapes.
pub const SHAPES: [&str; 67] = [
    "12 functions of 267 calls of 1,000 values",
    "24 functions of 267 calls of 1,000 values",
    "20,000 exported functions of one call of 100 values",
    "48,000 exported functions of one call of 100 values",
    "one long body",
    "49,999 locals live at once",
    "100,000 nested blocks",
    "many functions",
    "a br_table of 700 targets across 700 locals",
    "a br_table of 4,000 targets across 250 locals",
    "8,000 nested loops across 250 locals",
    "four functions near the limit",
    "a br_table of 50,000 targets",
    "a br_table across 10,000 live locals",
    "many br_tables of 50,000 targets",
    "a br_table of 1,000 targets across 1,000 locals",
    "4,000 nested loops across 1,000 locals",
    "a br_table of 50,000 targets in a later function",
    "six functions near the limit",
    "200 calls of 1,000 values",
    "3,000 calls of 1,000 values",
    "300 blocks of 1,000 values",
    "1,000 blocks of 1,000 values",
    "100 loops of 1,000 values",
    "300 loops of 1,000 values",
    "150,000 loads",
    "500,000 loads",
    "900,000 tests for zero",
    "7,000,000 tests for zero",
    "40,000 conversions",
    "3,500,000 conversions",
    "3,000 copies of memory",
    "500 functions of 50,000 locals",
    "10,000 functions of 50,000 locals",
    "50,001 empty functions",
    "small br_tables up to the cap",
    "140 ifs of 1,000 values",
    "200 indirect calls of 1,000 values",
    "600 types of 2,000 values",
    "700 types of 2,000 values",
    "600 named functions of 2,000 values",
    "700 named functions of 2,000 values",
    "40,000 exported functions",
    "50,000 elements at an offset from a global",
    "55,000 elements at an offset from a global",
    "200,000 elements at a constant offset",
    "100,000 passive elements",
    "110,000 passive elements",
    "14,000 data segments at an offset from a global",
    "16,000 data segments at an offset from a global",
    "99,000 data segments at a constant offset",
    "images of 7 memories of 16 MiB",
    "images of 9 memories of 16 MiB",
    "16 tables of a million elements",
    "100 tables of a million elements",
    "a constant expression of 700,000 terms",
    "99,000 data segments spread over 16 MiB",
    "a large image beside 50 sparse memories",
    "10,000 externrefs alive across 20,000 calls",
    "999 externrefs under a number across 60,000 calls",
    "1,000 externrefs never written across 12,500 calls",
    "1,000 externrefs alive at 40,000 of elem.drop",
    "1,000 externrefs alive at 27,000 of ref.func",
    "2,000 catches of 1,000 externrefs in one try_table",
    "2,000 try_tables that catch 1,000 externrefs",
    "2,000 catches of 1,000 v128 in one try_table",
    "1,000 throws of 1,000 externrefs",
];

/// The module of this name. The limit of the JavaScript interface on one body is 7,654,321
/// bytes, and on locals 50,000 with the parameters.
pub fn shape(what: &str) -> Vec<u8> {
    match what {
        "12 functions of 267 calls of 1,000 values" => calls(12, 267, 1_000),
        "24 functions of 267 calls of 1,000 values" => calls(24, 267, 1_000),
        "20,000 exported functions of one call of 100 values" => calls(20_000, 1, 100),
        "48,000 exported functions of one call of 100 values" => calls(48_000, 1, 100),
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
            many(MODULE_BYTES / (body.len() + 64), 100, &body)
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
        "50,001 empty functions" => unexported(50_001, 0, &[]),
        "small br_tables up to the cap" => small_tables(),
        "140 ifs of 1,000 values" => thousand(140, &IF_OF_TYPE),
        "200 indirect calls of 1,000 values" => thousand(200, &INDIRECT_CALL),
        "600 types of 2,000 values" => types(600, 2_000),
        "700 types of 2,000 values" => types(700, 2_000),
        "600 named functions of 2,000 values" => named(600, 2_000),
        "700 named functions of 2,000 values" => named(700, 2_000),
        "40,000 exported functions" => many(40_000, 0, &[]),
        "50,000 elements at an offset from a global" => elements(&FROM_GLOBAL, 50_000),
        "55,000 elements at an offset from a global" => elements(&FROM_GLOBAL, 55_000),
        "200,000 elements at a constant offset" => elements(&AT_ZERO, 200_000),
        "100,000 passive elements" => passive_elements(100_000),
        "110,000 passive elements" => passive_elements(110_000),
        "14,000 data segments at an offset from a global" => data_segments(14_000, &FROM_GLOBAL),
        "16,000 data segments at an offset from a global" => data_segments(16_000, &FROM_GLOBAL),
        "99,000 data segments at a constant offset" => data_segments(99_000, &AT_ZERO),
        "images of 7 memories of 16 MiB" => memory_images(7),
        "images of 9 memories of 16 MiB" => memory_images(9),
        "16 tables of a million elements" => table_images(16),
        "100 tables of a million elements" => table_images(100),
        "a constant expression of 700,000 terms" => long_expression(700_000),
        "99,000 data segments spread over 16 MiB" => spread_segments(99_000),
        "a large image beside 50 sparse memories" => image_beside_sparse(50),
        "10,000 externrefs alive across 20,000 calls" => references(10_000, 20_000),
        "999 externrefs under a number across 60,000 calls" => {
            references_under_a_number(999, 60_000)
        },
        "1,000 externrefs never written across 12,500 calls" => {
            unwritten_across(1_000, CALL_WITH_REFERENCE.repeat(12_500), &[])
        },
        "1,000 externrefs alive at 40,000 of elem.drop" => references_at_elem_drop(1_000, 40_000),
        "1,000 externrefs alive at 27,000 of ref.func" => references_at_ref_func(1_000, 27_000),
        "2,000 catches of 1,000 externrefs in one try_table" => catches(0x6f, 1, 2_000),
        "2,000 try_tables that catch 1,000 externrefs" => catches(0x6f, 2_000, 1),
        "2,000 catches of 1,000 v128 in one try_table" => catches(0x7b, 1, 2_000),
        "1,000 throws of 1,000 externrefs" => throws(1_000),
        _ => panic!("no module {what}"),
    }
}
