// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `MutDom<T>`, `MutNullableDom<T>`, `DomOnceCell<T>` and `UnrootedDom<'a, T>`: the cells that
//! DOM objects keep their references in, and the reference that the stack may hold for a while
//! without a root.
//!
//! This is `script_bindings/dom.rs` (342 uses of `MutNullableDom<` in Servo) with the same
//! methods and the same names, and `DomOnceCell` of `script/dom/bindings/root.rs`. What changes
//! is what is under them. On SpiderMonkey a `Dom<T>` is a pointer, and a cell copies it out
//! bit by bit (`ptr::read`) to root it again. Here a `Dom<T>` is a counted handle, so a cell
//! clones it, and a `DomRoot` that comes out of a cell is a handle of its own.
//!
//! # How a cell is traced
//!
//! A cell is traced by reading what it holds through its `UnsafeCell`, with no flag to look at
//! (there is none: these cells are `Cell`s of handles, not `RefCell`s). That is sound because a
//! cell never keeps a reference to its contents across a call that could run a collection: each
//! method reads or writes in one step, and the callback of [`MutNullableDom::or_init`] and
//! [`DomOnceCell::init_once`] runs while the cell is empty and holds nothing of it. The two
//! methods that do hand out a reference to the contents, `as_ref_unsafe` and `if_is_some`, are
//! what they are on SpiderMonkey: the caller must not write to the cell while the reference is
//! alive.
//!
//! A handle in a cell that is reported keeps its target alive for as long as the owner of the
//! cell is alive (the model of the module [`js::dom`](super)). A collection during `or_init`
//! therefore sees the new object where the callback holds it, as a [`DomRoot`] on the stack, and
//! afterwards where the cell holds it. `preck/js/tests/dom_cells.rs` has the tests.
//!
//! # `UnrootedDom` and `NoGC`
//!
//! `UnrootedDom<'a, T>` is a `Dom<T>` that borrows a `&'a NoGC`. On SpiderMonkey it is the only
//! way to keep a reference to a DOM object on the stack without rooting it, and the token is
//! what makes it safe: while it is alive nothing can collect. Here the handle in it is counted,
//! so the object is alive in any case, but the type is kept as it is, with the token: a function
//! that takes or returns one means the same on both engines, and `preck/dom-check/tests/
//! compile_fail.rs` shows that a collection is still refused while one is alive.
//!
//! # What is left out
//!
//! `assert_in_script` (see `cell.rs`), `MallocSizeOf` (see `cell.rs`), and the `crown` attributes
//! (decision D5 of `docs/design/boa-swap/milestone-2.md`: the lint is not run on Boa).

use std::cell::{OnceCell, UnsafeCell};
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;
use std::ops::Deref;
use std::{fmt, mem};

use boa_gc::Finalize;

use super::handle::{Dom, DomRoot};
use super::inherit::{DomStruct, Inherits};
use crate::boa::context::NoGC;

/// A holder that provides interior mutability for GC-managed values such as `Dom<T>`.
/// Essentially a `Cell<Dom<T>>`, but safer.
///
/// This should only be used as a field in other DOM objects, and the struct that has it must
/// report it to the collector: see the module's documentation.
pub struct MutDom<T: DomStruct> {
    val: UnsafeCell<Dom<T>>,
}

impl<T: DomStruct> MutDom<T> {
    /// Create a new `MutDom`.
    pub fn new(initial: &T) -> MutDom<T> {
        MutDom {
            val: UnsafeCell::new(Dom::from_ref(initial)),
        }
    }

    /// Set this `MutDom` to the given value.
    pub fn set(&self, val: &T) {
        let new = Dom::from_ref(val);
        // SAFETY: nothing keeps a reference to the contents across a call that writes (see the
        // module's documentation), and the thread is the only one that can reach the cell: a
        // `Dom` is not `Send` or `Sync`.
        let old = unsafe { mem::replace(&mut *self.val.get(), new) };
        // After the write, so that the cell is whole when a handle is given back.
        drop(old);
    }

    /// Get the value in this `MutDom`.
    pub fn get(&self) -> DomRoot<T> {
        // SAFETY: as in `set`; the reference lasts for this expression.
        DomRoot::from(unsafe { &*self.val.get() }.clone())
    }

    /// Get the [`DomStruct`] without rooting it, as an [`UnrootedDom`]. The return value shares
    /// the lifetime of the provided [`NoGC`], which implies that while the [`UnrootedDom`] is
    /// alive, garbage collection will not happen.
    pub fn get_unrooted<'a>(&self, no_gc: &'a NoGC) -> UnrootedDom<'a, T> {
        // SAFETY: as in `set`.
        UnrootedDom::from_dom(unsafe { &*self.val.get() }.clone(), no_gc)
    }

    /// Get a reference to the traced inner value of this [`MutDom`].
    ///
    /// # Safety
    ///
    /// - The caller *must not* modify the value of the [`MutDom`] while the reference is alive.
    /// - The caller *must ensure* that no garbage collection happens while the reference is
    ///   alive.
    pub unsafe fn as_ref_unsafe(&self) -> &Dom<T> {
        // SAFETY: as for the caller.
        unsafe { &*self.val.get() }
    }
}

impl<T: DomStruct> PartialEq for MutDom<T> {
    fn eq(&self, other: &Self) -> bool {
        // SAFETY: as in `set`; both references last for this expression.
        unsafe { *self.val.get() == *other.val.get() }
    }
}

impl<T: DomStruct + PartialEq> PartialEq<T> for MutDom<T> {
    fn eq(&self, other: &T) -> bool {
        // SAFETY: as above.
        unsafe { **self.val.get() == *other }
    }
}

impl<T: DomStruct> Finalize for MutDom<T> {
    boa_gc::empty_finalize!();
}

// SAFETY: the one thing in a `MutDom` is its handle, and it is reported in each of the three
// methods. The cell is read through its `UnsafeCell`, which is sound because no reference to
// its contents is alive across a call that can run a collection (see the module's
// documentation).
unsafe impl<T: DomStruct> boa_gc::Trace for MutDom<T> {
    crate::custom_trace!(this, mark, {
        // SAFETY: as above.
        mark(unsafe { &*this.val.get() });
    });
}

/// A reference to a DOM object that can live on the stack without a root of its own, because
/// it inherits the lifetime of a [`NoGC`], which is a token that ensures that garbage
/// collection will not happen.
pub struct UnrootedDom<'a, T: DomStruct> {
    inner: Dom<T>,
    _phantom: PhantomData<&'a ()>,
}

impl<T: DomStruct + fmt::Debug> fmt::Debug for UnrootedDom<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.inner.fmt(f)
    }
}

impl<T: DomStruct> Clone for UnrootedDom<'_, T> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            _phantom: PhantomData,
        }
    }
}

impl<'a, T: DomStruct> UnrootedDom<'a, T> {
    /// Construct an [`UnrootedDom`] with the lifetime of the given [`NoGC`] token. It is safe
    /// to keep the returned value on the stack as it cannot outlive the lifetime of the token,
    /// and the token ensures that no garbage collection will take place as long as it is alive.
    pub(super) fn from_dom(object: Dom<T>, _no_gc: &'a NoGC) -> UnrootedDom<'a, T> {
        UnrootedDom {
            inner: object,
            _phantom: PhantomData,
        }
    }

    /// Construct an [`UnrootedDom`] with the lifetime of the given [`NoGC`] token, from a
    /// reference to the object.
    pub fn from_ref(object: &T, no_gc: &'a NoGC) -> UnrootedDom<'a, T> {
        UnrootedDom::from_dom(Dom::from_ref(object), no_gc)
    }

    /// Cast a reference upwards to one of the interfaces that the object derives from.
    pub fn upcast<U>(dom: UnrootedDom<'a, T>) -> UnrootedDom<'a, U>
    where
        U: DomStruct,
        T: Inherits<U>,
    {
        UnrootedDom {
            inner: Dom::upcast(dom.inner),
            _phantom: PhantomData,
        }
    }

    /// Cast a reference downwards to one of the interfaces that the object might implement.
    pub fn downcast<U>(dom: UnrootedDom<'a, T>) -> Option<UnrootedDom<'a, U>>
    where
        U: Inherits<T>,
    {
        Dom::downcast(dom.inner).map(|inner| UnrootedDom {
            inner,
            _phantom: PhantomData,
        })
    }
}

impl<T: DomStruct> Deref for UnrootedDom<'_, T> {
    type Target = Dom<T>;

    fn deref(&self) -> &Dom<T> {
        &self.inner
    }
}

impl<T: DomStruct> PartialEq<T> for UnrootedDom<'_, T> {
    fn eq(&self, other: &T) -> bool {
        self.inner == other
    }
}

/// Compares by object, as [`Dom`] does.
impl<'a, 'b, T: DomStruct> PartialEq<UnrootedDom<'a, T>> for UnrootedDom<'b, T> {
    fn eq(&self, other: &UnrootedDom<'a, T>) -> bool {
        self.inner == other.inner
    }
}

impl<T: DomStruct> Eq for UnrootedDom<'_, T> {}

/// Hashes the address of the object, as [`Dom`] does.
impl<T: DomStruct> Hash for UnrootedDom<'_, T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.inner.hash(state);
    }
}

impl<T: DomStruct> Dom<T> {
    /// A version of this handle that may live on the stack for as long as the `NoGC` token
    /// borrows ([`UnrootedDom`]).
    pub fn as_unrooted<'no_gc>(&self, no_gc: &'no_gc NoGC) -> UnrootedDom<'no_gc, T> {
        UnrootedDom::from_dom(self.clone(), no_gc)
    }
}

impl<T: DomStruct> DomRoot<T> {
    /// A version of this handle that may live on the stack for as long as the `NoGC` token
    /// borrows ([`UnrootedDom`]).
    pub fn as_unrooted<'no_gc>(&self, no_gc: &'no_gc NoGC) -> UnrootedDom<'no_gc, T> {
        UnrootedDom::from_dom(self.as_traced(), no_gc)
    }
}

/// A holder that provides interior mutability for GC-managed values such as `Dom<T>`, with
/// nullability represented by an enclosing `Option`. Essentially a `Cell<Option<Dom<T>>>`, but
/// safer.
///
/// This should only be used as a field in other DOM objects, and the struct that has it must
/// report it to the collector: see the module's documentation.
pub struct MutNullableDom<T: DomStruct> {
    ptr: UnsafeCell<Option<Dom<T>>>,
}

impl<T: DomStruct> MutNullableDom<T> {
    /// Create a new `MutNullableDom`.
    pub fn new(initial: Option<&T>) -> MutNullableDom<T> {
        MutNullableDom {
            ptr: UnsafeCell::new(initial.map(Dom::from_ref)),
        }
    }

    /// Retrieve a copy of the current inner value. If it is `None`, it is initialized with the
    /// result of `cb` first.
    ///
    /// `cb` may run a collection. The cell is empty then, and holds nothing of what `cb` makes,
    /// which the callback roots itself (a `DomRoot` on its stack) until it returns.
    pub fn or_init<F>(&self, cb: F) -> DomRoot<T>
    where
        F: FnOnce() -> DomRoot<T>,
    {
        match self.get() {
            Some(inner) => inner,
            None => {
                let inner = cb();
                self.set(Some(&inner));
                inner
            },
        }
    }

    /// Get a rooted ([`DomRoot`]) reference to the value contained in this [`MutNullableDom`].
    pub fn get(&self) -> Option<DomRoot<T>> {
        // SAFETY: nothing keeps a reference to the contents across a call that writes (see the
        // module's documentation), and the thread is the only one that can reach the cell: a
        // `Dom` is not `Send` or `Sync`. The reference lasts for this expression.
        unsafe { &*self.ptr.get() }
            .as_ref()
            .map(|dom| DomRoot::from(dom.clone()))
    }

    /// Get a reference to the traced inner value of this [`MutNullableDom`].
    ///
    /// # Safety
    ///
    /// - The caller *must not* modify the value of the [`MutNullableDom`] while the reference is
    ///   alive.
    /// - The caller *must ensure* that no garbage collection happens while the reference is
    ///   alive.
    pub unsafe fn as_ref_unsafe(&self) -> Option<&Dom<T>> {
        // SAFETY: as for the caller.
        unsafe { (*self.ptr.get()).as_ref() }
    }

    /// Get the [`DomStruct`] without rooting it, as an [`UnrootedDom`]. This is safe as we take
    /// a reference to `NoGC` and bound the lifetime by it, which implies that while the
    /// [`UnrootedDom`] is alive, no collection runs.
    pub fn get_unrooted<'a>(&self, no_gc: &'a NoGC) -> Option<UnrootedDom<'a, T>> {
        // SAFETY: as in `get`.
        unsafe { &*self.ptr.get() }
            .as_ref()
            .map(|dom| UnrootedDom::from_dom(dom.clone(), no_gc))
    }

    /// Set this `MutNullableDom` to the given value.
    pub fn set(&self, val: Option<&T>) {
        let new = val.map(Dom::from_ref);
        // SAFETY: as in `get`; nothing is borrowed across this write.
        let old = unsafe { mem::replace(&mut *self.ptr.get(), new) };
        // After the write, so that the cell is whole when a handle is given back.
        drop(old);
    }

    /// Gets the current value out of this object and sets it to `None`.
    pub fn take(&self) -> Option<DomRoot<T>> {
        // SAFETY: as in `set`.
        let old = unsafe { (*self.ptr.get()).take() };
        old.map(DomRoot::from)
    }

    /// Sets the current value of this [`MutNullableDom`] to `None`.
    pub fn clear(&self) {
        self.set(None)
    }

    /// Returns whether a value is currently set, without rooting it. Servo's `is_some`, which took the
    /// place of `if_is_some` in Servo's own text (the first monthly merge); `if_is_some` stays here for
    /// the tests that name it.
    pub fn is_some(&self) -> bool {
        // SAFETY: as in `get`; the reference lasts for this expression.
        unsafe { &*self.ptr.get() }.is_some()
    }

    /// Runs the given callback on the object if it's not null.
    ///
    /// The reference that comes out lives as long as the borrow of the cell, as on SpiderMonkey.
    /// Nothing stops a later `set` from giving the object up, so the caller must not write to
    /// the cell, and must not let a collection run, while it keeps the reference.
    pub fn if_is_some<F, R>(&self, cb: F) -> Option<&R>
    where
        F: FnOnce(&T) -> &R,
    {
        // SAFETY: as in `get`; the reference to the handle lasts for the call of `cb`.
        unsafe { &*self.ptr.get() }.as_ref().map(|dom| cb(dom))
    }
}

impl<T: DomStruct> PartialEq for MutNullableDom<T> {
    fn eq(&self, other: &Self) -> bool {
        // SAFETY: as in `get`; both references last for this expression.
        unsafe { *self.ptr.get() == *other.ptr.get() }
    }
}

impl<T: DomStruct> PartialEq<Option<&T>> for MutNullableDom<T> {
    fn eq(&self, other: &Option<&T>) -> bool {
        // SAFETY: as in `get`.
        match (unsafe { &*self.ptr.get() }, other) {
            (Some(held), Some(other)) => held == other,
            (None, None) => true,
            _ => false,
        }
    }
}

impl<T: DomStruct> Default for MutNullableDom<T> {
    fn default() -> MutNullableDom<T> {
        MutNullableDom {
            ptr: UnsafeCell::new(None),
        }
    }
}

impl<T: DomStruct> Finalize for MutNullableDom<T> {
    boa_gc::empty_finalize!();
}

// SAFETY: the one thing in a `MutNullableDom` is its handle, and it is reported in each of the
// three methods. See `MutDom`.
unsafe impl<T: DomStruct> boa_gc::Trace for MutNullableDom<T> {
    crate::custom_trace!(this, mark, {
        // SAFETY: as for `MutDom`.
        if let Some(dom) = unsafe { &*this.ptr.get() } {
            mark(dom);
        }
    });
}

/// A holder that allows to lazily initialize the value only once `Dom<T>`, using `OnceCell`.
/// Essentially a `OnceCell<Dom<T>>`.
///
/// This should only be used as a field in other DOM objects, and the struct that has it must
/// report it to the collector: see the module's documentation.
pub struct DomOnceCell<T: DomStruct> {
    ptr: OnceCell<Dom<T>>,
}

impl<T: DomStruct> DomOnceCell<T> {
    /// Retrieve a reference to the current inner value. If it is `None`, it is initialized with
    /// the result of `cb` first.
    ///
    /// `cb` may run a collection; see [`MutNullableDom::or_init`]. A call of `init_once` on the
    /// same cell from inside `cb` panics, as `OnceCell::get_or_init` does.
    pub fn init_once<F>(&self, cb: F) -> &T
    where
        F: FnOnce() -> DomRoot<T>,
    {
        self.ptr.get_or_init(|| Dom::from(cb()))
    }
}

impl<T: DomStruct> Default for DomOnceCell<T> {
    fn default() -> DomOnceCell<T> {
        DomOnceCell {
            ptr: OnceCell::new(),
        }
    }
}

impl<T: DomStruct> Finalize for DomOnceCell<T> {
    boa_gc::empty_finalize!();
}

// SAFETY: the one thing in a `DomOnceCell` is a handle that is there or is not, and it is
// reported in each of the three methods. A `OnceCell` is read by `get`, which makes no
// reference that outlives the call.
unsafe impl<T: DomStruct> boa_gc::Trace for DomOnceCell<T> {
    crate::custom_trace!(this, mark, {
        if let Some(dom) = this.ptr.get() {
            mark(dom);
        }
    });
}

/// What must hold of the cells, checked when the crate is compiled: each is 8 bytes (`MutDom`,
/// `MutNullableDom`, `DomOnceCell`), as the handle in it is; and none may be sent to another
/// thread or shared with one, because the count that a handle changes is not atomic.
// The types are only ever named, never made.
#[allow(dead_code)]
mod assertions {
    use boa_gc::{Finalize, Trace, empty_trace};

    use super::{DomOnceCell, MutDom, MutNullableDom};
    use crate::boa::dom::DomStruct;

    #[repr(C)]
    struct Plain(u64);

    impl Finalize for Plain {
        boa_gc::empty_finalize!();
    }

    // SAFETY: a number holds no handle of the collector.
    unsafe impl Trace for Plain {
        empty_trace!();
    }

    // SAFETY: `Plain` is `#[repr(C)]` and aligned to 8, and the assertions below only name the
    // type: no value of it is made.
    unsafe impl DomStruct for Plain {}

    const _: () = {
        assert!(size_of::<MutDom<Plain>>() == 8);
        assert!(size_of::<MutNullableDom<Plain>>() == 8);
        assert!(size_of::<DomOnceCell<Plain>>() == 8);
    };

    // The same trick as in `handle.rs`: a type that is `Send` makes the call ambiguous.
    trait AmbiguousIfSend<A> {
        fn check() {}
    }
    impl<T: ?Sized> AmbiguousIfSend<()> for T {}
    impl<T: ?Sized + Send> AmbiguousIfSend<u8> for T {}

    trait AmbiguousIfSync<A> {
        fn check() {}
    }
    impl<T: ?Sized> AmbiguousIfSync<()> for T {}
    impl<T: ?Sized + Sync> AmbiguousIfSync<u8> for T {}

    const _: fn() = || {
        <MutDom<Plain> as AmbiguousIfSend<_>>::check();
        <MutDom<Plain> as AmbiguousIfSync<_>>::check();
        <MutNullableDom<Plain> as AmbiguousIfSend<_>>::check();
        <MutNullableDom<Plain> as AmbiguousIfSync<_>>::check();
        <DomOnceCell<Plain> as AmbiguousIfSend<_>>::check();
        <DomOnceCell<Plain> as AmbiguousIfSync<_>>::check();
    };
}
