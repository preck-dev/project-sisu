// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Tags and exceptions of `js::wasm` on a plain Boa context
//! (`docs/design/boa-swap/milestone-8.md`, section 6a).

#![cfg(all(
    feature = "boa",
    not(feature = "spidermonkey"),
    target_pointer_width = "64"
))]

mod wasm_common;

use boa_engine::{Context, JsArgs, JsResult, JsValue, NativeFunction, js_string};
use js::context::{JSContext, in_native_function};
use js::interop::{jsval_to_value, object_to_pointer, pointer_to_object, value_to_jsval};
use js::jsapi::JSObject;
use js::wasm;
use wasm_common::*;

const EXTERNREF: u8 = 0x6f;

/// The object at `pointer`, which was made just now.
fn object(pointer: *mut JSObject) -> JsValue {
    let pointer = std::ptr::NonNull::new(pointer).expect("an object");
    // SAFETY: the object was made just now, and nothing has run since.
    unsafe { pointer_to_object(pointer) }.into()
}

fn pointer(cx: &mut JSContext, value: &JsValue) -> *mut JSObject {
    value.as_object().map_or(std::ptr::null_mut(), |object| {
        object_to_pointer(cx, &object)
    })
}

/// Runs `body` in a native function; an error that it leaves pending is thrown.
fn native(
    context: &mut Context,
    body: impl FnOnce(&mut JSContext) -> Result<JsValue, ()>,
) -> JsResult<JsValue> {
    in_native_function(context, body).map(|value| value.expect("no error is pending"))
}

/// `tag("i32", "externref", …)`.
fn tag(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let kinds = args
        .iter()
        .map(|kind| {
            let kind = kind.to_string(context)?.to_std_string_escaped();
            Ok(match kind.as_str() {
                "i32" => wasm::ValueKind::I32,
                "i64" => wasm::ValueKind::I64,
                "anyfunc" => wasm::ValueKind::FuncRef,
                _ => wasm::ValueKind::ExternRef,
            })
        })
        .collect::<JsResult<Vec<_>>>()?;
    native(context, |cx| wasm::tag_new(cx, &kinds).map(object))
}

/// `exception(tag, …values)`.
fn exception(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    native(context, |cx| {
        let tag = pointer(cx, args.get_or_undefined(0));
        let values: Vec<_> = args
            .iter()
            .skip(1)
            .map(|value| value_to_jsval(cx, value))
            .collect();
        wasm::exception_new(cx, tag, &values).map(object)
    })
}

fn is(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    native(context, |cx| {
        let exception = pointer(cx, args.get_or_undefined(0));
        let tag = pointer(cx, args.get_or_undefined(1));
        wasm::exception_is(cx, exception, tag).map(JsValue::from)
    })
}

fn get_arg(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let index = args.get_or_undefined(2).to_u32(context)?;
    native(context, |cx| {
        let exception = pointer(cx, args.get_or_undefined(0));
        let tag = pointer(cx, args.get_or_undefined(1));
        // SAFETY: the value was made just now, and nothing has run since.
        wasm::exception_get_arg(cx, exception, tag, index)
            .map(|value| unsafe { jsval_to_value(value) })
    })
}

fn js_tag(_: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    native(context, |cx| wasm::js_tag(cx).map(object))
}

fn with_functions() -> Context {
    let mut context = context();
    add_functions(&mut context);
    context
}

/// The functions of this file, in the current realm.
fn add_functions(context: &mut Context) {
    for (name, function) in [
        ("tag", tag as fn(&JsValue, &[JsValue], &mut Context) -> _),
        ("exception", exception),
        ("is", is),
        ("getArg", get_arg),
        ("jsTag", js_tag),
    ] {
        context
            .register_global_builtin_callable(
                js_string!(name),
                0,
                NativeFunction::from_fn_ptr(function),
            )
            .expect("a new name");
    }
    eval(
        context,
        "function caught(f) { try { f(); } catch (e) { return e; } return 'nothing'; }",
    );
}

/// `throws(x)` throws the tag `number` with `x`; `run` calls the import `env.f` and gives the
/// value of the imported tag `env.tag` if that throws it, else -1.
fn catching() -> Builder {
    // `block (result i32) try_table (catch 0 0) call 0 end i32.const -1 end`.
    let run = [
        0x02, I32, 0x1f, 0x40, 1, 0x00, 0, 0, 0x10, 0, 0x0b, 0x41, 0x7f, 0x0b,
    ];
    // `local.get 0 throw 1`.
    let throws = [0x20, 0, 0x08, 1];
    Builder::default()
        .import("f", &[], &[])
        .import_tag("tag", &[I32])
        .tag(&[I32])
        .function("run", &[], &[I32], &run)
        .function("throws", &[I32], &[], &throws)
        .export_tag("number", 1)
        .export_tag("again", 0)
}

/// `all` calls `env.f` under `catch_all` and gives 1 if it threw; `rethrow` catches all with a
/// reference and throws it again.
fn catch_all() -> Builder {
    let all = [
        0x02, 0x40, 0x1f, 0x40, 1, 0x02, 0, 0x10, 0, 0x0b, 0x41, 0, 0x0f, 0x0b, 0x41, 1,
    ];
    let rethrow = [
        0x02, 0x69, 0x1f, 0x40, 1, 0x03, 0, 0x10, 0, 0x0b, 0x0f, 0x0b, 0x0a,
    ];
    Builder::default()
        .import("f", &[], &[])
        .function("all", &[], &[I32], &all)
        .function("rethrow", &[], &[], &rethrow)
}

#[test]
fn an_exception_of_wasm_has_its_tag_and_values() {
    let mut context = with_functions();
    declare(&mut context, "M", &catching());
    assert_eq!(
        eval(
            &mut context,
            "var t = tag('i32');
             var m = instantiate(M, { env: { f() {}, tag: t } });
             var e = caught(() => m.throws(7));
             [is(e, m.number), is(e, t), getArg(e, m.number, 0), m.again === t,
              caught(() => getArg(e, t, 0)).name, caught(() => getArg(e, m.number, 1)).name].join()"
        ),
        "true,false,7,true,TypeError,RangeError"
    );
}

#[test]
fn wasm_catches_an_exception_of_script_by_its_tag() {
    let mut context = with_functions();
    declare(&mut context, "M", &catching());
    assert_eq!(
        eval(
            &mut context,
            "var t = tag('i32'), what;
             var m = instantiate(M, { env: { f() { if (what) throw what; }, tag: t } });
             var out = [m.run()];
             what = exception(t, 42); out.push(m.run());
             // Another tag, and a value that is no exception, pass it by, as they were.
             what = exception(tag('i32'), 1); out.push(caught(() => m.run()) === what);
             what = { a: 1 }; out.push(caught(() => m.run()) === what);
             what = 'text'; out.push(caught(() => m.run()) === what);
             out.join()"
        ),
        "-1,42,true,true,true"
    );
}

#[test]
fn what_wasm_throws_again_is_what_script_threw() {
    let mut context = with_functions();
    declare(&mut context, "M", &catch_all());
    assert_eq!(
        eval(
            &mut context,
            "var what, m = instantiate(M, { env: { f() { if (what !== 0) throw what; } } });
             var out = [];
             for (what of [{}, undefined, null, 1.5, Symbol(), exception(tag())]) {
                 out.push(m.all() === 1 && Object.is(caught(() => m.rethrow()), what));
             }
             what = 0; out.push(m.all());
             // An error of the engine is one object to whoever sees it.
             var n = instantiate(M, { env: { f() { null.x; } } });
             out.push(caught(() => n.rethrow()).name);
             out.join()"
        ),
        "true,true,true,true,true,true,0,TypeError"
    );
}

#[test]
fn an_exception_of_another_realm_has_no_tag_of_this_one() {
    let mut context = with_functions();
    let a = context.realm().clone();
    let b = context.create_realm().expect("a second realm");
    context.enter_realm(b);
    add_functions(&mut context);
    eval(&mut context, "var tB = tag('i32'), eB = exception(tB, 1);");
    let tag_b = run(&mut context, "tB").expect("a tag");
    let exception_b = run(&mut context, "eB").expect("an exception");
    context.enter_realm(a);
    for (name, value) in [("tB", tag_b), ("eB", exception_b)] {
        context
            .global_object()
            .set(js_string!(name), value, true, &mut context)
            .expect("a property of the global");
    }
    declare(&mut context, "M", &catch_all());
    // Each realm has one tag, so that both have the same place in their stores.
    assert_eq!(
        eval(
            &mut context,
            "var tA = tag('i32');
             var m = instantiate(M, { env: { f() { throw eB; } } });
             [is(eB, tB), getArg(eB, tB, 0), is(eB, tA), caught(() => getArg(eB, tA, 0)).name,
              m.all(), Object.is(caught(() => m.rethrow()), eB)].join()"
        ),
        "true,1,false,TypeError,1,true"
    );
}

#[test]
fn the_tag_of_values_gives_wasm_the_value() {
    let mut context = with_functions();
    // `block (result externref) try_table (catch 0 0) call 0 end ref.null extern end`.
    let body = [
        0x02, EXTERNREF, 0x1f, 0x40, 1, 0x00, 0, 0, 0x10, 0, 0x0b, 0xd0, EXTERNREF, 0x0b,
    ];
    let module = Builder::default()
        .import("f", &[], &[])
        .import_tag("tag", &[EXTERNREF])
        .function("run", &[], &[EXTERNREF], &body)
        // `local.get 0 throw 0`.
        .function("throws", &[EXTERNREF], &[], &[0x20, 0, 0x08, 0]);
    declare(&mut context, "M", &module);
    assert_eq!(
        eval(
            &mut context,
            "var what = {}, m = instantiate(M, { env: { f() { throw what; }, tag: jsTag() } });
             [m.run() === what, caught(() => m.throws(what)) === what, jsTag() === jsTag(),
              caught(() => exception(jsTag(), 1)).name].join()"
        ),
        "true,true,true,TypeError"
    );
}

#[test]
fn a_start_function_may_throw() {
    let mut context = with_functions();
    declare(
        &mut context,
        "M",
        &Builder::default()
            .import("f", &[], &[])
            .function("call", &[], &[], &call(0))
            .start(1),
    );
    assert_eq!(
        eval(
            &mut context,
            "var what = {}; caught(() => instantiate(M, { env: { f() { throw what; } } })) === what"
        ),
        "true"
    );
}

#[test]
fn a_tag_has_at_most_a_thousand_values() {
    let mut context = with_functions();
    assert_eq!(
        eval(
            &mut context,
            "tag(...Array(1000).fill('i32'));
             caught(() => tag(...Array(1001).fill('i32'))).name"
        ),
        "TypeError"
    );
}

#[test]
fn a_tag_of_another_type_does_not_link() {
    let mut context = with_functions();
    declare(&mut context, "M", &catching());
    assert_eq!(
        eval(
            &mut context,
            "[tag('i64'), tag(), 1].map(t =>
                 caught(() => instantiate(M, { env: { f() {}, tag: t } })).name).join()"
        ),
        "LinkError,LinkError,LinkError"
    );
}

#[test]
fn a_trap_is_no_exception() {
    let mut context = with_functions();
    // `block try_table (catch_all 0) unreachable end end`.
    let body = [0x02, 0x40, 0x1f, 0x40, 1, 0x02, 0, 0x00, 0x0b, 0x0b];
    declare(
        &mut context,
        "M",
        &Builder::default().function("trap", &[], &[], &body),
    );
    assert_eq!(
        eval(&mut context, "caught(() => instantiate(M).trap()).name"),
        "RuntimeError"
    );
}
