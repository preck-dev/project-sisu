// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Calling a callback: the functions of SpiderMonkey's interface that `script_bindings/callback.rs` and the
//! callbacks that the generator writes stand on (milestone 3, issue 17 of `docs/design/boa-swap/milestone-3.md`).
//!
//! | name | `mozjs` path | here |
//! | --- | --- | --- |
//! | `IsCallable` | `jsapi` | `JsObject::is_callable` |
//! | `Call` | `rust::wrappers2` | `JsObject::call` with the values of the handles; a throw is the pending exception |
//! | `HandleValueArray` | `jsapi` | the same two fields, `length_` and `elements_` |
//! | `EnterRealm`, `LeaveRealm` | `rust::wrappers2` | `Context::enter_realm`, which gives back the realm that was left |
//! | `JS_WrapObject` | `rust::wrappers2` | nothing: Boa has no compartments, an object is the same in every realm |
//! | `HideScriptedCaller`, `UnhideScriptedCaller` | `jsapi` | the number of calls of script at the time, which `GetScriptedCallerGlobal` leaves out |
//!
//! What is different, and why it does not matter to a callback, is in `script-bindings-callbacks.md`.
//! [`EnterRealm`] on a function that script made enters the realm that the function was made in (`realm_of`;
//! the fork's topic `function-realm`).

pub mod jsapi {
    use super::super::context::{RawJSContext, with_thread_context};
    use super::super::jsapi::JSObject;
    use super::super::jsval::Value;
    use super::super::object::object_from_raw;
    use super::HIDDEN;

    /// A list of values to call a function with: SpiderMonkey's `JS::HandleValueArray`. The values must be
    /// rooted for as long as the array is used.
    #[repr(C)]
    #[derive(Debug, Clone, Copy)]
    pub struct HandleValueArray {
        /// The number of values.
        pub length_: usize,
        /// The first value.
        pub elements_: *const Value,
    }

    impl HandleValueArray {
        /// No values.
        pub fn empty() -> Self {
            HandleValueArray {
                length_: 0,
                elements_: std::ptr::null(),
            }
        }

        /// The values of a rooted vector.
        pub fn from_slice(values: &[Value]) -> Self {
            HandleValueArray {
                length_: values.len(),
                elements_: values.as_ptr(),
            }
        }
    }

    impl From<&super::super::gc::RootedGuard<'_, Vec<Value>>> for HandleValueArray {
        fn from(values: &super::super::gc::RootedGuard<'_, Vec<Value>>) -> Self {
            HandleValueArray::from_slice(values)
        }
    }

    /// Whether `obj` is a function (or any object that can be called).
    ///
    /// # Safety
    /// `obj` must be null or point to a live object.
    pub unsafe fn IsCallable(obj: *mut JSObject) -> bool {
        match std::ptr::NonNull::new(obj) {
            // SAFETY: the caller promises that the object is alive.
            Some(obj) => unsafe { object_from_raw(obj) }.is_callable(),
            None => false,
        }
    }

    /// Hides the calls of script that are running now from [`GetScriptedCallerGlobal`], until
    /// [`UnhideScriptedCaller`]: HTML's "prepare to run a callback" does this, so that what the callback calls
    /// is the incumbent, and the script around it is not.
    ///
    /// # Safety
    /// None needed; `unsafe` as on SpiderMonkey.
    ///
    /// [`GetScriptedCallerGlobal`]: crate::boa::script::globals::jsapi::GetScriptedCallerGlobal
    pub unsafe fn HideScriptedCaller(_cx: *mut RawJSContext) {
        // SAFETY: the calls are counted; nothing runs script.
        let calls = unsafe { with_thread_context(|ctx| ctx.stack_trace().count()) };
        HIDDEN.with_borrow_mut(|hidden| hidden.push(calls.unwrap_or(0)));
    }

    /// Ends what [`HideScriptedCaller`] began.
    ///
    /// # Safety
    /// None needed; `unsafe` as on SpiderMonkey.
    pub unsafe fn UnhideScriptedCaller(_cx: *mut RawJSContext) {
        HIDDEN.with_borrow_mut(|hidden| hidden.pop());
    }
}

thread_local! {
    /// For each [`jsapi::HideScriptedCaller`] that has not ended, the number of calls of script that were running.
    static HIDDEN: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// How many calls of script, the outermost first, are hidden now.
pub(crate) fn hidden_calls() -> usize {
    HIDDEN.with_borrow(|hidden| hidden.last().copied().unwrap_or(0))
}

pub mod wrappers2 {
    use super::super::context::{JSContext, with_thread_context};
    use super::super::gc::{HandleValue, MutableHandleObject, MutableHandleValue};
    use super::super::jsapi::{JSObject, Realm};
    use super::super::object::{object_from_raw, realm_to_enter};
    use super::super::value::{from_jsval, set_pending, set_pending_type_error, to_jsval};
    use super::jsapi::HandleValueArray;

    /// Calls `fun` with `thisv` and the values of `args`, and stores what it returns in `rval`. Returns false,
    /// with the error pending, if `fun` throws or is not callable, as `JS::Call` does.
    ///
    /// Boa runs a function in its own realm whatever the current one is, and gives it its own `Error` objects.
    ///
    /// # Safety
    /// `thisv`, `fun` and every value of `args` must be live, and `args` must point at `length_` values.
    pub unsafe fn Call(
        cx: &mut JSContext,
        thisv: HandleValue,
        fun: HandleValue,
        args: *const HandleValueArray,
        mut rval: MutableHandleValue,
    ) -> bool {
        // SAFETY: the caller promises that the handles and the values of `args` are live.
        let (this, fun, args) = unsafe {
            let list = &*args;
            let values = if list.length_ == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts(list.elements_, list.length_)
                    .iter()
                    .map(|value| from_jsval(*value))
                    .collect()
            };
            (from_jsval(thisv.get()), from_jsval(fun.get()), values)
        };
        let Some(function) = fun.as_callable() else {
            set_pending_type_error(cx, "the value that is called is not a function");
            return false;
        };
        #[cfg(target_pointer_width = "64")]
        super::super::dom::check_call(&mut cx.state().ctx, &fun, &this, &args);
        match function.call(&this, &args, &mut cx.state().ctx) {
            Ok(value) => match to_jsval(cx, &value) {
                Some(value) => {
                    rval.set(value);
                    true
                },
                None => false,
            },
            Err(error) => {
                set_pending(cx, error);
                false
            },
        }
    }

    /// Enters the realm of `target`, and gives what `LeaveRealm` takes to go back. The realm is the one that
    /// `AutoRealm::new` enters (`realm_of`): for a function, the one that it was made in.
    ///
    /// # Safety
    /// `target` must point to a live object. The result must be given to `LeaveRealm`, in the order that the
    /// realms were entered.
    pub unsafe fn EnterRealm(_cx: &JSContext, target: *mut JSObject) -> *mut Realm {
        let Some(target) = std::ptr::NonNull::new(target) else {
            return std::ptr::null_mut();
        };
        // SAFETY: the caller promises that the object is alive.
        let object = unsafe { object_from_raw(target) };
        // SAFETY: the caller holds a `&JSContext`, so no `&mut JSContext` is in use; entering a realm runs no
        // script.
        let old = unsafe {
            with_thread_context(|ctx| {
                let realm = realm_to_enter(ctx, &object);
                ctx.enter_realm(realm)
            })
        };
        match old {
            Some(old) => Box::into_raw(Box::new(old)),
            None => std::ptr::null_mut(),
        }
    }

    /// Goes back to the realm that `EnterRealm` left.
    ///
    /// # Safety
    /// `old_realm` must be what `EnterRealm` gave, and not used again.
    pub unsafe fn LeaveRealm(_cx: &JSContext, old_realm: *mut Realm) {
        if old_realm.is_null() {
            return;
        }
        // SAFETY: made by `Box::into_raw` in `EnterRealm`, and given back here only.
        let old = unsafe { *Box::from_raw(old_realm) };
        // SAFETY: as for `EnterRealm`.
        unsafe {
            with_thread_context(|ctx| {
                ctx.enter_realm(old);
            })
        };
    }

    /// Makes `*objp` usable in the current realm. Boa has no compartments and no wrappers between them: an
    /// object is the same object in every realm, so nothing changes. Null stays null.
    ///
    /// # Safety
    /// `objp` must hold null or a live object.
    pub unsafe fn JS_WrapObject(_cx: &mut JSContext, _objp: MutableHandleObject) -> bool {
        true
    }
}
