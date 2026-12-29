// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The harness of the fuzz target `bridge` (`docs/design/boa-swap/fuzzing.md`): the input is
//! made into modules and into script that calls them, with host functions that run more script.
//! So calls go in both directions and into each other, and the values of the JavaScript API are
//! ones that run script while they are converted.
//!
//! What counts as a finding: a panic, what a sanitizer says, a conversion of a number that is
//! not the standard's, and memory that a realm does not give back.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt::Write;
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use boa_engine::realm::Realm;
use boa_engine::{
    Context, JsArgs, JsObject, JsResult, JsString, JsValue, NativeFunction, Source, js_string,
};
use js::context::{JSContext, in_native_function};
use js::dom::ContextAccess;
use js::interop::{jsval_to_value, object_to_pointer, pointer_to_object, value_to_jsval};
use js::jsapi::JSObject;
use js::wasm::{self, ValueKind};

use crate::bytes::Bytes;
use crate::wasm_common::{Builder, F32, F64, I32, I64, V128, set_compiler};

const EXTERNREF: u8 = 0x6f;
const FUNCREF: u8 = 0x70;
/// The types of a function's parameters and results.
const TYPES: [u8; 7] = [I32, I64, F32, F64, EXTERNREF, FUNCREF, V128];
/// The most functions of script's that run for one statement, so that every program ends.
const BUDGET: u32 = 40;
/// The most statements of one program.
const STATEMENTS: usize = 40;

thread_local! {
    static MODULES: RefCell<HashMap<Vec<u8>, wasm::Module>> = RefCell::default();
    /// The bytes of the two modules of the program that runs.
    static PROGRAM: RefCell<Vec<Vec<u8>>> = RefCell::default();
    static INTERRUPT: RefCell<Arc<AtomicBool>> = RefCell::default();
    static LEFT: Cell<u32> = const { Cell::new(0) };
}

// --- The modules -------------------------------------------------------------------------------

/// What the host functions of a module take and give.
struct Signature {
    params: Vec<u8>,
    results: Vec<u8>,
}

fn types(bytes: &mut Bytes) -> Vec<u8> {
    let count = bytes.below(4);
    (0..count)
        // `v128` rarely: a function that has it cannot be called at all.
        .map(|_| {
            let byte = bytes.byte();
            if byte == 0xff {
                V128
            } else {
                TYPES[usize::from(byte) % (TYPES.len() - 1)]
            }
        })
        .collect()
}

fn locals(count: usize) -> Vec<u8> {
    (0..count).flat_map(|index| [0x20, index as u8]).collect()
}

struct Shape {
    imports: Vec<Signature>,
    global: (u8, bool),
    memory_imported: bool,
    start: bool,
}

impl Shape {
    fn new(bytes: &mut Bytes) -> Shape {
        let count = 1 + bytes.below(3);
        let imports = (0..count)
            .map(|_| Signature {
                params: types(bytes),
                results: types(bytes),
            })
            .collect();
        Shape {
            imports,
            global: (TYPES[bytes.below(6)], bytes.below(2) == 1),
            memory_imported: bytes.below(4) == 0,
            start: bytes.below(8) == 0,
        }
    }

    fn module(&self) -> Vec<u8> {
        let mut module = Builder::default();
        for (number, signature) in self.imports.iter().enumerate() {
            module = module.import(&format!("i{number}"), &signature.params, &signature.results);
        }
        // The host function `f`, of no values, and its index.
        let f = self.imports.len() as u8;
        module = module
            .import("f", &[], &[])
            .import_item("g", &[3, self.global.0, u8::from(self.global.1)])
            .import_tag("t", &[I32]);
        if self.memory_imported {
            module = module.import_item("m", &[2, 1, 1, 4]);
        } else {
            module = module.memory(1);
        }
        module = module.table(4).tag(&[I32]).tag(&[EXTERNREF]);
        for (number, signature) in self.imports.iter().enumerate() {
            let body = [locals(signature.params.len()), vec![0x10, number as u8]].concat();
            module = module
                .function(
                    &format!("c{number}"),
                    &signature.params,
                    &signature.results,
                    &body,
                )
                .export(&format!("r{number}"), number as u8);
        }
        for (name, ty) in [
            ("idI32", I32),
            ("idI64", I64),
            ("idF32", F32),
            ("idF64", F64),
            ("idRef", EXTERNREF),
            ("idFunc", FUNCREF),
        ] {
            module = module.function(name, &[ty], &[ty], &[0x20, 0]);
        }
        // `block (result i32) try_table (catch 0 0) call f end i32.const -1 end`.
        let run = [
            0x02, I32, 0x1f, 0x40, 1, 0x00, 0, 0, 0x10, f, 0x0b, 0x41, 0x7f, 0x0b,
        ];
        let run_ref = [
            0x02, EXTERNREF, 0x1f, 0x40, 1, 0x00, 2, 0, 0x10, f, 0x0b, 0xd0, EXTERNREF, 0x0b,
        ];
        let all = [
            0x02, 0x40, 0x1f, 0x40, 1, 0x02, 0, 0x10, f, 0x0b, 0x41, 0, 0x0f, 0x0b, 0x41, 1,
        ];
        let rethrow = [
            0x02, 0x69, 0x1f, 0x40, 1, 0x03, 0, 0x10, f, 0x0b, 0x0f, 0x0b, 0x0a,
        ];
        module = module
            .function(
                "pair",
                &[EXTERNREF, I32],
                &[I32, EXTERNREF],
                &[0x20, 1, 0x20, 0],
            )
            .function("grow", &[I32], &[I32], &[0x20, 0, 0x40, 0])
            .function("store", &[I32, I32], &[], &[0x20, 0, 0x20, 1, 0x36, 2, 0])
            .function("load", &[I32], &[I32], &[0x20, 0, 0x28, 2, 0])
            .function("tget", &[I32], &[FUNCREF], &[0x20, 0, 0x25, 0])
            .function("tset", &[I32, FUNCREF], &[], &[0x20, 0, 0x20, 1, 0x26, 0])
            .function("trap", &[], &[], &[0x00])
            .function("throws", &[I32], &[], &[0x20, 0, 0x08, 1])
            .function("throwsRef", &[EXTERNREF], &[], &[0x20, 0, 0x08, 2])
            .function("run", &[], &[I32], &run)
            .function("runRef", &[], &[EXTERNREF], &run_ref)
            .function("all", &[], &[I32], &all)
            .function("rethrow", &[], &[], &rethrow)
            .export_item("tab", 1, 0)
            .export_item("mem", 2, 0)
            .export_item("g", 3, 0)
            .export_item("t", 4, 0)
            .export_item("t1", 4, 1)
            .export_item("t2", 4, 2);
        if self.start {
            module = module.start(f);
        }
        module.build()
    }
}

// --- The script --------------------------------------------------------------------------------

struct Script<'a, 'b> {
    bytes: &'a mut Bytes<'b>,
    shapes: [Shape; 2],
}

const EXPORTS: [&str; 30] = [
    "c0",
    "c1",
    "c2",
    "r0",
    "r1",
    "r2",
    "idI32",
    "idI64",
    "idF32",
    "idF64",
    "idRef",
    "idFunc",
    "pair",
    "grow",
    "store",
    "load",
    "tget",
    "tset",
    "trap",
    "throws",
    "throwsRef",
    "run",
    "runRef",
    "all",
    "rethrow",
    "tab",
    "mem",
    "g",
    "t",
    "t2",
];
const NUMBERS: [&str; 14] = [
    "0",
    "-0",
    "1",
    "-1",
    "4",
    "2147483648",
    "4294967297.5",
    "-2147483649",
    "9007199254740993",
    "0.1",
    "1e39",
    "NaN",
    "Infinity",
    "-Infinity",
];
const BIGINTS: [&str; 5] = ["0n", "1n", "-1n", "(2n ** 64n - 1n)", "-(2n ** 63n) - 1n"];
/// Sizes of memories and tables: small ones, and ones that are refused.
const SIZES: [&str; 9] = [
    "0",
    "1",
    "2",
    "4",
    "16",
    "65537",
    "10000001",
    "4294967295",
    "undefined",
];
const KINDS: [&str; 7] = [
    "'i32'",
    "'i64'",
    "'f32'",
    "'f64'",
    "'v128'",
    "'externref'",
    "'anyfunc'",
];

impl Script<'_, '_> {
    fn slot(&mut self) -> String {
        format!("v[{}]", self.bytes.below(8))
    }

    fn export(&mut self) -> String {
        let object = self.bytes.pick(&["x", "x", "x", "y"]);
        format!("{object}.{}", self.bytes.pick(&EXPORTS))
    }

    /// The body of a function of script's, which spends the budget first.
    fn body(&mut self, depth: usize) -> String {
        let statement = self.statement(depth + 1);
        format!("if (!spend()) return 0; {statement}")
    }

    fn value(&mut self, depth: usize) -> String {
        let deep = depth > 3;
        match self.bytes.below(if deep { 7 } else { 13 }) {
            0 => self.bytes.pick(&NUMBERS).to_owned(),
            1 => self.bytes.pick(&BIGINTS).to_owned(),
            2 => self.slot(),
            3 => self.export(),
            4 => format!("h[{}]", self.bytes.below(8)),
            5 => self
                .bytes
                .pick(&[
                    "undefined",
                    "null",
                    "true",
                    "'12'",
                    "'x'",
                    "''",
                    "{}",
                    "[]",
                    "Symbol()",
                    "x",
                ])
                .to_owned(),
            6 => format!(
                "x.{}",
                self.bytes.pick(&["idI32", "idRef", "tab", "mem", "t2"])
            ),
            7 => {
                let body = self.body(depth);
                let value = self.value(depth + 1);
                format!("{{ valueOf() {{ {body}; return {value}; }} }}")
            },
            8 => {
                let count = self.bytes.below(5);
                let items: Vec<_> = (0..count).map(|_| self.value(depth + 1)).collect();
                format!("[{}]", items.join(", "))
            },
            9 => {
                let body = self.body(depth);
                let value = self.value(depth + 1);
                format!(
                    "{{ [Symbol.iterator]() {{ {body}; return [{value}, 1][Symbol.iterator](); }} }}"
                )
            },
            10 => self.function(depth),
            11 => {
                let body = self.body(depth);
                let value = self.value(depth + 1);
                format!("new Proxy({{}}, {{ get() {{ {body}; return {value}; }} }})")
            },
            _ => format!("({{ k: {} }})", self.value(depth + 1)),
        }
    }

    fn function(&mut self, depth: usize) -> String {
        let body = self.body(depth);
        let slot = self.slot();
        let value = self.value(depth + 1);
        format!("function (a, b) {{ {slot} = a; {body}; return {value}; }}")
    }

    /// An import object: mostly what module `which` asks for, sometimes anything.
    fn imports(&mut self, which: usize, depth: usize) -> String {
        let count = self.shapes[which].imports.len();
        let (global, mutable) = self.shapes[which].global;
        let mut entries = Vec::new();
        for name in (0..count)
            .map(|number| format!("i{number}"))
            .chain(["f".to_owned()])
        {
            let value = match self.bytes.below(16) {
                0 => self.value(depth + 1),
                1 => self.export(),
                _ => self.function(depth),
            };
            entries.push(format!("{name}: {value}"));
        }
        let global = match self.bytes.below(8) {
            0 => self.value(depth + 1),
            1 => "y.g".to_owned(),
            _ => {
                let (kind, value) = match global {
                    I32 => ("'i32'", "1"),
                    I64 => ("'i64'", "1n"),
                    F32 => ("'f32'", "0.1"),
                    F64 => ("'f64'", "0.1"),
                    FUNCREF => ("'anyfunc'", "null"),
                    _ => ("'externref'", "{}"),
                };
                if !mutable && global != FUNCREF && self.bytes.below(2) == 0 {
                    value.to_owned()
                } else {
                    format!("Global({kind}, {mutable}, {value})")
                }
            },
        };
        entries.push(format!("g: {global}"));
        let tag = match self.bytes.below(8) {
            0 => self.value(depth + 1),
            1 => "y.t".to_owned(),
            _ => "tag('i32')".to_owned(),
        };
        entries.push(format!("t: {tag}"));
        let memory = match self.bytes.below(8) {
            0 => self.value(depth + 1),
            1 => "y.mem".to_owned(),
            _ => "Memory(1, 4)".to_owned(),
        };
        entries.push(format!("m: {memory}"));
        format!("{{ env: {{ {} }} }}", entries.join(", "))
    }

    fn statement(&mut self, depth: usize) -> String {
        let deep = depth > 3;
        let slot = self.slot();
        match self.bytes.below(if deep { 8 } else { 20 }) {
            0 => format!("{slot} = {}", self.value(depth)),
            1 => {
                let function = self.export();
                let count = self.bytes.below(4);
                let arguments: Vec<_> = (0..count).map(|_| self.value(depth + 1)).collect();
                format!("{slot} = {function}({})", arguments.join(", "))
            },
            2 => "gc()".to_owned(),
            3 => {
                let size = self.bytes.pick(&SIZES);
                match self.bytes.below(5) {
                    0 => format!("x.grow({size})"),
                    1 => format!("grow(x.mem, {size})"),
                    2 => format!(
                        "{slot} = new Uint8Array(buffer(x.mem)); {slot}[{slot}.length - 1] = 7"
                    ),
                    3 => format!("if ({slot}?.length) {{ {slot}[{slot}.length - 1] += 1 }}"),
                    _ => format!("x.store({size}, 1); x.load({size})"),
                }
            },
            4 => match self.bytes.below(5) {
                0 => format!("{slot} = resizable(x.mem)"),
                1 => format!("{slot} = fixed(x.mem)"),
                2 => format!("buffer(x.mem).resize({})", self.bytes.below(8) * 65536),
                3 => "buffer(x.mem).transfer(8)".to_owned(),
                _ => format!("{slot} = buffer(h[{}])", self.bytes.below(8)),
            },
            5 => {
                // A conversion whose result the standard says.
                let number = self.bytes.pick(&NUMBERS);
                let bigint = self.bytes.pick(&BIGINTS);
                match self.bytes.below(4) {
                    0 => format!("check(x.idI32({number}), {number} | 0)"),
                    1 => format!("check(x.idI64({bigint}), BigInt.asIntN(64, {bigint}))"),
                    2 => format!("check(x.idF32({number}), Math.fround({number}))"),
                    _ => format!("check(x.idF64({number}), {number})"),
                }
            },
            6 => format!("throw {}", self.value(depth + 1)),
            7 => {
                if self.bytes.below(8) == 0 {
                    "interrupt()".to_owned()
                } else {
                    let value = self.value(depth + 1);
                    let index = self.bytes.below(6);
                    format!("x.tset({index}, {value}); {slot} = x.tget({index})")
                }
            },
            8 => {
                let first = self.statement(depth + 1);
                let second = self.statement(depth + 1);
                format!("try {{ {first} }} catch (e) {{ {slot} = e; {second} }}")
            },
            9 => format!(
                "{}; {}",
                self.statement(depth + 1),
                self.statement(depth + 1)
            ),
            10 => {
                let which = self.bytes.below(2);
                let imports = self.imports(which, depth);
                format!("x = instantiate({which}, {imports})")
            },
            11 => {
                let handle = self.bytes.below(8);
                let first = self.bytes.pick(&SIZES);
                let second = self.bytes.pick(&SIZES);
                let value = self.value(depth + 1);
                let kind = self.bytes.pick(&KINDS);
                match self.bytes.below(3) {
                    0 => format!("h[{handle}] = Memory({first}, {second})"),
                    1 => format!("h[{handle}] = Table({first}, {second}, {kind}, {value})"),
                    _ => format!(
                        "h[{handle}] = Global({kind}, {}, {value})",
                        self.bytes.below(2) == 1
                    ),
                }
            },
            12 => {
                let object = match self.bytes.below(4) {
                    0 => "x.tab".to_owned(),
                    1 => "x.g".to_owned(),
                    2 => "x.mem".to_owned(),
                    _ => format!("h[{}]", self.bytes.below(8)),
                };
                let size = self.bytes.pick(&SIZES);
                let value = self.value(depth + 1);
                match self.bytes.below(8) {
                    0 => format!("{slot} = get({object}, {size})"),
                    1 => format!("set({object}, {size}, {value})"),
                    2 => format!("set({object}, {size})"),
                    3 => format!("tgrow({object}, {size}, {value})"),
                    4 => format!("{slot} = length({object})"),
                    5 => format!("{slot} = value({object})"),
                    6 => format!("setValue({object}, {value})"),
                    _ => format!("grow({object}, {size})"),
                }
            },
            13 => {
                let count = self.bytes.below(4);
                let kinds: Vec<_> = (0..count).map(|_| self.bytes.pick(&KINDS)).collect();
                format!("h[{}] = tag({})", self.bytes.below(8), kinds.join(", "))
            },
            14 => {
                let tag = self
                    .bytes
                    .pick(&["h[0]", "h[1]", "x.t", "x.t1", "x.t2", "y.t", "jsTag()"]);
                let count = self.bytes.below(4);
                let values: String = (0..count)
                    .map(|_| format!(", {}", self.value(depth + 1)))
                    .collect();
                format!("{slot} = exception({tag}{values})")
            },
            15 => {
                let tag = self
                    .bytes
                    .pick(&["h[0]", "x.t", "x.t1", "x.t2", "y.t", "jsTag()"]);
                let exception = self.slot();
                let index = self.bytes.below(4);
                format!("is({exception}, {tag}); {slot} = getArg({exception}, {tag}, {index})")
            },
            16 => {
                // As many references as make Wasmtime's collector run.
                format!("for (let k = 0; k < 200; k++) {{ {slot} = x.idRef({{ k }}) }}")
            },
            17 => {
                let thrown = self.value(depth + 1);
                let function = self
                    .bytes
                    .pick(&["run", "runRef", "all", "rethrow", "c0", "c1", "c2"]);
                format!("{slot} = x.{function}({thrown})")
            },
            _ => format!("{slot} = x.pair({}, 1)", self.value(depth + 1)),
        }
    }
}

// --- What the script calls ---------------------------------------------------------------------

/// What the script has for `handle`, as `script` has a DOM object for it.
fn wrapper_of(cx: &mut JSContext, handle: *mut JSObject) -> (JsObject, *mut JSObject) {
    let handle = NonNull::new(handle).expect("an object");
    // SAFETY: the handle was made just now, and nothing has run since.
    let handle = unsafe { pointer_to_object(handle) };
    let wrapper = JsObject::with_null_proto();
    wrapper
        .create_data_property_or_throw(js_string!("handle"), handle, cx.boa_context())
        .expect("a new object");
    let pointer = object_to_pointer(cx, &wrapper);
    (wrapper, pointer)
}

fn wrap(cx: &mut JSContext, _: wasm::Kind, handle: *mut JSObject) -> *mut JSObject {
    wrapper_of(cx, handle).1
}

fn wrap_exception(cx: &mut JSContext, handle: *mut JSObject) -> *mut JSObject {
    let pointer = wrapper_of(cx, handle).1;
    // An error is left pending, and thrown.
    let _ = wasm::exception_bind(cx, handle, pointer);
    pointer
}

/// A new memory, table, global or tag, as script gets it.
fn wrapped(cx: &mut JSContext, handle: *mut JSObject) -> JsValue {
    let (wrapper, pointer) = wrapper_of(cx, handle);
    wasm::bind(handle, pointer);
    wrapper.into()
}

/// The handle that the argument `index` stands for, or the argument if it is no wrapper.
fn handle(cx: &mut JSContext, args: &[JsValue], index: usize) -> *mut JSObject {
    let Some(object) = args.get_or_undefined(index).as_object() else {
        return std::ptr::null_mut();
    };
    // Only of an object with no prototype, as ours are: no getter of script's runs.
    if object.prototype().is_none() &&
        let Ok(inner) = object.get(js_string!("handle"), cx.boa_context()) &&
        let Some(inner) = inner.as_object()
    {
        return object_to_pointer(cx, &inner);
    }
    object_to_pointer(cx, &object)
}

fn number(args: &[JsValue], index: usize, context: &mut Context) -> JsResult<Option<u32>> {
    let value = args.get_or_undefined(index);
    if value.is_undefined() {
        return Ok(None);
    }
    value.to_u32(context).map(Some)
}

fn kind(value: &JsValue) -> ValueKind {
    match value
        .as_string()
        .map(|text| text.to_std_string_escaped())
        .as_deref()
    {
        Some("i32") => ValueKind::I32,
        Some("i64") => ValueKind::I64,
        Some("f32") => ValueKind::F32,
        Some("f64") => ValueKind::F64,
        Some("v128") => ValueKind::V128,
        Some("anyfunc") => ValueKind::FuncRef,
        _ => ValueKind::ExternRef,
    }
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

/// The module `bytes`, compiled once for the process.
fn module(cx: &mut JSContext, bytes: &[u8]) -> Result<wasm::Module, ()> {
    if let Some(module) = MODULES.with_borrow(|modules| modules.get(bytes).cloned()) {
        return Ok(module);
    }
    let module = wasm::compile(cx, bytes)?;
    MODULES.with_borrow_mut(|modules| {
        if modules.len() >= 64 {
            modules.clear();
        }
        modules.insert(bytes.to_vec(), module.clone());
    });
    Ok(module)
}

type Native = fn(&JsValue, &[JsValue], &mut Context) -> JsResult<JsValue>;

const NATIVES: [(&str, Native); 21] = [
    ("instantiate", |_, args, context| {
        let which = number(args, 0, context)?.unwrap_or(0) as usize;
        let imports = args.get_or_undefined(1).as_object();
        let bytes = PROGRAM.with_borrow(|modules| modules[which % modules.len()].clone());
        native(context, |cx| {
            let imports = imports.as_ref().map(|object| object_to_pointer(cx, object));
            let module = module(cx, &bytes)?;
            let exports = wasm::instantiate(cx, &module, imports)?;
            let exports = NonNull::new(exports).expect("an object");
            // SAFETY: the object was made just now, and nothing has run since.
            Ok(unsafe { pointer_to_object(exports) }.into())
        })
    }),
    ("Memory", |_, args, context| {
        let initial = number(args, 0, context)?.unwrap_or(0);
        let maximum = number(args, 1, context)?;
        native(context, |cx| {
            let memory = wasm::memory_new(cx, initial, maximum)?;
            Ok(wrapped(cx, memory))
        })
    }),
    ("buffer", |_, args, context| {
        native(context, |cx| {
            let handle = handle(cx, args, 0);
            let buffer = wasm::memory_buffer(cx, handle)?;
            // SAFETY: the buffer was made or found just now.
            Ok(unsafe { pointer_to_object(NonNull::new(buffer).expect("a buffer")) }.into())
        })
    }),
    ("resizable", |_, args, context| {
        native(context, |cx| {
            let handle = handle(cx, args, 0);
            let buffer = wasm::memory_resizable_buffer(cx, handle)?;
            // SAFETY: the buffer was made or found just now.
            Ok(unsafe { pointer_to_object(NonNull::new(buffer).expect("a buffer")) }.into())
        })
    }),
    ("fixed", |_, args, context| {
        native(context, |cx| {
            let handle = handle(cx, args, 0);
            let buffer = wasm::memory_fixed_buffer(cx, handle)?;
            // SAFETY: the buffer was made or found just now.
            Ok(unsafe { pointer_to_object(NonNull::new(buffer).expect("a buffer")) }.into())
        })
    }),
    ("grow", |_, args, context| {
        let delta = number(args, 1, context)?.unwrap_or(0);
        native(context, |cx| {
            let handle = handle(cx, args, 0);
            wasm::memory_size(cx, handle)?;
            wasm::memory_grow(cx, handle, delta).map(JsValue::from)
        })
    }),
    ("Table", |_, args, context| {
        let initial = number(args, 0, context)?.unwrap_or(0);
        let maximum = number(args, 1, context)?;
        let element = kind(args.get_or_undefined(2));
        native(context, |cx| {
            let value = (args.len() > 3).then(|| value_to_jsval(cx, args.get_or_undefined(3)));
            let table = wasm::table_new(cx, element, initial, maximum, value)?;
            Ok(wrapped(cx, table))
        })
    }),
    ("get", |_, args, context| {
        let index = number(args, 1, context)?.unwrap_or(0);
        native(context, |cx| {
            let handle = handle(cx, args, 0);
            let value = wasm::table_get(cx, handle, index)?;
            // SAFETY: the value was just read, and nothing has run since.
            Ok(unsafe { jsval_to_value(value) })
        })
    }),
    ("set", |_, args, context| {
        let index = number(args, 1, context)?.unwrap_or(0);
        native(context, |cx| {
            let handle = handle(cx, args, 0);
            let value = (args.len() > 2).then(|| value_to_jsval(cx, args.get_or_undefined(2)));
            wasm::table_set(cx, handle, index, value).map(|()| JsValue::undefined())
        })
    }),
    ("tgrow", |_, args, context| {
        let delta = number(args, 1, context)?.unwrap_or(0);
        native(context, |cx| {
            let handle = handle(cx, args, 0);
            let value = (args.len() > 2).then(|| value_to_jsval(cx, args.get_or_undefined(2)));
            wasm::table_grow(cx, handle, delta, value).map(JsValue::from)
        })
    }),
    ("length", |_, args, context| {
        native(context, |cx| {
            let handle = handle(cx, args, 0);
            wasm::table_length(cx, handle).map(JsValue::from)
        })
    }),
    ("Global", |_, args, context| {
        let ty = kind(args.get_or_undefined(0));
        let mutable = args.get_or_undefined(1).to_boolean();
        native(context, |cx| {
            let value = value_to_jsval(cx, args.get_or_undefined(2));
            let global = wasm::global_new(cx, ty, mutable, value)?;
            Ok(wrapped(cx, global))
        })
    }),
    ("value", |_, args, context| {
        native(context, |cx| {
            let handle = handle(cx, args, 0);
            let value = wasm::global_get(cx, handle)?;
            // SAFETY: the value was just read, and nothing has run since.
            Ok(unsafe { jsval_to_value(value) })
        })
    }),
    ("setValue", |_, args, context| {
        native(context, |cx| {
            let handle = handle(cx, args, 0);
            let value = value_to_jsval(cx, args.get_or_undefined(1));
            wasm::global_set(cx, handle, value).map(|()| JsValue::undefined())
        })
    }),
    ("tag", |_, args, context| {
        let kinds: Vec<_> = args.iter().map(kind).collect();
        native(context, |cx| {
            let tag = wasm::tag_new(cx, &kinds)?;
            Ok(wrapped(cx, tag))
        })
    }),
    ("jsTag", |_, _, context| {
        native(context, |cx| {
            let tag = wasm::js_tag(cx)?;
            // SAFETY: the object is the state's, which the realm keeps.
            Ok(unsafe { pointer_to_object(NonNull::new(tag).expect("a tag")) }.into())
        })
    }),
    ("exception", |_, args, context| {
        native(context, |cx| {
            let tag = handle(cx, args, 0);
            let values: Vec<_> = args
                .iter()
                .skip(1)
                .map(|value| value_to_jsval(cx, value))
                .collect();
            let exception = wasm::exception_new(cx, tag, &values)?;
            let pointer = wrap_exception(cx, exception);
            // SAFETY: the wrapper was made just now, and nothing has collected since.
            Ok(unsafe { pointer_to_object(NonNull::new(pointer).expect("a wrapper")) }.into())
        })
    }),
    ("is", |_, args, context| {
        native(context, |cx| {
            let exception = handle(cx, args, 0);
            let tag = handle(cx, args, 1);
            wasm::exception_is(cx, exception, tag).map(JsValue::from)
        })
    }),
    ("getArg", |_, args, context| {
        let index = number(args, 2, context)?.unwrap_or(0);
        native(context, |cx| {
            let exception = handle(cx, args, 0);
            let tag = handle(cx, args, 1);
            let value = wasm::exception_get_arg(cx, exception, tag, index)?;
            // SAFETY: the value was just read, and nothing has run since.
            Ok(unsafe { jsval_to_value(value) })
        })
    }),
    ("gc", |_, _, _| {
        boa_gc::force_collect();
        Ok(JsValue::undefined())
    }),
    ("interrupt", |_, _, _| {
        INTERRUPT.with_borrow(|flag| flag.store(true, Ordering::Release));
        Ok(JsValue::undefined())
    }),
];

fn spend(_: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let left = LEFT.get();
    LEFT.set(left.saturating_sub(1));
    Ok((left > 0).into())
}

fn check(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (has, wants) = (args.get_or_undefined(0), args.get_or_undefined(1));
    assert!(
        JsValue::same_value(has, wants),
        "a conversion gave {} for {}",
        has.display(),
        wants.display()
    );
    Ok(JsValue::undefined())
}

fn register(context: &mut Context) {
    let own: [(&str, Native); 2] = [("spend", spend), ("check", check)];
    for (name, function) in NATIVES.into_iter().chain(own) {
        context
            .register_global_builtin_callable(
                JsString::from(name),
                0,
                NativeFunction::from_fn_ptr(function),
            )
            .expect("a new realm has none of these");
    }
}

/// Evaluates `script` in `realm` with a new budget and no interrupt. What it throws is
/// nothing of interest.
fn evaluate(context: &mut Context, realm: &Realm, script: &str) -> bool {
    LEFT.set(BUDGET);
    INTERRUPT.with_borrow(|flag| flag.store(false, Ordering::Release));
    let before = context.enter_realm(realm.clone());
    let done = context.eval(Source::from_bytes(script)).is_ok();
    context.enter_realm(before);
    done
}

/// The program that `data` stands for: two modules and statements, each with the realm, 0 or 1,
/// that it runs in.
fn program(data: &[u8]) -> ([Vec<u8>; 2], Vec<(usize, String)>) {
    let mut bytes = Bytes(data);
    let shapes = [Shape::new(&mut bytes), Shape::new(&mut bytes)];
    let modules = [shapes[0].module(), shapes[1].module()];
    let mut script = Script {
        bytes: &mut bytes,
        shapes,
    };
    let mut statements = Vec::new();
    // Each realm begins with an instance that links.
    // Chosen by 2s, not by the input: every import is what the module asks for.
    static LINKS: [u8; 64] = [2; 64];
    for realm in [0, 1] {
        let input = std::mem::replace(script.bytes, Bytes(&LINKS));
        let imports = script.imports(realm, 3);
        *script.bytes = input;
        statements.push((realm, format!("x = instantiate({realm}, {imports})")));
    }
    while !script.bytes.0.is_empty() && statements.len() < STATEMENTS {
        let realm = usize::from(script.bytes.below(8) == 0);
        statements.push((realm, script.statement(0)));
    }
    (modules, statements)
}

/// Runs one input.
pub fn run(data: &[u8]) {
    set_compiler();
    wasm::set_wrapper(wrap, wrap_exception);
    let (modules, statements) = program(data);
    PROGRAM.set(modules.to_vec());
    {
        let flag = Arc::new(AtomicBool::new(false));
        INTERRUPT.set(flag.clone());
        let mut context = Context::default();
        context.set_interrupt_flag(flag);
        register(&mut context);
        let first = context.realm().clone();
        let second = context.create_realm().expect("a realm");
        let shared = "var x = {}, y = {}, v = [], h = [];";
        assert!(evaluate(&mut context, &first, shared));
        assert!(evaluate(&mut context, &second, shared));
        let before = context.enter_realm(second.clone());
        register(&mut context);
        context.enter_realm(before);
        let realms = [first, second];
        for (realm, statement) in &statements {
            evaluate(&mut context, &realms[*realm], statement);
            // Each realm has the other's exports as `y`.
            let other = &realms[1 - *realm];
            let before = context.enter_realm(realms[*realm].clone());
            let exports = context.global_object().get(js_string!("x"), &mut context);
            context.enter_realm(other.clone());
            if let Ok(exports) = exports {
                let _ = context
                    .global_object()
                    .set(js_string!("y"), exports, false, &mut context);
            }
            context.enter_realm(before);
        }
    }
    boa_gc::force_collect();
    boa_gc::force_collect();
    assert_eq!(
        wasm::in_use(),
        (0, 0),
        "a realm did not give its memory back"
    );
}

/// The script of an input, to read a finding by.
#[allow(dead_code)]
pub fn script(data: &[u8]) -> String {
    let mut text = String::new();
    for (realm, statement) in program(data).1 {
        writeln!(text, "/* {realm} */ {statement};").expect("a `String` takes it");
    }
    text
}

/// How many of the statements of an input end without an exception: the test of the harness.
#[allow(dead_code)]
pub fn instantiates(data: &[u8]) -> bool {
    set_compiler();
    wasm::set_wrapper(wrap, wrap_exception);
    let (modules, statements) = program(data);
    PROGRAM.set(modules.to_vec());
    let mut context = Context::default();
    register(&mut context);
    let realm = context.realm().clone();
    assert!(evaluate(
        &mut context,
        &realm,
        "var x = {}, y = {}, v = [], h = [];"
    ));
    evaluate(&mut context, &realm, &statements[0].1)
}
