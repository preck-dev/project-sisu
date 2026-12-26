// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Native functions of the DOM inside each other end in a `RangeError` at `limits::NATIVE_DEPTH_LIMIT`
//! (issue #1955): script can catch it, the depth is exact, and the runtime goes on.
//!
//! Boa only: the native functions are Boa's.

#![cfg(all(feature = "boa", target_pointer_width = "64"))]

use boa_engine::{Context, JsArgs, JsResult, JsValue, NativeFunction, Source, js_string};
use js::context::native_functions_running;
use js::dom::interface::native_call;
use js::dom::testing;
use js::rust::limits::{self, NATIVE_DEPTH_LIMIT};
use js::rust::{JSEngine, Runtime};

/// Calls its argument from inside a native function, as a DOM method that runs a callback does.
fn call_back(_this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let callback = args
        .get_or_undefined(0)
        .as_callable()
        .expect("the argument is a function");
    native_call(context, |cx| {
        callback.call(&JsValue::undefined(), &[], js::interop::context(cx))
    })?
}

#[test]
fn native_functions_inside_each_other_end_in_a_range_error() {
    testing::on_a_thread_of_its_own(|| {
        let engine = JSEngine::init().expect("the engine starts once in a process");
        let mut runtime = Runtime::new(engine.handle());
        // As `script` does: Boa's own limit of calls is lower than this one.
        limits::apply(runtime.cx());
        let context = js::interop::context(runtime.cx());
        context
            .register_global_builtin_callable(
                js_string!("callBack"),
                1,
                NativeFunction::from_fn_ptr(call_back),
            )
            .expect("the function can be installed");
        let mut deepest = |code: &str| {
            context
                .eval(Source::from_bytes(code))
                .expect("script catches the error")
                .to_string(context)
                .expect("a string")
                .to_std_string_escaped()
        };
        let endless = "(() => { let depth = 0; const f = () => { depth++; callBack(f); }; \
                       try { f(); return 'ended'; } catch (e) { return `${e.name} ${e.message} ${depth}`; } })()";
        // The function runs once before the first native function, and once in each.
        let expected = format!(
            "RangeError Maximum call stack size exceeded {}",
            NATIVE_DEPTH_LIMIT + 1
        );
        assert_eq!(deepest(endless), expected);
        assert_eq!(native_functions_running(), 0);
        // The count is back at nothing: the same depth is reached again, and one that ends just below is let be.
        assert_eq!(deepest(endless), expected);
        let ends = format!(
            "(() => {{ let left = {NATIVE_DEPTH_LIMIT}; const f = () => {{ if (left--) callBack(f); }}; \
             f(); return 'ended'; }})()"
        );
        assert_eq!(deepest(&ends), "ended");
        drop(runtime);
    });
}
