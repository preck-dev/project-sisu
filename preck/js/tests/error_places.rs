// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Where an error was made, what `console.trace()` is told of the calls, and the rejections of a script with muted
//! errors (issue #629).
//!
//! Every test runs on a thread of its own with a runtime, so with the feature `gc-stress` every allocation
//! collects as well. Boa only.

#![cfg(all(feature = "boa", target_pointer_width = "64"))]

use std::cell::RefCell;
use std::ffi::CStr;
use std::ptr;
use std::sync::{Mutex, OnceLock, mpsc};

use js::context::JSContext;
use js::dom::testing;
use js::jsapi::{
    CallArgs, HandleValueArray, Heap, JS_GetFunctionObject, OnNewGlobalHookOption,
    PromiseRejectionHandlingState,
};
use js::jsval::{JSVal, UndefinedValue};
use js::realm::AutoRealm;
use js::rooted;
use js::rust::wrappers2::{
    Call, JS_ClearPendingException, JS_DefineProperty, JS_NewFunction, JS_NewGlobalObject,
    SetAnyPromiseIsHandled,
};
use js::rust::{
    HandleValue, JSEngine, JSEngineHandle, RealmOptions, Runtime, SIMPLE_GLOBAL_CLASS, StackEntry,
    capture_stack, compile_script, describe_scripted_caller, error_info_from_error_object,
    error_info_from_exception_stack, execute_script, mute_rejections_of, rejections,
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

/// What `probe()` saw: the calls, and the scripted caller.
type Seen = (Vec<StackEntry>, String, u32);

/// A function of the test, for script to call.
type Native = fn(&mut JSContext, CallArgs) -> bool;

thread_local! {
    static SEEN: RefCell<Option<Seen>> = const { RefCell::new(None) };
}

fn probe(cx: &mut JSContext, _args: js::jsapi::CallArgs) -> bool {
    let caller = describe_scripted_caller(cx).unwrap_or_default();
    let seen = (capture_stack(cx, 3), caller.filename, caller.line);
    SEEN.with_borrow_mut(|slot| *slot = Some(seen));
    true
}

/// Runs `test` in the realm of a new global that has the functions `probe` and `keep`.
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
            let natives: [(&CStr, Native); 3] =
                [(c"probe", probe), (c"keep", keep), (c"load", load)];
            for (name, native) in natives {
                // SAFETY: the name is a C string, and the function is rooted at once.
                rooted!(&in(realm) let function = unsafe {
                    JS_GetFunctionObject(JS_NewFunction(&mut realm, Some(native), 0, 0, name.as_ptr()))
                });
                rooted!(&in(realm) let mut value = UndefinedValue());
                value.set(js::jsval::ObjectValue(function.get()));
                // SAFETY: the handles hold live values.
                assert!(unsafe {
                    JS_DefineProperty(
                        &mut realm,
                        global.handle(),
                        name.as_ptr(),
                        value.handle(),
                        0,
                    )
                });
            }
            test(&mut realm);
        }
        drop(runtime);
    });
}

fn run(cx: &mut JSContext, code: &str, filename: &str) {
    let script = compile_script(cx, code, filename, 1);
    execute_script(cx, &script, None).expect("the script runs");
}

/// The file, the line and the column of the error object that `code` gives.
fn place_of_made(cx: &mut JSContext, code: &str) -> (String, u32, u32) {
    let script = compile_script(cx, code, "made.js", 1);
    rooted!(&in(cx) let mut rval = UndefinedValue());
    execute_script(cx, &script, Some(rval.handle_mut())).expect("the script runs");
    rooted!(&in(cx) let object = rval.to_object());
    let info = error_info_from_error_object(cx, object.handle()).expect("an error object");
    (info.filename, info.line, info.col)
}

#[test]
fn an_error_object_tells_where_it_was_made() {
    in_a_realm(|cx| {
        let (file, line, column) = place_of_made(
            cx,
            "1;\n\nfunction f() {\n  return new TypeError('x');\n}\nf();",
        );
        assert_eq!((file.as_str(), line, column), ("made.js", 4, 10));
        // One that the engine made and script caught.
        let (file, line, _) = place_of_made(
            cx,
            "let caught;\ntry {\n  null.f;\n} catch (e) {\n  caught = e;\n}\ncaught;",
        );
        assert_eq!((file.as_str(), line), ("made.js", 3));
    });
}

#[test]
fn the_stack_of_calls_has_the_names_and_the_places() {
    in_a_realm(|cx| {
        run(
            cx,
            "function inner() {\n  probe();\n}\nfunction outer() {\n  inner();\n}\nfunction top() {\n  outer();\n}\ntop();",
            "trace.js",
        );
        let (calls, _, _) = SEEN.take().expect("probe was called");
        let calls: Vec<_> = calls
            .iter()
            .map(|call| {
                (
                    call.function_name.as_str(),
                    call.filename.as_str(),
                    call.line,
                )
            })
            .collect();
        // At most three were asked for.
        assert_eq!(
            calls,
            [
                ("inner", "trace.js", 2),
                ("outer", "trace.js", 5),
                ("top", "trace.js", 8)
            ]
        );
        run(cx, "probe();", "trace.js");
        let (calls, _, _) = SEEN.take().expect("probe was called");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].function_name, "<anonymous>");
        assert!(calls[0].col > 0);
        // A script that was compiled without a file name (WebDriver, the embedder) is a call like any other.
        run(cx, "probe();", "");
        let (calls, _, _) = SEEN.take().expect("probe was called");
        assert_eq!(calls.len(), 1);
        assert_eq!((calls[0].filename.as_str(), calls[0].line), ("", 1));
    });
}

#[test]
fn the_code_of_eval_is_no_file() {
    in_a_realm(|cx| {
        run(cx, "\neval('\\n\\n\\nprobe()');", "page.js");
        let (calls, file, line) = SEEN.take().expect("probe was called");
        assert_eq!((file.as_str(), line), ("page.js", 2));
        assert!(
            calls.iter().all(|call| call.filename == "page.js"),
            "{calls:?}"
        );
    });
}

#[test]
fn a_script_with_muted_errors_tells_no_rejection() {
    in_a_realm(|cx| {
        rejections::track(cx);
        mute_rejections_of(cx, "https://other.example/muted.js");
        run(cx, "Promise.reject(1);", "https://other.example/muted.js");
        assert_eq!(rejections::take(cx).len(), 0);
        // Also through `eval`, which has no file of its own.
        run(
            cx,
            "eval('Promise.reject(2)');",
            "https://other.example/muted.js",
        );
        assert_eq!(rejections::take(cx).len(), 0);
        run(cx, "Promise.reject(3);", "https://example.org/own.js");
        assert_eq!(rejections::take(cx).len(), 1);
    });
}

/// `load()`: runs a text that does not parse and leaves the error pending, as `importScripts` does.
fn load(cx: &mut JSContext, _args: CallArgs) -> bool {
    let script = compile_script(cx, "1;\n  )", "bad.js", 1);
    execute_script(cx, &script, None).is_ok()
}

#[test]
fn a_syntax_error_of_a_loaded_script_names_that_script() {
    in_a_realm(|cx| {
        run(cx, "globalThis.nest = () => load();", "a.js");
        let script = compile_script(cx, "nest();", "outer.js", 1);
        assert!(execute_script(cx, &script, None).is_err());
        rooted!(&in(cx) let mut value = UndefinedValue());
        let info = error_info_from_exception_stack(cx, value.handle_mut())
            .expect("an exception is pending");
        assert_eq!((info.filename.as_str(), info.line), ("bad.js", 2));
        // The same of the error object, which is what a page's error handler is told of.
        rooted!(&in(cx) let object = value.to_object());
        let info = error_info_from_error_object(cx, object.handle()).expect("an error object");
        assert_eq!((info.filename.as_str(), info.line), ("bad.js", 2));
    });
}

/// Whether the error that `code` throws is reported as muted.
fn throws_muted(cx: &mut JSContext, code: &str, filename: &str) -> bool {
    let script = compile_script(cx, code, filename, 1);
    assert!(execute_script(cx, &script, None).is_err(), "{code}");
    rooted!(&in(cx) let mut value = UndefinedValue());
    error_info_from_exception_stack(cx, value.handle_mut())
        .expect("an exception is pending")
        .muted_errors
}

#[test]
fn an_exception_goes_by_the_file_that_threw_it() {
    in_a_realm(|cx| {
        let throws = "throw new Error('secret');";
        assert!(!throws_muted(cx, throws, MUTED));
        mute_rejections_of(cx, MUTED);
        assert!(throws_muted(cx, throws, MUTED));
        assert!(throws_muted(cx, "eval('null.secret');", MUTED));
        assert!(!throws_muted(cx, throws, OWN));
        // The page calls a function of the muted script, as a timer or a listener does.
        run(cx, "function secret() { null.secret; }", MUTED);
        assert!(throws_muted(cx, "secret();", OWN));
    });
}

/// Whether the error is reported as muted that `kept` throws when the host calls it for the script that set it.
fn timer_throws_muted(cx: &mut JSContext, kept: &Kept) -> bool {
    js::jobs::run_for(cx, &kept.initiator, |cx| {
        assert!(!call_and_keep_the_exception(cx, kept));
        rooted!(&in(cx) let mut value = UndefinedValue());
        error_info_from_exception_stack(cx, value.handle_mut())
            .expect("an exception is pending")
            .muted_errors
    })
}

#[test]
fn an_exception_of_code_from_a_string_goes_by_the_script_that_made_it() {
    in_a_realm(|cx| {
        mute_rejections_of(cx, MUTED);
        let made = |name: &str| {
            format!(
                "eval('globalThis.{name}Eval = function () {{ null.secret; }}'); \
                 globalThis.{name}New = new Function('null.secret'); \
                 globalThis.{name}Indirect = (0, eval)('(function () {{ null.secret; }})'); \
                 globalThis.{name}Throws = new Function('throw 1');"
            )
        };
        run(cx, &made("muted"), MUTED);
        run(cx, &made("own"), OWN);
        for kind in ["Eval", "New", "Indirect", "Throws"] {
            // Called by the other script, whose file must not decide.
            assert!(throws_muted(cx, &format!("muted{kind}();"), OWN), "{kind}");
            assert!(!throws_muted(cx, &format!("own{kind}();"), MUTED), "{kind}");
            // Called by the host, as a timer or a listener is: no file is on the stack at all.
            run(cx, &format!("keep(muted{kind}, 0);"), OWN);
            run(cx, &format!("keep(own{kind}, 0);"), OWN);
            let kept = KEPT.take();
            assert!(timer_throws_muted(cx, &kept[0]), "{kind}");
            assert!(!timer_throws_muted(cx, &kept[1]), "{kind}");
        }
        // A string that the host compiles belongs to the script that set the timer.
        run(cx, "keep(eval, 'null.secret');", MUTED);
        run(cx, "keep(eval, 'null.x');", OWN);
        let kept = KEPT.take();
        assert!(timer_throws_muted(cx, &kept[0]));
        assert!(!timer_throws_muted(cx, &kept[1]));
        // With no script named it may be a muted one's.
        let unnamed = Kept {
            initiator: Default::default(),
            function: Heap::boxed(kept[1].function.get()),
            text: Heap::boxed(kept[1].text.get()),
        };
        assert!(timer_throws_muted(cx, &unnamed));
        // The page still hears of its own.
        for code in [
            "eval('null.x');",
            "(0, eval)('null.x');",
            "new Function('null.x')();",
        ] {
            assert!(!throws_muted(cx, code, OWN), "{code}");
        }
    });
}

#[test]
fn an_exception_of_a_built_in_that_a_timer_calls_goes_by_the_script_that_set_it() {
    in_a_realm(|cx| {
        let timers = [
            "keep(eval, 'secret secret');",
            "keep(JSON.parse.bind(null, 'secret'), 0);",
        ];
        // No script is muted yet.
        for code in timers {
            run(cx, code, MUTED);
            let kept = KEPT.take();
            assert!(!timer_throws_muted(cx, &kept[0]), "{code}");
        }
        mute_rejections_of(cx, MUTED);
        for code in timers {
            run(cx, code, MUTED);
            run(cx, code, OWN);
            let kept = KEPT.take();
            assert!(timer_throws_muted(cx, &kept[0]), "{code}");
            assert!(!timer_throws_muted(cx, &kept[1]), "{code}");
        }
    });
}

#[test]
fn an_exception_of_code_that_belongs_to_no_script_may_be_a_muted_one_s() {
    in_a_realm(|cx| {
        run(
            cx,
            "keep(eval, 'globalThis.nobodys = () => { null.x; }');",
            OWN,
        );
        let kept = KEPT.take();
        // The host names no script, and there is no muted one yet to stand in.
        js::jobs::run_for(cx, &Default::default(), |cx| assert!(call(cx, &kept[0])));
        run(cx, "keep(nobodys, 0);", OWN);
        let kept = KEPT.take();
        assert!(!timer_throws_muted(cx, &kept[0]));
        mute_rejections_of(cx, MUTED);
        assert!(timer_throws_muted(cx, &kept[0]));
    });
}

#[test]
fn the_page_hears_of_its_own_eval_beside_a_muted_script() {
    in_a_realm(|cx| {
        rejections::track(cx);
        mute_rejections_of(cx, MUTED);
        run(cx, "eval('globalThis.muted = () => 0');", MUTED);
        for code in [
            "eval('Promise.reject(1)');",
            r#"eval("eval('Promise.reject(2)')");"#,
            "new Function('Promise.reject(3)')();",
            r#"eval("new Function('Promise.reject(4)')")();"#,
        ] {
            run(cx, code, OWN);
            assert_eq!(rejections::take(cx).len(), 1, "{code}");
        }
        // The same through several levels of the muted script.
        for code in [
            r#"eval("eval('Promise.reject(5)')");"#,
            r#"eval("new Function('eval(\"Promise.reject(6)\")')")();"#,
        ] {
            run(cx, code, MUTED);
            assert_eq!(rejections::take(cx).len(), 0, "{code}");
        }
        // No script is running when this `eval` makes its code, so it may be the muted script's.
        run(
            cx,
            // The `0` is what `eval` gives: a promise there would pass its reason on to the one of `then`.
            "Promise.resolve('Promise.reject(7); 0').then(eval);",
            MUTED,
        );
        assert!(js::jobs::run_jobs(cx));
        assert_eq!(rejections::take(cx).len(), 0);
    });
}

#[test]
fn code_that_a_muted_script_made_from_a_string_is_muted() {
    in_a_realm(|cx| {
        rejections::track(cx);
        // Before any script with muted errors, the page's own `eval` is told of.
        run(cx, "eval('Promise.reject(0)');", OWN);
        assert_eq!(rejections::take(cx).len(), 1);
        mute_rejections_of(cx, MUTED);
        run(
            cx,
            "eval('globalThis.viaEval = function () { Promise.reject(1); }'); \
             globalThis.viaNew = new Function('Promise.reject(2)');",
            MUTED,
        );
        assert_eq!(rejections::take(cx).len(), 0);
        // Called by the page's own script, whose file must not decide.
        for call in ["viaEval();", "viaNew();"] {
            run(cx, call, OWN);
            assert_eq!(rejections::take(cx).len(), 0, "{call}");
        }
        // With no file on the stack at all: the function is the job.
        run(
            cx,
            "Promise.resolve().then(new Function('Promise.reject(3)'));",
            MUTED,
        );
        assert!(js::jobs::run_jobs(cx));
        assert_eq!(rejections::take(cx).len(), 0);
    });
}

const MUTED: &str = "https://other.example/muted.js";
const OWN: &str = "https://example.org/own.js";

/// A callback and its text, as `setTimeout(f, 0, text)` hands them to the host, with the script that did.
struct Kept {
    initiator: js::jobs::Initiator,
    function: Box<Heap<JSVal>>,
    text: Box<Heap<JSVal>>,
}

thread_local! {
    static KEPT: RefCell<Vec<Kept>> = const { RefCell::new(Vec::new()) };
}

/// `keep(f, text)`: what a host does when a timer is set.
fn keep(cx: &mut JSContext, args: CallArgs) -> bool {
    let kept = Kept {
        initiator: js::jobs::initiator(cx),
        function: Heap::boxed(HandleValue::from_raw(args.get(0)).get()),
        text: Heap::boxed(HandleValue::from_raw(args.get(1)).get()),
    };
    KEPT.with_borrow_mut(|slot| slot.push(kept));
    true
}

/// Calls the function with its text, with no script running. Returns whether it returned.
fn call(cx: &mut JSContext, kept: &Kept) -> bool {
    let returned = call_and_keep_the_exception(cx, kept);
    if !returned {
        // SAFETY: the context is this thread's.
        unsafe { JS_ClearPendingException(cx) };
    }
    returned
}

/// The same; an exception stays pending.
fn call_and_keep_the_exception(cx: &mut JSContext, kept: &Kept) -> bool {
    rooted!(&in(cx) let this = UndefinedValue());
    rooted!(&in(cx) let function = kept.function.get());
    rooted!(&in(cx) let text = kept.text.get());
    rooted!(&in(cx) let mut rval = UndefinedValue());
    let args = HandleValueArray {
        length_: 1,
        elements_: &*text,
    };
    // SAFETY: the handles and the one value of `args` are rooted.
    unsafe {
        Call(
            cx,
            this.handle(),
            function.handle(),
            &args,
            rval.handle_mut(),
        )
    }
}

/// What the hook tells of when `code` of the page runs.
fn told(cx: &mut JSContext, code: &str) -> usize {
    run(cx, code, OWN);
    rejections::take(cx).len()
}

#[test]
fn a_function_made_in_a_job_of_a_muted_script_stays_muted() {
    in_a_realm(|cx| {
        rejections::track(cx);
        mute_rejections_of(cx, MUTED);
        run(
            cx,
            r#"
            Promise.resolve('globalThis.f = () => { Promise.reject(1); }; 0').then(eval);
            Promise.resolve('globalThis.g = () => { eval("Promise.reject(2)"); }; 0').then(eval);
            Promise.resolve('globalThis.o = { get x() { Promise.reject(3); } }; 0').then(eval);
            Promise.resolve('Promise.reject(4)').then(Function).then(h => { globalThis.h = h; });
            "#,
            MUTED,
        );
        assert!(js::jobs::run_jobs(cx));
        for code in ["f();", "g();", "o.x;", "h();"] {
            assert_eq!(told(cx, code), 0, "{code}");
        }
        // The same of the page's own script is told.
        run(
            cx,
            "Promise.resolve('globalThis.own = () => { Promise.reject(5); }; 0').then(eval);",
            OWN,
        );
        assert!(js::jobs::run_jobs(cx));
        assert_eq!(told(cx, "own();"), 1);
    });
}

#[test]
fn a_string_of_a_timer_belongs_to_the_script_that_set_it() {
    in_a_realm(|cx| {
        rejections::track(cx);
        let set = |cx: &mut JSContext, name: &str, script: &str| {
            run(
                cx,
                &format!("keep(eval, 'globalThis.{name} = () => {{ Promise.reject(1); }}');"),
                script,
            );
        };
        // The page's timers are set before and after the muted script is compiled, the muted ones between.
        set(cx, "before", OWN);
        mute_rejections_of(cx, MUTED);
        set(cx, "muted", MUTED);
        run(cx, "keep(eval, 'throw 1');", MUTED);
        set(cx, "after", OWN);
        run(cx, "keep(eval, 'throw 2');", OWN);
        set(cx, "mutedAfter", MUTED);
        let timers = KEPT.take();
        // An interval is called again and again.
        for _ in 0..2 {
            for timer in &timers {
                js::jobs::run_for(cx, &timer.initiator, |cx| call(cx, timer));
            }
            for (code, expected) in [
                ("before();", 1),
                ("muted();", 0),
                ("after();", 1),
                ("mutedAfter();", 0),
            ] {
                assert_eq!(told(cx, code), expected, "{code}");
            }
        }
    });
}

#[test]
fn the_name_of_a_timer_s_script_lasts_as_long_as_its_call() {
    in_a_realm(|cx| {
        rejections::track(cx);
        run(
            cx,
            "keep(eval, 'globalThis.made = () => { Promise.reject(1); }');",
            OWN,
        );
        run(cx, "keep(eval, 'throw 1');", OWN);
        mute_rejections_of(cx, MUTED);
        let timers = KEPT.take();
        let page = &timers[0];
        // Inside a call for the page's script: a checkpoint names no script.
        js::jobs::run_for(cx, &page.initiator, |cx| {
            js::jobs::run_for(cx, &Default::default(), |cx| assert!(call(cx, page)));
        });
        assert_eq!(told(cx, "made();"), 0);
        // The name is back after the inner call, also when a script is muted during the outer one.
        js::jobs::run_for(cx, &page.initiator, |cx| {
            js::jobs::run_for(cx, &Default::default(), |_| {});
            mute_rejections_of(cx, "https://other.example/second.js");
            assert!(call(cx, page));
        });
        assert_eq!(told(cx, "made();"), 1);
        // After the call, also one that throws, a string of the host is a muted script's again.
        js::jobs::run_for(cx, &timers[1].initiator, |cx| {
            assert!(!call(cx, &timers[1]));
        });
        assert!(call(cx, page));
        assert_eq!(told(cx, "made();"), 0);
    });
}

thread_local! {
    static TOLD: RefCell<Vec<(bool, u32)>> = const { RefCell::new(Vec::new()) };
}

/// Notes whether each promise is unhandled, and the line that script is at.
fn note_told(cx: &mut JSContext) {
    let line = describe_scripted_caller(cx).map_or(0, |caller| caller.line);
    for (_, state, _) in rejections::take(cx) {
        let unhandled = state == PromiseRejectionHandlingState::Unhandled;
        TOLD.with_borrow_mut(|told| told.push((unhandled, line)));
    }
}

#[test]
fn the_host_is_told_of_a_rejection_at_once() {
    in_a_realm(|cx| {
        rejections::track(cx);
        rejections::tell(cx, note_told);
        run(
            cx,
            "var p = Promise.reject(1);\n\np.catch(() => {});\n",
            "page.js",
        );
        assert_eq!(TOLD.take(), [(true, 1), (false, 3)]);
        // Handled by the host, with no script running.
        let script = compile_script(cx, "Promise.reject(2)", "page.js", 1);
        rooted!(&in(cx) let mut rval = UndefinedValue());
        execute_script(cx, &script, Some(rval.handle_mut())).expect("the script runs");
        rooted!(&in(cx) let promise = rval.to_object());
        TOLD.take();
        // SAFETY: the handle holds a live promise.
        assert!(unsafe { SetAnyPromiseIsHandled(cx, promise.handle()) });
        assert_eq!(TOLD.take(), [(false, 0)]);
    });
}
