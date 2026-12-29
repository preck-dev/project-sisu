// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `Reflector<T>`: what a DOM object keeps of its wrappers.
//!
//! This is the counterpart of `components/script_bindings/reflector.rs`. A DOM object starts
//! with a `Reflector` (Servo's `#[dom_struct]` puts it first, and so will the one of issue 10).
//! On SpiderMonkey the reflector holds the one JavaScript object that owns the DOM object. Here
//! the DOM object lives in Boa's collector and owns its wrappers, one for each world
//! ([`wrap`](super::wrap)); the reflector is where it holds them.
//!
//! - The page world's wrapper is in a slot of its own, a `Heap<*mut JSObject>`, so that
//!   [`Reflector::get_jsobject`] is one load and needs no context (decision D4 of
//!   `docs/design/boa-swap/milestone-2.md`).
//! - The wrappers of the other worlds are in a small table, empty until a second world asks.
//! - The size of the Rust memory that hangs off the object is put into the collector's count
//!   with `external_memory` (topic `gc-external-memory` of the fork), so that a page that holds
//!   large buffers is collected often enough.
//!
//! # What is different from `reflector.rs`
//!
//! - **The object is not given to the reflector; the reflector's owner is the collector.** The
//!   wrapper is made by [`MaybeUnreflectedDom::reflect_in_realm`](super::MaybeUnreflectedDom)
//!   and not by generated code, so `MutDomObject::init_reflector` has no counterpart for the
//!   normal case. [`Reflector::init_reflector`] is there for an object that code made itself
//!   (the proxy of `WindowProxy`, say).
//! - **`rust_size` is what the allocation does not hold.** On SpiderMonkey the DOM object is in
//!   a `Box`, so `size_of::<D>() + size_of::<Box<D>>()` is Rust memory that the engine cannot
//!   see. Here the allocation is in the collector, which counts its size already (header,
//!   table pointer and value), so counting `D` again would count it twice. `rust_size` is the
//!   associated memory, `AssociatedMemory`'s number, and nothing else; the argument stays so
//!   that calls read as before.
//! - **The bytes are given back by the reflector's `Drop`,** and by `drop_memory` if that is
//!   called first. SpiderMonkey's finalizer must call `drop_memory`; forgetting it there leaves
//!   a count that is too high for good. Here forgetting costs nothing, because the reflector
//!   knows what it has counted.
//! - **There is no `set_jsobject` that takes any pointer.** The pointer is the wrapper's own
//!   address, so nothing has to find it again; the slot holds the pointer and a counted handle.

use std::cell::Cell;

use boa_gc::{Finalize, GcRefCell, Trace, Tracer, external_memory};

use super::inherit::DomStruct;
use crate::boa::gc::{GCMethods, Handle, Heap};
use crate::boa::jsapi::JSObject;

/// The number of the page's world: the world whose wrapper has the slot of its own.
pub const PAGE_WORLD: u32 = 0;

/// What a DOM object says about the Rust memory that hangs off it, beside the object itself.
/// Servo's `AssociatedMemorySize`.
pub trait AssociatedMemorySize: Default + 'static {
    /// The number of bytes.
    fn size(&self) -> usize;
}

impl AssociatedMemorySize for () {
    fn size(&self) -> usize {
        0
    }
}

/// A DOM object whose associated memory changes: a `Cell` of the number of bytes.
#[derive(Default)]
pub struct AssociatedMemory(Cell<usize>);

impl AssociatedMemorySize for AssociatedMemory {
    fn size(&self) -> usize {
        self.0.get()
    }
}

/// One wrapper of a world other than the page's.
#[derive(Trace, Finalize)]
struct OtherWorld {
    #[unsafe_ignore_trace]
    world: u32,
    object: Heap<*mut JSObject>,
}

/// The part of every reflector that does not depend on the kind of associated memory: the
/// wrappers, the prototype id, and the bytes that have been counted.
///
/// It is public because a handle to any DOM object can be read as a handle to its `ReflectorBase`
/// (every DOM object starts with a `Reflector`, which starts with this), and that is what a
/// wrapper's data holds: one type for every kind of object.
#[repr(C)]
#[derive(Trace, Finalize)]
pub struct ReflectorBase {
    /// The page world's wrapper.
    object: Heap<*mut JSObject>,
    /// The wrappers of the other worlds: empty (and not allocated) until one is made.
    others: GcRefCell<Vec<OtherWorld>>,
    /// Cached prototype ID for fast type checks, as in Servo. `u16::MAX` until set.
    #[unsafe_ignore_trace]
    proto_id: Cell<u16>,
    /// The bytes that this reflector has put into the collector's count of external memory.
    counted: Counted,
}

/// The bytes that a reflector has put into the collector's count, which it gives back when it
/// is dropped. They are a field of their own, because a struct that derives `Trace` cannot
/// have a `Drop` (the derive writes one), and a field of a type with no handles in it can.
struct Counted(Cell<usize>);

impl Finalize for Counted {
    boa_gc::empty_finalize!();
}

// SAFETY: a number of bytes holds no handle of the collector.
unsafe impl Trace for Counted {
    boa_gc::empty_trace!();
}

impl Drop for Counted {
    fn drop(&mut self) {
        // The collector frees the object, or the thread ends: give back what was counted.
        // `external_memory` may be called from here (and from a finalizer).
        let counted = self.0.replace(0);
        if counted != 0 {
            external_memory::subtract(counted);
        }
    }
}

// SAFETY: `ReflectorBase` is `#[repr(C)]`, is aligned to 8, and is never made on its own: it is
// the start of a `Reflector`, in a DOM object that `Dom::new` has put in the collector.
unsafe impl DomStruct for ReflectorBase {}

impl ReflectorBase {
    fn new() -> ReflectorBase {
        ReflectorBase {
            object: Heap::default(),
            others: GcRefCell::new(Vec::new()),
            proto_id: Cell::new(u16::MAX),
            counted: Counted(Cell::new(0)),
        }
    }

    /// The cached prototype id.
    pub fn proto_id(&self) -> u16 {
        self.proto_id.get()
    }

    /// The wrapper of `world`, or null if there is none.
    pub(super) fn wrapper(&self, world: u32) -> *mut JSObject {
        if world == PAGE_WORLD {
            return self.object.get();
        }
        self.others
            .borrow()
            .iter()
            .find(|other| other.world == world)
            .map_or(std::ptr::null_mut(), |other| other.object.get())
    }

    /// Records `object` as the wrapper of `world`, which has none yet.
    pub(super) fn set_wrapper(&self, world: u32, object: *mut JSObject) {
        assert!(!object.is_null(), "a wrapper is not null");
        if world == PAGE_WORLD {
            assert!(self.object.get().is_null(), "the page world has a wrapper");
            self.object.set(object);
            return;
        }
        let mut others = self.others.borrow_mut();
        assert!(
            others.iter().all(|other| other.world != world),
            "world {world} has a wrapper"
        );
        let slot = Heap::default();
        slot.set(object);
        others.push(OtherWorld {
            world,
            object: slot,
        });
    }

    /// Sets what is counted as this object's external memory to `bytes`.
    fn set_counted(&self, bytes: usize) {
        let old = self.counted.0.replace(bytes);
        external_memory::subtract(old);
        external_memory::add(bytes);
    }
}

/// A struct to store a reference to the wrappers of a DOM object. Servo's `Reflector`.
///
/// It is `#[repr(C)]` and starts with a [`ReflectorBase`], so that a handle to any DOM object
/// can be read as a handle to its base ([`DomObject`]).
#[repr(C)]
pub struct Reflector<T = ()> {
    base: ReflectorBase,
    /// Associated memory size (of the Rust side), for the collector's count.
    size: T,
}

impl<T> Finalize for Reflector<T> {
    boa_gc::empty_finalize!();
}

// SAFETY: the one thing in a reflector that holds handles is its base, and each method hands
// the call on to it. `size` is a number of bytes.
unsafe impl<T: 'static> Trace for Reflector<T> {
    unsafe fn trace(&self, tracer: &mut Tracer) {
        // SAFETY: as for the caller, which is the collector.
        unsafe { Trace::trace(&self.base, tracer) }
    }

    unsafe fn trace_non_roots(&self) {
        // SAFETY: as above.
        unsafe { Trace::trace_non_roots(&self.base) }
    }

    fn run_finalizer(&self) {
        boa_gc::finalize_one(self);
        Trace::run_finalizer(&self.base);
    }
}

// SAFETY: a reflector is `#[repr(C)]`, aligned to 8, and only ever made as the start of a DOM
// object, which `Dom::new` puts into the collector.
unsafe impl<T: AssociatedMemorySize> DomStruct for Reflector<T> {}

impl<T> PartialEq for Reflector<T> {
    fn eq(&self, other: &Reflector<T>) -> bool {
        self.base.object.get() == other.base.object.get()
    }
}

impl<T> Reflector<T> {
    /// The page world's wrapper, as a handle. It is null until the object is reflected.
    ///
    /// This takes no context: the slot is a `Heap`, which keeps its wrapper alive for as long
    /// as the DOM object is alive, and the caller holds the object.
    #[inline]
    pub fn get_jsobject(&self) -> Handle<'_, *mut JSObject> {
        // SAFETY: the `Heap` is a member of an object that the caller holds (it has a `&self`),
        // and the object is in the collector, which does not move it.
        unsafe { self.base.object.handle() }
    }

    /// Get the cached prototype ID.
    #[inline]
    pub fn proto_id(&self) -> u16 {
        self.base.proto_id()
    }

    /// The slot of the page world's wrapper, for code that roots a handle to it.
    pub fn rootable(&self) -> &Heap<*mut JSObject> {
        &self.base.object
    }

    /// The part that does not depend on `T`.
    pub fn base(&self) -> &ReflectorBase {
        &self.base
    }

    /// Initializes the page world's slot with an object that code made itself, and counts
    /// the associated memory. May be called only once, and not for an object that has a wrapper.
    ///
    /// `D` is the type of the DOM object that holds this reflector: Servo's
    /// `MutDomObject::init_reflector::<D>` is called with it (`#[dom_struct]` writes the call with
    /// the type argument). Servo counts `size_of::<D>()` as associated memory; here the object
    /// is in the collector, which counts its size already, so `D` is not used (see
    /// [`Reflector::rust_size`]).
    ///
    /// An object set this way has no wrapper data, so [`unwrap_dom`](super::unwrap_dom) does not
    /// find the DOM object in it.
    ///
    /// # Safety
    /// `object` must point to a live object of the engine that was made by this crate.
    pub unsafe fn init_reflector<D>(&self, object: *mut JSObject)
    where
        T: AssociatedMemorySize,
    {
        self.base.set_wrapper(PAGE_WORLD, object);
        self.base.set_counted(self.size.size());
    }

    /// As [`Reflector::init_reflector`], and does not count the associated memory. Servo's
    /// `MutDomObject::init_reflector_without_associated_memory`.
    ///
    /// # Safety
    /// `object` must point to a live object of the engine that was made by this crate.
    pub unsafe fn init_reflector_without_associated_memory(&self, object: *mut JSObject) {
        self.base.set_wrapper(PAGE_WORLD, object);
    }
}

impl<T: AssociatedMemorySize> Reflector<T> {
    /// Create an uninitialized `Reflector`.
    // These are used by the bindings and do not need `default()` functions.
    #[expect(clippy::new_without_default)]
    pub fn new() -> Reflector<T> {
        Reflector {
            base: ReflectorBase::new(),
            size: T::default(),
        }
    }

    /// The Rust memory that hangs off the object `d`, and that the collector cannot see: the
    /// associated memory. `d` is not counted, because it is in the collector's allocation (see
    /// the module's documentation). The argument is there so that calls read as Servo's.
    pub fn rust_size<D>(&self, _: &D) -> usize {
        self.size.size()
    }

    /// Takes the associated memory back out of the collector's count. It is called by the
    /// reflector's `Drop` as well, so a DOM object that does not call it loses nothing.
    pub fn drop_memory<D>(&self, _: &D) {
        self.base.set_counted(0);
    }

    /// Puts the associated memory into the collector's count. Called when the object is
    /// reflected.
    pub(super) fn count_memory<D>(&self, d: &D) {
        self.base.set_counted(self.rust_size(d));
    }
}

impl Reflector<AssociatedMemory> {
    /// Update the associated memory size. The next allocation in the collector collects, if the
    /// count with the new size is above the collector's threshold.
    pub fn update_memory_size<D>(&self, d: &D, new_size: usize) {
        if self.size.size() == new_size {
            return;
        }
        self.size.0.set(new_size);
        self.base.set_counted(self.rust_size(d));
    }
}

/// The type that sets the prototype id of a DOM object before it is reflected. Servo's
/// `PrototypeInitializer`; the id is a `u16` here because the generated enum `PrototypeList::ID`
/// does not exist yet.
pub trait PrototypeInitializer {
    /// Sets the prototype id.
    fn set_proto_id(&mut self, id: u16);
}

impl<T: AssociatedMemorySize> PrototypeInitializer for Reflector<T> {
    #[inline]
    fn set_proto_id(&mut self, id: u16) {
        self.base.proto_id.set(id);
    }
}

/// The prototype id of a DOM interface. Servo's `HasPrototype`.
pub trait HasPrototype {
    /// The id of the interface's prototype in the table of each world.
    const PROTOTYPE_ID: u16;
}

/// Returns a handle to a `Heap` member of a reflected DOM object. Servo's `rooted_heap_handle`.
/// The callback is a projection: it must return a reference to a `Heap` member of the object.
pub fn rooted_heap_handle<'a, T: DomStruct, U: GCMethods + Copy>(
    object: &'a T,
    f: impl Fn(&'a T) -> &'a Heap<U>,
) -> Handle<'a, U> {
    // SAFETY: a `Heap` that is a member of a DOM object is reachable by the collector for as
    // long as the object is, and an object that a `&T` points at is in the collector, held by
    // the caller, which does not move it.
    unsafe { f(object).handle() }
}

/// A DOM object: a struct in the collector that starts with a [`Reflector`]. Servo's
/// `DomObject`.
///
/// # Safety
///
/// An implementation promises two things. `#[dom_struct]` writes `DomStruct` (issue 10); the
/// binding generator writes this trait and `Inherits`, because `derives` needs the range of
/// prototype ids that descend from the interface (Servo's `PROTO_FIRST` and `PROTO_LAST`).
///
/// - **The reflector is at offset 0.** The struct is `#[repr(C)]` and its first field is a
///   `Reflector<Self::ReflectorType>`, or a struct that starts with one (the parent), and
///   [`DomObject::reflector`] returns it. A handle to the object can then be read as a handle
///   to its [`ReflectorBase`], which is what a wrapper's data holds.
/// - **[`derives`](DomObject::derives) is right.** It returns true for the prototype id of
///   `Self` and of every interface derived from it, and for no other. A wrong `true` lets a
///   handle be read as a type it is not.
pub unsafe trait DomObject: DomStruct {
    /// The kind of associated memory.
    type ReflectorType: AssociatedMemorySize;

    /// Returns the receiver's reflector.
    fn reflector(&self) -> &Reflector<Self::ReflectorType>;

    /// Whether an object whose prototype id is `proto_id` is a `Self`, or derived from it.
    /// Servo's `IDLInterface::derives`.
    fn derives(proto_id: u16) -> bool;
}

// SAFETY: a reflector is its own start, and every object derives from it.
unsafe impl<T: AssociatedMemorySize> DomObject for Reflector<T> {
    type ReflectorType = T;

    fn reflector(&self) -> &Reflector<T> {
        self
    }

    fn derives(_: u16) -> bool {
        true
    }
}
