// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! No finalizer of the browser may bring a dead object back (issue 1992): what the finalizer of
//! a DOM object frees is not in the collector's heap, so an object that came back would point at
//! freed memory. The collector counts such collections (`boa_gc::control::brought_back`), and a
//! debug build fails where it finds the count above zero. These tests give it a finalizer that
//! does bring something back, and see each of those places fail.
//!
//! Boa only, and only where debug assertions are on.

#![cfg(all(feature = "boa", target_pointer_width = "64", debug_assertions))]

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};

use boa_gc::{Finalize, Gc, Trace};
use js::dom::testing;
use js::jsapi::GCReason;
use js::rust::wrappers2::JS_GC;
use js::rust::{JSEngine, Runtime};

/// A value whose finalizer keeps what the value holds.
#[derive(Trace)]
struct Phoenix {
    child: Gc<u32>,
}

impl Finalize for Phoenix {
    fn finalize(&self) {
        // A handle that is never given back: its target is alive from here on.
        std::mem::forget(self.child.clone());
    }
}

/// Leaves a `Phoenix` for the next collection.
fn leave_a_phoenix() {
    drop(Gc::new(Phoenix { child: Gc::new(7) }));
}

#[track_caller]
fn assert_says_brought_back(panic: &(dyn Any + Send)) {
    let message = panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| panic.downcast_ref::<&str>().copied())
        .unwrap_or_default();
    assert!(message.contains("brought a dead object back"), "{message}");
}

/// The end of a script thread, as the tests of the DOM end theirs.
#[test]
fn shutting_down_a_thread_fails_if_something_came_back() {
    let panic = catch_unwind(|| {
        testing::on_a_thread_of_its_own(leave_a_phoenix);
    })
    .expect_err("the finalizer brought its child back");
    assert_says_brought_back(&*panic);
}

/// The two places of the browser: a collection that it asks for, and the end of the runtime of
/// a script thread. One test, because a process starts the engine once.
#[test]
fn a_collection_and_the_end_of_the_runtime_fail_if_something_came_back() {
    let engine = JSEngine::init().expect("the engine starts once in a process");
    let mut runtime = Runtime::new(engine.handle());
    leave_a_phoenix();

    let panic = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: nothing of the engine is held across the call.
        unsafe { JS_GC(runtime.cx(), GCReason::API) };
    }))
    .expect_err("JS_GC ran the finalizer");
    assert_says_brought_back(&*panic);

    let panic = catch_unwind(AssertUnwindSafe(|| drop(runtime)))
        .expect_err("the count stays above zero for the thread");
    assert_says_brought_back(&*panic);
}
