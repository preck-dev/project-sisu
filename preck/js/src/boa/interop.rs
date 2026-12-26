// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `js::interop`: the way from an object of Boa to a `*mut JSObject`, for code that is written
//! for Boa only.
//!
//! This is not a path of `mozjs`: code that has to compile against both engines must not use it.
//! It exists because Boa 0.22 has no public way to turn a `JsObject` into a pointer (decision
//! record 0003 names the topic `raw-handles`), while a test of the memory model has to put an
//! object with its own data, one that holds a handle back to the object that holds it, behind a
//! `Heap`. Milestone 2's wrappers (`js::dom`) will use the same step inside this crate.

use std::ptr::NonNull;

use boa_engine::object::JsObject;
use boa_engine::{Context, JsValue};

use super::context::JSContext;
use super::jsapi::JSObject;
use super::jsval::JSVal;
use super::object::{object_from_raw, object_to_raw};
use super::value::{from_jsval, to_jsval};

/// The pointer for `object`.
///
/// As for every function of SpiderMonkey that returns an object that is not rooted yet, the
/// pointer keeps nothing alive: the caller roots it (a `rooted!` slot, a `Heap`) before anything
/// can collect, and keeps `object` until then. Asking twice for one object gives one pointer,
/// for as long as the object lives: the pointer is the object's own address.
pub fn object_to_pointer(_cx: &mut JSContext, object: &JsObject) -> *mut JSObject {
    object_to_raw(object)
}

/// The same as [`object_to_pointer`], for a native function of Boa, which has Boa's own
/// context and no `JSContext` (the one behind it is borrowed by the call that is running the
/// script).
///
/// Script that registers a function with a DOM object (`addEventListener`) reaches the object's
/// `Heap` through a native function, so this is the step that the native function takes.
pub fn object_to_pointer_in(_context: &mut Context, object: &JsObject) -> *mut JSObject {
    object_to_raw(object)
}

/// The object of the engine that `pointer` points at.
///
/// # Safety
/// `pointer` must point at a live object (`object_to_pointer`, a function of `wrappers2` that
/// returns an object, or a wrapper of `js::dom`), and something must keep the object alive (a
/// root, a `Heap`) until this call returns.
pub unsafe fn pointer_to_object(pointer: NonNull<JSObject>) -> JsObject {
    // SAFETY: as for the caller.
    unsafe { object_from_raw(pointer) }
}

/// Boa's own context, behind a `JSContext`.
///
/// For code that runs a script or makes an object of the engine itself, as the tests of
/// `js::dom` do. It borrows the `JSContext`, so nothing else can use it meanwhile.
pub fn context(cx: &mut JSContext) -> &mut Context {
    &mut cx.state().ctx
}

/// The `JSVal` of a value. It keeps nothing alive: the caller keeps `value`.
pub fn value_to_jsval(cx: &mut JSContext, value: &JsValue) -> JSVal {
    to_jsval(cx, value).expect("every value has a `JSVal`")
}

/// The value of a `JSVal`.
///
/// # Safety
/// What `value` points at must be alive.
pub unsafe fn jsval_to_value(value: JSVal) -> JsValue {
    // SAFETY: as for the caller.
    unsafe { from_jsval(value) }
}
