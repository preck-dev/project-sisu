// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The names of `mozjs` that promises in the generated glue and in its tests use (issue 18 of
//! `docs/design/boa-swap/milestone-3.md`), on both engines:
//!
//! | name | `mozjs` path |
//! | --- | --- |
//! | `CallOriginalPromiseResolve` | `mozjs::rust::wrappers2::CallOriginalPromiseResolve` |
//! | `CallOriginalPromiseReject` | `mozjs::rust::wrappers2::CallOriginalPromiseReject` |
//! | `NewPromiseObject` | `mozjs::rust::wrappers2::NewPromiseObject` |
//! | `ResolvePromise` | `mozjs::rust::wrappers2::ResolvePromise` |
//! | `RejectPromise` | `mozjs::rust::wrappers2::RejectPromise` |
//! | `GetPromiseState` | `mozjs::rust::wrappers2::GetPromiseState` |
//! | `PromiseState` | `mozjs::jsapi::PromiseState` |
//!
//! No job is queued here (see below); the generator tests of `script_bindings` run the jobs of promises on Boa,
//! through `js::jobs`.

use std::ffi::CString;
use std::ptr;

use js::context::JSContext;
use js::conversions::ToJSValConvertible;
use js::jsapi::{JSObject, PromiseState};
use js::jsval::{Int32Value, ObjectValue, UndefinedValue};
use js::realm::CurrentRealm;
use js::rooted;
use js::rust::wrappers2::{
    CallOriginalPromiseReject, CallOriginalPromiseResolve, GetPromiseState,
    JS_ClearPendingException, JS_IsExceptionPending, NewPromiseObject, RejectPromise,
    ResolvePromise,
};
use js::rust::{CompileOptionsWrapper, HandleObject, evaluate_script};

/// The state of the promise in `promise`.
fn state(promise: HandleObject) -> PromiseState {
    // SAFETY: the handle holds a live promise.
    unsafe { GetPromiseState(promise) }
}

/// The object that `code` evaluates to, in the current realm's global.
fn evaluate_object(cx: &mut JSContext, global: HandleObject, code: &str) -> *mut JSObject {
    rooted!(&in(cx) let mut value = UndefinedValue());
    let options = CompileOptionsWrapper::new(cx, CString::new("promise_names").unwrap(), 1);
    assert!(evaluate_script(cx, global, code, value.handle_mut(), options).is_ok());
    assert!(value.get().is_object(), "{code} is an object");
    value.get().to_object()
}

fn promises(cx: &mut JSContext) {
    // SAFETY: a live context, and rooted values, throughout.
    unsafe {
        // A promise without an executor is pending until it is resolved or rejected.
        rooted!(&in(cx) let no_executor = ptr::null_mut::<JSObject>());
        rooted!(&in(cx) let resolved = NewPromiseObject(cx, no_executor.handle()));
        assert!(!resolved.get().is_null());
        assert_eq!(state(resolved.handle()), PromiseState::Pending);
        rooted!(&in(cx) let five = Int32Value(5));
        assert!(ResolvePromise(cx, resolved.handle(), five.handle()));
        assert_eq!(state(resolved.handle()), PromiseState::Fulfilled);

        rooted!(&in(cx) let rejected = NewPromiseObject(cx, no_executor.handle()));
        rooted!(&in(cx) let mut reason = UndefinedValue());
        "no".to_jsval(cx, reason.handle_mut());
        assert!(RejectPromise(cx, rejected.handle(), reason.handle()));
        assert_eq!(state(rejected.handle()), PromiseState::Rejected);

        // Resolved with another promise or a thenable, a promise follows it, which queues a job. The runtime of
        // `mozjs` has no job queue until the embedder gives it one (`script` does), and a job queued without one
        // crashes SpiderMonkey, so no job is queued here; the generator tests follow thenables on Boa.

        // A promise that a script made is settled as well, however the script made it, and only once: what the
        // script or the host calls afterwards does nothing. The promise of a `then` is not in the list, because
        // SpiderMonkey asks the missing job queue for the host's data in `then` already.
        let current_global = CurrentRealm::assert(cx).global().get();
        rooted!(&in(cx) let global = current_global);
        for maker in [
            "new Promise(() => {})",
            "Promise.race([])",
            "new (class extends Promise {})(() => {})",
            "(globalThis.made = Promise.withResolvers()).promise",
        ] {
            rooted!(&in(cx) let promise = evaluate_object(cx, global.handle(), maker));
            assert_eq!(state(promise.handle()), PromiseState::Pending, "{maker}");
            assert!(
                ResolvePromise(cx, promise.handle(), five.handle()),
                "{maker}"
            );
            assert_eq!(state(promise.handle()), PromiseState::Fulfilled, "{maker}");
            assert!(
                RejectPromise(cx, promise.handle(), reason.handle()),
                "{maker}"
            );
            assert_eq!(state(promise.handle()), PromiseState::Fulfilled, "{maker}");

            rooted!(&in(cx) let promise = evaluate_object(cx, global.handle(), maker));
            assert!(
                RejectPromise(cx, promise.handle(), reason.handle()),
                "{maker}"
            );
            assert_eq!(state(promise.handle()), PromiseState::Rejected, "{maker}");
            assert!(
                ResolvePromise(cx, promise.handle(), five.handle()),
                "{maker}"
            );
            assert_eq!(state(promise.handle()), PromiseState::Rejected, "{maker}");
        }
        // `made` is of the last promise, which the host rejected.
        rooted!(&in(cx) let promise = evaluate_object(cx, global.handle(), "made.resolve(1), made.promise"));
        assert_eq!(state(promise.handle()), PromiseState::Rejected);

        // An executor is called at once with the resolving functions; one that throws rejects.
        rooted!(&in(cx) let resolving = evaluate_object(cx, global.handle(), "(function (resolve) { resolve(2); })"));
        rooted!(&in(cx) let made = NewPromiseObject(cx, resolving.handle()));
        assert_eq!(state(made.handle()), PromiseState::Fulfilled);
        rooted!(&in(cx) let throwing = evaluate_object(cx, global.handle(), "(function () { throw new Error('no'); })"));
        rooted!(&in(cx) let made = NewPromiseObject(cx, throwing.handle()));
        assert!(!made.get().is_null());
        assert!(!JS_IsExceptionPending(cx));
        assert_eq!(state(made.handle()), PromiseState::Rejected);

        // `Promise.resolve`: a promise is itself, any other value a new promise that it fulfils.
        rooted!(&in(cx) let resolved_value = ObjectValue(resolved.get()));
        assert_eq!(
            CallOriginalPromiseResolve(cx, resolved_value.handle()),
            resolved.get()
        );
        rooted!(&in(cx) let rejected_value = ObjectValue(rejected.get()));
        assert_eq!(
            CallOriginalPromiseResolve(cx, rejected_value.handle()),
            rejected.get()
        );
        rooted!(&in(cx) let of_five = CallOriginalPromiseResolve(cx, five.handle()));
        assert!(!of_five.get().is_null());
        assert_ne!(of_five.get(), resolved.get());
        assert_eq!(state(of_five.handle()), PromiseState::Fulfilled);

        // `Promise.reject`: a new promise rejected with the value, even if the value is a promise.
        rooted!(&in(cx) let of_reason = CallOriginalPromiseReject(cx, reason.handle()));
        assert!(!of_reason.get().is_null());
        assert_eq!(state(of_reason.handle()), PromiseState::Rejected);
        rooted!(&in(cx) let of_promise = CallOriginalPromiseReject(cx, resolved_value.handle()));
        assert_ne!(of_promise.get(), resolved.get());
        assert_eq!(state(of_promise.handle()), PromiseState::Rejected);

        assert!(!JS_IsExceptionPending(cx));
        JS_ClearPendingException(cx);
    }
}

#[test]
fn promises_by_the_names_of_mozjs() {
    preck_js_check::run(promises);
}
