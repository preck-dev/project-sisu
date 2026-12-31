// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Before a limit of the process refuses WebAssembly something, what is garbage is collected
//! (issue #2512). A test file of its own: each test fills the process.

#![cfg(all(
    feature = "boa",
    not(feature = "spidermonkey"),
    target_pointer_width = "64"
))]

mod wasm_common;

use std::sync::{Mutex, MutexGuard, PoisonError};

use boa_engine::Context;
use js::wasm;
use wasm_common::*;

/// The memories and the bytes that the process may have.
const MEMORIES: usize = 1_000;
const BYTES: usize = 4 << 30;
const PAGE: usize = 64 << 10;

/// The counts of the process are shared by the tests, which therefore run one at a time.
fn alone() -> MutexGuard<'static, ()> {
    static ALONE: Mutex<()> = Mutex::new(());
    ALONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A context with the modules `ONE`, a memory of a page, and `GIB`, a memory of 1 GiB, and
/// `GROW`, a memory of a page and `g(pages)`, which grows it from inside WebAssembly.
fn asking() -> Context {
    let mut context = context();
    declare(&mut context, "ONE", &Builder::default().memory(1));
    declare(&mut context, "GIB", &Builder::default().memory(16_384));
    // `local.get 0`, `memory.grow`.
    let grow = Builder::default()
        .memory(1)
        .function("g", &[I32], &[I32], &[0x20, 0, 0x40, 0]);
    declare(&mut context, "GROW", &grow);
    context
}

/// Contexts that together have `count` instances of `module`, at most `each` in one.
fn holding(module: &Builder, count: usize, each: usize) -> Vec<Context> {
    (0..count.div_ceil(each))
        .map(|index| {
            let mut context = context();
            declare(&mut context, "M", module);
            let here = each.min(count - index * each);
            assert_eq!(
                eval(
                    &mut context,
                    &format!(
                        "var all = []; while (all.length < {here}) all.push(instantiate(M)); 'made'"
                    )
                ),
                "made"
            );
            context
        })
        .collect()
}

/// Every memory that the process may have, as garbage that no collection has taken.
fn memories_as_garbage() {
    let held = holding(&Builder::default().memory(0), MEMORIES, 100);
    drop(held);
    assert_eq!(wasm::in_use().1, MEMORIES, "not collected yet");
}

/// Every byte that the process may have but a page, likewise.
fn bytes_as_garbage() {
    let held = holding(&Builder::default().memory(16_384), (BYTES >> 30) - 1, 1);
    let less = holding(&Builder::default().memory(16_383), 1, 1);
    drop((held, less));
    assert!(wasm::in_use().0 >= BYTES - PAGE, "not collected yet");
}

/// Runs `script` in a context that was made before `fill` left its garbage, and expects a
/// collection to have made room for it.
fn collects_first(fill: fn(), before: &str, script: &str, expected: &str) {
    let _alone = alone();
    boa_gc::force_collect();
    let mut context = asking();
    eval(&mut context, before);
    fill();
    let collections = wasm::collections_for_limits();
    assert_eq!(eval(&mut context, script), expected);
    assert_eq!(wasm::collections_for_limits(), collections + 1);
    drop(context);
    boa_gc::force_collect();
}

#[test]
fn a_new_memory_collects_before_it_is_refused() {
    collects_first(
        memories_as_garbage,
        "'ready'",
        "instantiate(ONE); 'made'",
        "made",
    );
}

#[test]
fn an_instantiation_collects_before_it_is_refused_for_its_bytes() {
    collects_first(
        bytes_as_garbage,
        "'ready'",
        "instantiate(GIB); 'made'",
        "made",
    );
}

#[test]
fn memory_grow_of_wasm_collects_before_it_gives_minus_one() {
    collects_first(
        bytes_as_garbage,
        // Its page is part of what fills the process, so one context holds a page less.
        "var exports = instantiate(GROW); 'ready'",
        "String(exports.g(16))",
        "1",
    );
}

/// All that the process may have is alive: a page that asks again and again gets a few
/// collections, not one for each request.
#[test]
fn a_loop_at_the_limit_makes_few_collections() {
    let _alone = alone();
    boa_gc::force_collect();
    let mut context = asking();
    let held = holding(&Builder::default().memory(0), MEMORIES, 100);
    let collections = wasm::collections_for_limits();
    assert_eq!(
        eval(
            &mut context,
            "var refused = 0;
             for (var i = 0; i < 1000; i++)
                 try { instantiate(ONE) } catch (e) { if (e instanceof RangeError) refused++ }
             String(refused)"
        ),
        "1000"
    );
    // At the 1st, 2nd, 4th, ..., 512th.
    assert_eq!(wasm::collections_for_limits(), collections + 10);
    drop(held);
    // The count begins anew when something is given back.
    boa_gc::force_collect();
    let held = holding(&Builder::default().memory(0), MEMORIES, 100);
    let collections = wasm::collections_for_limits();
    assert_eq!(
        eval(
            &mut context,
            "try { instantiate(ONE); 'made' } catch (e) { e.name }"
        ),
        "RangeError"
    );
    assert_eq!(wasm::collections_for_limits(), collections + 1);
    drop(held);
    drop(context);
    boa_gc::force_collect();
}

/// The collections of 100 refusals of `script`, between which `between` runs.
fn collections_of_100(context: &mut Context, script: &str, mut between: impl FnMut()) -> usize {
    let collections = wasm::collections_for_limits();
    for _ in 0..100 {
        between();
        assert_eq!(
            eval(
                context,
                &format!("try {{ {script}; 'made' }} catch (e) {{ e.name }}")
            ),
            "RangeError"
        );
    }
    wasm::collections_for_limits() - collections
}

/// A page makes and drops a realm that holds code and no memory between its requests: that
/// gives back nothing of what was refused, so the count does not begin anew.
#[test]
fn realms_that_give_back_another_kind_do_not_make_more_collections() {
    let _alone = alone();
    boa_gc::force_collect();
    let mut asking = asking();
    let held = holding(&Builder::default().memory(0), MEMORIES, 100);
    let collections = collections_of_100(&mut asking, "instantiate(ONE)", || {
        drop(holding(&Builder::default(), 1, 1));
    });
    // At the 1st, 2nd, 4th, ..., 64th.
    assert_eq!(collections, 7);
    drop(held);
    drop(asking);
    boa_gc::force_collect();
}

/// Likewise a realm that gives back some of what was refused, but less than was asked.
#[test]
fn realms_that_give_back_too_little_do_not_make_more_collections() {
    let _alone = alone();
    boa_gc::force_collect();
    let mut asking = asking();
    // All the bytes but a page.
    let held = holding(&Builder::default().memory(16_384), (BYTES >> 30) - 1, 1);
    let less = holding(&Builder::default().memory(16_383), 1, 1);
    let collections = collections_of_100(&mut asking, "instantiate(GIB)", || {
        drop(holding(&Builder::default().memory(1), 1, 1));
        // As one of the engine's own collections would.
        boa_gc::force_collect();
    });
    assert_eq!(collections, 7);
    drop((held, less, asking));
    boa_gc::force_collect();
}
