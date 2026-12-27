// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `RootedTraceableBox`, `RootableVec`, `RootedVec` and the macro `rooted_vec!`: the containers
//! that `mozjs` has in `js::gc` (its `gc/collections.rs`).
//!
//! On SpiderMonkey each of them registers what it holds in a table that the collector reads. On
//! Boa nothing is registered: a handle that sits outside Boa's heap is a root (see `gc`), and a
//! `Box` or a `Vec` is outside it. What the container holds must therefore keep its own counted
//! handles (a `Heap`, and later a `Dom`), which is what `Traceable` means on Boa (see
//! `stand-in-slice-1.md`, row 4).
//!
//! This file does not name Boa's collector. The two impls that do (`Finalize` and `Trace` of
//! `RootedTraceableBox`) are in `gc`, next to those of `Heap`.

use std::ops::{Deref, DerefMut};
use std::ptr;

use super::gc::{Finalize, GCMethods, Handle, Heap, Traceable};

/// A vector of items to be rooted with [`RootedVec`]. Guaranteed to be empty when not rooted.
pub struct RootableVec<T: Traceable> {
    v: Vec<T>,
}

impl<T: Traceable> RootableVec<T> {
    /// Creates a vector of items of type `T` that can be rooted later.
    pub fn new_unrooted() -> RootableVec<T> {
        RootableVec { v: Vec::new() }
    }
}

// SAFETY: the vector is reported to the collector through its items, as it is on SpiderMonkey.
// `mark` hands each of the three calls on to the vector, which hands them on to its items. A
// `RootableVec` outside the collector is traced by nothing, and its items, which hold their own
// counted handles, are roots; a `RootableVec` that is a field of an object in the collector is
// traced with it.
unsafe impl<T: Traceable> Traceable for RootableVec<T> {
    crate::custom_trace!(this, mark, {
        mark(&this.v);
    });
}

impl<T: Traceable> Finalize for RootableVec<T> {
    boa_gc::empty_finalize!();
}
/// A vector of items rooted for the lifetime `'a`: while it is alive, what its items point at
/// is kept alive. Make one with `rooted_vec!`.
pub struct RootedVec<'a, T: Traceable + 'static> {
    root: &'a mut RootableVec<T>,
}

impl<'a, T: Traceable + 'static> RootedVec<'a, T> {
    /// An empty rooted vector.
    pub fn new(root: &'a mut RootableVec<T>) -> RootedVec<'a, T> {
        RootedVec { root }
    }

    /// A rooted vector holding the items of `iter`.
    pub fn from_iter<I>(root: &'a mut RootableVec<T>, iter: I) -> Self
    where
        I: Iterator<Item = T>,
    {
        root.v.extend(iter);
        RootedVec { root }
    }
}

impl<'a, T: Traceable + 'static> Drop for RootedVec<'a, T> {
    fn drop(&mut self) {
        // As on SpiderMonkey: the vector is empty again once it is not rooted.
        self.clear();
    }
}

impl<'a, T: Traceable> Deref for RootedVec<'a, T> {
    type Target = Vec<T>;

    fn deref(&self) -> &Vec<T> {
        &self.root.v
    }
}

impl<'a, T: Traceable> DerefMut for RootedVec<'a, T> {
    fn deref_mut(&mut self) -> &mut Vec<T> {
        &mut self.root.v
    }
}

/// Roots any `Traceable` thing for the life of the box, at the cost of putting it in a `Box`.
/// Unlike a `rooted!` slot, the `RootedTraceableBox` can be moved.
///
/// If you have GC things like `*mut JSObject` or `JSVal`, use `rooted!`. If you know what you are
/// doing, use this.
pub struct RootedTraceableBox<T: Traceable + 'static> {
    // As in `mozjs`: a raw pointer, which also keeps the type from being `Send`. Null once the
    // box has been given back by `into_box`.
    pub(crate) ptr: *mut T,
}

impl<T: Traceable + 'static> RootedTraceableBox<T> {
    /// Roots a `Traceable` thing for the life of this `RootedTraceableBox`.
    pub fn new(traceable: T) -> RootedTraceableBox<T> {
        Self::from_box(Box::new(traceable))
    }

    /// Consumes a boxed `Traceable` and roots it for the life of this `RootedTraceableBox`.
    pub fn from_box(boxed_traceable: Box<T>) -> RootedTraceableBox<T> {
        RootedTraceableBox {
            ptr: Box::into_raw(boxed_traceable),
        }
    }

    /// Returns the underlying pointer.
    ///
    /// # Safety
    /// As on SpiderMonkey: the pointer is valid while `self` is alive and not moved out of.
    pub unsafe fn ptr(&self) -> *mut T {
        self.ptr
    }

    /// Destroys this root and returns the boxed value.
    ///
    /// On SpiderMonkey the value is no longer rooted afterwards. On Boa what its `Heap`s point at
    /// stays alive for as long as the box does, because each `Heap` holds its own handle (see the
    /// pull request's list of differences).
    pub fn into_box(mut self) -> Box<T> {
        self.cleanup()
    }

    fn cleanup(&mut self) -> Box<T> {
        let ptr = std::mem::replace(&mut self.ptr, ptr::null_mut());
        // SAFETY: `ptr` came from `Box::into_raw` in `from_box`, and `cleanup` runs once: it
        // leaves null behind, which `drop` checks for.
        unsafe { Box::from_raw(ptr) }
    }
}

impl<T> RootedTraceableBox<Heap<T>>
where
    Heap<T>: Traceable + 'static,
    T: GCMethods + Copy,
{
    /// A handle to the value of the `Heap` in the box.
    pub fn handle(&'_ self) -> Handle<'_, T> {
        // SAFETY: the `Heap` is in the box, which does not move it and keeps it alive for as long
        // as the handle's lifetime, which borrows `self`.
        unsafe { (*self.ptr).handle() }
    }
}

impl<T: Traceable> Deref for RootedTraceableBox<T> {
    type Target = T;

    fn deref(&self) -> &T {
        // SAFETY: `ptr` points at the box's contents while `self` is alive.
        unsafe { &*self.ptr }
    }
}

impl<T: Traceable> DerefMut for RootedTraceableBox<T> {
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: as above, and `&mut self` makes the reference the only one.
        unsafe { &mut *self.ptr }
    }
}

impl<T: Traceable + 'static> Drop for RootedTraceableBox<T> {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            drop(self.cleanup());
        }
    }
}

/// Makes a rooted vector, for the rest of the scope, as the macro of `mozjs` of the same name.
///
/// `rooted_vec!(let mut v);` makes an empty one, `rooted_vec!(let v <- iter);` and
/// `rooted_vec!(let mut v <- iter);` one that holds the items of `iter`.
#[macro_export]
macro_rules! rooted_vec {
    (let mut $name:ident) => {
        let mut __root = $crate::gc::RootableVec::new_unrooted();
        let mut $name = $crate::gc::RootedVec::new(&mut __root);
    };
    (let $name:ident <- $iter:expr) => {
        let mut __root = $crate::gc::RootableVec::new_unrooted();
        let $name = $crate::gc::RootedVec::from_iter(&mut __root, $iter);
    };
    (let mut $name:ident <- $iter:expr) => {
        let mut __root = $crate::gc::RootableVec::new_unrooted();
        let mut $name = $crate::gc::RootedVec::from_iter(&mut __root, $iter);
    };
}
