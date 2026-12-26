// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `js::rust::evaluate_script` on Boa (issue 7 of `docs/design/boa-swap/milestone-3.md`, row 16 of
//! `docs/design/boa-swap/stand-in-slice-1.md`): the function that `script_bindings`' test harness runs script
//! with, written in SpiderMonkey's own names so that one harness runs under both engines. The first test is the
//! test of `mozjs`'s own `evaluate`, with the same text.
//!
//! Every test runs on a thread of its own with a runtime, through `js::dom::testing::on_a_thread_of_its_own`, so
//! with the feature `gc-stress` every allocation collects as well. Boa only.

#![cfg(all(feature = "boa", target_pointer_width = "64"))]

use std::ffi::CString;
use std::ptr;
use std::sync::{Mutex, OnceLock, mpsc};

use js::context::JSContext;
use js::dom::testing;
use js::jsapi::{GetNonCCWObjectGlobal, OnNewGlobalHookOption};
use js::jsval::{JSVal, UndefinedValue};
use js::realm::AutoRealm;
use js::rooted;
use js::rust::wrappers2::{JS_ClearPendingException, JS_IsExceptionPending, JS_NewGlobalObject};
use js::rust::{
    CompileOptionsWrapper, HandleObject, JSEngine, JSEngineHandle, RealmOptions, Runtime,
    SIMPLE_GLOBAL_CLASS, evaluate_script,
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

fn with_runtime(test: impl FnOnce(&mut JSContext) + Send + 'static) {
    testing::on_a_thread_of_its_own(move || {
        let mut runtime = Runtime::new(engine_handle());
        test(runtime.cx());
        drop(runtime);
    });
}

/// Runs `code` in `global` and gives what it returned (a number or a boolean: the value is not rooted when
/// this returns), or `Err(())` if it threw.
fn run(cx: &mut JSContext, global: HandleObject, code: &str) -> Result<JSVal, ()> {
    rooted!(&in(cx) let mut rval = UndefinedValue());
    let options = CompileOptionsWrapper::new(cx, CString::new("test").expect("no nul"), 1);
    evaluate_script(cx, global, code, rval.handle_mut(), options)?;
    Ok(rval.get())
}

#[test]
fn a_script_gives_the_value_of_its_last_statement() {
    with_runtime(|cx| {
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
        let value = run(cx, global.handle(), "1 + 1").expect("the script runs");
        assert_eq!(value.to_int32(), 2);
        let value = run(cx, global.handle(), "var a = 3; a * a === 9").expect("the script runs");
        assert!(value.to_boolean());
        let value = run(cx, global.handle(), "typeof globalThis").expect("the script runs");
        assert!(value.is_string());
    });
}

#[test]
fn a_script_runs_in_the_realm_of_the_global_that_it_is_given() {
    with_runtime(|cx| {
        let options = RealmOptions::default();
        // SAFETY: each global is rooted at once.
        rooted!(&in(cx) let first = unsafe {
            JS_NewGlobalObject(
                cx,
                &SIMPLE_GLOBAL_CLASS,
                ptr::null_mut(),
                OnNewGlobalHookOption::FireOnNewGlobalHook,
                &*options,
            )
        });
        // SAFETY: as above.
        rooted!(&in(cx) let second = unsafe {
            JS_NewGlobalObject(
                cx,
                &SIMPLE_GLOBAL_CLASS,
                ptr::null_mut(),
                OnNewGlobalHookOption::FireOnNewGlobalHook,
                &*options,
            )
        });
        run(cx, first.handle(), "var only_in_the_first = 7;").expect("the script runs");
        let seen_in_first = run(cx, first.handle(), "only_in_the_first === 7").expect("runs");
        let seen_in_second = run(
            cx,
            second.handle(),
            "typeof only_in_the_first === 'undefined'",
        )
        .expect("runs");
        assert!(seen_in_first.to_boolean());
        assert!(
            seen_in_second.to_boolean(),
            "the second global has the variable of the first"
        );
        // The realm that was current before is current again after: a script in the first still runs.
        let again = run(cx, first.handle(), "only_in_the_first + 1").expect("the script runs");
        assert_eq!(again.to_int32(), 8);
    });
}

/// The realm of a function is the one that made it, also when it is asked from another realm
/// (the fork's topic `function-realm`). A revoked proxy and an object that is no function are
/// found by their chain of prototypes; one with no prototype is taken for the current realm's.
#[test]
fn the_realm_of_an_object_is_the_one_that_made_it() {
    with_runtime(|cx| {
        let options = RealmOptions::default();
        // SAFETY: each global is rooted at once.
        rooted!(&in(cx) let first = unsafe {
            JS_NewGlobalObject(
                cx,
                &SIMPLE_GLOBAL_CLASS,
                ptr::null_mut(),
                OnNewGlobalHookOption::FireOnNewGlobalHook,
                &*options,
            )
        });
        // SAFETY: as above.
        rooted!(&in(cx) let second = unsafe {
            JS_NewGlobalObject(
                cx,
                &SIMPLE_GLOBAL_CLASS,
                ptr::null_mut(),
                OnNewGlobalHookOption::FireOnNewGlobalHook,
                &*options,
            )
        });
        for (code, is_of_the_second) in [
            ("(function () {})", true),
            ("(function () {}).bind(null)", true),
            ("new Proxy(function () {}, {})", true),
            (
                "const r = Proxy.revocable(function () {}, {}); r.revoke(); r.proxy",
                true,
            ),
            (
                "const s = Proxy.revocable({}, {}); s.revoke(); s.proxy",
                true,
            ),
            ("({})", true),
            // Two prototypes away from the `Object.prototype` of its realm.
            ("Object.create(Object.create({}))", true),
            ("Object.create(null)", false),
        ] {
            rooted!(&in(cx) let mut made = UndefinedValue());
            let options = CompileOptionsWrapper::new(cx, CString::new("test").expect("no nul"), 1);
            evaluate_script(cx, second.handle(), code, made.handle_mut(), options)
                .expect("the script runs");
            rooted!(&in(cx) let object = made.to_object());
            // Asked from the first realm.
            let _realm = AutoRealm::new_from_handle(cx, first.handle());
            // SAFETY: the object is rooted, and the context is not in use.
            let global = unsafe { GetNonCCWObjectGlobal(object.get()) };
            let expected = if is_of_the_second {
                second.get()
            } else {
                first.get()
            };
            assert_eq!(global, expected, "{code}");
        }
    });
}

#[test]
fn a_script_that_throws_leaves_the_error_pending_and_the_runtime_usable() {
    with_runtime(|cx| {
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
        assert!(run(cx, global.handle(), "throw new TypeError('no')").is_err());
        // SAFETY: nothing is used after the call that needs more than a live context.
        assert!(unsafe { JS_IsExceptionPending(cx) });
        // SAFETY: as above.
        unsafe { JS_ClearPendingException(cx) };
        assert!(!unsafe { JS_IsExceptionPending(cx) });
        // A syntax error is one too.
        assert!(run(cx, global.handle(), "let = = ;").is_err());
        // SAFETY: as above.
        unsafe { JS_ClearPendingException(cx) };
        let value = run(cx, global.handle(), "40 + 2").expect("the script runs after the errors");
        assert_eq!(value.to_int32(), 42);
    });
}

/// Data nested as deeply as a page likes gives an error that script can catch, and the process goes on
/// (issue #517; without the fork's topic `stack-depth` this thread's stack overflows). The depth is past
/// the levels that Boa's guard lets run inside each other (10,000 for built-ins, such as this one), so
/// no build gets to the end.
#[cfg_attr(
    feature = "gc-stress",
    ignore = "a collection at every allocation of 100,000 objects takes too long"
)]
#[test]
fn deeply_nested_data_gives_an_error_and_the_process_goes_on() {
    with_runtime(|cx| {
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
        run(
            cx,
            global.handle(),
            "var deep = '['.repeat(100000) + ']'.repeat(100000);
             function thrown(f) { try { f(); return 'nothing'; } catch (e) { return e.name; } }",
        )
        .expect("the script runs");
        for check in [
            // `JSON.parse` alone keeps its nesting in a list, so it reads the text to the end.
            "Array.isArray(JSON.parse(deep))",
            "thrown(() => JSON.stringify(JSON.parse(deep))) === 'RangeError'",
            "thrown(() => String(JSON.parse(deep))) === 'RangeError'",
            // With a reviver the text is checked first, and that check stops at 128 levels.
            "thrown(() => JSON.parse(deep, (key, value) => value)) === 'SyntaxError'",
            // The realm is as usable as before.
            "JSON.stringify(JSON.parse('[[1]]')) === '[[1]]'",
        ] {
            let value = run(cx, global.handle(), check).expect("the script runs");
            assert!(value.to_boolean(), "{check}");
        }
    });
}
