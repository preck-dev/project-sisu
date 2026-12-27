// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Weak references to DOM objects, on Boa's `WeakGc`. Issue 12 of
//! `docs/design/boa-swap/milestone-2.md`; the design is in `docs/design/boa-swap/weak-refs.md`.
//!
//! This is the counterpart of `components/script_bindings/weakref.rs` (`WeakRef`,
//! `WeakReferenceable`) and of `components/script/dom/bindings/weakref.rs` (`MutableWeakRef`,
//! `WeakRefVec`, `WeakRefEntry`, `DOMTracker`), with the same names and methods.
//!
//! # How it differs from Servo's
//!
//! - **Any DOM object can be weakly referenced.** Servo's weak reference is an `Rc`'s `Weak`,
//!   so only an interface that is allocated in an `Rc` can have one (`weakReferenceable` in
//!   `Bindings.conf`), and only its leaf type. Here the allocation is the collector's, and
//!   [`WeakRef::new`] makes the handle again from the reference (`Gc::from_ref`), so an
//!   interface that is not marked can have one, and so can a parent type. [`WeakReferenceable`]
//!   is kept as a marker all the same: the binding generator writes `impl WeakReferenceable
//!   for X {}` for every marked interface, and the 180 bounds `T: WeakReferenceable` compile
//!   unchanged. See the page for what the alternative would cost.
//! - **Nobody sets `None` in a slot when the object is collected.** Servo's object clears its
//!   `WeakBox` when it is finalized (`DOM_WEAK_SLOT`); here the collector clears the ephemeron
//!   that the weak reference is, as it frees the object.
//! - **A list is not cleaned up when it is traced.** Servo's `MutableWeakRef`, `WeakRefVec` and
//!   `DOMTracker` drop their dead references in `trace`. In Boa's `trace` nobody knows yet which
//!   objects are dead: that is what the collection finds out afterwards. So the lists are
//!   cleaned when they are used (`update`, `retain_alive`) and, for a list that only grows,
//!   when it has doubled since the last time ([`WeakRefVec::push`]).
//! - **A dead reference is equal to the dead references of the same address.** See
//!   [`WeakRef`].
//! - **`unrooted` gives a handle.** Servo's returns an `UnrootedDom`, which is issue 11's. See
//!   [`WeakRef::unrooted`].
//!
//! # Not in a `Drop`
//!
//! `root` and `unrooted` give `None` while the collector frees objects, so in the `Drop` of a
//! DOM object. The other methods that look at the collector (`new`, `is_alive`, `==` on a
//! reference) must not be called there. Dropping a `WeakRef` is fine.

use std::hash::{Hash, Hasher};
use std::ops::{Deref, DerefMut};
use std::ptr;

use boa_gc::{Finalize, GcRefCell, Trace, Tracer, WeakGc};

use super::handle::{Dom, DomRoot};
use super::inherit::DomStruct;
use crate::boa::context::NoGC;

/// Marks an interface whose objects may be weakly referenced. Servo's `WeakReferenceable`.
///
/// The binding generator writes the impl for the interfaces marked `weakReferenceable` in
/// `Bindings.conf`. On Boa the mark is not needed for anything (every DOM object can be
/// weakly referenced); it is kept so that the generated code and the bounds of `script` need
/// no change. The trait is not `unsafe`, because nothing here depends on it.
pub trait WeakReferenceable: DomStruct {
    /// Downgrade a DOM object reference to a weak one. Servo's method of the same name.
    ///
    /// Unlike on SpiderMonkey, this does not panic for a parent type: `value` may be the
    /// start of a derived object, and the weak reference is then to the whole object.
    fn downgrade(&self) -> WeakRef<Self> {
        WeakRef::new(self)
    }
}

/// A weak reference to a DOM object. Servo's `WeakRef`.
///
/// It is a `WeakGc`: an ephemeron in the collector's list, which does not keep the object
/// alive and which the collector clears when it frees the object. It is traced like any other
/// handle: in a traced field of a DOM object it is not a root, anywhere else it is one, but
/// only of the ephemeron (a few words), never of the object.
///
/// # Equality and hash
///
/// Two references are equal when they were made from the same object, as on SpiderMonkey
/// (where they share the `Rc`'s allocation), and that stays so after the object is freed.
/// The collector keeps no identity for a freed object, so a `WeakRef` also holds the address
/// that it was made from, and the hash is the hash of that address: it does not change when
/// the object dies, so a reference stays findable in a `HashSet`. Two things follow.
///
/// - A reference to a live object and a dead one of the same address are not equal: the
///   address was reused by a new object.
/// - Two dead references of the same address are equal, though they may have been made from
///   two different objects that were freed one after the other at that address.
///   SpiderMonkey cannot confuse them, because a `Weak` keeps its `Rc`'s allocation. Nothing
///   that Servo does with a dead reference depends on telling them apart: they are skipped
///   (`root` is `None`) and dropped from the list they are in.
pub struct WeakRef<T: WeakReferenceable> {
    weak: WeakGc<T>,
    address: *const T,
}

impl<T: WeakReferenceable> WeakRef<T> {
    /// Create a new weak reference from a `WeakReferenceable` interface instance. Servo's
    /// `WeakRef::new`, which is a convenience wrapper around [`WeakReferenceable::downgrade`].
    pub fn new(value: &T) -> Self {
        // A counted handle for as long as the ephemeron is made: the collector may not free
        // the object between the two steps.
        let strong = Dom::from_ref(value);
        WeakRef {
            weak: WeakGc::new(strong.gc()),
            address: ptr::from_ref(value),
        }
    }

    /// DomRoot a weak reference. Returns `None` if the object was already collected.
    ///
    /// Also `None` while the collector frees objects, so in the `Drop` of a DOM object: the
    /// object of this reference may be one of those that it frees, or has freed (when a thread
    /// ends it frees all of them), and no handle to it may be read (issue #1449).
    pub fn root(&self) -> Option<DomRoot<T>> {
        if !boa_gc::finalizer_safe() {
            return None;
        }
        self.weak
            .upgrade()
            .map(|handle| DomRoot::from(Dom::from_gc(handle)))
    }

    /// The object, if it is still alive, for a caller that holds the [`NoGC`] token.
    ///
    /// Servo's returns an `UnrootedDom<'a, T>`, a reference that is valid for as long as no
    /// collection can run. That type is issue 11's. Until it is there, this returns a handle
    /// (a count up and down, about 2 ns). A reference would not be sound here: the
    /// collector also runs when an allocation passes its threshold, and `NoGC` does not stop
    /// that, so the object of a weak reference, which may have no other owner, could be
    /// freed under it. When `UnrootedDom` exists, this is the one function to change.
    pub fn unrooted(&self, _no_gc: &NoGC) -> Option<DomRoot<T>> {
        self.root()
    }

    /// Return whether the weakly-referenced object is still alive: it has not been freed.
    ///
    /// An object that nothing refers to any more is alive until a collection frees it.
    pub fn is_alive(&self) -> bool {
        self.weak.is_upgradable()
    }
}

impl<T: WeakReferenceable> Clone for WeakRef<T> {
    fn clone(&self) -> Self {
        WeakRef {
            weak: self.weak.clone(),
            address: self.address,
        }
    }
}

impl<T: WeakReferenceable> Eq for WeakRef<T> {}

impl<T: WeakReferenceable> PartialEq for WeakRef<T> {
    fn eq(&self, other: &Self) -> bool {
        self.address == other.address && self.is_alive() == other.is_alive()
    }
}

/// A weak reference equals an object that it was made from, as long as the object is alive.
impl<T: WeakReferenceable> PartialEq<T> for WeakRef<T> {
    fn eq(&self, other: &T) -> bool {
        ptr::eq(self.address, other) && self.is_alive()
    }
}

/// Hashes the address of the object that the reference was made from, which does not change
/// when the object dies.
impl<T: WeakReferenceable> Hash for WeakRef<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.address.hash(state);
    }
}

impl<T: WeakReferenceable> Finalize for WeakRef<T> {
    boa_gc::empty_finalize!();
}

// SAFETY: a `WeakRef` holds one `WeakGc` (and an address, which is not a handle), and each
// method hands the call on to it. The `WeakGc` marks its ephemeron and not its target, which
// is the point. The ephemeron's count is given back when the `WeakGc` is dropped, also in a
// sweep.
unsafe impl<T: WeakReferenceable> Trace for WeakRef<T> {
    unsafe fn trace(&self, tracer: &mut Tracer) {
        // SAFETY: as for the caller, which is the collector.
        unsafe { Trace::trace(&self.weak, tracer) }
    }

    unsafe fn trace_non_roots(&self) {
        // SAFETY: as above.
        unsafe { Trace::trace_non_roots(&self.weak) }
    }

    fn run_finalizer(&self) {
        boa_gc::finalize_one(self);
        Trace::run_finalizer(&self.weak);
    }
}

/// A mutable weak reference to a DOM object. Servo's `MutableWeakRef`.
///
/// Servo drops the reference when it is traced and the object is dead. Here a dead reference
/// stays until it is replaced ([`set`](MutableWeakRef::set)) or the owner is freed: it holds
/// an ephemeron, a few words, and [`root`](MutableWeakRef::root) says `None` all the same.
pub struct MutableWeakRef<T: WeakReferenceable> {
    cell: GcRefCell<Option<WeakRef<T>>>,
}

impl<T: WeakReferenceable> MutableWeakRef<T> {
    /// Create a new mutable weak reference.
    pub fn new(value: Option<&T>) -> MutableWeakRef<T> {
        MutableWeakRef {
            cell: GcRefCell::new(value.map(WeakRef::new)),
        }
    }

    /// Set the pointee of a mutable weak reference.
    pub fn set(&self, value: Option<&T>) {
        *self.cell.borrow_mut() = value.map(WeakRef::new);
    }

    /// DomRoot a mutable weak reference. Returns `None` if the object was already collected.
    pub fn root(&self) -> Option<DomRoot<T>> {
        self.cell.borrow().as_ref().and_then(WeakRef::root)
    }
}

impl<T: WeakReferenceable> Finalize for MutableWeakRef<T> {
    boa_gc::empty_finalize!();
}

// SAFETY: the one thing in it that holds a handle is the cell, and each method hands the call
// on to it.
unsafe impl<T: WeakReferenceable> Trace for MutableWeakRef<T> {
    unsafe fn trace(&self, tracer: &mut Tracer) {
        // SAFETY: as for the caller, which is the collector.
        unsafe { Trace::trace(&self.cell, tracer) }
    }

    unsafe fn trace_non_roots(&self) {
        // SAFETY: as above.
        unsafe { Trace::trace_non_roots(&self.cell) }
    }

    fn run_finalizer(&self) {
        boa_gc::finalize_one(self);
        Trace::run_finalizer(&self.cell);
    }
}

/// The smallest length at which [`WeakRefVec::push`] looks for dead references.
const MIN_PRUNE: usize = 16;

/// A vector of weak references. Servo's `WeakRefVec`.
///
/// Servo's retains only the references to live objects when it is traced. Boa cannot do that
/// in `trace`, so the vector does it when it is used (`update`, `retain_alive`) and when it
/// has doubled since the last time: [`push`](WeakRefVec::push), which hides `Vec::push`, looks
/// for dead references at 16 elements, and then at twice what is left. A vector that only
/// grows is therefore never more than twice as long as the live references it holds, plus 16,
/// and a push costs a constant amount on average.
pub struct WeakRefVec<T: WeakReferenceable> {
    vec: Vec<WeakRef<T>>,
    prune_at: usize,
}

impl<T: WeakReferenceable> WeakRefVec<T> {
    /// Create a new vector of weak references.
    pub fn new() -> Self {
        WeakRefVec {
            vec: Vec::new(),
            prune_at: MIN_PRUNE,
        }
    }

    /// Adds a reference. Drops the dead ones first if the vector has reached the length at
    /// which it looks for them.
    pub fn push(&mut self, weak: WeakRef<T>) {
        if self.vec.len() >= self.prune_at {
            self.retain_alive();
            self.prune_at = (self.vec.len() * 2).max(MIN_PRUNE);
        }
        self.vec.push(weak);
    }

    /// Calls a function on each reference which still points to a live object. The order of
    /// the references isn't preserved.
    pub fn update<F: FnMut(WeakRefEntry<T>)>(&mut self, mut f: F) {
        let mut i = 0;
        while i < self.vec.len() {
            if self.vec[i].is_alive() {
                f(WeakRefEntry {
                    vec: self,
                    index: &mut i,
                });
            } else {
                self.vec.swap_remove(i);
            }
        }
    }

    /// Clears the vector of its dead references.
    pub fn retain_alive(&mut self) {
        self.update(|_| ());
    }
}

impl<T: WeakReferenceable> Default for WeakRefVec<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: WeakReferenceable> Deref for WeakRefVec<T> {
    type Target = Vec<WeakRef<T>>;

    fn deref(&self) -> &Vec<WeakRef<T>> {
        &self.vec
    }
}

impl<T: WeakReferenceable> DerefMut for WeakRefVec<T> {
    fn deref_mut(&mut self) -> &mut Vec<WeakRef<T>> {
        &mut self.vec
    }
}

impl<T: WeakReferenceable> Finalize for WeakRefVec<T> {
    boa_gc::empty_finalize!();
}

// SAFETY: the one thing in it that holds handles is the vector, and each method hands the call
// on to it. `prune_at` is a number.
unsafe impl<T: WeakReferenceable> Trace for WeakRefVec<T> {
    unsafe fn trace(&self, tracer: &mut Tracer) {
        // SAFETY: as for the caller, which is the collector.
        unsafe { Trace::trace(&self.vec, tracer) }
    }

    unsafe fn trace_non_roots(&self) {
        // SAFETY: as above.
        unsafe { Trace::trace_non_roots(&self.vec) }
    }

    fn run_finalizer(&self) {
        boa_gc::finalize_one(self);
        Trace::run_finalizer(&self.vec);
    }
}

/// An entry of a vector of weak references. Passed to the closure given to
/// `WeakRefVec::update`.
pub struct WeakRefEntry<'a, T: WeakReferenceable> {
    vec: &'a mut WeakRefVec<T>,
    index: &'a mut usize,
}

impl<'a, T: WeakReferenceable + 'a> Deref for WeakRefEntry<'a, T> {
    type Target = WeakRef<T>;

    fn deref(&self) -> &WeakRef<T> {
        &self.vec.vec[*self.index]
    }
}

impl<'a, T: WeakReferenceable + 'a> Drop for WeakRefEntry<'a, T> {
    fn drop(&mut self) {
        *self.index += 1;
    }
}

/// The weak references to all the objects of one kind that are alive, for code that has to
/// visit them (the WebGL objects of a context, say). Servo's `DOMTracker`.
///
/// It keeps its list in a `GcRefCell`, the cell that `DomRefCell` is made on (issue 11). Servo
/// cleans the list when it is traced; here [`track`](DOMTracker::track) does it when the list
/// has doubled ([`WeakRefVec::push`]), and [`for_each`](DOMTracker::for_each) every time.
pub struct DOMTracker<T: WeakReferenceable> {
    dom_objects: GcRefCell<WeakRefVec<T>>,
}

impl<T: WeakReferenceable> DOMTracker<T> {
    /// A tracker of no object.
    pub fn new() -> Self {
        Self {
            dom_objects: GcRefCell::new(WeakRefVec::new()),
        }
    }

    /// Adds `dom_object` to the list.
    pub fn track(&self, dom_object: &T) {
        self.dom_objects.borrow_mut().push(WeakRef::new(dom_object));
    }

    /// Calls `f` on each object that is still alive. Objects that are not are dropped from the
    /// list. The order of the objects isn't preserved.
    pub fn for_each<F: FnMut(DomRoot<T>)>(&self, mut f: F) {
        self.dom_objects.borrow_mut().update(|weak_ref| {
            let root = weak_ref.root().unwrap();
            f(root);
        });
    }
}

impl<T: WeakReferenceable> Default for DOMTracker<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: WeakReferenceable> Finalize for DOMTracker<T> {
    boa_gc::empty_finalize!();
}

// SAFETY: the one thing in it that holds handles is the list, and each method hands the call on
// to it.
unsafe impl<T: WeakReferenceable> Trace for DOMTracker<T> {
    unsafe fn trace(&self, tracer: &mut Tracer) {
        // SAFETY: as for the caller, which is the collector.
        unsafe { Trace::trace(&self.dom_objects, tracer) }
    }

    unsafe fn trace_non_roots(&self) {
        // SAFETY: as above.
        unsafe { Trace::trace_non_roots(&self.dom_objects) }
    }

    fn run_finalizer(&self) {
        boa_gc::finalize_one(self);
        Trace::run_finalizer(&self.dom_objects);
    }
}
