// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `js::context`: the token that says "script may run here".
//!
//! `JSContext` and `NoGC` keep SpiderMonkey's rules: a function that may collect garbage takes
//! `&mut JSContext`; one that cannot takes `&NoGC`, which a `&JSContext` turns into; and while a
//! `&NoGC` is alive, no `&mut JSContext` can be made.
//!
//! # A `JSContext` in a native function
//!
//! A native function of Boa is given `&mut Context` and nothing else. [`in_native_function`]
//! makes a `JSContext` from that reference for the length of a closure, so that the function can
//! call what takes `&mut JSContext` (every method of every `…Methods` trait of the bindings).
//! Decision record 0006 (`docs/decisions/0006-a-jscontext-in-a-native-function.md`) says why it
//! is built this way. In short:
//!
//! - **A `JSContext` is a pointer to Boa's `Context` and to nothing else.** [`RawJSContext`] is
//!   `#[repr(transparent)]` over `Context`, and the exception that is pending on a context is
//!   kept in the context's own host data. So the pointer that `in_native_function` makes from
//!   `&mut Context` covers exactly the memory that the reference covers.
//! - **The `JSContext` of a native function is a reborrow of its `&mut Context`.** The closure
//!   gets it for a lifetime of its own, so it cannot keep it, and the function cannot use its
//!   `&mut Context` meanwhile. The `JSContext` of the code that ran the script is borrowed by
//!   that call until the native function returns.
//! - **Any other `JSContext` of the thread is refused while a native function runs.** A
//!   `JSContext` made with [`JSContext::from_ptr`] (from [`Runtime::get`](super::rust::Runtime::get),
//!   say) would be a second `&mut` to the context that the native function's `JSContext` is
//!   using. The thread counts the native functions that are running inside each other;
//!   `from_ptr` panics if one is running, and every `JSContext` panics if it is used at another
//!   count than the one it was made at.

use std::cell::Cell;
use std::ops::{Deref, DerefMut};
use std::ptr::NonNull;

use boa_engine::{Context, JsError, JsResult};

thread_local! {
    /// How many slots of pending exceptions of this thread hold one (never fewer: a context that is dropped with
    /// one stays counted). A context does not leave its thread. While this is zero nothing is pending, and no slot
    /// has to be looked for in a context's host data: every native function of the DOM takes the pending
    /// exception twice, a read of an item or of the `length` of a list too (issue #2267).
    static PENDING: Cell<usize> = const { Cell::new(0) };
}

/// Puts `error` in `slot`, and keeps [`PENDING`] right.
fn fill(slot: &Cell<Option<JsError>>, error: Option<JsError>) -> Option<JsError> {
    let filled = usize::from(error.is_some());
    let old = slot.replace(error);
    PENDING.set(PENDING.get() + filled - usize::from(old.is_some()));
    old
}

/// What `*mut js::jsapi::JSContext` points at on Boa: Boa's context itself.
///
/// It is `#[repr(transparent)]`, so a `&mut Context` and a pointer to a `RawJSContext` cover the
/// same memory: that is what lets [`in_native_function`] make a `JSContext` from the reference
/// that a native function of Boa is given. Anything that SpiderMonkey keeps per context (the
/// pending exception) is kept in the context's host data, not next to it.
#[repr(transparent)]
pub struct RawJSContext {
    pub(crate) ctx: Context,
}

/// The exception that is pending on a context, as SpiderMonkey keeps one per context. It is in
/// the host data of Boa's context (`Context::insert_data`), outside Boa's collector, so the error
/// it holds is a root while it is pending, as it was when it was a field next to the context.
#[derive(Default)]
struct PendingException(Cell<Option<JsError>>);

impl RawJSContext {
    /// The slot of the pending exception, if the context has one yet. A context that a runtime
    /// made has one from the start; another gets one when an exception is first set on it.
    fn pending(&self) -> Option<&Cell<Option<JsError>>> {
        self.ctx.get_data::<PendingException>().map(|slot| &slot.0)
    }

    /// The slot of the pending exception, made if the context has none yet.
    fn pending_slot(&mut self) -> &Cell<Option<JsError>> {
        if !self.ctx.has_data::<PendingException>() {
            self.ctx.insert_data(PendingException::default());
        }
        &self
            .ctx
            .get_data::<PendingException>()
            .expect("the slot of the pending exception was just made")
            .0
    }

    /// Gives the context a slot for the pending exception, so that reading it never has to
    /// make one. For [`Runtime::new`](super::rust::Runtime::new).
    pub(crate) fn new(ctx: Context) -> RawJSContext {
        let mut raw = RawJSContext { ctx };
        raw.pending_slot();
        raw
    }
}

thread_local! {
    /// How many calls of [`in_native_function`] are running on this thread, one inside the
    /// other. `const` and without a destructor, so it can be read at any time.
    static NATIVE_DEPTH: Cell<u32> = const { Cell::new(0) };
    /// The context that the innermost native function that [`in_native_function`] runs is using,
    /// for [`with_thread_context`]. `None` outside one.
    static CURRENT: Cell<Option<NonNull<RawJSContext>>> = const { Cell::new(None) };
}

/// A wrapper for the pointer to the context of a [`Runtime`](super::rust::Runtime). Every
/// function that takes `&mut JSContext` can collect garbage; one that takes `&JSContext` cannot.
pub struct JSContext {
    pub(crate) ptr: NonNull<RawJSContext>,
    /// How many native functions were running on the thread when this was made: 0 for one made
    /// by [`JSContext::from_ptr`], the count including its own for one that
    /// [`in_native_function`] made. It may be used only while the count is the same.
    depth: u32,
    // A zero-sized token, kept here so that `&mut NoGC` can be handed out safely.
    no_gc: NoGC,
}

impl JSContext {
    /// Wraps the pointer to a context.
    ///
    /// # Safety
    /// `cx` must point to a live context, and only one `JSContext` for it may be used at a time,
    /// except for the ones that `AutoRealm` and `CurrentRealm` make and keep borrowed.
    ///
    /// # Panics
    /// If a native function that [`in_native_function`] runs is running on this thread: the
    /// context is the one that the native function's own `JSContext` is using, and a second one
    /// would be a second `&mut` to it. A native function uses the `JSContext` that it is given.
    #[track_caller]
    pub unsafe fn from_ptr(cx: NonNull<RawJSContext>) -> JSContext {
        let running = NATIVE_DEPTH.get();
        assert!(
            running == 0,
            "js::context::JSContext::from_ptr: a second JSContext for this thread's context, made while {running} \
             native function(s) are running on it; that would be a second `&mut JSContext` to the context that \
             the innermost one is using: use the JSContext that js::context::in_native_function gave it"
        );
        JSContext {
            ptr: cx,
            depth: 0,
            no_gc: NoGC(()),
        }
    }

    /// The context of this thread, if it has one: SpiderMonkey's `JSContext::get_from_thread`. It is the context
    /// of the innermost native function that [`in_native_function`] runs (and has that function's depth), or the
    /// runtime's if none runs; `None` without a runtime.
    ///
    /// # Safety
    /// As [`JSContext::from_ptr`]: no other `&mut JSContext` for the context may be used while the result is.
    /// The caller does what SpiderMonkey's caller does with it: enters a realm and reads, without calling script
    /// that could use the native function's own `JSContext`.
    #[must_use]
    pub unsafe fn get_from_thread() -> Option<JSContext> {
        let ptr = CURRENT.get().or_else(super::rust::Runtime::get)?;
        Some(JSContext {
            ptr,
            depth: NATIVE_DEPTH.get(),
            no_gc: NoGC(()),
        })
    }

    /// A second `JSContext` with the same pointer and the same depth, for `AutoRealm`, which
    /// keeps the one it was made from borrowed for as long as it lives.
    ///
    /// # Safety
    /// `self` must stay mutably borrowed, and unused, for as long as the result is alive.
    pub(crate) unsafe fn reborrow(&mut self) -> JSContext {
        self.check();
        JSContext {
            ptr: self.ptr,
            depth: self.depth,
            no_gc: NoGC(()),
        }
    }

    /// Panics if `self` is used while a native function that it did not make is running.
    #[inline]
    #[track_caller]
    fn check(&self) {
        let running = NATIVE_DEPTH.get();
        assert!(
            self.depth == running,
            "js::context: a second `&mut JSContext` for this thread's context: a JSContext made with \
             {} native function(s) running is used while {running} are running. The innermost native \
             function's JSContext is the only one that may be used until it returns",
            self.depth
        );
    }

    /// The `NoGC` token for as long as `self` is borrowed.
    #[inline]
    #[must_use]
    pub fn no_gc(&self) -> &NoGC {
        &NoGC(())
    }

    /// The `NoGC` token, mutably, for as long as `self` is borrowed mutably.
    #[inline]
    #[must_use]
    pub fn no_gc_mut(&mut self) -> &mut NoGC {
        &mut self.no_gc
    }

    /// The pointer to the context, for a call that may collect.
    ///
    /// # Safety
    /// Use the result as the argument of the call and do not keep it.
    #[track_caller]
    pub unsafe fn raw_cx(&mut self) -> *mut RawJSContext {
        self.check();
        self.ptr.as_ptr()
    }

    /// The pointer to the context, for a call that cannot collect.
    ///
    /// # Safety
    /// Use the result as the argument of the call and do not keep it.
    #[track_caller]
    pub unsafe fn raw_cx_no_gc(&self) -> *mut RawJSContext {
        self.check();
        self.ptr.as_ptr()
    }

    #[track_caller]
    pub(crate) fn state(&mut self) -> &mut RawJSContext {
        self.check();
        // SAFETY: a `JSContext` points to a live context (see `from_ptr` and
        // `in_native_function`); `&mut self` makes sure that no other reference through this
        // wrapper exists, and `check` that no native function that this one did not make is
        // using the context through its own.
        unsafe { self.ptr.as_mut() }
    }

    #[track_caller]
    fn state_ref(&self) -> &RawJSContext {
        self.check();
        // SAFETY: as for `state`; a `&JSContext` cannot be used to change the context, and while
        // it is alive no `&mut` to this wrapper exists.
        unsafe { self.ptr.as_ref() }
    }

    /// Leaves `error` pending on the context, in place of any that was.
    pub(crate) fn set_pending(&mut self, error: JsError) {
        fill(self.state().pending_slot(), Some(error));
    }

    /// Takes the pending exception off the context.
    pub(crate) fn take_pending(&mut self) -> Option<JsError> {
        let state = self.state();
        if PENDING.get() == 0 {
            return None;
        }
        state.pending().and_then(|slot| fill(slot, None))
    }

    /// Whether an exception is pending.
    pub(crate) fn is_pending(&self) -> bool {
        let state = self.state_ref();
        PENDING.get() != 0 &&
            state.pending().is_some_and(|slot| {
                // A `Cell` of a value that is not `Copy` is read by taking it and putting it back.
                let error = slot.take();
                let pending = error.is_some();
                slot.set(error);
                pending
            })
    }

    /// Drops the pending exception, if there is one.
    pub(crate) fn clear_pending(&self) {
        if let Some(slot) = self.state_ref().pending() {
            fill(slot, None);
        }
    }
}

/// Puts the thread's count of running native functions, and the context of the innermost, back to what
/// they were before the call that this guards, also when the closure panics.
struct NativeDepth(u32, Option<NonNull<RawJSContext>>);

impl Drop for NativeDepth {
    fn drop(&mut self) {
        NATIVE_DEPTH.set(self.0);
        CURRENT.set(self.1);
    }
}

/// Runs `body` with a `JSContext` made from the `&mut Context` of a native function of Boa, and
/// turns the exception that `body` leaves pending into the error that the native function
/// returns.
///
/// This is the step from Boa's shape of a native function,
/// `fn(&JsValue, &[JsValue], &mut Context) -> JsResult<JsValue>`, to code that takes
/// `&mut JSContext`:
///
/// ```ignore
/// fn get_name(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
///     js::context::in_native_function(context, |cx| {
///         // Code that takes `&mut JSContext`. An exception that it leaves pending (a
///         // conversion that fails, `js::error::throw_type_error`, a call into script that
///         // throws) is thrown to script when the native function returns.
///         JsValue::undefined()
///     })
/// }
/// ```
///
/// - **Exceptions.** The context's pending exception is the native function's own while `body`
///   runs: one that was pending when it was called is put aside and put back afterwards (on
///   SpiderMonkey, script is not run with an exception pending, so there should be none). If an
///   exception is pending when `body` returns, it is taken off the context and returned as the
///   error, whatever `body` returned; otherwise `body`'s value is returned. On SpiderMonkey a
///   native function returns `false` to throw the pending exception; here the exception being
///   pending is what throws it.
/// - **Re-entrancy.** `body` may run script that calls this or another native function, which
///   calls `in_native_function` again: each call gets its own `JSContext`, derived from the
///   `&mut Context` that Boa passed to it, so the calls nest like the reborrows they are.
/// - **One `JSContext` at a time.** While `body` runs, every other `JSContext` of the thread is
///   refused: [`JSContext::from_ptr`] panics, and so does any use of a `JSContext` that was made
///   before (the one of the script thread, say, if a pointer to it was kept). See the module's
///   documentation.
///
/// # Panics
/// If `body` panics, the panic goes on after the thread's count is put back; the exception that
/// was pending before the call is lost then.
pub fn in_native_function<R>(
    context: &mut Context,
    body: impl FnOnce(&mut JSContext) -> R,
) -> JsResult<R> {
    let below = NATIVE_DEPTH.get();
    let depth = below
        .checked_add(1)
        .expect("fewer than 2^32 native functions run inside each other");
    NATIVE_DEPTH.set(depth);
    let _restore = NativeDepth(below, CURRENT.get());
    // The pointer is derived from `context`, the native function's own reborrow of the context,
    // and `RawJSContext` is `#[repr(transparent)]` over `Context`, so it reaches what `context`
    // reaches and nothing else. `context` is not used again here; `cx` lives in this frame and
    // is lent to `body` for a lifetime that `body` cannot extend.
    let mut cx = JSContext {
        ptr: NonNull::from(context).cast::<RawJSContext>(),
        depth,
        no_gc: NoGC(()),
    };
    CURRENT.set(Some(cx.ptr));
    let before = cx.take_pending();
    let value = body(&mut cx);
    let thrown = cx.take_pending();
    if let Some(error) = before {
        cx.set_pending(error);
    }
    match thrown {
        Some(error) => Err(error),
        None => Ok(value),
    }
}

/// Runs `body` with Boa's context of this thread, for the few things that need it where SpiderMonkey's
/// interface gives no `JSContext`: reading the bytes of a typed array (`js::typedarray`) asks the array for
/// its buffer, which the fork of Boa gives only through `&mut Context`. `None` if the thread has no context
/// that this crate knows: no runtime and no native function running.
///
/// The context is the innermost native function's (what [`in_native_function`] was given), or else the
/// runtime's. `body` is for a call that cannot run script, and must not make a `JSContext`.
///
/// # Safety
/// The caller holds a `&NoGC` (or has no `JSContext` in use). A `&mut JSContext` for this context is then
/// not in use: every use of one needs the `&mut`, which the `&NoGC` borrowed from it forbids, and a second
/// `JSContext` for the thread is refused while a native function runs (see the module's documentation).
/// So no other reference to the context is used while `body` runs, which is what the `&mut Context` says.
pub(crate) unsafe fn with_thread_context<R>(body: impl FnOnce(&mut Context) -> R) -> Option<R> {
    let pointer = CURRENT.get().or_else(super::rust::Runtime::get)?;
    // SAFETY: `pointer` is the context of a native function that is running, or of this thread's runtime,
    // and is alive for as long as either; `RawJSContext` is `repr(transparent)` over `Context`. The rest is
    // for the caller, as above.
    Some(body(unsafe { &mut (*pointer.as_ptr()).ctx }))
}

/// How many calls of [`in_native_function`] are running on this thread, one inside the other.
/// For the limit of `js::dom::interface::native_call`, and for tests.
#[must_use]
pub fn native_functions_running() -> u32 {
    NATIVE_DEPTH.get()
}

impl AsMut<JSContext> for JSContext {
    fn as_mut(&mut self) -> &mut JSContext {
        self
    }
}

impl Deref for JSContext {
    type Target = NoGC;

    fn deref(&self) -> &NoGC {
        self.no_gc()
    }
}

impl DerefMut for JSContext {
    fn deref_mut(&mut self) -> &mut NoGC {
        self.no_gc_mut()
    }
}

/// A token that says that no garbage collection can happen while it is alive. It cannot be made
/// except from a [`JSContext`] (or from nothing, with `unsafe`).
pub struct NoGC(());

impl NoGC {
    /// A token from nothing.
    ///
    /// # Safety
    /// No `JSContext` or other `NoGC` may be alive while this one is.
    pub unsafe fn new() -> Self {
        NoGC(())
    }
}
