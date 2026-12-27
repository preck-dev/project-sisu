// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The count of live DOM objects, and the one place where a DOM object is allocated.
//!
//! A forgotten trace is a leak on Boa, not a dangling pointer (the plan, 4.1), so the guard
//! against it is a count: how many DOM objects of this thread have been allocated and not yet
//! freed. It goes up in [`Dom::new`](super::Dom::new) and down when the collector frees the
//! allocation, which is later than the drop of the last handle: an object that nothing refers
//! to is counted until a collection has run. A thread that has dropped its roots and collected
//! must read zero (issue 14 of `docs/design/boa-swap/milestone-2.md` makes that a check).
//!
//! The count is kept in debug builds, which is what tests are, and in any build with the feature
//! `dom-live-count` of `preck-js`. A release build without the feature keeps none and allocates
//! the value as it is. The feature exists so that the cost can be measured: build the same
//! release program with and without it (`preck/js/examples/dom_handles.rs` does).
//!
//! A debug build also keeps a registry: the name of the Rust type of each live object, and how
//! many there are of it, so that [`shut_down_thread`](super::shut_down_thread) can say *which*
//! objects were left. A release build has the count and no names, so that the cost measured
//! with the feature is that of the number alone.

use boa_gc::{Gc, Trace};

/// The number of DOM objects of the calling thread that [`Dom::new`](super::Dom::new) has
/// allocated and the collector has not freed yet, or `None` in a build that does not count (a
/// release build without the feature `dom-live-count`).
///
/// An object that nothing refers to any more is still counted until a collection frees it.
#[must_use]
pub fn live_objects() -> Option<usize> {
    #[cfg(any(debug_assertions, feature = "dom-live-count"))]
    {
        Some(counted::live())
    }
    #[cfg(not(any(debug_assertions, feature = "dom-live-count")))]
    {
        None
    }
}

/// The number of wrappers (the objects of the engine that [`wrap`](super::wrap) makes) of the
/// calling thread that have been made and not freed yet, or `None` in a build that does not
/// count. It is kept where [`live_objects`] is, and for the same reason: a wrapper that is never
/// freed is a leak.
#[must_use]
pub fn live_wrappers() -> Option<usize> {
    #[cfg(any(debug_assertions, feature = "dom-live-count"))]
    {
        Some(counted::wrappers())
    }
    #[cfg(not(any(debug_assertions, feature = "dom-live-count")))]
    {
        None
    }
}

/// The Rust types of the DOM objects of the calling thread that are alive, with how many there
/// are of each, in the order of the names. Empty in a build that keeps no names (a release
/// build, with or without the feature `dom-live-count`), and also when nothing is alive.
#[must_use]
pub(super) fn live_types() -> Vec<(&'static str, usize)> {
    #[cfg(debug_assertions)]
    {
        counted::types()
    }
    #[cfg(not(debug_assertions))]
    {
        Vec::new()
    }
}

/// Counts a wrapper as made. Used by the data of a wrapper.
pub(super) fn wrapper_made() {
    #[cfg(any(debug_assertions, feature = "dom-live-count"))]
    counted::wrapper_made();
}

/// Counts a wrapper as freed. Used by the data of a wrapper, in its `Drop`.
pub(super) fn wrapper_freed() {
    #[cfg(any(debug_assertions, feature = "dom-live-count"))]
    counted::wrapper_freed();
}

/// Puts `value` into the collector, as the one allocation of a DOM object, and counts it where
/// the build counts.
#[cfg(any(debug_assertions, feature = "dom-live-count"))]
pub(super) fn allocate<T: Trace + 'static>(value: T) -> Gc<T> {
    let counted = Gc::new(counted::Counted::new(value));
    // SAFETY: `Counted<T>` is `#[repr(transparent)]` over a `T`, so the allocation holds a `T`
    // at the place where a `Gc<T>` looks for it. Tracing, finalizing and dropping go on using
    // the functions of `Counted<T>`, which the allocation remembers (`Gc::cast_unchecked`), and
    // that is how its `Drop` gets to count down.
    let handle = unsafe { Gc::cast_unchecked::<T>(counted) };
    #[cfg(debug_assertions)]
    counted::register(std::ptr::from_ref::<T>(&handle).cast::<()>());
    handle
}

/// The check of the plan's 4.1 and risk R10: a handle is cloned and dropped only on the thread
/// that owns the heap its object is in. It is a debug build's, as the registry of type names
/// is (a release build checks nothing and pays nothing).
///
/// A handle is neither `Send` nor `Sync`, which the compiler enforces, so the check is for what
/// the compiler cannot see: a handle taken through a raw pointer to another thread, for
/// example by code that reads the DOM from layout's thread, where its count would change
/// without a lock and go wrong silently. `what` names the operation for the message.
///
/// It does nothing while the collector is dropping values (a sweep, which runs on the owning
/// thread but frees objects in an order of its own: a handle in an object that is swept can
/// outlive the registry entry of its target), and when the thread's state is gone (the end of
/// the thread).
#[cfg(debug_assertions)]
#[track_caller]
pub(super) fn assert_on_heap_thread(object: *const (), what: &str) {
    if !boa_gc::finalizer_safe() {
        return;
    }
    if counted::is_registered(object) == Some(false) {
        panic!(
            "js::dom: a handle was {what} on a thread that does not own the heap of its object \
             ({object:p}). Handles are not atomic: clone and drop them only on the thread that \
             made the object (layout reads the DOM through `LayoutDom`, which holds no count)."
        );
    }
}

/// Puts `value` into the collector, as the one allocation of a DOM object. This build does not
/// count.
#[cfg(not(any(debug_assertions, feature = "dom-live-count")))]
pub(super) fn allocate<T: Trace + 'static>(value: T) -> Gc<T> {
    Gc::new(value)
}

#[cfg(any(debug_assertions, feature = "dom-live-count"))]
mod counted {
    use std::cell::Cell;
    #[cfg(debug_assertions)]
    use std::cell::RefCell;
    #[cfg(debug_assertions)]
    use std::collections::{BTreeMap, HashSet};
    #[cfg(debug_assertions)]
    use std::hash::{BuildHasherDefault, Hasher};

    use boa_gc::{Finalize, Trace, Tracer};

    // A number with no destructor, so it can be read and written at any point in the life of
    // the thread, also while the collector frees what is left as the thread ends.
    thread_local!(static LIVE: Cell<usize> = const { Cell::new(0) });
    thread_local!(static WRAPPERS: Cell<usize> = const { Cell::new(0) });

    // The registry of type names. Unlike the numbers above it has a destructor, so it can be gone
    // while the collector frees what is left as the thread ends: every use is `try_with`, and a
    // registry that is gone has nothing left to say. The number is what counts.
    #[cfg(debug_assertions)]
    thread_local!(static TYPES: RefCell<BTreeMap<&'static str, usize>> = const { RefCell::new(BTreeMap::new()) });

    // The addresses of this thread's live DOM objects: the heap an object is in is the one of the
    // thread that made it, and this is how a handle finds out whether it is on that thread. Like
    // the registry above it has a destructor, so every use is `try_with`.
    #[cfg(debug_assertions)]
    thread_local!(static OWNED: RefCell<HashSet<usize, BuildHasherDefault<AddressHasher>>> = RefCell::new(HashSet::default()));

    /// A hasher for addresses: they are already well spread, and every handle of a debug build
    /// looks one up when it is cloned and when it is dropped.
    #[cfg(debug_assertions)]
    #[derive(Default)]
    pub(super) struct AddressHasher(u64);

    #[cfg(debug_assertions)]
    impl Hasher for AddressHasher {
        fn finish(&self) -> u64 {
            // The product's low bits are weak for an address that is a multiple of 16; its
            // high bits are not.
            self.0.rotate_left(26)
        }

        fn write(&mut self, bytes: &[u8]) {
            for &byte in bytes {
                self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        }

        fn write_usize(&mut self, value: usize) {
            self.0 = (value as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        }
    }

    /// Records that the object at `object` is in this thread's heap.
    #[cfg(debug_assertions)]
    pub(super) fn register(object: *const ()) {
        let _ = OWNED.try_with(|owned| owned.borrow_mut().insert(object.addr()));
    }

    /// Whether the object at `object` is in this thread's heap, or `None` when the thread's
    /// state is gone (it is ending).
    #[cfg(debug_assertions)]
    pub(super) fn is_registered(object: *const ()) -> Option<bool> {
        OWNED
            .try_with(|owned| owned.borrow().contains(&object.addr()))
            .ok()
    }

    #[cfg(debug_assertions)]
    pub(super) fn types() -> Vec<(&'static str, usize)> {
        TYPES
            .try_with(|types| {
                types
                    .borrow()
                    .iter()
                    .map(|(&name, &count)| (name, count))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(super) fn live() -> usize {
        LIVE.get()
    }

    pub(super) fn wrappers() -> usize {
        WRAPPERS.get()
    }

    pub(super) fn wrapper_made() {
        WRAPPERS.set(WRAPPERS.get() + 1);
    }

    pub(super) fn wrapper_freed() {
        WRAPPERS.set(WRAPPERS.get().saturating_sub(1));
    }

    /// The value of a counted allocation. It is the value and nothing else, so a handle to the
    /// allocation can be read as a handle to the value.
    #[repr(transparent)]
    pub(super) struct Counted<T>(T);

    impl<T> Counted<T> {
        pub(super) fn new(value: T) -> Counted<T> {
            LIVE.set(LIVE.get() + 1);
            #[cfg(debug_assertions)]
            let _ = TYPES.try_with(|types| {
                *types
                    .borrow_mut()
                    .entry(std::any::type_name::<T>())
                    .or_default() += 1;
            });
            Counted(value)
        }
    }

    impl<T> Drop for Counted<T> {
        fn drop(&mut self) {
            LIVE.set(LIVE.get() - 1);
            // `Counted` is `repr(transparent)`: its address is the value's, which is what a
            // handle's is.
            #[cfg(debug_assertions)]
            let _ =
                OWNED.try_with(|owned| owned.borrow_mut().remove(&std::ptr::from_ref(self).addr()));
            #[cfg(debug_assertions)]
            let _ = TYPES.try_with(|types| {
                let mut types = types.borrow_mut();
                let name = std::any::type_name::<T>();
                if let Some(count) = types.get_mut(name) {
                    *count -= 1;
                    if *count == 0 {
                        types.remove(name);
                    }
                }
            });
        }
    }

    impl<T: Trace> Finalize for Counted<T> {
        boa_gc::empty_finalize!();
    }

    // SAFETY: the one thing in a `Counted` is the value, and each method hands the call on to
    // it. `run_finalizer` is handed on too: it is the value's own word that it is about to be
    // swept. Boa's handles need none: they are given back when they are dropped.
    unsafe impl<T: Trace> Trace for Counted<T> {
        unsafe fn trace(&self, tracer: &mut Tracer) {
            // SAFETY: as for the caller, which is the collector.
            unsafe { Trace::trace(&self.0, tracer) }
        }

        unsafe fn trace_non_roots(&self) {
            // SAFETY: as above.
            unsafe { Trace::trace_non_roots(&self.0) }
        }

        fn run_finalizer(&self) {
            boa_gc::finalize_one(self);
            Trace::run_finalizer(&self.0);
        }
    }
}
