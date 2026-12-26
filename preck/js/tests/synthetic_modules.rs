// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The records of JSON, CSS and text modules on Boa (issue #1899): a source module imports their default export.
//!
//! Every test runs on a thread of its own with a runtime, so with the feature `gc-stress` every allocation
//! collects as well. Boa only.

#![cfg(all(feature = "boa", target_pointer_width = "64"))]

use std::ptr;

use js::context::JSContext;
use js::dom::testing;
use js::jsapi::OnNewGlobalHookOption;
use js::jsval::UndefinedValue;
use js::modules::{
    CompiledModule, Evaluation, compile_json_module, compile_module, create_default_export_module,
    evaluate, link,
};
use js::realm::AutoRealm;
use js::rooted;
use js::rust::wrappers2::{JS_ClearPendingException, JS_GetPendingException, JS_NewGlobalObject};
use js::rust::{
    JSEngine, RealmOptions, Runtime, SIMPLE_GLOBAL_CLASS, ThreadSafeJSContext, compile_script,
    execute_script,
};

/// Runs `test` in the realm of a new global.
fn in_a_realm(test: impl FnOnce(&mut JSContext) + Send + 'static) {
    testing::on_a_thread_of_its_own(move || {
        let mut runtime = Runtime::new(engine_handle());
        {
            let cx = runtime.cx();
            let options = RealmOptions::default();
            // SAFETY: the global is rooted at once.
            rooted!(&in(cx) let global = unsafe {
                JS_NewGlobalObject(
                    cx,
                    &SIMPLE_GLOBAL_CLASS,
                    ptr::null_mut(),
                    OnNewGlobalHookOption::FireOnNewGlobalHook,
                    &*options,
                )
            });
            let mut realm = AutoRealm::new_from_handle(cx, global.handle());
            test(&mut realm);
        }
        drop(runtime);
    });
}

/// A handle to the engine, which starts once in a process and stays for the rest of it.
fn engine_handle() -> js::rust::JSEngineHandle {
    static HANDLE: std::sync::OnceLock<std::sync::Mutex<js::rust::JSEngineHandle>> =
        std::sync::OnceLock::new();
    HANDLE
        .get_or_init(|| {
            let engine = JSEngine::init().expect("the engine starts once in a process");
            let handle = engine.handle();
            std::mem::forget(engine);
            std::sync::Mutex::new(handle)
        })
        .lock()
        .expect("the handle is not poisoned")
        .clone()
}

fn run(cx: &mut JSContext, code: &str) {
    let script = compile_script(cx, code, "a.js", 1);
    execute_script(cx, &script, None).expect("the script runs");
}

/// Runs a module whose one import is `imported`, and which says in `globalThis.ok` what `check` gives.
fn check_import(cx: &mut JSContext, imported: &CompiledModule, check: &str) {
    let source =
        format!("import value from './m'; globalThis.ok = false; globalThis.ok = {check};");
    let module = compile_module(cx, &source, "main.js", 1).expect("the module is parsed");
    let requests = module.requests();
    assert_eq!(requests.len(), 1);
    module.set_imported(&requests[0], imported);
    link(cx, &module).expect("the graph links");
    assert!(matches!(evaluate(cx, &module), Evaluation::Done));

    let script = compile_script(cx, "globalThis.ok === true", "a.js", 1);
    rooted!(&in(cx) let mut rval = UndefinedValue());
    execute_script(cx, &script, Some(rval.handle_mut())).expect("the script runs");
    assert!(rval.get().to_boolean(), "{check}");
}

#[test]
fn a_json_module_exports_what_its_text_parses_to() {
    in_a_realm(|cx| {
        // None of the page's code takes part.
        run(
            cx,
            "globalThis.ran = false;
             JSON.parse = () => { ran = true; };
             Object.defineProperty(Object.prototype, 'a', { set() { ran = true; }, configurable: true });",
        );
        let module = compile_json_module(cx, r#"{"a": [1, "two", null]}"#).expect("it is JSON");
        assert!(module.requests().is_empty());
        check_import(
            cx,
            &module,
            "!ran && Object.getPrototypeOf(value) === Object.prototype && Object.hasOwn(value, 'a') && \
             value.a.length === 3 && value.a[1] === 'two' && value.a[2] === null",
        );
    });
}

#[test]
fn a_text_that_is_not_json_is_a_syntax_error() {
    in_a_realm(|cx| {
        for source in ["", "{", "{'a': 1}", "1 2", "({})", "[1,]"] {
            assert!(compile_json_module(cx, source).is_err(), "{source}");
            rooted!(&in(cx) let mut error = UndefinedValue());
            // SAFETY: the context is in a realm, and the handle is rooted.
            assert!(unsafe { JS_GetPendingException(cx, error.handle_mut()) });
            // SAFETY: the same.
            unsafe { JS_ClearPendingException(cx) };
            let holder = create_default_export_module(cx, error.handle());
            check_import(cx, &holder, "value instanceof SyntaxError");
        }
    });
}

/// A request to interrupt the thread, which another thread makes when a page or a worker ends, stops the parser
/// at a text that is not JSON and after about a thousand values. The caller reads the exception all the same.
#[test]
fn a_stopped_json_parse_leaves_an_exception_that_can_be_read() {
    in_a_realm(|cx| {
        let long = format!("[{}1]", "1,".repeat(2000));
        let thread = ThreadSafeJSContext::current();
        for source in ["{", long.as_str()] {
            thread.request_interrupt_callback();
            assert!(compile_json_module(cx, source).is_err(), "not stopped");
            rooted!(&in(cx) let mut error = UndefinedValue());
            // SAFETY: the context is in a realm, and the handle is rooted.
            assert!(unsafe { JS_GetPendingException(cx, error.handle_mut()) });
            // SAFETY: the same.
            unsafe { JS_ClearPendingException(cx) };
            assert!(thread.take_interrupt_request());
        }
    });
}

#[test]
fn a_default_export_module_exports_the_value_itself() {
    in_a_realm(|cx| {
        for code in [
            "globalThis.made = {}",
            "globalThis.made = 'a text, \\u{1F600}'",
        ] {
            let script = compile_script(cx, code, "a.js", 1);
            rooted!(&in(cx) let mut value = UndefinedValue());
            execute_script(cx, &script, Some(value.handle_mut())).expect("the script runs");
            let module = create_default_export_module(cx, value.handle());
            // A second importer gets the same value.
            check_import(cx, &module, "value === made");
            check_import(cx, &module, "value === made");
        }
    });
}
