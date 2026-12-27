// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `js::gc` and the rooting types of `js::jsapi` and `js::rust`.
//!
//! SpiderMonkey's rules are kept: a raw pointer or a `JSVal` is only valid while something that
//! the collector knows about holds it. On Boa that something is a counted handle. A rooting slot
//! (`rooted!`, `Heap`) holds the value together with one counted handle to what it points at, so
//! that Boa's collector, which treats every handle outside its heap as a root, finds it. Code that
//! follows SpiderMonkey's rules is then correct here, as the plan (section 3) says.
//!
//! Boa decides what is a root by counting: a handle is a root when it has more owners than the
//! collector found while tracing the objects of its own heap. So a slot that sits inside an
//! object in Boa's collector must report its handle to Boa's `Trace`, or the handle counts as a
//! root and what it points at is never freed (milestone 2, section 3, item 3). `Keep`, `Rooted`
//! and `Heap` report the one handle they hold. On the stack, in a `Box` or anywhere else outside
//! the collector nothing traces them, and the handle is a root there, as it should be.

use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::fmt;
use std::marker::PhantomData;
use std::mem::MaybeUninit;
use std::ops::Deref;
use std::ptr::{self, NonNull};

use boa_engine::object::JsObject;
use boa_engine::value::raw_handles;
use boa_engine::{JsBigInt, JsString, JsSymbol};
pub use boa_gc::Trace;
#[doc(hidden)]
pub use boa_gc::empty_finalize as __boa_empty_finalize;
// What `js::custom_trace!` and `js::impl_finalize!` name through `$crate::gc`. Not for other code.
#[doc(hidden)]
pub use boa_gc::{Finalize, Tracer, custom_trace as __boa_custom_trace};

/// Boa's `Trace`, under the name that Servo's code uses for `mozjs`'s trait (decision D2 of
/// `docs/design/boa-swap/milestone-2.md`). A type that implements it also implements
/// [`Finalize`](https://docs.rs/boa_gc/latest/boa_gc/trait.Finalize.html), which
/// `js::impl_finalize!` writes on Boa.
///
/// A `use` of a name brings in everything that has the name, and Boa's `Trace` is a trait and a
/// derive macro. Servo renames `Traceable` to `JSTraceable` in the files that also write
/// `#[derive(JSTraceable)]`, where Boa's derive would win over the one in Servo's crates and
/// would not write the `Finalize` that `#[derive(JSTraceable)]` does. The names of
/// `boa_traceable` are therefore made of Boa's glob (the trait) and of one explicit macro that
/// shadows Boa's, which is Servo's own derive: `Traceable` is the trait of Boa and the derive of
/// Servo, as `mozjs`'s `Traceable` plus `#[macro_use] extern crate jstraceable_derive` is on
/// SpiderMonkey.
pub use self::boa_traceable::Trace as Traceable;

/// Fails a debug build if a collection of the calling thread found that a finalizer had brought
/// a dead object back. Boa's collector allows that; the browser may not, because the finalizer of
/// a DOM object frees its Rust struct, which is not in the collector's heap. The count is kept
/// for the life of the thread, so a collection that the engine started by itself is seen at the
/// next call.
pub(crate) fn debug_assert_nothing_brought_back() {
    // A second panic while the thread unwinds would end the process and hide the first.
    if !std::thread::panicking() {
        debug_assert_eq!(
            boa_gc::control::brought_back(),
            0,
            "a finalizer brought a dead object back"
        );
    }
}

mod boa_traceable {
    // The explicit `use` wins over the glob, in the namespace of macros only: the trait of the
    // glob stays.
    pub use boa_gc::*;
    pub use jstraceable_derive::JSTraceable as Trace;
}

// The names that the scripting crates need, one module for each issue of milestone 4 (`script/`, decision D4).
pub use super::collections::{RootableVec, RootedTraceableBox, RootedVec};
use super::context::{NoGC, RawJSContext};
pub use super::custom::{CustomAutoRooter, CustomAutoRooterGuard, CustomTrace};
use super::jsapi::{JSObject, JSString, PropertyDescriptor, Symbol, jsid};
use super::jsval::{JSVal, NULL_VALUE, UNDEFINED_VALUE};
use super::object::{object_from_raw, string_from_raw};
use super::roots;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::clone::gc::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::execution::gc::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::globals::gc::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::promises::gc::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::runtime::gc::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::tracing::gc::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::values::gc::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::web::gc::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::webapis::gc::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::window_proxy::gc::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::workers::gc::*;

/// The counted handle that a rooting slot holds for the value in it. Dropping it gives the count
/// back. Only Boa's collector reads it, through `Trace`, and only when the slot sits inside an
/// object of the collector.
pub struct Keep {
    kept: KeepInner,
}

enum KeepInner {
    Nothing,
    Object { held: JsObject },
    String { held: JsString },
    // A symbol is counted, like a string, and is nothing that the collector frees.
    Symbol { held: JsSymbol },
    // Counted too.
    BigInt { held: JsBigInt },
    // What a `PropertyDescriptor` points at: its value, its getter and its setter.
    Several { held: Vec<Keep> },
}

impl Keep {
    pub(crate) fn nothing() -> Keep {
        Keep {
            kept: KeepInner::Nothing,
        }
    }

    /// The handles of several values, as one.
    pub(crate) fn several(held: Vec<Keep>) -> Keep {
        Keep {
            kept: KeepInner::Several { held },
        }
    }

    /// # Safety
    /// `symbol` must be null or a live symbol.
    pub(crate) unsafe fn symbol(symbol: *mut Symbol) -> Keep {
        match NonNull::new(symbol) {
            // SAFETY: the caller promises that the symbol is alive.
            Some(symbol) => Keep {
                kept: KeepInner::Symbol {
                    held: unsafe { raw_handles::symbol_ref_from_raw(symbol.cast()) },
                },
            },
            None => Keep::nothing(),
        }
    }

    /// # Safety
    /// `bigint` must be null or a live big integer.
    pub(crate) unsafe fn bigint(bigint: *mut c_void) -> Keep {
        match NonNull::new(bigint) {
            // SAFETY: the caller promises that the big integer is alive.
            Some(bigint) => Keep {
                kept: KeepInner::BigInt {
                    held: unsafe { raw_handles::bigint_ref_from_raw(bigint) },
                },
            },
            None => Keep::nothing(),
        }
    }

    /// # Safety
    /// `object` must be null or a live object.
    pub(crate) unsafe fn object(object: *mut JSObject) -> Keep {
        match NonNull::new(object) {
            // SAFETY: the caller promises that the object is alive.
            Some(object) => Keep {
                kept: KeepInner::Object {
                    held: unsafe { object_from_raw(object) },
                },
            },
            None => Keep::nothing(),
        }
    }

    /// # Safety
    /// `string` must be null or a live string.
    pub(crate) unsafe fn string(string: *mut JSString) -> Keep {
        match NonNull::new(string) {
            // SAFETY: the caller promises that the string is alive.
            Some(string) => Keep {
                kept: KeepInner::String {
                    held: unsafe { string_from_raw(string) },
                },
            },
            None => Keep::nothing(),
        }
    }
}

impl Finalize for Keep {
    boa_gc::empty_finalize!();
}

// SAFETY: a `Keep` holds one handle, none, or a list of `Keep`s, and each method hands the call on to
// the implementation of what it holds. That is what lets Boa's collector count the handle as owned by its heap
// when the `Keep` is reached by tracing.
unsafe impl Trace for Keep {
    unsafe fn trace(&self, tracer: &mut Tracer) {
        match &self.kept {
            KeepInner::Nothing => {},
            // SAFETY: as for the caller, which is the collector.
            KeepInner::Object { held } => unsafe { Trace::trace(held, tracer) },
            // SAFETY: as above.
            KeepInner::String { held } => unsafe { Trace::trace(held, tracer) },
            // SAFETY: as above.
            KeepInner::Symbol { held } => unsafe { Trace::trace(held, tracer) },
            // SAFETY: as above.
            KeepInner::BigInt { held } => unsafe { Trace::trace(held, tracer) },
            // SAFETY: as above.
            KeepInner::Several { held } => unsafe { Trace::trace(held, tracer) },
        }
    }

    unsafe fn trace_non_roots(&self) {
        match &self.kept {
            KeepInner::Nothing => {},
            // SAFETY: as for the caller, which is the collector.
            KeepInner::Object { held } => unsafe { Trace::trace_non_roots(held) },
            // SAFETY: as above.
            KeepInner::String { held } => unsafe { Trace::trace_non_roots(held) },
            // SAFETY: as above.
            KeepInner::Symbol { held } => unsafe { Trace::trace_non_roots(held) },
            // SAFETY: as above.
            KeepInner::BigInt { held } => unsafe { Trace::trace_non_roots(held) },
            // SAFETY: as above.
            KeepInner::Several { held } => unsafe { Trace::trace_non_roots(held) },
        }
    }

    fn run_finalizer(&self) {
        boa_gc::finalize_one(self);
        match &self.kept {
            KeepInner::Nothing => {},
            KeepInner::Object { held } => Trace::run_finalizer(held),
            KeepInner::String { held } => Trace::run_finalizer(held),
            KeepInner::Symbol { held } => Trace::run_finalizer(held),
            KeepInner::BigInt { held } => Trace::run_finalizer(held),
            KeepInner::Several { held } => Trace::run_finalizer(held),
        }
    }
}

/// A type that can sit in a rooting slot. SpiderMonkey's trait of the same name says which kind
/// of root a type needs; here it says which counted handle to hold.
pub trait RootKind: Sized {
    /// The counted handle for `value`.
    #[doc(hidden)]
    fn keep(value: &Self) -> Keep;
}

impl RootKind for *mut JSObject {
    fn keep(value: &Self) -> Keep {
        // SAFETY: a value in a slot is live, by the rules of rooting.
        unsafe { Keep::object(*value) }
    }
}

impl RootKind for *mut JSString {
    fn keep(value: &Self) -> Keep {
        // SAFETY: a value in a slot is live, by the rules of rooting.
        unsafe { Keep::string(*value) }
    }
}

impl RootKind for JSVal {
    fn keep(value: &Self) -> Keep {
        // SAFETY: a value in a slot is live, by the rules of rooting.
        unsafe {
            if value.is_object() {
                Keep::object(value.to_object())
            } else if value.is_string() {
                Keep::string(value.to_string())
            } else if value.is_symbol() {
                Keep::symbol(value.to_symbol())
            } else if value.is_bigint() {
                Keep::bigint(value.to_bigint())
            } else {
                Keep::nothing()
            }
        }
    }
}

impl RootKind for jsid {
    fn keep(value: &Self) -> Keep {
        // SAFETY: a value in a slot is live, by the rules of rooting.
        unsafe {
            if value.is_string() {
                Keep::string(value.to_string())
            } else if value.is_symbol() {
                Keep::symbol(value.to_symbol())
            } else {
                Keep::nothing()
            }
        }
    }
}

/// A vector of values in a rooting slot (`rooted!(&in(cx) let mut args = vec![])`) keeps what every item points at
/// alive. The slot is told when an item changes (`RootedGuard::extend`, `set_index`, `handle_mut_at`).
impl RootKind for Vec<JSVal> {
    fn keep(value: &Self) -> Keep {
        Keep::several(value.iter().map(<JSVal as RootKind>::keep).collect())
    }
}

impl RootKind for PropertyDescriptor {
    fn keep(value: &Self) -> Keep {
        // SAFETY: a value in a slot is live, by the rules of rooting.
        let (getter, setter) =
            unsafe { (Keep::object(value.getter_), Keep::object(value.setter_)) };
        Keep::several(vec![
            <JSVal as RootKind>::keep(&value.value_),
            getter,
            setter,
        ])
    }
}

impl<T: Rootable> RootKind for T {
    fn keep(_: &Self) -> Keep {
        // What a `Rootable` struct points at is kept alive by its own `Heap` fields.
        Keep::nothing()
    }
}

/// A value that has a safe starting value, for `rooted!(… let x: T)` and for `Heap::default`.
pub trait GCMethods: RootKind + Copy {
    /// The starting value: null, or `undefined`.
    ///
    /// # Safety
    /// The value must not point at anything.
    unsafe fn initial() -> Self;
}

impl GCMethods for *mut JSObject {
    unsafe fn initial() -> Self {
        ptr::null_mut()
    }
}

impl GCMethods for *mut JSString {
    unsafe fn initial() -> Self {
        ptr::null_mut()
    }
}

impl GCMethods for JSVal {
    unsafe fn initial() -> Self {
        JSVal::default()
    }
}

impl GCMethods for jsid {
    unsafe fn initial() -> Self {
        jsid::default()
    }
}

// `Traceable` is Boa's `Trace`, imported at the top (decision D2 of
// `docs/design/boa-swap/milestone-2.md`). On SpiderMonkey it is the trait with `trace(&self,
// *mut JSTracer)`. A type that sits in an object of Boa's collector reports what it holds to
// the three methods of `Trace`; `Heap`, `Rooted` and `Keep` do, each with the one counted handle
// they hold. `js::custom_trace!` and `js::impl_finalize!` write the methods and the `Finalize`
// that the trait needs, from the same text as on SpiderMonkey.
//
// The `Traceable` of the first slice, which had the method of SpiderMonkey's signature and which
// Boa's collector never called, is gone: nothing could hold both, and it left `Traceable` and
// `Trace` as two traits that code had to implement twice (milestone 2, section 3, item 4).

/// Marks a struct that `rooted!` may hold. Its fields are `Heap`s, which hold their own counted
/// handles.
pub trait Rootable: Traceable + Sized {}

impl<T: Rootable> Rootable for Option<T> {}

impl<T: Traceable> Rootable for Vec<T> {}

impl<T: Traceable> Rootable for Box<T> {}

/// A value in a rooting slot, with the counted handle that keeps what it points at alive.
#[repr(C)]
pub struct Rooted<T: RootKind> {
    // Must stay the first field: a handle points at it, and `MutableHandle::set` finds the
    // whole slot from that address.
    pub(crate) value: T,
    keep: Keep,
}

impl<T: RootKind> Finalize for Rooted<T> {
    boa_gc::empty_finalize!();
}

// SAFETY: the one handle that a slot holds is in `keep`. `value` is a pointer or a number and
// keeps nothing alive.
unsafe impl<T: RootKind> Trace for Rooted<T> {
    unsafe fn trace(&self, tracer: &mut Tracer) {
        // SAFETY: as for the caller, which is the collector.
        unsafe { Trace::trace(&self.keep, tracer) }
    }

    unsafe fn trace_non_roots(&self) {
        // SAFETY: as above.
        unsafe { Trace::trace_non_roots(&self.keep) }
    }

    fn run_finalizer(&self) {
        boa_gc::finalize_one(self);
        Trace::run_finalizer(&self.keep);
    }
}

impl<T: RootKind> Rooted<T> {
    /// A slot holding `initial`.
    pub fn new_unrooted(initial: T) -> Rooted<T> {
        Rooted {
            keep: T::keep(&initial),
            value: initial,
        }
    }

    pub(crate) fn set_value(&mut self, value: T) {
        // The new handle is made before the old one is let go.
        let keep = T::keep(&value);
        self.keep = keep;
        self.value = value;
        // If this slot's value is a raw value root (`AddRawValueRoot`), the root follows it.
        roots::follow(&raw const self.value as usize, || T::keep(&self.value));
    }
}

impl<T> Rooted<Vec<T>>
where
    Vec<T>: RootKind,
{
    /// Takes a counted handle for each item again, after an item was written through a pointer.
    pub(crate) fn keep_items(&mut self) {
        let keep = <Vec<T> as RootKind>::keep(&self.value);
        self.keep = keep;
        roots::follow(&raw const self.value as usize, || {
            <Vec<T> as RootKind>::keep(&self.value)
        });
    }
}

/// `rooted!` puts the value in a slot of the stack frame and this guard puts the slot to use.
/// Example: `rooted!(&in(cx) let x = UndefinedValue());`.
pub struct RootedGuard<'a, T: 'a + RootKind> {
    root: *mut Rooted<T>,
    anchor: PhantomData<&'a mut Rooted<T>>,
}

impl<'a, T: 'a + RootKind> RootedGuard<'a, T> {
    /// Fills the slot with `initial`. `rooted!` is the better way to call this.
    pub fn new(_cx: *mut RawJSContext, root: &'a mut MaybeUninit<Rooted<T>>, initial: T) -> Self {
        let root: *mut Rooted<T> = root.write(Rooted::new_unrooted(initial));
        RootedGuard {
            root,
            anchor: PhantomData,
        }
    }

    /// A handle to the value.
    pub fn handle(&'a self) -> Handle<'a, T> {
        // SAFETY: the slot is a rooting slot.
        unsafe { Handle::from_marked_location(self.as_ptr()) }
    }

    /// A mutable handle to the value.
    pub fn handle_mut(&'_ mut self) -> MutableHandle<'_, T> {
        // SAFETY: the slot is a rooting slot.
        unsafe { MutableHandle::from_marked_location(self.as_ptr()) }
    }

    /// A pointer to the value in the slot.
    pub fn as_ptr(&self) -> *mut T {
        // SAFETY: `root` points into a live allocation.
        unsafe { &raw mut (*self.root).value }
    }

    /// A reference to the value. No collection can run while it is alive, because it borrows the
    /// `NoGC` token.
    pub fn as_ref<'s: 'r, 'cx: 'r, 'r>(&'s self, _no_gc: &'cx NoGC) -> &'r T
    where
        'a: 's,
    {
        // SAFETY: the slot is alive for `'a`.
        unsafe { &*self.as_ptr() }
    }

    /// The value.
    pub fn get(&self) -> T
    where
        T: Copy,
    {
        *self.deref()
    }

    /// Replaces the value, and with it what is kept alive.
    pub fn set(&mut self, value: T) {
        // SAFETY: `root` points at the slot that `new` filled.
        unsafe { (*self.root).set_value(value) }
    }
}

impl<'a, T: 'a + RootKind> Deref for RootedGuard<'a, T> {
    type Target = T;

    fn deref(&self) -> &T {
        // SAFETY: `root` points at the slot that `new` filled.
        unsafe { &(*self.root).value }
    }
}

impl<'a, T: 'a + RootKind> Drop for RootedGuard<'a, T> {
    fn drop(&mut self) {
        // SAFETY: `root` points at the slot that `new` filled, and this is its only drop.
        unsafe { ptr::drop_in_place(self.root) }
    }
}

/// A vector of values in a rooting slot, as `mozjs`'s `RootedGuard<Vec<T>>` is for any `T` with `Vec<T>: RootKind`:
/// the arguments of a call (`rooted!(&in(cx) let mut argv = vec![])`, a vector of values), or a vector of traceable
/// items (`rooted!(&in(cx) let mut filled = Vec::new())`). One impl for both, as `mozjs` has: with two, a call on
/// a slot whose item type is not known yet (`vec![]`, then `argv.extend(…)`) would find both and be refused.
///
/// What an item points at is kept alive in one of two ways. A traceable item (a `Heap`, a `Dom`, a struct of them)
/// holds its own counted handles; `Vec<T>: RootKind` then asks for nothing, and `keep_items` has nothing to take.
/// A `JSVal` is a bare value: the slot takes a counted handle for each (`RootKind for Vec<JSVal>`), and each
/// method that changes an item has it taken again.
impl<'a, T> RootedGuard<'a, Vec<T>>
where
    Vec<T>: RootKind,
{
    /// Adds `value` at the end.
    pub fn push(&mut self, value: T) {
        // SAFETY: the slot is a rooting slot, and nothing else borrows it while this runs.
        let slot = unsafe { &mut *self.root };
        slot.value.push(value);
        slot.keep_items();
    }

    /// Adds `iterator`'s values at the end.
    pub fn extend(&mut self, iterator: impl Iterator<Item = T>) {
        // SAFETY: as for `push`.
        let slot = unsafe { &mut *self.root };
        slot.value.extend(iterator);
        slot.keep_items();
    }

    /// Replaces the value at `index`.
    pub fn set_index(&mut self, index: usize, value: T) {
        // SAFETY: as for `push`.
        let slot = unsafe { &mut *self.root };
        slot.value[index] = value;
        slot.keep_items();
    }

    /// A handle to the value at `index`.
    pub fn handle_at(&'_ self, index: usize) -> Handle<'_, T> {
        assert!(index < self.len());
        // SAFETY: the item is in the buffer of the vector in the slot, which is alive as long as `self`.
        unsafe { Handle::from_marked_location(self.deref().as_ptr().add(index)) }
    }

    /// Empties the vector and gives its values.
    pub fn take(&'_ mut self) -> Vec<T> {
        // SAFETY: as for `push`.
        let slot = unsafe { &mut *self.root };
        let values = std::mem::take(&mut slot.value);
        slot.keep_items();
        values
    }
}

impl<'a> RootedGuard<'a, Vec<JSVal>> {
    /// A mutable handle to the value at `index`: a value written through it is kept alive, as one written
    /// through the handle of a slot is.
    pub fn handle_mut_at(&'_ mut self, index: usize) -> MutableHandle<'_, JSVal> {
        assert!(index < self.len());
        // SAFETY: the item is in the buffer of the vector in the slot, which is alive as long as `self`;
        // `self.root` is the slot that holds the vector.
        unsafe {
            let slot = &mut *self.root;
            MutableHandle {
                ptr: NonNull::new_unchecked(slot.value.as_mut_ptr().add(index)),
                element_of: NonNull::new(self.root),
                anchor: PhantomData,
            }
        }
    }
}

/// A read-only handle to a value that is held in a rooting slot.
pub struct Handle<'a, T: 'a> {
    ptr: NonNull<T>,
    _phantom: PhantomData<&'a T>,
}

impl<T> Clone for Handle<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Handle<'_, T> {}

/// A handle through which the value in a rooting slot can be replaced.
pub struct MutableHandle<'a, T: 'a> {
    ptr: NonNull<T>,
    /// The slot of the vector that this value is an item of (`RootedGuard::<Vec<JSVal>>::handle_mut_at`), which
    /// keeps its items alive and must be told when one is written.
    element_of: Option<NonNull<Rooted<Vec<JSVal>>>>,
    anchor: PhantomData<&'a mut T>,
}

/// A handle to an object pointer.
pub type HandleObject<'a> = Handle<'a, *mut JSObject>;
/// A handle to a string pointer.
pub type HandleString<'a> = Handle<'a, *mut JSString>;
/// A handle to a value.
pub type HandleValue<'a> = Handle<'a, JSVal>;
/// A mutable handle to an object pointer.
pub type MutableHandleObject<'a> = MutableHandle<'a, *mut JSObject>;
/// A mutable handle to a string pointer.
pub type MutableHandleString<'a> = MutableHandle<'a, *mut JSString>;
/// A mutable handle to a value.
pub type MutableHandleValue<'a> = MutableHandle<'a, JSVal>;
/// A handle to the key of a property.
pub type HandleId<'a> = Handle<'a, jsid>;
/// A mutable handle to the key of a property.
pub type MutableHandleId<'a> = MutableHandle<'a, jsid>;

impl Handle<'static, JSVal> {
    /// A handle to `null`, for a value that is not there (`mozjs`'s `HandleValue::null()`).
    pub fn null() -> Self {
        // SAFETY: a static is a location that lives for ever, and a read-only handle never looks for a counted
        // handle beside the value; `null` points at nothing.
        unsafe { Handle::from_marked_location(&raw const NULL_VALUE) }
    }

    /// A handle to `undefined` (`mozjs`'s `HandleValue::undefined()`).
    pub fn undefined() -> Self {
        // SAFETY: as for `null`.
        unsafe { Handle::from_marked_location(&raw const UNDEFINED_VALUE) }
    }
}

impl<'a, T> Handle<'a, T> {
    /// A handle from the handle that `Heap::handle` gives. On SpiderMonkey that is a raw handle of the C++
    /// interface and this makes the safe one of it; Boa's `Heap::handle` gives this type already, so the
    /// function is the identity, and the code that calls it is one text for both engines.
    pub fn from_raw(handle: Handle<'a, T>) -> Self {
        handle
    }

    /// The value.
    pub fn get(&self) -> T
    where
        T: Copy,
    {
        // SAFETY: a handle points at a live slot.
        unsafe { *self.ptr.as_ptr() }
    }

    /// A reference to the value. No collection can run while it is alive.
    pub fn as_ref<'s: 'r, 'cx: 'r, 'r>(&'s self, _no_gc: &'cx NoGC) -> &'r T
    where
        'a: 's,
    {
        // SAFETY: a handle points at a live slot.
        unsafe { self.ptr.as_ref() }
    }

    /// A handle to the value at `ptr`.
    ///
    /// # Safety
    /// On SpiderMonkey `ptr` may be any location that the collector knows about. Here it must be
    /// the value of a rooting slot of this stand-in (a `rooted!` variable, a `Heap`), because a
    /// mutable handle has to find the counted handle next to the value.
    pub unsafe fn from_marked_location(ptr: *const T) -> Self {
        Handle {
            ptr: NonNull::new(ptr.cast_mut()).expect("a handle needs a location"),
            _phantom: PhantomData,
        }
    }
}

impl<'a, T> Deref for Handle<'a, T> {
    type Target = T;

    fn deref(&self) -> &T {
        // SAFETY: a handle points at a live slot.
        unsafe { self.ptr.as_ref() }
    }
}

impl<'a, T> MutableHandle<'a, T> {
    /// A mutable handle to the value at `ptr`.
    ///
    /// # Safety
    /// As for [`Handle::from_marked_location`].
    pub unsafe fn from_marked_location(ptr: *mut T) -> Self {
        MutableHandle {
            ptr: NonNull::new(ptr).expect("a handle needs a location"),
            element_of: None,
            anchor: PhantomData,
        }
    }

    /// A read-only handle to the same value.
    pub fn handle(&self) -> Handle<'a, T> {
        // SAFETY: this handle was made from a rooting slot.
        unsafe { Handle::from_marked_location(self.ptr.as_ptr()) }
    }

    /// The value.
    pub fn get(&self) -> T
    where
        T: Copy,
    {
        // SAFETY: a handle points at a live slot.
        unsafe { *self.ptr.as_ptr() }
    }

    /// Replaces the value, and with it what is kept alive.
    pub fn set(&mut self, value: T)
    where
        T: RootKind + Copy,
    {
        if let Some(owner) = self.element_of {
            // SAFETY: the handle was made by `handle_mut_at` of the guard of `owner`, which is alive and
            // holds the item that `ptr` points at, in the buffer of its vector.
            unsafe {
                *self.ptr.as_ptr() = value;
                (*owner.as_ptr()).keep_items();
            }
            return;
        }
        // SAFETY: a mutable handle points at the `value` field of a `Rooted<T>`, which is the
        // first field of a `repr(C)` struct, so the address is that of the whole slot.
        unsafe { (*self.ptr.as_ptr().cast::<Rooted<T>>()).set_value(value) }
    }

    /// A reference to the value. No collection can run while it is alive.
    pub fn as_ref<'s: 'r, 'cx: 'r, 'r>(&'s self, _no_gc: &'cx NoGC) -> &'r T
    where
        'a: 's,
    {
        // SAFETY: a handle points at a live slot.
        unsafe { self.ptr.as_ref() }
    }

    /// A copy with a shorter lifetime that borrows this one, so that a mutable handle can be
    /// passed on and used again.
    pub fn reborrow<'b>(&'b mut self) -> MutableHandle<'b, T>
    where
        'a: 'b,
    {
        MutableHandle {
            ptr: self.ptr,
            element_of: self.element_of,
            anchor: PhantomData,
        }
    }
}

impl<'a, T> Deref for MutableHandle<'a, T> {
    type Target = T;

    fn deref(&self) -> &T {
        // SAFETY: a handle points at a live slot.
        unsafe { self.ptr.as_ref() }
    }
}

/// A value in a struct, as SpiderMonkey's `Heap<T>`. It holds the counted handle itself, so it
/// keeps what it points at alive wherever the struct lives, and lets it go when it is dropped or
/// set to something else.
#[repr(C)]
pub struct Heap<T: GCMethods + Copy> {
    slot: UnsafeCell<Rooted<T>>,
}

impl<T: GCMethods + Copy> Heap<T> {
    /// A boxed `Heap` holding `value`.
    pub fn boxed(value: T) -> Box<Heap<T>> {
        let boxed = Box::new(Heap::default());
        boxed.set(value);
        boxed
    }

    /// Replaces the value.
    pub fn set(&self, value: T) {
        // SAFETY: nothing else borrows the slot while a `Heap` method runs.
        unsafe { (*self.slot.get()).set_value(value) }
    }

    /// The value.
    pub fn get(&self) -> T {
        // SAFETY: nothing else borrows the slot while a `Heap` method runs.
        unsafe { (*self.slot.get()).value }
    }

    /// A pointer to the value. Writing through it skips the counted handle: use `set`.
    pub fn get_unsafe(&self) -> *mut T {
        // SAFETY: the slot is alive as long as `self`.
        unsafe { &raw mut (*self.slot.get()).value }
    }

    /// A handle to the value.
    ///
    /// # Safety
    /// As on SpiderMonkey, the `Heap` must itself be reachable by the collector, here by being
    /// alive, and must not be moved or dropped while the handle is in use.
    pub unsafe fn handle(&self) -> Handle<'_, T> {
        // SAFETY: the value of a `Heap` is the value of a rooting slot.
        unsafe { Handle::from_marked_location(self.get_unsafe()) }
    }
}

impl<T: GCMethods + Copy> Default for Heap<T> {
    fn default() -> Self {
        Heap {
            // SAFETY: the starting value points at nothing.
            slot: UnsafeCell::new(Rooted::new_unrooted(unsafe { T::initial() })),
        }
    }
}

impl<T: GCMethods + Copy + PartialEq> PartialEq for Heap<T> {
    fn eq(&self, other: &Self) -> bool {
        self.get() == other.get()
    }
}

/// Prints the value that the `Heap` holds, as the `Heap` of `mozjs` (a struct that derives `Debug`) prints its
/// one field. `script` derives `Debug` for structs that hold a `Box<Heap<JSVal>>` (`ValueWithSize`).
impl<T: GCMethods + Copy + fmt::Debug> fmt::Debug for Heap<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Heap").field(&self.get()).finish()
    }
}

impl<T: GCMethods + Copy> Finalize for Heap<T> {
    boa_gc::empty_finalize!();
}

// SAFETY: the one handle that a `Heap` holds is the one in its slot, and it is reported. A `Heap`
// inside an object of Boa's collector is then not a root: it keeps its target alive only while
// the object is alive. A `Heap` outside the collector is traced by nothing and is a root.
unsafe impl<T: GCMethods + Copy> Trace for Heap<T> {
    unsafe fn trace(&self, tracer: &mut Tracer) {
        // SAFETY: nothing else borrows the slot while the collector runs; the rest is as for
        // the caller.
        unsafe { Trace::trace(&*self.slot.get(), tracer) }
    }

    unsafe fn trace_non_roots(&self) {
        // SAFETY: as above.
        unsafe { Trace::trace_non_roots(&*self.slot.get()) }
    }

    fn run_finalizer(&self) {
        boa_gc::finalize_one(self);
        // SAFETY: nothing else borrows the slot while the collector runs.
        Trace::run_finalizer(unsafe { &*self.slot.get() });
    }
}

impl<T: Trace + 'static> Finalize for RootedTraceableBox<T> {
    boa_gc::empty_finalize!();
}

// SAFETY: the one thing that a `RootedTraceableBox` owns is its contents, and each method hands the
// call on to them, as `Box<T>` does in Boa. So a box outside Boa's heap is traced by nothing and
// whatever handles it holds are roots; a box that is a field of an object in the collector reports
// its contents with the object, and they are not roots there, and are given back when the object
// is dropped. SpiderMonkey roots the box wherever it is; see the pull request's list of
// differences.
unsafe impl<T: Trace + 'static> Trace for RootedTraceableBox<T> {
    unsafe fn trace(&self, tracer: &mut Tracer) {
        // SAFETY: as for the caller, which is the collector.
        unsafe { Trace::trace(&**self, tracer) }
    }

    unsafe fn trace_non_roots(&self) {
        // SAFETY: as above.
        unsafe { Trace::trace_non_roots(&**self) }
    }

    fn run_finalizer(&self) {
        boa_gc::finalize_one(self);
        Trace::run_finalizer(&**self);
    }
}

/// Roots a value for the rest of the scope, as SpiderMonkey's macro of the same name.
///
/// `rooted!(&in(cx) let x = value);` and `rooted!(&in(cx) let x: Type);` are supported, with
/// `let mut` as well.
#[macro_export]
macro_rules! rooted {
    (&in($cx:expr) $($t:tt)*) => {
        $crate::rooted!(in(unsafe { $cx.raw_cx_no_gc() }) $($t)*);
    };
    (in($cx:expr) let $($var:ident)+ = $init:expr) => {
        let mut __root = ::std::mem::MaybeUninit::uninit();
        let $($var)+ = $crate::gc::RootedGuard::new($cx, &mut __root, $init);
    };
    (in($cx:expr) let $($var:ident)+: $type:ty = $init:expr) => {
        let mut __root = ::std::mem::MaybeUninit::uninit();
        let $($var)+: $crate::gc::RootedGuard<$type> =
            $crate::gc::RootedGuard::new($cx, &mut __root, $init);
    };
    (in($cx:expr) let $($var:ident)+: $type:ty) => {
        let mut __root = ::std::mem::MaybeUninit::uninit();
        // SAFETY: the starting value points at nothing.
        let $($var)+: $crate::gc::RootedGuard<$type> = $crate::gc::RootedGuard::new(
            $cx,
            &mut __root,
            unsafe { <$type as $crate::gc::GCMethods>::initial() },
        );
    };
}
