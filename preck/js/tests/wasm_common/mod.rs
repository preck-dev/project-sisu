// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the tests of `js::wasm` share: small modules, written as bytes so that no parser of the
//! text format is needed, and a plain Boa context whose script can instantiate them.

// Each test file uses a part of this.
#![allow(dead_code)]

use boa_engine::{Context, JsArgs, JsResult, JsString, JsValue, NativeFunction, Source, js_string};
use js::context::in_native_function;
use js::interop::{object_to_pointer, pointer_to_object};
use js::wasm;

mod builder;

pub use builder::*;

/// `instantiate(bytes, imports)` of the test's script: the exports object.
fn instantiate(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let list = args
        .get_or_undefined(0)
        .as_object()
        .expect("an array of bytes");
    let length = list
        .get(js_string!("length"), context)?
        .to_length(context)?;
    let bytes = (0..length)
        .map(|index| Ok(list.get(index, context)?.to_i32(context)? as u8))
        .collect::<JsResult<Vec<u8>>>()?;
    let imports = args.get_or_undefined(1).as_object();
    let exports = in_native_function(context, |cx| {
        let imports = imports.as_ref().map(|object| object_to_pointer(cx, object));
        let module = wasm::compile(cx, &bytes)?;
        wasm::instantiate(cx, &module, imports)
    })?;
    let exports = exports.expect("an error is pending, and was returned above");
    let exports = std::ptr::NonNull::new(exports).expect("an object");
    // SAFETY: the object was made just now, and nothing has run since.
    Ok(unsafe { pointer_to_object(exports) }.into())
}

/// Lets this process compile, which outside of tests it does not.
pub fn set_compiler() {
    wasm::set_compiler(preck_wasm_compiler::InThisProcess);
}

/// Gives the current realm of `context` the function `instantiate`.
pub fn set_up(context: &mut Context) {
    set_compiler();
    context
        .register_global_builtin_callable(
            js_string!("instantiate"),
            2,
            NativeFunction::from_fn_ptr(instantiate),
        )
        .expect("a new realm has no `instantiate`");
}

/// Declares a module as a global array of bytes.
pub fn declare(context: &mut Context, variable: &str, module: &Builder) {
    let bytes: Vec<String> = module.build().iter().map(u8::to_string).collect();
    eval(context, &format!("var {variable} = [{}];", bytes.join(",")));
}

pub fn context() -> Context {
    let mut context = Context::default();
    set_up(&mut context);
    context
}

pub fn run(context: &mut Context, script: &str) -> JsResult<JsValue> {
    context.eval(Source::from_bytes(script))
}

/// Runs `script` and gives its value as a string.
pub fn eval(context: &mut Context, script: &str) -> String {
    let value = run(context, script).unwrap_or_else(|error| panic!("{script}: {error}"));
    value
        .to_string(context)
        .map(|text: JsString| text.to_std_string_escaped())
        .expect("a value that is a string")
}
