// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `js::wasm` on a plain Boa context: calls in both directions, errors, the levels of calls
//! between script and Wasm, and the interrupt (`docs/design/boa-swap/milestone-8.md`,
//! sections 4 and 5).

#![cfg(all(
    feature = "boa",
    not(feature = "spidermonkey"),
    target_pointer_width = "64"
))]

mod wasm_common;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::Ordering;
use std::time::Duration;

use boa_engine::{Context, JsResult, JsString, JsValue, NativeFunction, Script, Source, js_string};
use js::context::in_native_function;
use js::rust::ThreadSafeJSContext;
use js::wasm;
use wasm_common::*;

/// `call` calls the imported `env.f`; `trap` traps; `spin` never ends.
fn levels() -> Builder {
    Builder::default()
        .import("f", &[], &[])
        .function("call", &[], &[], &call(0))
        .function("trap", &[], &[], UNREACHABLE)
        .function("spin", &[], &[], FOREVER)
}

/// A context with `level(f)`, the exports of an instance whose `env.f` is `f`, and `log`.
fn with_levels() -> Context {
    let mut context = context();
    declare(&mut context, "LEVELS", &levels());
    eval(
        &mut context,
        "var log = []; function level(f) { return instantiate(LEVELS, { env: { f: f } }); }",
    );
    context
}

#[test]
fn values_cross_in_both_directions() {
    let mut context = context();
    let both = [get(0), call(0)].concat();
    for (index, ty) in [I32, I64, F32, F64].into_iter().enumerate() {
        let module =
            Builder::default()
                .import("f", &[ty], &[ty])
                .function("through", &[ty], &[ty], &both);
        declare(&mut context, &format!("T{index}"), &module);
    }
    assert_eq!(
        eval(
            &mut context,
            "function through(module, value) {
                return instantiate(module, { env: { f: x => x } }).through(value);
             }
             [through(T0, 4294967297.5), through(T1, 2n ** 64n - 1n),
              through(T2, 0.1), through(T3, 0.1)].join()"
        ),
        "1,-1,0.10000000149011612,0.1"
    );
}

#[test]
fn several_results_are_an_array_both_ways() {
    let mut context = context();
    let module = Builder::default().import("f", &[], &[I32, I32]).function(
        "both",
        &[],
        &[I32, I32],
        &call(0),
    );
    declare(&mut context, "M", &module);
    assert_eq!(
        eval(
            &mut context,
            "instantiate(M, { env: { f: () => new Set([1, 2]) } }).both().join()"
        ),
        "1,2"
    );
}

#[test]
fn an_exported_function_is_one_object_and_is_named_by_its_index() {
    let mut context = with_levels();
    assert_eq!(
        eval(
            &mut context,
            "var a = level(() => {});
             var b = instantiate(LEVELS, { env: { f: a.trap } });
             [a.call.name, a.spin.name, a.call.length, Object.isFrozen(a),
              Object.getPrototypeOf(a)].join()"
        ),
        "1,3,0,true,"
    );
}

#[test]
fn a_function_that_is_exported_again_is_the_same_object() {
    let mut context = context();
    let own = Builder::default()
        .function("first", &[], &[], &[])
        .function("own", &[], &[], &[]);
    declare(&mut context, "OWN", &own);
    let again = Builder::default().import("f", &[], &[]).export("again", 0);
    declare(&mut context, "AGAIN", &again);
    // And once more, from the instance that only passed it on.
    assert_eq!(
        eval(
            &mut context,
            "var a = instantiate(OWN);
             var b = instantiate(AGAIN, { env: { f: a.own } });
             var c = instantiate(AGAIN, { env: { f: b.again } });
             [b.again === a.own, c.again === a.own, a.own.name, c.again.name].join()"
        ),
        "true,true,1,1"
    );
}

#[test]
fn the_first_use_is_not_stopped_by_an_interrupt_or_a_limit() {
    for interrupted in [true, false] {
        let mut context = Context::default();
        context
            .interrupt_flag()
            .store(interrupted, Ordering::Release);
        if !interrupted {
            context.runtime_limits_mut().set_recursion_limit(0);
        }
        let limit = context.runtime_limits().recursion_limit();
        // The state of the realm is made here, to make the `CompileError`.
        let refused = in_native_function(&mut context, |cx| {
            wasm::throw_compile_error(cx, "no module");
        });
        assert!(refused.is_err(), "an error is pending");
        assert_eq!(
            context.interrupt_flag().load(Ordering::Acquire),
            interrupted
        );
        assert_eq!(context.runtime_limits().recursion_limit(), limit);
        context.interrupt_flag().store(false, Ordering::Release);
        context.runtime_limits_mut().set_recursion_limit(512);
        // The three types are there.
        let types = in_native_function(&mut context, |cx| wasm::compile(cx, b"no module").is_err());
        let error = types.expect_err("an error is pending").to_string();
        assert!(error.contains("CompileError"), "{error}");
    }
}

/// A module of the sections given: each its id and its content.
fn of_sections(sections: &[(u8, &[u8])]) -> Vec<u8> {
    let mut module = b"\0asm\x01\0\0\0".to_vec();
    for (id, content) in sections {
        module.push(*id);
        module.extend(number(content.len()));
        module.extend_from_slice(content);
    }
    module
}

/// A module with a memory and one function, of the type `ty` with the instructions `body`.
fn of_body(ty: &[u8], body: &[u8]) -> Vec<u8> {
    let types = [&[0x01][..], ty].concat();
    let mut code = vec![0x00]; // No locals.
    code.extend_from_slice(body);
    code.push(0x0b); // `end`.
    let code = [vec![0x01], number(code.len()), code].concat();
    of_sections(&[
        (1, &types),
        (3, &[0x01, 0x00]),
        (5, &[0x01, 0x00, 0x01]),
        (10, &code),
    ])
}

/// `body` in a function of the type `() -> ()`.
fn of_code(body: &[u8]) -> Vec<u8> {
    of_body(&[0x60, 0x00, 0x00], body)
}

/// One small module for each feature that is on.
fn features_on() -> Vec<(&'static str, Vec<u8>)> {
    // `v128.const 0`.
    let v128 = [&[0xfd, 0x0c][..], &[0; 16]].concat();
    vec![
        (
            "multi-value",
            of_body(&[0x60, 0x00, 0x02, I32, I32], &[0x41, 0, 0x41, 0]),
        ),
        ("sign extension", of_code(&[0x41, 0, 0xc0, 0x1a])),
        (
            "saturating float to int",
            of_code(&[0x43, 0, 0, 0, 0, 0xfc, 0x00, 0x1a]),
        ),
        (
            "a mutable global that is exported",
            of_sections(&[(6, &[1, I32, 1, 0x41, 0, 0x0b]), (7, &[1, 1, b'g', 3, 0])]),
        ),
        ("reference types", of_code(&[0xd0, 0x70, 0x1a])),
        ("externref", of_sections(&[(4, &[1, 0x6f, 0x00, 0])])),
        ("call_ref", of_code(&[0xd0, 0x00, 0x14, 0x00])),
        (
            "a typed reference",
            of_sections(&[(1, &[2, 0x60, 0, 0, 0x60, 1, 0x64, 0, 0])]),
        ),
        (
            "bulk memory",
            of_code(&[0x41, 0, 0x41, 0, 0x41, 0, 0xfc, 0x0b, 0x00]),
        ),
        ("multiple memories", of_sections(&[(5, &[2, 0, 1, 0, 1])])),
        ("tail calls", of_code(&[0x12, 0x00])),
        (
            "extended constants",
            of_sections(&[(6, &[1, I32, 0, 0x41, 1, 0x41, 2, 0x6a, 0x0b])]),
        ),
        ("SIMD", of_code(&[&v128[..], &[0x1a]].concat())),
        ("try_table", of_code(&[0x1f, 0x40, 0x00, 0x0b])),
        (
            "relaxed SIMD",
            of_code(&[&v128[..], &v128, &[0xfd, 0x80, 0x02, 0x1a]].concat()),
        ),
    ]
}

/// One small module for each feature that is off and has something a module can say.
fn features_off() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("memory64", of_sections(&[(5, &[1, 0x04, 1])])),
        ("custom page sizes", of_sections(&[(5, &[1, 0x08, 1, 0])])),
        ("shared memory", of_sections(&[(5, &[1, 0x03, 1, 1])])),
        (
            "a shared global",
            of_sections(&[(6, &[1, I32, 2, 0x41, 0, 0x0b])]),
        ),
        ("legacy exceptions", of_code(&[0x06, 0x40, 0x19, 0x0b])),
        ("a struct type", of_sections(&[(1, &[1, 0x5f, 0])])),
        ("an i31 reference", of_code(&[0x41, 0, 0xfb, 0x1c, 0x1a])),
        ("an array type", of_sections(&[(1, &[1, 0x5e, I32, 0])])),
        (
            "stack switching",
            of_sections(&[(1, &[2, 0x60, 0, 0, 0x5d, 0])]),
        ),
        (
            "memory control",
            of_code(&[0x41, 0, 0x41, 0, 0xfc, 0x12, 0x00]),
        ),
        (
            "wide arithmetic",
            of_code(&[0x42, 0, 0x42, 0, 0x42, 0, 0x42, 0, 0xfc, 0x13, 0x1a, 0x1a]),
        ),
        (
            "custom descriptors",
            of_sections(&[(1, &[1, 0x4e, 2, 0x4d, 1, 0x5f, 0, 0x4c, 0, 0x5f, 0])]),
        ),
        (
            "compact imports",
            of_sections(&[
                (1, &[1, 0x60, 0, 0]),
                (2, &[1, 3, b'e', b'n', b'v', 0, 0x7f, 1, 1, b'f', 0, 0]),
            ]),
        ),
        ("a component", b"\0asm\x0d\0\x01\0".to_vec()),
    ]
}

#[test]
fn the_features_are_the_ones_written_down() {
    for (feature, module) in features_on() {
        assert!(wasm::validate(&module), "{feature} is on");
    }
    let mut context = with_levels();
    for (feature, module) in features_off() {
        assert!(!wasm::validate(&module), "{feature} is off");
        let compiled = in_native_function(&mut context, |cx| wasm::compile(cx, &module).is_err());
        let error = compiled.expect_err("an error is pending").to_string();
        assert!(error.contains("CompileError"), "{feature} is off: {error}");
    }
}

/// A function whose `br_table` has `targets` targets besides the default one.
fn of_br_table(targets: usize) -> Vec<u8> {
    // `block`, `i32.const 0`, `br_table` with the block as every target and as the default,
    // `end`.
    let mut body = vec![0x02, 0x40, 0x41, 0, 0x0e];
    body.extend(number(targets));
    body.extend(vec![0; targets + 1]);
    body.push(0x0b);
    of_code(&body)
}

#[test]
fn validate_agrees_with_compile() {
    // An empty custom section of this name.
    let named = |name: &str| {
        let content = [number(name.len()), name.as_bytes().to_vec()].concat();
        of_sections(&[(0, &content)])
    };
    // What, the module, and whether it is accepted.
    let mut modules: Vec<(&str, Vec<u8>, bool)> = features_on()
        .into_iter()
        .map(|(feature, module)| (feature, module, true))
        .collect();
    modules.extend([
        ("a br_table of 65,520 targets", of_br_table(65_520), true),
        ("a br_table of 65,521 targets", of_br_table(65_521), false),
        ("webidl-bindings", named("webidl-bindings"), false),
        ("wasm-interface-types", named("wasm-interface-types"), false),
        ("a section of another name", named("any other"), true),
        (
            "an import of an exact function",
            of_sections(&[
                (1, &[1, 0x60, 0, 0]),
                (2, &[1, 3, b'e', b'n', b'v', 1, b'f', 0x20, 0]),
            ]),
            false,
        ),
    ]);
    let mut context = with_levels();
    for (what, module, accepted) in modules {
        let compiled =
            in_native_function(&mut context, |cx| wasm::compile(cx, &module).map(|_| ()));
        match compiled {
            Ok(result) => assert!(accepted && result.is_ok(), "{what} compiled"),
            Err(error) => {
                let error = error.to_string();
                assert!(
                    !accepted && error.contains("CompileError"),
                    "{what}: {error}"
                );
            },
        }
        assert_eq!(wasm::validate(&module), accepted, "{what}");
    }
}

#[test]
fn the_errors_have_their_types() {
    let mut context = with_levels();
    declare(
        &mut context,
        "START",
        &Builder::default()
            .function("trap", &[], &[], UNREACHABLE)
            .start(0),
    );
    assert_eq!(
        eval(
            &mut context,
            "function name(f) { try { f(); return 'none'; } catch (e) { return e.name; } }
             [name(() => instantiate([1, 2, 3])),
              name(() => instantiate(LEVELS)),
              name(() => instantiate(LEVELS, { env: { f: 1 } })),
              name(() => level(() => {}).trap()),
              name(() => instantiate(START)),
              name(() => { var v = level(() => {}); instantiate(LEVELS, { env: { f: v.trap } }).call(); })
             ].join()"
        ),
        "CompileError,TypeError,LinkError,RuntimeError,RuntimeError,RuntimeError"
    );
}

#[test]
fn the_exception_of_an_import_is_the_same_value_at_every_level() {
    let mut context = with_levels();
    assert_eq!(
        eval(
            &mut context,
            "var thrown = { mine: true };
             var inner = level(() => { throw thrown; });
             var outer = level(() => inner.call());
             try { outer.call(); 'none' } catch (e) { String(e === thrown) }"
        ),
        "true"
    );
}

/// Script, Wasm, script, Wasm, script, with `innermost` in the last; then the script of the
/// middle calls into Wasm again and instantiates.
fn around(innermost: &str) -> String {
    let mut context = with_levels();
    eval(
        &mut context,
        &format!(
            "var inner = level(() => {{ {innermost} }});
             var outer = level(() => {{
                 try {{ inner.call(); log.push('returned'); }} catch (e) {{ log.push(e.name); }}
                 level(() => log.push('again')).call();
             }});
             outer.call();
             level(() => log.push('after')).call();
             log.join()"
        ),
    )
}

#[test]
fn the_outer_level_goes_on_after_the_inner_one_returns() {
    assert_eq!(around(""), "returned,again,after");
}

#[test]
fn the_outer_level_goes_on_after_the_inner_one_throws() {
    assert_eq!(around("throw new TypeError();"), "TypeError,again,after");
}

#[test]
fn the_outer_level_goes_on_after_the_inner_one_traps() {
    assert_eq!(around("inner.trap();"), "RuntimeError,again,after");
}

#[test]
fn the_outer_level_goes_on_after_the_inner_one_panics() {
    fn explode(_: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
        panic!("a panic of the test");
    }
    let mut context = with_levels();
    context
        .register_global_builtin_callable(
            js_string!("explode"),
            0,
            NativeFunction::from_fn_ptr(explode),
        )
        .expect("`explode` is new");
    let script = "var inner = level(explode); level(() => inner.call()).call();";
    assert!(catch_unwind(AssertUnwindSafe(|| run(&mut context, script))).is_err());
    assert_eq!(
        eval(
            &mut context,
            "level(() => level(() => log.push('again')).call()).call(); log.join()"
        ),
        "again"
    );
}

#[test]
fn a_call_reaches_the_store_of_its_own_realm() {
    let mut context = with_levels();
    let a = context.realm().clone();
    // `a.call()` runs the function that realm B gives to `g`.
    eval(&mut context, "var g; var a = level(() => g());");
    let call_a = run(&mut context, "a.call").expect("an export");

    let b = context.create_realm().expect("a second realm");
    context.enter_realm(b);
    set_up(&mut context);
    declare(&mut context, "LEVELS", &levels());
    context
        .global_object()
        .set(js_string!("callA"), call_a, true, &mut context)
        .expect("a property of the global");
    eval(
        &mut context,
        "var log = [];
         function level(f) { return instantiate(LEVELS, { env: { f: f } }); }",
    );
    let inside_b = run(
        &mut context,
        "(() => { log.push('b'); level(() => log.push('new in b')).call(); })",
    )
    .expect("a function");
    let b = context.enter_realm(a);
    context
        .global_object()
        .set(js_string!("g"), inside_b, true, &mut context)
        .expect("a property of the global");
    context.enter_realm(b);
    // B's Wasm, B's script, A's Wasm, B's script, B's Wasm; then from inside A's host function
    // A's own export again, through B.
    assert_eq!(
        eval(
            &mut context,
            "level(() => callA()).call(); level(() => { callA(); callA(); }).call(); log.join()"
        ),
        "b,new in b,b,new in b,b,new in b"
    );
}

#[test]
fn a_result_converted_by_script_reaches_the_store() {
    let mut context = context();
    declare(
        &mut context,
        "ONE",
        &Builder::default()
            .import("f", &[], &[I32])
            .function("call", &[], &[I32], &call(0))
            .function("five", &[], &[I32], &[0x41, 0x05]),
    );
    declare(
        &mut context,
        "TWO",
        &Builder::default()
            .import("f", &[], &[I32, I32])
            .function("call", &[], &[I32, I32], &call(0))
            .function("five", &[], &[I32], &[0x41, 0x05]),
    );
    declare(
        &mut context,
        "SEVEN",
        &Builder::default().function("seven", &[], &[I32], &[0x41, 0x07]),
    );
    assert_eq!(
        eval(
            &mut context,
            "var one, two;
             function seven() { return instantiate(SEVEN).seven(); }
             one = instantiate(ONE, { env: { f: () => ({ valueOf: () => one.five() + seven() }) } });
             two = instantiate(TWO, { env: { f: () => ({ *[Symbol.iterator]() { yield two.five() + seven(); yield seven(); } }) } });
             [one.call(), two.call()].join()"
        ),
        "12,12,7"
    );
}

#[test]
fn recursion_between_script_and_wasm_is_a_range_error() {
    // The stack of a thread that runs scripts.
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let mut context = with_levels();
            assert_eq!(
                eval(
                    &mut context,
                    "var again = level(() => again.call());
                     try { again.call(); 'none' } catch (e) { e.name }"
                ),
                "RangeError"
            );
            assert_eq!(eval(&mut context, "level(() => {}).call(); 'ran'"), "ran");
            // At the innermost level, script runs as deep in Boa's own native recursion as
            // Boa lets it: callbacks of built-ins, one inside the other.
            assert_eq!(
                eval(
                    &mut context,
                    "var deep = () => [0].map(deep), done = false, depth = 0;
                     var last = level(() => {
                         if (++depth < 200) { last.call(); return; }
                         done = true;
                         deep();
                     });
                     try { last.call(); 'none' } catch (e) { done + ' ' + e.name }"
                ),
                "true RangeError"
            );
        })
        .expect("a thread")
        .join()
        .expect("no stack overflow");
}

/// Recurses natively until no more than `left` bytes of the thread's stack are left.
fn deeper(left: usize, at_the_bottom: &mut dyn FnMut()) {
    let padding = std::hint::black_box([0u8; 4096]);
    if stacker::remaining_stack().expect("a known stack") > left {
        deeper(left, at_the_bottom);
    } else {
        at_the_bottom();
    }
    std::hint::black_box(padding);
}

#[test]
fn a_call_with_little_stack_left_is_a_range_error() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let mut context = with_levels();
            eval(&mut context, "var kept = level(() => {}).call; 'kept'");
            // Compiled here: what is run at the bottom neither parses nor calls from Rust,
            // where Boa would go on on a new piece of stack.
            let script = Script::parse(
                Source::from_bytes("try { kept(); 'ran' } catch (e) { e.name }"),
                None,
                &mut context,
            )
            .expect("a script");
            let ran = JsValue::from(js_string!("ran"));
            assert_eq!(script.evaluate(&mut context).expect("runs"), ran);
            deeper(400 * 1024, &mut || {
                assert_eq!(
                    script.evaluate(&mut context).expect("runs"),
                    JsValue::from(js_string!("RangeError"))
                );
            });
            assert_eq!(script.evaluate(&mut context).expect("runs"), ran);
        })
        .expect("a thread")
        .join()
        .expect("no panic");
}

/// Runs `script` and interrupts it from another thread; it must end with an error that no
/// script caught.
fn interrupt(context: &mut Context, script: &str) {
    let flag = context.interrupt_flag();
    let handle = ThreadSafeJSContext::current();
    let asker = std::thread::spawn({
        let flag = flag.clone();
        move || {
            std::thread::sleep(Duration::from_millis(200));
            flag.store(true, Ordering::Release);
            // Moves the engine's epoch, so that running Wasm looks at the flag.
            handle.request_interrupt_callback();
        }
    });
    let result = run(context, script);
    asker.join().expect("the asking thread");
    flag.store(false, Ordering::Release);
    let error = result.expect_err("the script was interrupted");
    assert!(
        error.to_string().contains("interrupted"),
        "ended by another error: {error}"
    );
}

#[test]
fn an_interrupt_ends_a_loop() {
    let mut context = with_levels();
    interrupt(&mut context, "level(() => {}).spin();");
    assert_eq!(eval(&mut context, "level(() => {}).call(); 'ran'"), "ran");
}

#[test]
fn an_interrupt_passes_every_level_uncaught() {
    let mut context = with_levels();
    interrupt(
        &mut context,
        "var inner = level(() => {
             try { level(() => {}).spin(); } catch { log.push('catch'); } finally { log.push('finally'); }
         });
         var outer = level(() => {
             try { inner.call(); } catch { log.push('catch'); } finally { log.push('finally'); }
         });
         try { outer.call(); } catch { log.push('catch'); } finally { log.push('finally'); }",
    );
    assert_eq!(eval(&mut context, "log.join()"), "");
}

#[test]
fn an_error_type_takes_the_prototype_of_the_realm_of_new_target() {
    let mut context = context();
    // The types are reached through an error of each realm.
    let types = "var type = bytes => { try { instantiate(bytes); } catch (error) { return error.constructor; } };
         var CompileError = type([1]);";
    let a = context.realm().clone();
    eval(&mut context, types);
    let b = context.create_realm().expect("a second realm");
    context.enter_realm(b);
    set_up(&mut context);
    eval(&mut context, types);
    let theirs = run(&mut context, "CompileError.prototype").expect("an object");
    let foreign = run(
        &mut context,
        "var f = new Function(); f.prototype = 1; f.bind()",
    )
    .expect("a function");
    context.enter_realm(a);
    for (name, value) in [("theirs", theirs), ("foreign", foreign)] {
        context
            .global_object()
            .set(JsString::from(name), value, true, &mut context)
            .expect("a property of the global");
    }
    assert_eq!(
        eval(
            &mut context,
            "Object.getPrototypeOf(Reflect.construct(CompileError, [], foreign)) === theirs"
        ),
        "true"
    );
}
