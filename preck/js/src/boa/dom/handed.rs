// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A check of debug builds: what the host hands to script is of the world that is given it (issue 2752, step A4 of
//! `docs/design/extensions.md`).
//!
//! It is asked at the three places where a value goes from the host to script: the value of a generated native
//! function ([`value_for_script`]), what such a function throws (`native_call`), and `this` and the arguments of a
//! callback (`Call`). It sees two kinds of object: a wrapper, which carries the number of its world, and a function,
//! which carries its realm. **A plain object, an array, a promise or an error carries neither and is not seen**, nor is
//! what such an object holds. So the check finds mistakes and is no wall.
//!
//! Every window and every worker counts as the page's world: only an isolated world has a number of its own, and
//! nothing but the tests makes one yet. In a release build nothing is asked.

use std::cell::Cell;

use boa_engine::realm::Realm;
use boa_engine::{Context, JsValue};

use super::reflector::PAGE_WORLD;
use super::world::{ContextAccess, WorldData};
use super::wrap::wrapper_world;
use crate::boa::context::JSContext;
use crate::boa::gc::HandleValue;
use crate::boa::value::from_jsval;

thread_local! {
    /// Whether [`leave_calls_unchecked`] was called on this thread.
    static CALLS_UNCHECKED: Cell<bool> = const { Cell::new(false) };
}

/// Leaves `this` and the arguments of callbacks unchecked on this thread from now on. For the tests of what a listener
/// in an isolated world does: it is given the page's wrapper of its event and of its target until step B3 (row 7).
/// Nothing else may call it, and B3 takes it away.
#[doc(hidden)]
pub fn leave_calls_unchecked() {
    CALLS_UNCHECKED.set(true);
}

/// The value of Boa for what a generated native function returns to the script of the current realm.
///
/// # Panics
/// In a debug build, if it is a wrapper or a function of another world.
#[must_use]
pub fn value_for_script(cx: &mut JSContext, value: HandleValue<'_>) -> JsValue {
    // SAFETY: a handle holds a live value.
    let value = unsafe { from_jsval(value.get()) };
    check_in_current_world(cx, &value, "the value of a native function");
    value
}

/// Panics in a debug build if `value`, which is `what`, is a wrapper or a function of a world that is not the current
/// one.
#[track_caller]
pub(super) fn check_in_current_world(cx: &mut JSContext, value: &JsValue, what: &str) {
    if cfg!(debug_assertions) && value.is_object() {
        let context = cx.boa_context();
        let world = world_of_realm(context.realm());
        check(context, world, value, what);
    }
}

/// Panics in a debug build if `this` or one of `arguments` is a wrapper or a function of a world that is not the one of
/// `function`, which the host is about to call. The current realm is not asked: a function runs in its own.
#[track_caller]
pub(crate) fn check_call(
    context: &mut Context,
    function: &JsValue,
    this: &JsValue,
    arguments: &[JsValue],
) {
    if !cfg!(debug_assertions) || CALLS_UNCHECKED.get() {
        return;
    }
    let Some(world) = world_of(context, function) else {
        return;
    };
    check(context, world, this, "`this` of a callback");
    for argument in arguments {
        check(context, world, argument, "an argument of a callback");
    }
}

#[track_caller]
fn check(context: &mut Context, world: u32, value: &JsValue, what: &str) {
    if let Some(other) = world_of(context, value) {
        assert!(
            other == world,
            "{what} is of world {other} and is handed to world {world}"
        );
    }
}

/// The world of a wrapper or a function. `None` for every other value, and for a revoked proxy of a function, which has
/// no realm.
fn world_of(context: &mut Context, value: &JsValue) -> Option<u32> {
    let object = value.as_object()?;
    if let Some(world) = wrapper_world(&object) {
        return Some(world);
    }
    if !object.is_callable() {
        return None;
    }
    let realm = object.get_function_realm(context).ok()?;
    Some(world_of_realm(&realm))
}

/// The number of the world that `realm` is. One that is no world counts as the page's.
fn world_of_realm(realm: &Realm) -> u32 {
    realm
        .host_defined()
        .get::<WorldData>()
        .map_or(PAGE_WORLD, |world| world.number)
}
