// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `Dom<T>` and `DomRoot<T>`: the two names of a handle to a DOM object.
//!
//! Both hold one counted handle of Boa's collector, a `Gc<T>`, and nothing else. Why it is a
//! `Gc<T>` and not a pointer to the value is in the documentation of the module.

use std::hash::{Hash, Hasher};
use std::mem::ManuallyDrop;
use std::ops::Deref;
use std::{fmt, ptr};

use boa_gc::{Finalize, Gc, Trace, Tracer};

use super::inherit::{DomStruct, Inherits};
use super::live;

/// The largest alignment that a DOM object may have. Up to it, `boa_gc` puts the value at the
/// same place in its allocation whatever its alignment (`Gc::from_ref`, topic `gc-from-ref` of
/// our fork of Boa).
pub const MAX_ALIGN: usize = 16;

/// A reference to a DOM object, for a field of another DOM object.
///
/// It is one counted handle of Boa's collector. Where it sits decides what it is: reported by
/// the `Trace` of an object in the collector, it keeps its target alive for as long as that
/// object is alive; anywhere else (the stack, a `Box`, a field that is not traced) it is a
/// root. A field that a struct forgets to trace is therefore a leak, and never a dangling
/// pointer.
///
/// On SpiderMonkey a `Dom<T>` on the stack is an error that `crown` looks for. Here it is a
/// handle like any other; [`DomRoot`] stays as the name for one that is meant to be a root, so
/// that code written for SpiderMonkey reads the same (decision D3 of
/// `docs/design/boa-swap/milestone-2.md`).
#[repr(transparent)]
pub struct Dom<T: Trace + 'static> {
    handle: Gc<T>,
}

impl<T: DomStruct> Dom<T> {
    /// Moves `value` into the collector and returns the first handle to it.
    ///
    /// This is the only way in. A struct with an alignment above 16 is refused at compile time.
    pub fn new(value: T) -> Dom<T> {
        const {
            // The test `dom_alignment` looks for this text in the compiler's output.
            assert!(
                align_of::<T>() <= MAX_ALIGN,
                "js::dom: the alignment of a DOM object must be 16 or less, or it cannot be found again from a reference to its parent"
            );
        }
        Dom {
            handle: live::allocate(value),
        }
    }

    /// A new handle to the object that `value` is, or is the start of.
    ///
    /// `value` may be the parent at the start of a derived object: the handle is then to the
    /// whole object, typed as its parent, as [`Dom::upcast`] gives it.
    pub fn from_ref(value: &T) -> Dom<T> {
        // The count of a handle is not atomic: a handle is made only on the thread of its heap.
        #[cfg(debug_assertions)]
        super::live::assert_on_heap_thread(ptr::from_ref(value).cast(), "made from a reference");
        // SAFETY: a `&T` of a `DomStruct` is the value of an allocation of the collector, or
        // the parent at offset 0 of one (the third promise of `DomStruct`), and what was
        // allocated has an alignment of 16 at most (`Dom::new`). The allocation is alive while
        // the reference is, because the reference came out of a handle.
        Dom {
            handle: unsafe { Gc::from_ref(value) },
        }
    }

    /// A handle to the same object under the name that is meant for the stack.
    pub fn as_rooted(&self) -> DomRoot<T> {
        DomRoot { dom: self.clone() }
    }

    /// The handle as one to the parent, or to an ancestor further up, that the object starts
    /// with. Nothing is counted: the handle is the same one.
    ///
    /// This is a function and not a method, as on SpiderMonkey, so that `upcast` on a handle
    /// goes on meaning the method of the object behind it.
    pub fn upcast<P>(this: Dom<T>) -> Dom<P>
    where
        P: DomStruct,
        T: Inherits<P>,
    {
        let handle = this.into_gc();
        // SAFETY: a `T` starts with a `P` (`Inherits`), and both are aligned to 16 at most, so
        // the value is at the same place in the allocation under either type. The allocation
        // goes on being traced and freed as what it was made as.
        Dom {
            handle: unsafe { Gc::cast_unchecked::<P>(handle) },
        }
    }

    /// The handle as one to a derived type, if the object is of that type. If it is not, the
    /// handle is dropped.
    pub fn downcast<C>(this: Dom<T>) -> Option<Dom<C>>
    where
        C: Inherits<T>,
    {
        // The guard of `Castable::is` in Servo (`script_bindings/inheritance.rs`), which catches
        // a `Drop` that interacts with DOM objects while the runtime shuts down and finalizes
        // what is left. Here it is the thread that shuts down (`shut_down_thread`).
        debug_assert!(
            super::thread_is_alive(),
            "Attempting to interact with DOM objects after the thread has shut down."
        );
        if !C::is_instance(&this) {
            return None;
        }
        let handle = this.into_gc();
        // SAFETY: the object is a `C` (the second promise of `Inherits`), and a `C` starts with
        // the `T` that the handle pointed at.
        Some(Dom {
            handle: unsafe { Gc::cast_unchecked::<C>(handle) },
        })
    }
}

impl<T: Trace + 'static> Dom<T> {
    /// The handle as one to another type, with no check.
    ///
    /// This is for `js::dom`'s own code, which reads a handle to any DOM object as a handle to
    /// the `Reflector` that the object starts with, and back (`DomObject`).
    ///
    /// # Safety
    /// The object must be a `P` or start with one (a `P` at offset 0), and `P` must be aligned
    /// to 16 at most, so that the value is at the same place in the allocation under either
    /// type.
    pub(super) unsafe fn cast_unchecked<P: Trace + 'static>(this: Dom<T>) -> Dom<P> {
        let handle = this.into_gc();
        // SAFETY: as for the caller.
        Dom {
            handle: unsafe { Gc::cast_unchecked::<P>(handle) },
        }
    }

    /// The collector's own handle, for `js::dom`'s own code (weak references).
    pub(super) fn gc(&self) -> &Gc<T> {
        &self.handle
    }

    /// The collector's own handle, which this one is given up for. It is not dropped, so the
    /// check of `drop` does not run: the count goes on in the handle that is returned.
    fn into_gc(self) -> Gc<T> {
        let this = ManuallyDrop::new(self);
        // SAFETY: `this` is never used or dropped again, so the handle is moved out and not
        // copied.
        unsafe { ptr::read(&raw const this.handle) }
    }

    /// A handle made from the collector's own, which is moved in.
    pub(super) fn from_gc(handle: Gc<T>) -> Dom<T> {
        Dom { handle }
    }

    /// The address of the object. It does not move for as long as it is alive.
    pub fn as_ptr(&self) -> *const T {
        ptr::from_ref::<T>(&self.handle)
    }
}

impl<T: Trace + 'static> Deref for Dom<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.handle
    }
}

impl<T: Trace + 'static> Clone for Dom<T> {
    fn clone(&self) -> Dom<T> {
        // The check of the plan's 4.1 and risk R10, here and in `drop`: the count of a handle is
        // not atomic, so it may change only on the thread of its heap. Debug builds only.
        #[cfg(debug_assertions)]
        super::live::assert_on_heap_thread(self.as_ptr().cast(), "cloned");
        Dom {
            handle: Gc::clone(&self.handle),
        }
    }
}

/// The other half of the check of `clone` (debug builds only: a release build has no `Drop` here,
/// and the handle's own is the collector's).
#[cfg(debug_assertions)]
impl<T: Trace + 'static> Drop for Dom<T> {
    fn drop(&mut self) {
        // While the collector drops values, reading the object through the handle is not allowed.
        if boa_gc::finalizer_safe() {
            super::live::assert_on_heap_thread(self.as_ptr().cast(), "dropped");
        }
    }
}

/// Two handles are equal when they are to the same object.
impl<T: Trace + 'static> PartialEq for Dom<T> {
    fn eq(&self, other: &Self) -> bool {
        Gc::ptr_eq(&self.handle, &other.handle)
    }
}

/// A handle equals a reference when the reference is to its object.
impl<T: Trace + 'static> PartialEq<&T> for Dom<T> {
    fn eq(&self, other: &&T) -> bool {
        ptr::eq(self.as_ptr(), *other)
    }
}

impl<T: Trace + 'static> Eq for Dom<T> {}

/// Hashes the address of the object.
impl<T: Trace + 'static> Hash for Dom<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_ptr().hash(state);
    }
}

impl<T: Trace + fmt::Debug + 'static> fmt::Debug for Dom<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        (**self).fmt(f)
    }
}

impl<T: Trace + 'static> Finalize for Dom<T> {
    boa_gc::empty_finalize!();
}

// SAFETY: a `Dom` holds one handle, and each method hands the call on to that handle's own
// implementation. All three are needed: `trace_non_roots` is what makes a `Dom` in a traced
// field not a root and `trace` keeps its target alive. The handle is given back when it is
// dropped, also in a sweep.
unsafe impl<T: Trace + 'static> Trace for Dom<T> {
    unsafe fn trace(&self, tracer: &mut Tracer) {
        // SAFETY: as for the caller, which is the collector.
        unsafe { Trace::trace(&self.handle, tracer) }
    }

    unsafe fn trace_non_roots(&self) {
        // SAFETY: as above.
        unsafe { Trace::trace_non_roots(&self.handle) }
    }

    fn run_finalizer(&self) {
        boa_gc::finalize_one(self);
        Trace::run_finalizer(&self.handle);
    }
}

/// A reference to a DOM object, for the stack.
///
/// It is the same handle as a [`Dom`] under another name, and it dereferences to the object.
/// The name says what the handle is for, not what it is: outside the collector it is a root
/// because it is there, and in a traced field of an object it is not one. On SpiderMonkey a
/// `DomRoot` is a root wherever it is, and its `trace` does nothing; here it reports its
/// handle, so a cycle through one that was put in a DOM object is collected.
#[repr(transparent)]
pub struct DomRoot<T: Trace + 'static> {
    dom: Dom<T>,
}

impl<T: DomStruct> DomRoot<T> {
    /// A new handle to the object that `value` is, or is the start of. See [`Dom::from_ref`].
    pub fn from_ref(value: &T) -> DomRoot<T> {
        DomRoot {
            dom: Dom::from_ref(value),
        }
    }

    /// A handle to the same object under the name that is meant for a field of a DOM object.
    pub fn as_traced(&self) -> Dom<T> {
        self.dom.clone()
    }

    /// The handle as one to the parent, or to an ancestor further up. See [`Dom::upcast`].
    pub fn upcast<P>(root: DomRoot<T>) -> DomRoot<P>
    where
        P: DomStruct,
        T: Inherits<P>,
    {
        DomRoot {
            dom: Dom::upcast(root.dom),
        }
    }

    /// The handle as one to a derived type, if the object is of that type. See
    /// [`Dom::downcast`].
    pub fn downcast<C>(root: DomRoot<T>) -> Option<DomRoot<C>>
    where
        C: Inherits<T>,
    {
        Dom::downcast(root.dom).map(|dom| DomRoot { dom })
    }
}

impl<T: Trace + 'static> Deref for DomRoot<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.dom
    }
}

impl<T: Trace + 'static> Clone for DomRoot<T> {
    fn clone(&self) -> DomRoot<T> {
        DomRoot {
            dom: self.dom.clone(),
        }
    }
}

/// Two handles are equal when they are to the same object.
impl<T: Trace + 'static> PartialEq for DomRoot<T> {
    fn eq(&self, other: &Self) -> bool {
        self.dom == other.dom
    }
}

impl<T: Trace + 'static> Eq for DomRoot<T> {}

/// Hashes the address of the object, as [`Dom`] does.
impl<T: Trace + 'static> Hash for DomRoot<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.dom.hash(state);
    }
}

impl<T: Trace + fmt::Debug + 'static> fmt::Debug for DomRoot<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.dom.fmt(f)
    }
}

/// The same handle under the other name. Nothing is counted.
impl<T: Trace + 'static> From<Dom<T>> for DomRoot<T> {
    fn from(dom: Dom<T>) -> DomRoot<T> {
        DomRoot { dom }
    }
}

/// The same handle under the other name. Nothing is counted.
impl<T: Trace + 'static> From<DomRoot<T>> for Dom<T> {
    fn from(root: DomRoot<T>) -> Dom<T> {
        root.dom
    }
}

impl<T: Trace + 'static> Finalize for DomRoot<T> {
    boa_gc::empty_finalize!();
}

// SAFETY: a `DomRoot` holds one `Dom`, and each method hands the call on to it.
unsafe impl<T: Trace + 'static> Trace for DomRoot<T> {
    unsafe fn trace(&self, tracer: &mut Tracer) {
        // SAFETY: as for the caller, which is the collector.
        unsafe { Trace::trace(&self.dom, tracer) }
    }

    unsafe fn trace_non_roots(&self) {
        // SAFETY: as above.
        unsafe { Trace::trace_non_roots(&self.dom) }
    }

    fn run_finalizer(&self) {
        boa_gc::finalize_one(self);
        Trace::run_finalizer(&self.dom);
    }
}

/// What must hold of the two handles, checked when the crate is compiled: each is 8 bytes, with
/// room for `None` in them, for an object of alignment 8 and of 16; and neither may be sent to
/// another thread or shared with one, because the count that a handle changes is not atomic.
// The two structs are only ever named as types, never made.
#[allow(dead_code)]
mod assertions {
    use boa_gc::{Finalize, Trace, empty_trace};

    use super::{Dom, DomRoot};

    struct Align8(u64);

    #[repr(align(16))]
    struct Align16(u8);

    impl Finalize for Align8 {
        boa_gc::empty_finalize!();
    }
    impl Finalize for Align16 {
        boa_gc::empty_finalize!();
    }

    // SAFETY: a number holds no handle of the collector.
    unsafe impl Trace for Align8 {
        empty_trace!();
    }

    // SAFETY: as above.
    unsafe impl Trace for Align16 {
        empty_trace!();
    }

    const _: () = {
        assert!(align_of::<Align8>() == 8);
        assert!(align_of::<Align16>() == 16);

        assert!(size_of::<Dom<Align8>>() == 8);
        assert!(size_of::<Option<Dom<Align8>>>() == 8);
        assert!(size_of::<DomRoot<Align8>>() == 8);
        assert!(size_of::<Option<DomRoot<Align8>>>() == 8);

        assert!(size_of::<Dom<Align16>>() == 8);
        assert!(size_of::<Option<Dom<Align16>>>() == 8);
        assert!(size_of::<DomRoot<Align16>>() == 8);
        assert!(size_of::<Option<DomRoot<Align16>>>() == 8);
    };

    // A type that is `Send` has two impls of `AmbiguousIfSend` to choose from, and the compiler
    // cannot infer which `A` is meant; a type that is not has one. The same for `Sync`. So the
    // function below compiles only while the four lines name types that are neither. `Align8`
    // itself is both, so it is the handle that takes them away.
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
        fn is_send_and_sync<T: Send + Sync>() {}
        is_send_and_sync::<Align8>();

        <Dom<Align8> as AmbiguousIfSend<_>>::check();
        <Dom<Align8> as AmbiguousIfSync<_>>::check();
        <DomRoot<Align8> as AmbiguousIfSend<_>>::check();
        <DomRoot<Align8> as AmbiguousIfSync<_>>::check();
    };
}
