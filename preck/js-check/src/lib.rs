// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! One test suite for both JavaScript engines.
//!
//! The tests in `tests/` are built twice from the same source, once with the feature
//! `spidermonkey` and once with `boa` (the default), and must pass under both. They use only
//! names of the crate `js` (package `preck-js`): the paths `mozjs` has and the stand-in on Boa
//! offers (decision record 0003, the plan in `docs/design/boa-swap.md`, section 3). Nothing in
//! this crate or in its tests names `mozjs` or `boa_engine`, or asks which engine it runs on.
//!
//! This file holds what every test needs: an engine, a runtime and a global object with its
//! realm entered, and a class of objects that count how many of them have been freed.

use std::ptr;

use js::context::JSContext;
use js::jsapi::OnNewGlobalHookOption;
use js::realm::AutoRealm;
use js::rooted;
use js::rust::wrappers2::JS_NewGlobalObject;
use js::rust::{JSEngine, RealmOptions, Runtime, SIMPLE_GLOBAL_CLASS};

/// Starts the engine and a runtime, makes a global object, enters its realm, and runs `test`
/// there. The engine can be started once per process, so each test file calls this once and has
/// one test in it.
pub fn run(test: impl FnOnce(&mut JSContext)) {
    let engine = JSEngine::init().expect("the engine starts once in a process");
    let mut runtime = Runtime::new(engine.handle());
    let context = runtime.cx();
    let options = RealmOptions::default();

    // SAFETY: the global object is rooted as soon as it is made, and the realm is entered
    // before anything is allocated in it.
    unsafe {
        rooted!(&in(context) let global = JS_NewGlobalObject(
            context,
            &SIMPLE_GLOBAL_CLASS,
            ptr::null_mut(),
            OnNewGlobalHookOption::FireOnNewGlobalHook,
            &*options,
        ));
        let mut realm = AutoRealm::new_from_handle(context, global.handle());
        test(&mut realm);
    }
}

/// Objects of a class that counts its finalizations, to see that a collection frees what is
/// not rooted and keeps what is.
pub mod counted {
    use std::ptr;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use js::context::JSContext;
    use js::jsapi::{GCContext, JSCLASS_FOREGROUND_FINALIZE, JSClass, JSClassOps, JSObject};
    use js::rust::wrappers2::JS_NewObject;

    static FINALIZED: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "C" fn finalize(_context: *mut GCContext, _object: *mut JSObject) {
        FINALIZED.fetch_add(1, Ordering::SeqCst);
    }

    static OPS: JSClassOps = JSClassOps {
        addProperty: None,
        delProperty: None,
        enumerate: None,
        newEnumerate: None,
        resolve: None,
        mayResolve: None,
        finalize: Some(finalize),
        call: None,
        construct: None,
        trace: None,
    };

    static CLASS: JSClass = JSClass {
        name: c"Counted".as_ptr(),
        flags: JSCLASS_FOREGROUND_FINALIZE,
        cOps: &OPS,
        spec: ptr::null(),
        ext: ptr::null(),
        oOps: ptr::null(),
    };

    /// How many objects of the class have been freed so far in this process.
    pub fn finalized() -> usize {
        FINALIZED.load(Ordering::SeqCst)
    }

    /// Makes an object of the class. The caller must root it before anything else can run.
    ///
    /// # Safety
    /// As for any function that returns an object that is not rooted yet.
    pub unsafe fn new_object(cx: &mut JSContext) -> *mut JSObject {
        // SAFETY: the class is a static, and the caller roots the result.
        unsafe { JS_NewObject(cx, &CLASS) }
    }
}

/// The rule for the bytes of a buffer source (issue 19), as the compiler holds it, on both engines.
///
/// A slice of the bytes of a buffer lives as long as the `&NoGC` that it was asked with, and a `&NoGC` is
/// borrowed from the context, so every call that takes `&mut JSContext` (and so can run script, which can
/// detach or resize the buffer) is refused while a slice is in use.
///
/// The slice is used and then the context is:
///
/// ```
/// use js::context::JSContext;
/// use js::rust::wrappers2::JS_NewPlainObject;
/// use js::typedarray::Uint8Array;
///
/// fn sum_then_run_script(cx: &mut JSContext, array: &Uint8Array) -> u32 {
///     let sum = array
///         .as_slice_safe(cx.no_gc())
///         .map_or(0, |bytes| bytes.iter().map(|byte| u32::from(*byte)).sum());
///     // SAFETY: a live context.
///     let _ = unsafe { JS_NewPlainObject(cx) };
///     sum
/// }
/// ```
///
/// The slice is used after the context was: the same text with the two lines in the other order does not
/// compile, because the slice still borrows the context:
///
/// ```compile_fail,E0502
/// use js::context::JSContext;
/// use js::rust::wrappers2::JS_NewPlainObject;
/// use js::typedarray::Uint8Array;
///
/// fn sum_after_script_could_run(cx: &mut JSContext, array: &Uint8Array) -> u32 {
///     let bytes = array.as_slice_safe(cx.no_gc());
///     // SAFETY: a live context.
///     let _ = unsafe { JS_NewPlainObject(cx) };
///     bytes.map_or(0, |bytes| bytes.iter().map(|byte| u32::from(*byte)).sum())
/// }
/// ```
///
/// Nor can a slice be kept past the `&NoGC` it came with:
///
/// ```compile_fail,E0515
/// use js::context::JSContext;
/// use js::typedarray::Uint8Array;
///
/// fn keep<'a>(cx: &mut JSContext, array: &Uint8Array) -> Option<&'a [u8]> {
///     array.as_slice_safe(cx.no_gc())
/// }
/// ```
pub mod borrow_rules {}
