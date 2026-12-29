// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Memories, tables and globals of `js::wasm` on a plain Boa context, where a handle is its own
//! object (`docs/design/boa-swap/milestone-8.md`, sections 3 and 6).

#![cfg(all(
    feature = "boa",
    not(feature = "spidermonkey"),
    target_pointer_width = "64"
))]

mod wasm_common;

use std::ptr::NonNull;

use boa_engine::object::builtins::JsArrayBuffer;
use boa_engine::{Context, JsArgs, JsResult, JsValue, NativeFunction, js_string};
use js::context::{JSContext, in_native_function};
use js::interop::{jsval_to_value, object_to_pointer, pointer_to_object, value_to_jsval};
use js::jsapi::JSObject;
use js::wasm;
use wasm_common::*;

// --- What the script of a test calls ---------------------------------------------------------

/// The handle in the argument `index`.
fn handle(cx: &mut JSContext, args: &[JsValue], index: usize) -> *mut JSObject {
    let object = args.get_or_undefined(index).as_object().expect("a handle");
    object_to_pointer(cx, &object)
}

fn object(pointer: *mut JSObject) -> JsValue {
    let pointer = NonNull::new(pointer).expect("an object");
    // SAFETY: the object was made or found just now, and nothing has run since.
    unsafe { pointer_to_object(pointer) }.into()
}

fn size(args: &[JsValue], index: usize, context: &mut Context) -> JsResult<Option<u32>> {
    let value = args.get_or_undefined(index);
    if value.is_undefined() {
        return Ok(None);
    }
    value.to_u32(context).map(Some)
}

/// Runs `body` as the native function of a DOM object would.
fn native(
    context: &mut Context,
    body: impl FnOnce(&mut JSContext) -> Result<JsValue, ()>,
) -> JsResult<JsValue> {
    in_native_function(context, |cx| {
        body(cx).unwrap_or_else(|()| JsValue::undefined())
    })
}

fn memory(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let initial = size(args, 0, context)?.unwrap_or(0);
    let maximum = size(args, 1, context)?;
    native(context, |cx| {
        wasm::memory_new(cx, initial, maximum).map(object)
    })
}

fn buffer(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    native(context, |cx| {
        let handle = handle(cx, args, 0);
        wasm::memory_buffer(cx, handle).map(object)
    })
}

fn resizable(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    native(context, |cx| {
        let handle = handle(cx, args, 0);
        wasm::memory_resizable_buffer(cx, handle).map(object)
    })
}

fn fixed(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    native(context, |cx| {
        let handle = handle(cx, args, 0);
        wasm::memory_fixed_buffer(cx, handle).map(object)
    })
}

fn grow(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let delta = size(args, 1, context)?.unwrap_or(0);
    native(context, |cx| {
        let handle = handle(cx, args, 0);
        wasm::memory_grow(cx, handle, delta).map(JsValue::from)
    })
}

fn table(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let initial = size(args, 0, context)?.unwrap_or(0);
    let maximum = size(args, 1, context)?;
    let kind = if args.get_or_undefined(2).to_boolean() {
        wasm::ValueKind::ExternRef
    } else {
        wasm::ValueKind::FuncRef
    };
    native(context, |cx| {
        wasm::table_new(cx, kind, initial, maximum, None).map(object)
    })
}

fn get(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let index = size(args, 1, context)?.unwrap_or(0);
    native(context, |cx| {
        let handle = handle(cx, args, 0);
        let value = wasm::table_get(cx, handle, index)?;
        // SAFETY: the value was just read, and nothing has run since.
        Ok(unsafe { jsval_to_value(value) })
    })
}

fn set(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let index = size(args, 1, context)?.unwrap_or(0);
    native(context, |cx| {
        let handle = handle(cx, args, 0);
        let value = (args.len() > 2).then(|| value_to_jsval(cx, args.get_or_undefined(2)));
        wasm::table_set(cx, handle, index, value).map(|()| JsValue::undefined())
    })
}

fn global(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let kind = args
        .get_or_undefined(0)
        .to_string(context)?
        .to_std_string_escaped();
    let kind = match kind.as_str() {
        "i32" => wasm::ValueKind::I32,
        "i64" => wasm::ValueKind::I64,
        "anyfunc" => wasm::ValueKind::FuncRef,
        "externref" => wasm::ValueKind::ExternRef,
        _ => wasm::ValueKind::V128,
    };
    let mutable = args.get_or_undefined(1).to_boolean();
    native(context, |cx| {
        let value = value_to_jsval(cx, args.get_or_undefined(2));
        wasm::global_new(cx, kind, mutable, value).map(object)
    })
}

fn value(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    native(context, |cx| {
        let handle = handle(cx, args, 0);
        let value = wasm::global_get(cx, handle)?;
        // SAFETY: the value was just read, and nothing has run since.
        Ok(unsafe { jsval_to_value(value) })
    })
}

fn set_value(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    native(context, |cx| {
        let handle = handle(cx, args, 0);
        let value = value_to_jsval(cx, args.get_or_undefined(1));
        wasm::global_set(cx, handle, value).map(|()| JsValue::undefined())
    })
}

type Native = fn(&JsValue, &[JsValue], &mut Context) -> JsResult<JsValue>;

fn set_up_objects(context: &mut Context) {
    let functions: [(_, Native); 11] = [
        (js_string!("Memory"), memory),
        (js_string!("buffer"), buffer),
        (js_string!("resizable"), resizable),
        (js_string!("fixed"), fixed),
        (js_string!("grow"), grow),
        (js_string!("Table"), table),
        (js_string!("get"), get),
        (js_string!("set"), set),
        (js_string!("Global"), global),
        (js_string!("value"), value),
        (js_string!("setValue"), set_value),
    ];
    for (name, function) in functions {
        context
            .register_global_builtin_callable(name, 3, NativeFunction::from_fn_ptr(function))
            .expect("a new realm has none of these");
    }
    eval(
        context,
        "function thrown(f) { try { f(); return 'nothing'; } catch (e) { return e.name; } }",
    );
}

fn with_objects() -> Context {
    let mut context = context();
    set_up_objects(&mut context);
    context
}

// --- Modules -----------------------------------------------------------------------------------

/// A module of the sections given, each as its number and its items.
fn module(sections: &[(u8, &[&[u8]])]) -> Vec<u8> {
    let mut module = b"\0asm\x01\0\0\0".to_vec();
    for (id, items) in sections {
        let mut body = vec![items.len() as u8];
        for item in *items {
            body.extend_from_slice(item);
        }
        assert!(body.len() < 128, "one byte of LEB128");
        module.push(*id);
        module.push(body.len() as u8);
        module.extend(body);
    }
    module
}

fn declare_bytes(context: &mut Context, variable: &str, bytes: &[u8]) {
    let bytes: Vec<String> = bytes.iter().map(u8::to_string).collect();
    eval(context, &format!("var {variable} = [{}];", bytes.join(",")));
}

/// Imports `env.memory` (1 to 4 pages) and `env.f`, and exports the memory, `grow` (grows by a
/// page, then calls `f`), `store`, `load` and `growTrap`.
fn memory_module() -> Vec<u8> {
    module(&[
        (
            1,
            &[
                &[0x60, 0, 0],
                &[0x60, 2, 0x7f, 0x7f, 0],
                &[0x60, 1, 0x7f, 1, 0x7f],
            ],
        ),
        (
            2,
            &[
                b"\x03env\x06memory\x02\x01\x01\x04",
                b"\x03env\x01f\x00\x00",
            ],
        ),
        (3, &[&[0], &[1], &[2], &[0]]),
        (
            7,
            &[
                b"\x06memory\x02\x00",
                b"\x04grow\x00\x01",
                b"\x05store\x00\x02",
                b"\x04load\x00\x03",
                b"\x08growTrap\x00\x04",
            ],
        ),
        (
            10,
            &[
                &[9, 0, 0x41, 1, 0x40, 0, 0x1a, 0x10, 0, 0x0b],
                &[9, 0, 0x20, 0, 0x20, 1, 0x36, 2, 0, 0x0b],
                &[7, 0, 0x20, 0, 0x28, 2, 0, 0x0b],
                &[8, 0, 0x41, 1, 0x40, 0, 0x1a, 0x00, 0x0b],
            ],
        ),
    ])
}

/// Imports `env.g`, puts it and `own` into the table `table` of 3 elements, and exports `own`,
/// which gives 7.
fn table_module() -> Vec<u8> {
    module(&[
        (1, &[&[0x60, 0, 1, 0x7f]]),
        (2, &[b"\x03env\x01g\x00\x00"]),
        (3, &[&[0]]),
        (4, &[&[0x70, 0x00, 3]]),
        (7, &[b"\x05table\x01\x00", b"\x03own\x00\x01"]),
        (9, &[&[0x00, 0x41, 0, 0x0b, 2, 0, 1]]),
        (10, &[&[4, 0, 0x41, 7, 0x0b]]),
    ])
}

/// Imports the `i32` global `env.g`, exports it as `g`, and `read`, which gives its value.
fn global_module(mutable: u8) -> Vec<u8> {
    let import = [b"\x03env\x01g\x03\x7f".as_slice(), &[mutable]].concat();
    module(&[
        (1, &[&[0x60, 0, 1, 0x7f]]),
        (2, &[&import]),
        (3, &[&[0]]),
        (7, &[b"\x01g\x03\x00", b"\x04read\x00\x00"]),
        (10, &[&[4, 0, 0x23, 0, 0x0b]]),
    ])
}

/// Exports `g`, a global of type `(ref func)`.
fn reference_exporter(mutable: u8) -> Vec<u8> {
    module(&[
        (1, &[&[0x60, 0, 0]]),
        (3, &[&[0]]),
        (6, &[&[0x64, 0x70, mutable, 0xd2, 0, 0x0b]]),
        (7, &[b"\x01g\x03\x00"]),
        (10, &[&[2, 0, 0x0b]]),
    ])
}

/// Imports `env.g`, a global of the type that `ty` encodes.
fn reference_importer(ty: &[u8], mutable: u8) -> Vec<u8> {
    let import = [b"\x03env\x01g\x03".as_slice(), ty, &[mutable]].concat();
    module(&[(2, &[&import])])
}

fn with_memory_module() -> Context {
    let mut context = with_objects();
    declare_bytes(&mut context, "MEMORY", &memory_module());
    eval(
        &mut context,
        "var m = Memory(1, 4);
         function use(f) { return instantiate(MEMORY, { env: { memory: m, f: f || (() => {}) } }); }",
    );
    context
}

// --- Memories ----------------------------------------------------------------------------------

#[test]
fn a_memory_is_shared_by_the_page_and_two_instances() {
    let mut context = with_memory_module();
    assert_eq!(
        eval(
            &mut context,
            "var a = use(), b = use(); var bytes = new Uint8Array(buffer(m));
             a.store(0, 42); var one = [b.load(0), bytes[0]];
             bytes[4] = 9; [one, a.load(4), b.load(4), a.memory === m, b.memory === m,
              buffer(m) === buffer(m), buffer(m).byteLength].join()"
        ),
        "42,42,9,9,true,true,true,65536"
    );
}

#[test]
fn a_buffer_is_detached_when_wasm_grows_the_memory() {
    let mut context = with_memory_module();
    // Before an imported function runs, and when the call ends without one.
    assert_eq!(
        eval(
            &mut context,
            "var held = buffer(m), seen;
             var a = use(() => { seen = [held.byteLength, buffer(m).byteLength]; });
             a.grow();
             var second = buffer(m);
             var trap = thrown(() => a.growTrap());
             [seen, trap, second.byteLength, buffer(m).byteLength].join()"
        ),
        "0,131072,RuntimeError,0,196608"
    );
}

#[test]
fn a_memory_grows_from_script() {
    let mut context = with_memory_module();
    assert_eq!(
        eval(
            &mut context,
            "var one = buffer(m); var a = grow(m, 0); var two = buffer(m);
             var b = grow(m, 2); var three = buffer(m);
             [a, one.byteLength, two.byteLength, b, three.byteLength, thrown(() => grow(m, 2)),
              three.byteLength, buffer(m) === three].join()"
        ),
        "1,0,0,1,196608,RangeError,196608,true"
    );
}

#[test]
fn a_resizable_buffer_follows_the_memory() {
    let mut context = with_memory_module();
    eval(&mut context, "var fixed0 = buffer(m); var seen");
    assert_eq!(
        eval(
            &mut context,
            "var b = resizable(m); var bytes = new Uint8Array(b);
             [b.resizable, b.maxByteLength, b.byteLength, fixed0.byteLength, b === buffer(m),
              b === resizable(m)].join()"
        ),
        "true,262144,65536,0,true,true"
    );
    // Wasm grows the memory: before the imported function runs, the same buffer is longer.
    assert_eq!(
        eval(
            &mut context,
            "var a = use(() => { seen = [b.byteLength, bytes.length]; });
             a.store(0, 5); a.grow(); a.store(65536, 6);
             [seen, b.byteLength, bytes[0], bytes[65536], buffer(m) === b].join()"
        ),
        "131072,131072,131072,5,6,true"
    );
    // And when a call ends in a trap.
    assert_eq!(
        eval(
            &mut context,
            "[thrown(() => a.growTrap()), b.byteLength].join()"
        ),
        "RuntimeError,196608"
    );
}

#[test]
fn a_resizable_buffer_grows_the_memory_by_whole_pages() {
    let mut context = with_objects();
    assert_eq!(
        eval(
            &mut context,
            "var m = Memory(0, 4); var b = resizable(m); var bytes = new Uint8Array(b);
             b.resize(131072); bytes[131071] = 3;
             var errors = [thrown(() => b.resize(131073)), thrown(() => b.resize(65536)),
                           thrown(() => b.resize(327680)), thrown(() => b.transfer())];
             b.resize(131072);
             var before = grow(m, 1);
             [errors, before, b.byteLength, bytes.length, bytes[131071], buffer(m) === b].join()"
        ),
        "RangeError,RangeError,RangeError,TypeError,2,196608,196608,3,true"
    );
}

#[test]
fn a_resizable_buffer_and_a_fixed_one_replace_each_other() {
    let mut context = with_objects();
    assert_eq!(
        eval(
            &mut context,
            "var m = Memory(1, 2); var one = buffer(m); new Uint8Array(one)[0] = 8;
             var same = fixed(m) === one; var two = resizable(m); var three = fixed(m);
             [same, one.byteLength, two.byteLength, three.resizable, new Uint8Array(three)[0],
              buffer(m) === three].join()"
        ),
        "true,0,0,false,8,true"
    );
    // With no maximum there is no resizable buffer, and the fixed one stays.
    assert_eq!(
        eval(
            &mut context,
            "var n = Memory(1); var held = buffer(n);
             [thrown(() => resizable(n)), held.byteLength, buffer(n) === held].join()"
        ),
        "TypeError,65536,true"
    );
    // A memory of no pages at most.
    assert_eq!(
        eval(
            &mut context,
            "var z = resizable(Memory(0, 0)); [z.resizable, z.byteLength, z.maxByteLength].join()"
        ),
        "true,0,0"
    );
}

#[test]
fn a_memory_does_not_move_when_it_grows() {
    fn address(context: &mut Context) -> usize {
        let object = run(context, "buffer(m)")
            .expect("a buffer")
            .as_object()
            .expect("an object");
        let buffer = JsArrayBuffer::from_object(object).expect("an ArrayBuffer");
        buffer.data().expect("attached").as_ptr() as usize
    }
    let mut context = with_objects();
    eval(&mut context, "var m = Memory(1, 100)");
    let before = address(&mut context);
    eval(&mut context, "grow(m, 99)");
    assert_eq!(address(&mut context), before);
    assert_eq!(eval(&mut context, "thrown(() => grow(m, 1))"), "RangeError");
}

#[test]
fn a_buffer_of_a_memory_cannot_be_detached_by_script() {
    let mut context = with_objects();
    assert_eq!(
        eval(
            &mut context,
            "var m = Memory(1); var b = buffer(m);
             [thrown(() => b.transfer()), thrown(() => b.transferToFixedLength()),
              thrown(() => b.resize(0)), b.byteLength].join()"
        ),
        "TypeError,TypeError,TypeError,65536"
    );
}

#[test]
fn a_memory_grows_under_a_sort_of_its_bytes() {
    let mut context = with_objects();
    assert_eq!(
        eval(
            &mut context,
            "var m = Memory(1); var bytes = new Uint8Array(buffer(m), 0, 8);
             bytes.set([8, 7, 6, 5, 4, 3, 2, 1]);
             bytes.sort((a, b) => { grow(m, 0); return a - b; });
             bytes.length"
        ),
        "0"
    );
}

#[test]
fn a_memory_that_cannot_be_is_a_range_error() {
    let mut context = with_objects();
    assert_eq!(
        eval(
            &mut context,
            "[thrown(() => Memory(2, 1)), thrown(() => Memory(65537)),
              thrown(() => Memory(0, 65537)), thrown(() => Memory(40000)),
              thrown(() => { for (;;) Memory(0); }),
              thrown(() => Table(2, 1)), thrown(() => Table(20000000)),
              thrown(() => { for (;;) Table(0); })].join()"
        ),
        "RangeError,RangeError,RangeError,RangeError,RangeError,RangeError,RangeError,RangeError"
    );
}

#[test]
fn a_realm_has_at_most_a_hundred_memories_and_tables() {
    let mut context = with_objects();
    assert_eq!(
        eval(
            &mut context,
            "[Memory, Table].map(make => { var n = 0; thrown(() => { for (; n < 200; n++) make(0); }); return n; })
                 .join()"
        ),
        "100,100"
    );
}

#[test]
fn an_import_must_be_of_the_kind_and_the_size() {
    let mut context = with_memory_module();
    eval(
        &mut context,
        "function with_(memory) { return thrown(() => instantiate(MEMORY, { env: { memory, f() {} } })); }",
    );
    assert_eq!(
        eval(
            &mut context,
            "[with_(Memory(1, 4)), with_(Memory(0, 4)), with_(Memory(1)), with_(Memory(1, 5)),
              with_(Table(1)), with_({}), with_(1)].join()"
        ),
        "nothing,LinkError,LinkError,LinkError,LinkError,LinkError,LinkError"
    );
}

#[test]
fn an_object_of_another_store_is_refused() {
    let mut context = with_memory_module();
    let other = context.create_realm().expect("a realm");
    let first = context.enter_realm(other);
    set_up(&mut context);
    set_up_objects(&mut context);
    let memory = run(&mut context, "Memory(1, 4)").expect("a memory");
    declare_bytes(&mut context, "TABLE", &table_module());
    let global = run(&mut context, "Global('externref', false, {})").expect("a global");
    let function = run(
        &mut context,
        "instantiate(TABLE, { env: { g: () => 1 } }).own",
    )
    .expect("a function");
    context.enter_realm(first);
    for (name, value) in [
        ("theirs", memory),
        ("theirFunction", function),
        ("theirGlobal", global),
    ] {
        context
            .register_global_property(
                boa_engine::JsString::from(name),
                value,
                boa_engine::property::Attribute::all(),
            )
            .expect("a new name");
    }
    // Imports the immutable `externref` global `env.g`.
    let externref = module(&[(2, &[b"\x03env\x01g\x03\x6f\x00"])]);
    declare_bytes(&mut context, "EXTERNREF", &externref);
    assert_eq!(
        eval(
            &mut context,
            "[thrown(() => instantiate(MEMORY, { env: { memory: theirs, f() {} } })),
              thrown(() => set(Table(1), 0, theirFunction)),
              thrown(() => instantiate(EXTERNREF, { env: { g: theirGlobal } })),
              thrown(() => instantiate(EXTERNREF, { env: { g: {} } }))].join()"
        ),
        "LinkError,TypeError,LinkError,nothing"
    );
}

#[test]
fn a_buffer_keeps_its_memory_alive() {
    let mut context = with_objects();
    eval(
        &mut context,
        "var held = (() => { var m = Memory(1); return buffer(m); })(); var bytes = new Uint8Array(held);",
    );
    boa_gc::force_collect();
    assert_eq!(
        eval(
            &mut context,
            "bytes[65535] = 3; [held.byteLength, bytes[65535]].join()"
        ),
        "65536,3"
    );
}

// --- Tables ------------------------------------------------------------------------------------

#[test]
fn a_function_read_from_a_table_is_the_exported_one() {
    let mut context = with_objects();
    declare_bytes(&mut context, "TABLE", &table_module());
    // `g` is first a function of another instance, then one of JavaScript.
    assert_eq!(
        eval(
            &mut context,
            "var one = instantiate(TABLE, { env: { g: () => 1 } });
             var two = instantiate(TABLE, { env: { g: one.own } });
             var three = instantiate(TABLE, { env: { g: () => 3 } });
             [get(two.table, 0) === one.own, get(two.table, 1) === two.own, two.own === one.own,
              get(two.table, 2), get(three.table, 0)(), get(one.table, 0)(),
              get(three.table, 0) === get(three.table, 0),
              get(three.table, 0) === get(one.table, 0)].join()"
        ),
        "true,true,false,,3,1,true,false"
    );
}

#[test]
fn a_table_is_set_and_read() {
    let mut context = with_objects();
    declare_bytes(&mut context, "TABLE", &table_module());
    assert_eq!(
        eval(
            &mut context,
            "var own = instantiate(TABLE, { env: { g: () => 1 } }).own; var t = Table(2);
             set(t, 1, own);
             var one = [get(t, 0), get(t, 1) === own, get(t, 1)()];
             set(t, 1, null);
             [one, get(t, 1), thrown(() => get(t, 2)), thrown(() => set(t, 2, own)),
              thrown(() => set(t, 0, () => 1)), thrown(() => set(t, 0, 1))].join()"
        ),
        ",true,7,,RangeError,RangeError,TypeError,TypeError"
    );
}

// --- Globals -----------------------------------------------------------------------------------

#[test]
fn a_constant_global_of_a_narrower_type_links() {
    let mut context = with_objects();
    for (name, mutable) in [("CONST", 0), ("MUTABLE", 1)] {
        declare_bytes(&mut context, name, &reference_exporter(mutable));
        declare_bytes(
            &mut context,
            &format!("{name}_WIDE"),
            &reference_importer(&[0x70], mutable),
        );
        declare_bytes(
            &mut context,
            &format!("{name}_SAME"),
            &reference_importer(&[0x64, 0x70], mutable),
        );
    }
    assert_eq!(
        eval(
            &mut context,
            "var c = instantiate(CONST), m = instantiate(MUTABLE);
             var link = (bytes, from) => thrown(() => instantiate(bytes, { env: { g: from.g } }));
             [link(CONST_WIDE, c), link(CONST_SAME, c), link(MUTABLE_WIDE, m),
              link(MUTABLE_SAME, m)].join()"
        ),
        "nothing,nothing,LinkError,nothing"
    );
}

#[test]
fn a_global_of_the_page_and_of_an_instance() {
    let mut context = with_objects();
    declare_bytes(&mut context, "CONST", &global_module(0));
    declare_bytes(&mut context, "MUTABLE", &global_module(1));
    assert_eq!(
        eval(
            &mut context,
            "var number = instantiate(CONST, { env: { g: 5 } });
             var g = Global('i32', false, 9), made = instantiate(CONST, { env: { g } });
             [number.read(), value(number.g), made.read(), made.g === g,
              thrown(() => setValue(g, 1))].join()"
        ),
        "5,5,9,true,TypeError"
    );
    assert_eq!(
        eval(
            &mut context,
            "var g = Global('i32', true, 1), a = instantiate(MUTABLE, { env: { g } });
             var b = instantiate(MUTABLE, { env: { g: a.g } });
             setValue(g, 4); [a.read(), b.read(), a.g === g, b.g === g].join()"
        ),
        "4,4,true,true"
    );
}

#[test]
fn an_imported_global_must_fit() {
    let mut context = with_objects();
    declare_bytes(&mut context, "CONST", &global_module(0));
    declare_bytes(&mut context, "MUTABLE", &global_module(1));
    assert_eq!(
        eval(
            &mut context,
            "function with_(module, g) { return thrown(() => instantiate(module, { env: { g } })); }
             [with_(CONST, '5'), with_(CONST, 5n), with_(CONST, Global('i64')),
              with_(CONST, Global('i32', true)), with_(MUTABLE, 5),
              with_(MUTABLE, Global('i32'))].join()"
        ),
        "LinkError,LinkError,LinkError,LinkError,LinkError,LinkError"
    );
}

#[test]
fn a_global_of_each_type() {
    let mut context = with_objects();
    declare_bytes(&mut context, "TABLE", &table_module());
    assert_eq!(
        eval(
            &mut context,
            "var own = instantiate(TABLE, { env: { g: () => 1 } }).own;
             var f = Global('anyfunc', true);
             var empty = value(f); setValue(f, own);
             [value(Global('i32')), value(Global('i64')), value(Global('i32', false, '3')),
              value(Global('i64', false, 2n ** 63n)), empty, value(f) === own,
              thrown(() => setValue(f, () => 1)), thrown(() => Global('i64', false, 1)),
              thrown(() => Global('v128'))].join()"
        ),
        "0,0,3,-9223372036854775808,,true,TypeError,TypeError,TypeError"
    );
}

// --- References to values of script --------------------------------------------------------------

/// Imports the `externref` table `env.t`, and exports `back`, which gives its argument back, and
/// `keep`, which puts it into the table at 0; and `through`, which gives it to `env.f` and gives
/// what that returns.
fn reference_module() -> Vec<u8> {
    module(&[
        (1, &[&[0x60, 1, 0x6f, 1, 0x6f], &[0x60, 1, 0x6f, 0]]),
        (
            2,
            &[b"\x03env\x01f\x00\x00", b"\x03env\x01t\x01\x6f\x00\x01"],
        ),
        (3, &[&[0], &[1], &[0]]),
        (
            7,
            &[
                b"\x04back\x00\x01",
                b"\x04keep\x00\x02",
                b"\x07through\x00\x03",
            ],
        ),
        (
            10,
            &[
                &[4, 0, 0x20, 0, 0x0b],
                &[8, 0, 0x41, 0, 0x20, 0, 0x26, 0, 0x0b],
                &[6, 0, 0x20, 0, 0x10, 0, 0x0b],
            ],
        ),
    ])
}

#[test]
fn a_value_of_script_crosses_as_itself() {
    let mut context = with_objects();
    declare_bytes(&mut context, "REFERENCES", &reference_module());
    assert_eq!(
        eval(
            &mut context,
            "var t = Table(1, undefined, true), o = {}, s = Symbol();
             var seen = [], x = instantiate(REFERENCES, { env: { t, f: v => { seen.push(v); return v; } } });
             var same = [o, s, 'a', 1n, 2.5, null, undefined].every(
                 v => x.back(v) === v && x.through(v) === v && (x.keep(v), get(t, 0) === v));
             x.keep(o); var kept = get(t, 0) === o; set(t, 0); var cleared = get(t, 0);
             var g = Global('externref', true, o), h = Global('externref'), n = Global('externref', false, null);
             var a = value(g) === o; setValue(g, s);
             [same, seen.length, kept, cleared, a, value(g) === s, value(h), value(n),
              get(Table(1, undefined, true), 0)].map(String).join()"
        ),
        "true,7,true,undefined,true,true,undefined,null,undefined"
    );
}

#[test]
fn a_reference_that_is_not_nullable_refuses_null() {
    let mut context = with_objects();
    // `same`, of the type `(ref extern) -> externref`.
    let bytes = module(&[
        (1, &[&[0x60, 1, 0x64, 0x6f, 1, 0x6f]]),
        (3, &[&[0]]),
        (7, &[b"\x04same\x00\x00"]),
        (10, &[&[4, 0, 0x20, 0, 0x0b]]),
    ]);
    declare_bytes(&mut context, "NEVER_NULL", &bytes);
    assert_eq!(
        eval(
            &mut context,
            "var x = instantiate(NEVER_NULL);
             [x.same(1), thrown(() => x.same(null))].join()"
        ),
        "1,TypeError"
    );
}

#[test]
fn a_reference_that_wasm_has_dropped_leaves_room() {
    let mut context = with_objects();
    // Far more references, one after the other, than the heap holds at once.
    assert_eq!(
        eval(
            &mut context,
            "var t = Table(1, undefined, true);
             for (var i = 0; i < 2000000; i++) set(t, 0, { i });
             get(t, 0).i"
        ),
        "1999999"
    );
}

#[test]
fn a_value_that_was_only_passed_to_wasm_is_let_go() {
    let mut context = with_objects();
    declare_bytes(&mut context, "REFERENCES", &reference_module());
    // `back` only takes the value; `keep` puts it into the table, where the next one replaces it.
    eval(
        &mut context,
        "var t = Table(1, undefined, true);
         var x = instantiate(REFERENCES, { env: { t, f: v => v } });
         var passed = [];
         for (var i = 0; i < 1000; i++) {
             var o = { i };
             passed.push(new WeakRef(o));
             if (i % 2) { x.back(o); } else { x.keep(o); }
         }
         x.keep(null);
         o = null;",
    );
    context.clear_kept_objects();
    boa_gc::force_collect();
    // Those made since the last collection, at most 128, are still held.
    assert_eq!(
        eval(
            &mut context,
            "passed.filter(w => w.deref() !== undefined).length <= 128"
        ),
        "true"
    );
}

#[test]
fn references_over_the_heap_are_a_range_error() {
    let mut context = with_objects();
    assert_eq!(
        eval(
            &mut context,
            "var t = Table(2000000, undefined, true), i = 0;
             var name = thrown(() => { for (; i < 2000000; i++) set(t, i, i); });
             [name, i > 10000, i < 2000000, get(t, 0), get(t, i - 1) === i - 1].join()"
        ),
        "RangeError,true,true,0,true"
    );
}
