// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a page may make WebAssembly take (`docs/design/boa-swap/milestone-8.md`, section 7).

#![cfg(all(
    feature = "boa",
    not(feature = "spidermonkey"),
    target_pointer_width = "64"
))]

mod wasm_common;

use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use boa_engine::{Context, JsResult, JsValue, NativeFunction, js_string};
use js::context::in_native_function;
use js::wasm;
use wasm_common::*;

/// The warnings of the whole test program, for the test below that reads them.
struct Warnings(Mutex<Vec<String>>);

static WARNINGS: Warnings = Warnings(Mutex::new(Vec::new()));

impl log::Log for Warnings {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Warn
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

/// The counts of the process are shared by the tests, which therefore run one at a time.
static ALONE: Mutex<()> = Mutex::new(());

/// The name of the error that `count` instances of `module` end with, or how many were made.
fn make(context: &mut Context, module: &str, count: u32) -> String {
    eval(
        context,
        &format!(
            "var made = 0;
             try {{ for (; made < {count}; made++) instantiate({module}); String(made) }}
             catch (e) {{ e.name + ' after ' + made }}"
        ),
    )
}

#[test]
fn the_counts_of_the_process_are_given_back() {
    let _alone = ALONE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let before = wasm::in_use();
    // 64 MiB: a hundred rounds are more than the process may have at once.
    let module = Builder::default().memory(1_024);
    // A context each round, not a realm: Boa frees no realm while its context lives.
    for round in 0..1_100 {
        let mut context = context();
        declare(&mut context, "M", &module);
        assert_eq!(make(&mut context, "M", 1), "1", "round {round}");
        assert_ne!(wasm::in_use(), before);
        drop(context);
        boa_gc::force_collect();
    }
    assert_eq!(wasm::in_use(), before);
}

#[test]
fn memories_and_tables_are_refused_at_the_limit() {
    let _alone = ALONE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut context = context();
    declare(&mut context, "ONE", &Builder::default().memory(1));
    // 2.5 GiB, more than a realm may have.
    declare(&mut context, "BIG", &Builder::default().memory(40_000));
    declare(&mut context, "TABLE", &Builder::default().table(6_000_000));
    declare(&mut context, "NONE", &Builder::default());

    assert_eq!(make(&mut context, "BIG", 1), "RangeError after 0");
    assert_eq!(make(&mut context, "TABLE", 2), "RangeError after 1");
    assert_eq!(make(&mut context, "ONE", 101), "RangeError after 100");
    // The page goes on.
    assert_eq!(make(&mut context, "NONE", 1), "1");
    // Collected while this test has the process to itself: the other one looks at the counts.
    drop(context);
    boa_gc::force_collect();
}

/// A run over real sites finds the limits in the log, also where the page goes on (issue #2120).
#[test]
fn a_limit_that_is_met_is_written_to_the_log() {
    let _alone = ALONE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    log::set_logger(&WARNINGS).expect("no other test sets a logger");
    log::set_max_level(log::LevelFilter::Warn);
    let met = || {
        let mut warnings = WARNINGS.0.lock().expect("nothing panics here");
        std::mem::take(&mut *warnings)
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
    assert_eq!(met(), Vec::<String>::new());

    // 2 GiB is what a realm may have; the page catches the error.
    assert_eq!(
        eval(
            &mut context,
            "try { new WebAssembly.Memory({ initial: 40000 }) } catch (e) { e.name }"
        ),
        "RangeError"
    );
    assert_eq!(met(), ["WebAssembly limit: bytes of memory"]);

    assert_eq!(
        eval(
            &mut context,
            "var kept = [];
             try { for (;;) kept.push(new WebAssembly.Memory({ initial: 0 })) } catch (e) { e.name }"
        ),
        "RangeError"
    );
    assert_eq!(met(), ["WebAssembly limit: memories, tables or globals"]);

    // Calls from script into WebAssembly and back, without end.
    let calls = Builder::default()
        .import("f", &[], &[])
        .function("g", &[], &[], &call(0));
    declare(&mut context, "calls", &calls);
    assert_eq!(
        eval(
            &mut context,
            "var exports = instantiate(calls, { env: { f: () => exports.g() } });
             try { exports.g() } catch (e) { e.name }"
        ),
        "RangeError"
    );
    assert_eq!(met(), ["WebAssembly limit: depth of calls"]);
    drop(context);
    boa_gc::force_collect();
}

#[test]
fn a_refused_instantiation_takes_no_instance_and_no_table() {
    let _alone = ALONE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut context = context();
    // More elements than a realm may have.
    declare(&mut context, "OVER", &Builder::default().table(11_000_000));
    declare(&mut context, "TABLE", &Builder::default().table(1));
    // More than the realm may have of instances, and of tables.
    assert_eq!(
        eval(
            &mut context,
            "var refused = 0;
             for (var i = 0; i < 1100; i++) {
                 try { instantiate(OVER) } catch (e) { if (e instanceof RangeError) refused++ }
             }
             String(refused)"
        ),
        "1100"
    );
    assert_eq!(make(&mut context, "TABLE", 101), "RangeError after 100");
    declare(&mut context, "NONE", &Builder::default());
    assert_eq!(make(&mut context, "NONE", 1_000), "RangeError after 900");
}

/// What a store's heap of references takes once something is made in it.
const REFERENCE_HEAP_PAGE: usize = 64 << 10;

/// What the start function's import does in the test below.
fn interrupt(_: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    context.interrupt_flag().store(true, Ordering::Release);
    Ok(JsValue::undefined())
}

#[test]
fn a_start_function_whose_import_throws_keeps_the_instance() {
    let _alone = ALONE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let before = wasm::in_use();
    let mut context = context();
    context
        .register_global_builtin_callable(
            js_string!("interrupt"),
            0,
            NativeFunction::from_fn_ptr(interrupt),
        )
        .expect("a new realm has no `interrupt`");
    // The import is the function 0, the start function is 1 and calls it.
    let module = Builder::default()
        .import("f", &[], &[])
        .function("start", &[], &[], &call(0))
        .memory(1_024)
        .start(1);
    declare(&mut context, "M", &module);
    assert_eq!(
        eval(
            &mut context,
            "var thrown = {};
             try { instantiate(M, { env: { f: () => { throw thrown } } }); 'none' }
             catch (e) { String(e === thrown) }"
        ),
        "true"
    );
    // The memory stays: the store keeps the instance until it goes. What was thrown went
    // through the heap of references, which counts too.
    let kept = (before.0 + (64 << 20) + REFERENCE_HEAP_PAGE, before.1 + 1);
    assert_eq!(wasm::in_use(), kept);

    // The loop is where Boa sees the flag, inside the start function's import.
    let stopped = run(
        &mut context,
        "var log = [];
         try { instantiate(M, { env: { f: () => { interrupt(); for (;;) {} } } }) }
         catch (e) { log.push('caught') }
         finally { log.push('finally') }",
    );
    // As text at once: the error would keep what is collected below.
    let error = stopped
        .expect_err("the interrupt ends the script")
        .to_string();
    assert!(error.contains("the host interrupted"), "{error}");
    context.interrupt_flag().store(false, Ordering::Release);
    assert_eq!(eval(&mut context, "log.join()"), "");
    let both = (before.0 + (128 << 20) + REFERENCE_HEAP_PAGE, before.1 + 2);
    assert_eq!(wasm::in_use(), both);

    drop(context);
    boa_gc::force_collect();
    assert_eq!(wasm::in_use(), before);
}

/// Wasm's own `throw` takes room in the heap of references too.
#[test]
fn a_start_function_that_fills_the_heap_of_references_keeps_the_instance() {
    let _alone = ALONE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let before = wasm::in_use();
    let mut context = context();
    const V128: u8 = 0x7b;
    // The function 0 throws the tag with 1,000 zeros: `v128.const 0` each, then `throw 0`.
    let mut throws = [[0xfd, 0x0c].as_slice(), &[0; 16]].concat().repeat(1_000);
    throws.extend([0x08, 0]);
    // The function 1 keeps what it catches on its stack while it calls itself:
    // `block (result exnref) try_table (catch_all_ref 0) call 0 end unreachable end
    // call 1 throw_ref`.
    let keeps = [
        0x02, 0x69, 0x1f, 0x40, 1, 0x03, 0, 0x10, 0, 0x0b, 0x00, 0x0b, 0x10, 1, 0x0a,
    ];
    let module = Builder::default()
        .tag(&[V128; 1_000])
        .function("throws", &[], &[], &throws)
        .function("keeps", &[], &[], &keeps)
        .memory(1_024)
        .start(1);
    declare(&mut context, "M", &module);
    assert_eq!(
        eval(
            &mut context,
            "try { instantiate(M); 'none' } catch (e) { e.name + ': ' + e.message }"
        ),
        "RangeError: the heap of references is full"
    );
    // The store keeps the instance until it goes, and with it the memory.
    let kept = wasm::in_use();
    assert!(kept.0 >= before.0 + (64 << 20), "{kept:?}");
    assert_eq!(kept.1, before.1 + 1);

    drop(context);
    boa_gc::force_collect();
    assert_eq!(wasm::in_use(), before);
}

/// An interrupt that is asked for while a module is compiled ends the wait at once.
#[test]
fn an_interrupt_ends_the_wait_for_a_slow_compile() {
    // Many functions, so that compiling takes longer than the thread sleeps.
    let body = [0x41, 0, 0x41, 1, 0x6a].iter().copied();
    let body: Vec<u8> = body
        .chain([0x41, 1, 0x6a].repeat(20_000))
        .chain([0x1a])
        .collect();
    let mut module = Builder::default();
    for index in 0..100 {
        module = module.function(&format!("f{index}"), &[], &[], &body);
    }
    let module = module.build();
    set_compiler();
    let mut context = Context::default();
    let flag = context.interrupt_flag();
    let asking = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        let asked = Instant::now();
        flag.store(true, Ordering::Release);
        asked
    });
    let compiled = in_native_function(&mut context, |cx| wasm::compile(cx, &module).map(|_| ()));
    let ended = Instant::now();
    let asked = asking.join().expect("the thread ends");
    let error = compiled
        .expect_err("the compile takes longer than the thread sleeps")
        .to_string();
    assert!(error.contains("the host interrupted"), "{error}");
    assert!(ended.duration_since(asked) < Duration::from_millis(100));
}

#[test]
fn a_start_function_that_passes_v128_to_an_import_keeps_the_instance() {
    let _alone = ALONE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let before = wasm::in_use();
    let mut context = context();
    // `v128.const 0`, then the import, which is the function 0.
    let mut body = vec![0xfd, 0x0c];
    body.extend([0; 16]);
    body.extend(call(0));
    let module = Builder::default()
        .import("f", &[V128], &[])
        .function("start", &[], &[], &body)
        .memory(1_024)
        .start(1);
    declare(&mut context, "M", &module);
    assert_eq!(
        eval(
            &mut context,
            "try { instantiate(M, { env: { f: () => {} } }); 'none' } catch (e) { e.name }"
        ),
        "TypeError"
    );
    // The `TypeError` went into Wasm as an exception, through the heap of references.
    let kept = (before.0 + (64 << 20) + REFERENCE_HEAP_PAGE, before.1 + 1);
    assert_eq!(wasm::in_use(), kept);

    drop(context);
    boa_gc::force_collect();
    assert_eq!(wasm::in_use(), before);
}

#[test]
fn a_module_over_the_size_limit_is_a_range_error() {
    let over = Builder::default()
        .custom("padding", &vec![0; wasm::MODULE_BYTES])
        .build();
    assert!(wasm::validate(&over), "`validate` still answers");
    set_compiler();
    let mut context = Context::default();
    let refused = in_native_function(&mut context, |cx| wasm::compile(cx, &over).is_err());
    let error = refused.expect_err("an exception is pending");
    assert!(error.to_string().starts_with("RangeError"), "{error}");
}
