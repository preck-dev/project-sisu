// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `js::rust::compile_script` and `js::rust::execute_script` on Boa (issue #614, decisions D1 and D2 of
//! `docs/design/boa-swap/milestone-5.md`): the line that a script begins on, the place of an error, and a parse
//! error that is kept until the script runs.
//!
//! Every test runs on a thread of its own with a runtime, so with the feature `gc-stress` every allocation
//! collects as well. Boa only.

#![cfg(all(feature = "boa", target_pointer_width = "64"))]

use std::ptr;
use std::sync::{Mutex, OnceLock, mpsc};

use js::context::JSContext;
use js::dom::testing;
use js::jsapi::OnNewGlobalHookOption;
use js::jsval::UndefinedValue;
use js::realm::AutoRealm;
use js::rooted;
use js::rust::wrappers2::{JS_IsExceptionPending, JS_NewGlobalObject};
use js::rust::{
    CompiledScript, ErrorInfo, JSEngine, JSEngineHandle, RealmOptions, Runtime,
    SIMPLE_GLOBAL_CLASS, compile_script, error_info_from_exception_stack, execute_script,
};

/// A handle to the engine, which starts once in a process: a thread of its own owns it for as long as the
/// process lives, and every test thread takes a handle for its runtime.
fn engine_handle() -> JSEngineHandle {
    static HANDLE: OnceLock<Mutex<JSEngineHandle>> = OnceLock::new();
    HANDLE
        .get_or_init(|| {
            let (sender, receiver) = mpsc::channel();
            std::thread::spawn(move || {
                let engine = JSEngine::init().expect("the engine starts once in a process");
                sender.send(engine.handle()).expect("the test is waiting");
                loop {
                    std::thread::park();
                }
            });
            Mutex::new(receiver.recv().expect("the engine thread sends a handle"))
        })
        .lock()
        .expect("the handle is not poisoned")
        .clone()
}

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

/// Runs `script` and gives the report of what it threw.
fn report(cx: &mut JSContext, script: &CompiledScript) -> ErrorInfo {
    assert!(execute_script(cx, script, None).is_err(), "nothing thrown");
    rooted!(&in(cx) let mut value = UndefinedValue());
    error_info_from_exception_stack(cx, value.handle_mut()).expect("an exception is pending")
}

/// The number that `code` gives.
fn number(cx: &mut JSContext, code: &str) -> i32 {
    let script = compile_script(cx, code, "number.js", 1);
    rooted!(&in(cx) let mut rval = UndefinedValue());
    execute_script(cx, &script, Some(rval.handle_mut())).expect("the script runs");
    rval.get().to_int32()
}

#[test]
fn a_script_is_compiled_and_runs_only_when_it_is_asked_to() {
    in_a_realm(|cx| {
        number(cx, "globalThis.runs = 0");
        let script = compile_script(cx, "runs += 1", "a.js", 1);
        assert!(script.parse_error().is_none());
        assert_eq!(number(cx, "runs"), 0);
        boa_gc::force_collect();
        execute_script(cx, &script, None).expect("the script runs");
        execute_script(cx, &script, None).expect("the script runs again");
        assert_eq!(number(cx, "runs"), 2);
    });
}

#[test]
fn a_value_that_nobody_wants_is_not_converted() {
    in_a_realm(|cx| {
        let script = compile_script(cx, "Symbol('no JSVal')", "a.js", 1);
        execute_script(cx, &script, None).expect("the value is dropped");
        rooted!(&in(cx) let mut rval = UndefinedValue());
        execute_script(cx, &script, Some(rval.handle_mut())).expect("a symbol has a value");
        assert!(rval.get().is_symbol());
    });
}

#[test]
fn an_error_has_the_file_the_line_and_the_column_where_it_was_thrown() {
    in_a_realm(|cx| {
        let source = "var a = 1;\n\nfunction f() {\n    null.f;\n}\nf();";
        let script = compile_script(cx, source, "https://example.org/a.js", 1);
        let info = report(cx, &script);
        assert_eq!(
            (info.filename.as_str(), info.line, info.col),
            ("https://example.org/a.js", 4, 10),
            "{info:?}"
        );
        // The same for a value that is no error object.
        let script = compile_script(cx, "\nthrow 'text';", "b.js", 1);
        let info = report(cx, &script);
        assert_eq!((info.filename.as_str(), info.line), ("b.js", 2), "{info:?}");
        assert_eq!(info.message, "uncaught exception: text");
        // A string that looks like a line of the stack of calls is not taken for one.
        let script = compile_script(cx, "throw 'x\\n    at f (other.js:9:9)\\ny';", "c.js", 1);
        assert_eq!(report(cx, &script).filename, "c.js");
    });
}

#[test]
fn an_error_in_eval_is_placed_at_the_call_of_eval() {
    in_a_realm(|cx| {
        // The read of `null` has a place inside `eval`'s code, which is no place in a file.
        let script = compile_script(cx, "\n\neval('\\n\\n\\n\\nnull.f');", "a.js", 1);
        let info = report(cx, &script);
        assert_eq!((info.filename.as_str(), info.line), ("a.js", 3), "{info:?}");
    });
}

#[test]
fn a_script_without_a_file_name_still_has_the_line_of_an_error() {
    in_a_realm(|cx| {
        // The script of WebDriver and of the embedder has no file name.
        let script = compile_script(cx, "\nnull.f;", "", 1);
        let info = report(cx, &script);
        assert_eq!((info.filename.as_str(), info.line), ("", 2), "{info:?}");
    });
}

#[test]
fn the_first_line_moves_the_lines_of_errors() {
    in_a_realm(|cx| {
        let script = compile_script(cx, "1;\nnull.f;", "page.html", 10);
        assert_eq!(report(cx, &script).line, 11);
        // 0 counts as 1.
        let script = compile_script(cx, "null.f;", "page.html", 0);
        assert_eq!(report(cx, &script).line, 1);
        // A hashbang comment stays one.
        let script = compile_script(cx, "#!/bin/js\nnull.f;", "page.html", 5);
        assert_eq!(report(cx, &script).line, 6);
    });
}

#[test]
fn a_parse_error_is_kept_and_thrown_when_the_script_runs() {
    in_a_realm(|cx| {
        number(cx, "globalThis.ran = 0");
        let script = compile_script(cx, "ran = 1;\nvar = 1;", "page.html", 20);
        // SAFETY: a live context.
        assert!(!unsafe { JS_IsExceptionPending(cx) });
        let error = script.parse_error().expect("a parse error");
        assert_eq!(
            (error.filename.as_str(), error.line),
            ("page.html", 21),
            "{error:?}"
        );
        assert!(error.col > 0, "{error:?}");
        assert!(!error.message.contains(" at line "), "{error:?}");
        let message = error.message.clone();
        assert_eq!(report(cx, &script).message, message);
        assert_eq!(number(cx, "ran"), 0);
        // A text that ends too early is an error of its last line.
        let script = compile_script(cx, "f(\n\n", "page.html", 3);
        let error = script.parse_error().expect("a parse error");
        assert_eq!(error.line, 4, "{error:?}");
    });
}

#[test]
fn a_thrown_symbol_is_reported_and_does_not_stay_pending() {
    in_a_realm(|cx| {
        let script = compile_script(cx, "throw Symbol('thrown')", "a.js", 1);
        assert!(execute_script(cx, &script, None).is_err());
        rooted!(&in(cx) let mut value = UndefinedValue());
        let info = error_info_from_exception_stack(cx, value.handle_mut()).expect("a report");
        assert_eq!(info.message, "uncaught exception: Symbol(thrown)");
        assert!(value.get().is_symbol());
        // SAFETY: a live context.
        assert!(!unsafe { JS_IsExceptionPending(cx) });
    });
}

/// The read of a name alone has a place, so the `ReferenceError` of an undeclared one is reported
/// at the line that names it.
#[test]
fn an_undeclared_name_alone_has_its_place() {
    in_a_realm(|cx| {
        let script = compile_script(cx, "1;\nmissing();", "a.js", 1);
        let info = report(cx, &script);
        assert_eq!((info.filename.as_str(), info.line), ("a.js", 2), "{info:?}");
    });
}

/// Issue #726: the functions of a page's first script see the `let`, `const` and `class` names of the scripts
/// after it, from the moment those run, also when all of them are compiled first (as with `defer`).
#[test]
fn a_function_sees_the_let_of_a_later_script() {
    for compiled_first in [false, true] {
        in_a_realm(move |cx| {
            let texts = [
                "function kinds() { return (typeof a === 'number') + 2 * (typeof b === 'number') + 4 * (typeof C === 'function'); }\n\
                 function sum() { return a + b + new C().c; }\n\
                 function set() { a = 10; }",
                "let a = 1; const b = 2;",
                "class C { c = 3; }",
            ];
            let compile = |cx: &mut JSContext, text| compile_script(cx, text, "a.js", 1);
            let mut early = Vec::new();
            if compiled_first {
                early.extend(texts.map(|text| compile(cx, text)));
            }
            for (at, kinds) in [0, 3, 7].into_iter().enumerate() {
                if compiled_first {
                    execute_script(cx, &early[at], None).expect("the script runs");
                } else {
                    let script = compile(cx, texts[at]);
                    execute_script(cx, &script, None).expect("the script runs");
                }
                assert_eq!(number(cx, "kinds()"), kinds, "after script {at}");
                assert_eq!(
                    number(
                        cx,
                        "new Function('return kinds() + (typeof a === \"number\")')()"
                    ),
                    kinds + kinds % 2
                );
            }
            assert_eq!(number(cx, "sum()"), 6);
            assert_eq!(number(cx, "set(); sum()"), 15);
        });
    }
}
