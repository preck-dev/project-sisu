// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `DomRefCell<T>`: the shareable mutable container that DOM objects keep their fields in.
//!
//! This is `script_bindings/cell.rs` (575 uses of `DomRefCell<` in Servo) with the same methods,
//! the same names and the same borrow rules, and a `Trace` of Boa's in place of `JSTraceable`.
//!
//! # A cell that is mutably borrowed when the collector runs
//!
//! On SpiderMonkey the cell's `JSTraceable` borrows the cell (`this.borrow()`), so a collection
//! while a `RefMut` is alive would panic. Servo prevents that in the types: `safe_borrow_mut`
//! takes a `&NoGC`, and a collection needs a `&mut JSContext`. The older `borrow_mut` has no
//! such guard.
//!
//! Here the collector may run while a cell is borrowed mutably, and the rule is: **a cell that
//! is mutably borrowed is not traced, and what it holds is kept alive all the same.** Boa finds
//! its roots by counting. A handle is a root unless the `Trace` of an object in the collector
//! reports it, so a handle in a cell that is not reported is a root for as long as the borrow
//! lasts, and what it points at is marked from there. When the borrow ends the cell is reported
//! again, and its handles are ordinary fields. This is also what Boa's own `GcRefCell` does.
//!
//! It is the rule that does not read the contents of the cell. The other one, to read them with
//! no regard for the borrow flag, would make a shared reference to a value that a `RefMut` has
//! `&mut` access to, which Rust does not allow even when nobody writes at that moment. Its cost
//! is that a cycle through a cell that is borrowed is collected one collection later than it
//! would be. `preck/js/tests/dom_cells.rs` tests the rule: `a_collection_while_a_cell_is_borrowed_*`.
//!
//! # What is left out
//!
//! - `assert_in_script` and `assert_in_layout`, which Servo's methods call. They read the
//!   thread's state (`style::thread_state`), which this crate does not have. A handle of this
//!   module is neither `Send` nor `Sync`, so a cell that holds one cannot leave its thread; a
//!   cell of plain data can, as `RefCell` can, and the assertions are put back in the thin
//!   version in `script_bindings` (decision D1 of `docs/design/boa-swap/milestone-2.md`).
//! - `MallocSizeOf` and `MallocConditionalSizeOf`, for the same reason: `malloc_size_of` is not
//!   a dependency here.
//! - `CustomTraceable`, which is `script_bindings`' own trait.

use std::cell::{BorrowError, BorrowMutError};
pub use std::cell::{Ref, RefCell, RefMut};

use boa_gc::{Finalize, Trace, Tracer};

use crate::boa::context::NoGC;

/// A mutable field in the DOM.
///
/// This extends the API of `std::cell::RefCell` to allow unsafe access in certain situations.
/// It is traced by Boa's `Trace` when its contents are; see the module's documentation for what
/// happens when it is traced while it is borrowed mutably.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DomRefCell<T> {
    value: RefCell<T>,
}

// Functionality specific to Servo's `DomRefCell` type
// ===================================================

impl<T> DomRefCell<T> {
    /// Return a reference to the contents. For use in layout only.
    ///
    /// # Safety
    ///
    /// Unlike `RefCell::borrow`, this method is unsafe because it does not return a `Ref`, thus
    /// leaving the borrow flag untouched. Mutably borrowing the `RefCell` while the reference
    /// returned by this method is alive is undefined behaviour.
    ///
    /// # Panics
    ///
    /// Panics if the value is currently mutably borrowed. (Servo's version also panics off the
    /// layout thread; see the module's documentation.)
    pub unsafe fn borrow_for_layout(&self) -> &T {
        // SAFETY: as for the caller.
        unsafe {
            self.value
                .try_borrow_unguarded()
                .expect("cell is mutably borrowed")
        }
    }

    /// Borrow the contents for the purpose of script deallocation.
    ///
    /// # Safety
    ///
    /// Unlike `RefCell::borrow`, this method is unsafe because it does not return a `Ref`, thus
    /// leaving the borrow flag untouched. Mutably borrowing the `RefCell` while the reference
    /// returned by this method is alive is undefined behaviour.
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn borrow_for_script_deallocation(&self) -> &mut T {
        // SAFETY: as for the caller.
        unsafe { &mut *self.value.as_ptr() }
    }

    /// Mutably borrow a cell for layout. Ideally this would use
    /// `RefCell::try_borrow_mut_unguarded`, but that does not exist yet.
    ///
    /// # Safety
    ///
    /// Unlike `RefCell::borrow`, this method is unsafe because it does not return a `Ref`, thus
    /// leaving the borrow flag untouched. Mutably borrowing the `RefCell` while the reference
    /// returned by this method is alive is undefined behaviour.
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn borrow_mut_for_layout(&self) -> &mut T {
        // SAFETY: as for the caller.
        unsafe { &mut *self.value.as_ptr() }
    }

    /// Mutably borrows the wrapped value.
    ///
    /// The borrow lasts until the returned `RefMut` exits scope. The value cannot be borrowed
    /// while this borrow is active.
    ///
    /// By passing a `&NoGC` we statically prevent a collection from running while the borrow is
    /// active. On SpiderMonkey that prevents a panic when tracing (which calls `borrow`); on
    /// Boa a collection would be harmless (see the module's documentation), and the token is
    /// kept so that the same call compiles against both.
    ///
    /// # Panics
    ///
    /// Panics if the value is currently borrowed.
    #[track_caller]
    pub fn safe_borrow_mut<'a: 'r, 'no_cx: 'r, 'r>(
        &'a self,
        _no_gc: &'no_cx NoGC,
    ) -> RefMut<'r, T> {
        self.value.borrow_mut()
    }

    /// Mutably borrows the wrapped value, as [`safe_borrow_mut`](Self::safe_borrow_mut).
    ///
    /// Returns an error if the value is currently borrowed.
    pub fn safe_try_borrow_mut<'a: 'r, 'no_cx: 'r, 'r>(
        &'a self,
        _no_gc: &'no_cx NoGC,
    ) -> Result<RefMut<'r, T>, BorrowMutError> {
        self.value.try_borrow_mut()
    }
}

// Functionality duplicated with `std::cell::RefCell`
// ===================================================

impl<T> DomRefCell<T> {
    /// Create a new `DomRefCell` containing `value`.
    pub fn new(value: T) -> DomRefCell<T> {
        DomRefCell {
            value: RefCell::new(value),
        }
    }

    /// Immutably borrows the wrapped value.
    ///
    /// The borrow lasts until the returned `Ref` exits scope. Multiple immutable borrows can be
    /// taken out at the same time.
    ///
    /// # Panics
    ///
    /// Panics if the value is currently mutably borrowed.
    #[track_caller]
    pub fn borrow(&self) -> Ref<'_, T> {
        self.value.borrow()
    }

    /// Mutably borrows the wrapped value.
    ///
    /// The borrow lasts until the returned `RefMut` exits scope. The value cannot be borrowed
    /// while this borrow is active.
    ///
    /// # Panics
    ///
    /// Panics if the value is currently borrowed.
    #[track_caller]
    pub fn borrow_mut(&self) -> RefMut<'_, T> {
        self.value.borrow_mut()
    }

    /// Attempts to immutably borrow the wrapped value.
    ///
    /// The borrow lasts until the returned `Ref` exits scope. Multiple immutable borrows can be
    /// taken out at the same time.
    ///
    /// Returns an error if the value is currently mutably borrowed.
    pub fn try_borrow(&self) -> Result<Ref<'_, T>, BorrowError> {
        self.value.try_borrow()
    }

    /// Mutably borrows the wrapped value.
    ///
    /// The borrow lasts until the returned `RefMut` exits scope. The value cannot be borrowed
    /// while this borrow is active.
    ///
    /// Returns an error if the value is currently borrowed.
    pub fn try_borrow_mut(&self) -> Result<RefMut<'_, T>, BorrowMutError> {
        self.value.try_borrow_mut()
    }
}

impl<T: Default> DomRefCell<T> {
    /// Takes the wrapped value, leaving `Default::default()` in its place.
    ///
    /// # Panics
    ///
    /// Panics if the value is currently borrowed.
    pub fn take(&self) -> T {
        self.value.take()
    }
}

impl<T> Finalize for DomRefCell<T> {
    boa_gc::empty_finalize!();
}

// SAFETY: the one thing in a `DomRefCell` is its value, and each method hands the call on to it
// through a shared reference that is made only when no `RefMut` exists (`try_borrow_unguarded`
// says no while one does). A cell that is mutably borrowed is left out of all three, which
// keeps what it holds alive: see the module's documentation. A shared borrow may be alive, and
// does not matter: nothing writes during a collection, and the collection does not take the
// flag.
unsafe impl<T: Trace> Trace for DomRefCell<T> {
    unsafe fn trace(&self, tracer: &mut Tracer) {
        // SAFETY: as above; `trace` is called by the collector.
        if let Ok(value) = unsafe { self.value.try_borrow_unguarded() } {
            // SAFETY: as for the caller, which is the collector.
            unsafe { Trace::trace(value, tracer) }
        }
    }

    unsafe fn trace_non_roots(&self) {
        // SAFETY: as above.
        if let Ok(value) = unsafe { self.value.try_borrow_unguarded() } {
            // SAFETY: as for the caller, which is the collector.
            unsafe { Trace::trace_non_roots(value) }
        }
    }

    fn run_finalizer(&self) {
        boa_gc::finalize_one(self);
        // SAFETY: as above.
        if let Ok(value) = unsafe { self.value.try_borrow_unguarded() } {
            Trace::run_finalizer(value);
        }
    }
}
