// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Names of `mozjs` for issue 8 of `docs/design/boa-swap/milestone-4.md` (promises, the streams' pieces and the
//! custom element registry). Each submodule is re-exported, with a glob, by the module of `js` of the same name
//! (decision D4), so a name added here is found at the path that `mozjs` gives it.
//!
//! | `mozjs` path | Names |
//! | --- | --- |
//! | `js::jsapi` | `JSNative`, `JS_GetFunctionObject`, `GetFunctionNativeReserved`, `SetFunctionNativeReserved`, `GetPromiseUserInputEventHandlingState`, `PromiseRejectionHandlingState` |
//! | `js::rust::wrappers2` | `JS_NewFunction`, `NewFunctionWithReserved`, `IsPromiseObject`, `AddPromiseReactions`, `GetPromiseIsHandled`, `SetAnyPromiseIsHandled`, `SetPromiseUserInputEventHandlingState` |
//! | `js::rust` (not names of `mozjs`) | `rejections`: what the engine told the host about rejected promises, with the promises |
//!
//! # A native function is not `extern "C"` here
//!
//! A native function of `mozjs` is `unsafe extern "C" fn(*mut JSContext, argc: u32, vp: *mut Value) -> bool` and
//! builds its [`CallArgs`](super::values::jsapi::CallArgs) with `CallArgs::from_vp`. Boa calls a native function
//! with `this` and a slice, and has no `vp`, so [`JSNative`](jsapi::JSNative) is **`fn(&mut JSContext, CallArgs)
//! -> bool`**: the function is given what the SpiderMonkey function builds first thing, and `script`'s Boa text of
//! a native function (`function.rs`, `promise.rs`) is that function's body under another signature. The function
//! object that [`JS_NewFunction`](wrappers2::JS_NewFunction) makes is a Boa native function over a closure: the
//! closure makes the `JSContext` (`native_call`, as the generated entry points do), roots the call's values
//! (`NativeCall`), calls the `JSNative`, and gives back what it wrote through `rval`; `false` with an exception
//! pending is that exception thrown, as on SpiderMonkey.
//!
//! - **The callee** is the function object itself. Boa's native function is not given it, so the closure holds it
//!   (a cell of the closure's captures, which the collector traces: a cycle, which a tracing collector frees).
//! - **The reserved slots** of `NewFunctionWithReserved` (two, as `mozjs`'s extended function has) are in an
//!   object that holds two `Heap<JSVal>` and is kept in a `WeakMap` of the context, from the function: they are
//!   traced with that object, so a value in a slot (the handler of a promise reaction, which may hold the promise)
//!   is not a root, and a cycle through it is freed. `GetFunctionNativeReserved` gives the address of the slot, as
//!   `mozjs` does; it is good while the function is alive.
//! - **Not a constructor.** The flags of `JS_NewFunction` are not read: `JSFUN_CONSTRUCTOR` is not supported (no
//!   native function that `script` makes is a constructor), and `new.target` is never set.
//!
//! # What a promise has that Boa's does not say
//!
//! - **`[[PromiseIsHandled]]`** is private to Boa's promise object. `GetPromiseIsHandled` reads a flag that the
//!   stand-in keeps (a `WeakMap`, by promise) and sets when it adds reactions (`AddPromiseReactions`), when
//!   `SetAnyPromiseIsHandled` is called, and when the engine tells the host that a handler was added to a rejected
//!   promise. **A promise that script handled while it was pending is not flagged**, so for it
//!   `GetPromiseIsHandled` says false where SpiderMonkey says true. The one use that `script` has of it asks
//!   about promises that were rejected with no handler, for which the answer is the same.
//! - **The rejection tracker.** SpiderMonkey's `SetPromiseRejectionTrackerCallback` hands its function the promise.
//!   Boa's hook (`js::jobs`) keeps the promises that it is told of and calls the host's function at once
//!   ([`rejections::tell`](rust::rejections::tell)), which takes them with
//!   [`rejections::take`](rust::rejections::take) (`script`'s `boa/promise`).
//! - **`AddPromiseReactions`** is `then` on Boa, which makes a derived promise that a reaction that throws
//!   rejects; the host's reaction functions do not throw, and one that does is reported as an unhandled rejection
//!   of the derived promise, where SpiderMonkey reports the exception from the job.
//! - **`ResolvePromise` and `RejectPromise`** settle only the promises that `NewPromiseObject` made (`rust.rs`);
//!   `script` settles only promises that it made.

use boa_engine::object::JsObject;
use boa_engine::object::builtins::JsWeakMap;
use boa_engine::{Context, JsValue};

/// The flags of a promise that the stand-in keeps for it (see the module's documentation): a number in a
/// `WeakMap` of the context's host data, from the promise.
struct PromiseFlags(JsWeakMap);

/// Whether the promise has had a handler added, or was marked handled.
const HANDLED: i32 = 1;
/// The shift of `PromiseUserInputEventHandlingState` in the flags.
const STATE_SHIFT: u32 = 1;

fn promise_flags(ctx: &mut Context) -> JsWeakMap {
    if let Some(flags) = ctx.get_data::<PromiseFlags>() {
        return flags.0.clone();
    }
    let flags = crate::boa::jobs::weak_map(ctx);
    ctx.insert_data(PromiseFlags(flags.clone()));
    flags
}

fn flags_of(ctx: &mut Context, promise: &JsObject) -> i32 {
    promise_flags(ctx)
        .get(promise, ctx)
        .ok()
        .and_then(|value| value.as_number())
        .map_or(0, |number| number as i32)
}

fn set_flags(ctx: &mut Context, promise: &JsObject, flags: i32) {
    promise_flags(ctx)
        .set(promise, JsValue::from(flags), ctx)
        .expect("a promise is an object, which a WeakMap holds");
}

/// Marks the promise handled. Returns whether it was not before.
pub(crate) fn note_handled(ctx: &mut Context, promise: &JsObject) -> bool {
    let flags = flags_of(ctx, promise);
    if flags & HANDLED != 0 {
        return false;
    }
    set_flags(ctx, promise, flags | HANDLED);
    true
}

/// The reserved slots of a function that `NewFunctionWithReserved` made, as an object of the collector.
mod reserved {
    use boa_engine::object::JsObject;
    use boa_engine::object::builtins::JsWeakMap;
    use boa_engine::{Context, JsData};
    use boa_gc::{Finalize, Trace};

    use crate::boa::gc::Heap;
    use crate::boa::jsval::{JSVal, UndefinedValue};

    /// How many slots a function has: `mozjs`'s extended function has two.
    pub(super) const SLOTS: usize = 2;

    /// The slots. A `Heap` in an object of the collector is traced with it, and is not a root.
    #[derive(Trace, Finalize, JsData)]
    struct Reserved {
        slots: [Heap<JSVal>; SLOTS],
    }

    /// The `WeakMap` of the context, from a function to its [`Reserved`].
    struct ReservedOfFunction(JsWeakMap);

    fn map(ctx: &mut Context) -> JsWeakMap {
        if let Some(map) = ctx.get_data::<ReservedOfFunction>() {
            return map.0.clone();
        }
        let map = crate::boa::jobs::weak_map(ctx);
        ctx.insert_data(ReservedOfFunction(map.clone()));
        map
    }

    /// Gives `function` its slots, all `undefined`.
    pub(super) fn add(ctx: &mut Context, function: &JsObject) {
        let slots = JsObject::from_proto_and_data(
            None,
            Reserved {
                slots: std::array::from_fn(|_| {
                    let slot = Heap::default();
                    slot.set(UndefinedValue());
                    slot
                }),
            },
        );
        map(ctx)
            .set(function, slots.into(), ctx)
            .expect("a function is an object, which a WeakMap holds");
    }

    /// Runs `body` with the slot `which` of `function`.
    ///
    /// # Panics
    /// If the function has no slots (it was not made with `NewFunctionWithReserved`), or `which` is not below
    /// [`SLOTS`].
    pub(super) fn with_slot<R>(
        ctx: &mut Context,
        function: &JsObject,
        which: usize,
        body: impl FnOnce(&Heap<JSVal>) -> R,
    ) -> R {
        assert!(which < SLOTS, "a function has {SLOTS} reserved slots");
        let holder = map(ctx)
            .get(function, ctx)
            .ok()
            .and_then(|holder| holder.as_object())
            .expect("the function was made with NewFunctionWithReserved");
        let reserved = holder
            .downcast_ref::<Reserved>()
            .expect("the holder is a Reserved");
        body(&reserved.slots[which])
    }
}

/// Re-exported by `js::jsapi`.
pub mod jsapi {
    use std::ptr::NonNull;

    use super::{STATE_SHIFT, flags_of, reserved};
    use crate::boa::context::{JSContext, with_thread_context};
    use crate::boa::jsapi::{JSFunction, JSObject, PromiseUserInputEventHandlingState};
    use crate::boa::jsval::JSVal;
    use crate::boa::object::object_from_raw;
    use crate::boa::script::values::jsapi::CallArgs;

    /// What a native function is on Boa (`JSNative`): see the documentation of the module. `None` is not a
    /// function: `JS_NewFunction` refuses it.
    pub type JSNative = Option<fn(&mut JSContext, CallArgs) -> bool>;

    /// Whether a promise was rejected with no handler yet, or got one (`JS::PromiseRejectionHandlingState`).
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    #[repr(u32)]
    pub enum PromiseRejectionHandlingState {
        /// The promise was rejected and has no handler.
        Unhandled = 0,
        /// A handler was added to a promise that was rejected.
        Handled = 1,
    }

    /// The object that a function is (`JS_GetFunctionObject`): the same pointer on Boa, where a function is an
    /// object like any other.
    ///
    /// # Safety
    /// `fun` must be null or point to a live function.
    #[must_use]
    pub unsafe fn JS_GetFunctionObject(fun: *mut JSFunction) -> *mut JSObject {
        fun
    }

    /// The address of a reserved slot of a function that `NewFunctionWithReserved` made
    /// (`js::GetFunctionNativeReserved`). It is good while the function is alive, and the value in it is kept
    /// alive by the function.
    ///
    /// # Safety
    /// `fun` must point to a live function that `NewFunctionWithReserved` made, a thread's context must exist,
    /// and no `&mut JSContext` may be used while the function runs (the caller holds none that it uses).
    ///
    /// # Panics
    /// If `which` is not 0 or 1, or the function has no slots.
    #[must_use]
    pub unsafe fn GetFunctionNativeReserved(fun: *mut JSObject, which: usize) -> *const JSVal {
        let function = NonNull::new(fun).expect("the function is not null");
        // SAFETY: the caller promises that the function is alive.
        let function = unsafe { object_from_raw(function) };
        // SAFETY: the caller uses no `&mut JSContext` meanwhile; the body reads a `WeakMap` and runs no script.
        unsafe {
            with_thread_context(|ctx| {
                reserved::with_slot(ctx, &function, which, |slot| slot.get_unsafe().cast_const())
            })
        }
        .expect("a context exists on this thread")
    }

    /// Sets a reserved slot of a function that `NewFunctionWithReserved` made (`js::SetFunctionNativeReserved`).
    ///
    /// # Safety
    /// As [`GetFunctionNativeReserved`]; `val` must point to a live value.
    ///
    /// # Panics
    /// If `which` is not 0 or 1, or the function has no slots.
    pub unsafe fn SetFunctionNativeReserved(fun: *mut JSObject, which: usize, val: *const JSVal) {
        let function = NonNull::new(fun).expect("the function is not null");
        // SAFETY: the caller promises that the function is alive and `val` points to a live value.
        let (function, value) = unsafe { (object_from_raw(function), *val) };
        // SAFETY: as for `GetFunctionNativeReserved`.
        unsafe {
            with_thread_context(|ctx| {
                reserved::with_slot(ctx, &function, which, |slot| slot.set(value));
            })
        }
        .expect("a context exists on this thread");
    }
    /// What `SetPromiseUserInputEventHandlingState` recorded for the promise
    /// (`JS::GetPromiseUserInputEventHandlingState`): `DontCare` if it recorded nothing.
    ///
    /// # Safety
    /// `promise` must point to a live promise, and no `&mut JSContext` may be used meanwhile.
    #[must_use]
    pub unsafe fn GetPromiseUserInputEventHandlingState(
        promise: *mut JSObject,
    ) -> PromiseUserInputEventHandlingState {
        let promise = NonNull::new(promise).expect("the promise is not null");
        // SAFETY: the caller promises that the promise is alive.
        let promise = unsafe { object_from_raw(promise) };
        // SAFETY: the body reads a `WeakMap`, and no `&mut JSContext` is used meanwhile.
        let flags = unsafe { with_thread_context(|ctx| flags_of(ctx, &promise)) }
            .expect("a context exists on this thread");
        match flags >> STATE_SHIFT {
            1 => PromiseUserInputEventHandlingState::HadUserInteractionAtCreation,
            2 => PromiseUserInputEventHandlingState::DidntHaveUserInteractionAtCreation,
            _ => PromiseUserInputEventHandlingState::DontCare,
        }
    }
}

/// Re-exported by `js::rust::wrappers2`.
pub mod wrappers2 {
    use std::ffi::{CStr, c_char, c_uint};
    use std::ptr::NonNull;

    use boa_engine::native_function::NativeFunction;
    use boa_engine::object::builtins::{JsFunction, JsPromise};
    use boa_engine::object::{FunctionObjectBuilder, JsObject};
    use boa_engine::{JsError, JsNativeError, JsResult, JsString, JsValue};
    use boa_gc::{Finalize, Gc, GcRefCell, Trace};

    use super::jsapi::JSNative;
    use super::{HANDLED, STATE_SHIFT, flags_of, note_handled, reserved, set_flags};
    use crate::boa::context::{JSContext, with_thread_context};
    use crate::boa::dom::interface::native_call;
    use crate::boa::gc::HandleObject;
    use crate::boa::jobs;
    use crate::boa::jsapi::{JSFunction, PromiseUserInputEventHandlingState};
    use crate::boa::object::{object_from_raw, object_to_raw};
    use crate::boa::script::values::jsapi::{CallArgs, NativeCall};
    use crate::boa::value::{set_pending, set_pending_type_error};

    /// What the closure of a native function holds: the function to call, and its own object.
    #[derive(Trace, Finalize)]
    struct Captures {
        #[unsafe_ignore_trace]
        function: fn(&mut JSContext, CallArgs) -> bool,
        callee: Gc<GcRefCell<Option<JsObject>>>,
    }

    /// The object that a handle holds.
    ///
    /// # Safety
    /// The handle must hold a live object, which is not null.
    unsafe fn object_of(handle: HandleObject) -> JsObject {
        let pointer = NonNull::new(handle.get()).expect("the object is not null");
        // SAFETY: as for the caller.
        unsafe { object_from_raw(pointer) }
    }

    /// The body of every function that [`JS_NewFunction`] makes: a call of the `JSNative`.
    fn call(
        this: &JsValue,
        args: &[JsValue],
        captures: &Captures,
        context: &mut boa_engine::Context,
    ) -> JsResult<JsValue> {
        let callee = captures
            .callee
            .borrow()
            .clone()
            .expect("the function's object was kept when it was made");
        let function = captures.function;
        let result = native_call(context, |cx| {
            let call = NativeCall::new(cx, &callee, this, args, None)?;
            // SAFETY: the call is boxed and outlives the arguments, which are not used after it.
            let arguments = unsafe { call.args() };
            function(cx, arguments).then(|| call.result())
        })?;
        result.ok_or_else(|| {
            JsError::from(
                JsNativeError::error()
                    .with_message("a native function of the DOM failed with no exception pending"),
            )
        })
    }

    /// Makes a function.
    ///
    /// # Safety
    /// `name` must be null or point to a C string.
    unsafe fn new_function(
        cx: &mut JSContext,
        native: JSNative,
        nargs: c_uint,
        name: *const c_char,
        with_reserved: bool,
    ) -> *mut JSFunction {
        let function = native.expect("a native function is given a function to call");
        let name = if name.is_null() {
            JsString::default()
        } else {
            // SAFETY: as for the caller.
            JsString::from(unsafe { CStr::from_ptr(name) }.to_string_lossy().as_ref())
        };
        let ctx = &mut cx.state().ctx;
        let realm = ctx.realm().clone();
        let callee = Gc::new(GcRefCell::new(None));
        let captures = Captures {
            function,
            callee: callee.clone(),
        };
        let native_function = NativeFunction::from_copy_closure_with_captures(
            |this, args, captures: &Captures, ctx| call(this, args, captures, ctx),
            captures,
        );
        let object: JsObject = FunctionObjectBuilder::new(&realm, native_function)
            .name(name)
            .length(nargs as usize)
            .build()
            .into();
        *callee.borrow_mut() = Some(object.clone());
        if with_reserved {
            reserved::add(ctx, &object);
        }
        object_to_raw(&object)
    }

    /// A function that calls `native` (`JS_NewFunction`), with `nargs` for its `length` and `name` (null for
    /// none), in the current realm. The flags are not read (see the module's documentation). The result is not
    /// rooted: root it before anything else can allocate.
    ///
    /// # Safety
    /// `name` must be null or point to a C string.
    ///
    /// # Panics
    /// If `native` is `None`.
    pub unsafe fn JS_NewFunction(
        cx: &mut JSContext,
        native: JSNative,
        nargs: c_uint,
        _flags: c_uint,
        name: *const c_char,
    ) -> *mut JSFunction {
        // SAFETY: as for this function.
        unsafe { new_function(cx, native, nargs, name, false) }
    }

    /// As [`JS_NewFunction`], with two reserved slots, `undefined`, that `GetFunctionNativeReserved` and
    /// `SetFunctionNativeReserved` read and write.
    ///
    /// # Safety
    /// As [`JS_NewFunction`].
    pub unsafe fn NewFunctionWithReserved(
        cx: &mut JSContext,
        native: JSNative,
        nargs: c_uint,
        _flags: c_uint,
        name: *const c_char,
    ) -> *mut JSFunction {
        // SAFETY: as for this function.
        unsafe { new_function(cx, native, nargs, name, true) }
    }

    /// Whether `obj` is a promise of the engine's own (`JS::IsPromiseObject`). Null is not.
    ///
    /// # Safety
    /// `obj` must hold null or a live object.
    #[must_use]
    pub unsafe fn IsPromiseObject(obj: HandleObject) -> bool {
        match NonNull::new(obj.get()) {
            // SAFETY: the caller promises that the object is alive.
            Some(pointer) => JsPromise::from_object(unsafe { object_from_raw(pointer) }).is_ok(),
            None => false,
        }
    }

    /// The function that an object is, or `None` for null.
    ///
    /// # Safety
    /// The handle must hold null or a live object.
    unsafe fn function_of(handle: HandleObject) -> Result<Option<JsFunction>, ()> {
        match NonNull::new(handle.get()) {
            None => Ok(None),
            // SAFETY: as for the caller.
            Some(pointer) => JsFunction::from_object(unsafe { object_from_raw(pointer) })
                .map(Some)
                .ok_or(()),
        }
    }

    /// Adds the reactions of a promise (`JS::AddPromiseReactions`): `on_fulfilled` and `on_rejected`, functions
    /// (either may be null), run as jobs when the promise is settled, with its value or its reason. The promise
    /// is then handled. Returns false, with an exception pending, if either is not a function or the promise
    /// is not one.
    ///
    /// # Safety
    /// The handles must hold live objects, or null for a reaction.
    pub unsafe fn AddPromiseReactions(
        cx: &mut JSContext,
        promise: HandleObject,
        on_fulfilled: HandleObject,
        on_rejected: HandleObject,
    ) -> bool {
        // SAFETY: as for this function.
        let (promise_object, on_fulfilled, on_rejected) = unsafe {
            (
                object_of(promise),
                function_of(on_fulfilled),
                function_of(on_rejected),
            )
        };
        let (Ok(on_fulfilled), Ok(on_rejected)) = (on_fulfilled, on_rejected) else {
            set_pending_type_error(cx, "a promise reaction is not a function");
            return false;
        };
        let Ok(promise) = JsPromise::from_object(promise_object.clone()) else {
            set_pending_type_error(cx, "AddPromiseReactions is given a promise");
            return false;
        };
        let ctx = &mut cx.state().ctx;
        match promise.then(on_fulfilled, on_rejected, ctx) {
            Ok(_derived) => {
                note_handled(ctx, &promise_object);
                true
            },
            Err(error) => {
                set_pending(cx, error);
                false
            },
        }
    }

    /// Whether the promise has a handler (`JS::GetPromiseIsHandled`), as far as the stand-in knows: see the
    /// module's documentation.
    ///
    /// # Safety
    /// `promise` must hold a live promise, and no `&mut JSContext` may be used meanwhile.
    #[must_use]
    pub unsafe fn GetPromiseIsHandled(promise: HandleObject) -> bool {
        // SAFETY: as for this function.
        let promise = unsafe { object_of(promise) };
        // SAFETY: the body reads a `WeakMap`, and no `&mut JSContext` is used meanwhile.
        unsafe { with_thread_context(|ctx| flags_of(ctx, &promise) & HANDLED != 0) }
            .expect("a context exists on this thread")
    }

    /// Marks a promise handled (`JS::SetAnyPromiseIsHandled`). One that was rejected with no handler is told to
    /// the host as handled (see `rejections`), as SpiderMonkey tells its tracker. Returns true.
    ///
    /// # Safety
    /// `promise` must hold a live promise.
    pub unsafe fn SetAnyPromiseIsHandled(cx: &mut JSContext, promise: HandleObject) -> bool {
        // SAFETY: as for this function.
        let promise = unsafe { object_of(promise) };
        let ctx = &mut cx.state().ctx;
        if note_handled(ctx, &promise) {
            let rejected = JsPromise::from_object(promise.clone()).is_ok_and(|promise| {
                matches!(
                    promise.state(),
                    boa_engine::builtins::promise::PromiseState::Rejected(_)
                )
            });
            if rejected {
                jobs::record_handled(ctx, &promise);
            }
        }
        true
    }

    /// Records whether the user was interacting when the promise was made
    /// (`JS::SetPromiseUserInputEventHandlingState`). Returns true.
    ///
    /// # Safety
    /// `promise` must hold a live promise, and no `&mut JSContext` may be used meanwhile.
    pub unsafe fn SetPromiseUserInputEventHandlingState(
        promise: HandleObject,
        state: PromiseUserInputEventHandlingState,
    ) -> bool {
        // SAFETY: as for this function.
        let promise = unsafe { object_of(promise) };
        // SAFETY: the body reads and writes a `WeakMap`, and no `&mut JSContext` is used meanwhile.
        unsafe {
            with_thread_context(|ctx| {
                let flags = flags_of(ctx, &promise);
                set_flags(
                    ctx,
                    &promise,
                    (flags & HANDLED) | ((state as i32) << STATE_SHIFT),
                );
            })
        }
        .expect("a context exists on this thread");
        true
    }
}

/// Re-exported by `js::glue`.
pub mod glue {}
/// Re-exported by `js::jsval`.
pub mod jsval {}

/// Re-exported by `js::rust`.
pub mod rust {
    /// What the engine told the host about rejected promises, with the promises (`js::jobs` has it as text, for
    /// the tests of the generated glue). Not names of `mozjs`: SpiderMonkey hands the promise to the host's
    /// function (`SetPromiseRejectionTrackerCallback`), and here the function takes what was told.
    pub mod rejections {
        use boa_engine::object::JsObject;

        use crate::boa::context::JSContext;
        use crate::boa::gc::Heap;
        use crate::boa::jobs::{self, Operation};
        use crate::boa::jsapi::{JSObject, PromiseRejectionHandlingState};
        use crate::boa::object::object_to_raw;

        /// Starts keeping the promises that the engine tells the host about, until they are taken. Without it
        /// the hook keeps no promise, so a runtime whose host never takes them does not hold them.
        pub fn track(cx: &mut JSContext) {
            jobs::track_promises(cx);
        }

        /// Has `told` called each time there is a promise more to [`take`], at the moment the engine says so:
        /// a task that the host queues for it keeps its place among the tasks that script queues around it.
        pub fn tell(cx: &mut JSContext, told: fn(&mut JSContext)) {
            jobs::tell_of_promises(cx, told);
        }

        /// The promises that the engine told the host about since the last call, in order, each rooted by its
        /// slot: one that was rejected with no handler (`Unhandled`), and one that got a handler after it was
        /// rejected (`Handled`).
        ///
        /// The last part is the global object of the realm that the engine told it in, rooted like the promise, or
        /// `None` if that is not the global of a DOM object (a realm of no window or worker).
        #[must_use]
        pub fn take(cx: &mut JSContext) -> Vec<Rejected> {
            jobs::take_tracked_promises(cx)
                .into_iter()
                .map(|(operation, promise, global)| {
                    (
                        Heap::boxed(object_to_raw(&promise)),
                        match operation {
                            Operation::Reject => PromiseRejectionHandlingState::Unhandled,
                            Operation::Handle => PromiseRejectionHandlingState::Handled,
                        },
                        dom_global(&global).then(|| Heap::boxed(object_to_raw(&global))),
                    )
                })
                .collect()
        }

        /// A promise, what happened to it, and the global that [`take`] describes.
        pub type Rejected = (
            Box<Heap<*mut JSObject>>,
            PromiseRejectionHandlingState,
            Option<Box<Heap<*mut JSObject>>>,
        );

        #[cfg(target_pointer_width = "64")]
        fn dom_global(global: &JsObject) -> bool {
            crate::boa::dom::wrapper_world(global).is_some()
        }

        #[cfg(not(target_pointer_width = "64"))]
        fn dom_global(_global: &JsObject) -> bool {
            false
        }
    }
}

/// Re-exported by `js::gc`.
pub mod gc {}
