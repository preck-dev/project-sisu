// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Leaving a thread in order, and the teardown count (issue 14 of
//! `docs/design/boa-swap/milestone-2.md`; the plan, 4.1, "Leaving a thread in order").
//!
//! # The crash
//!
//! When a thread ends, Boa's collector frees whatever is left from the destructor of a
//! thread-local, at a point among the thread's other destructors that the standard library does
//! not promise. The `Drop` of a value in the heap that uses another thread-local finds it
//! destroyed already if that one was first used later than the heap was (destructors run
//! in the reverse order of first use on Linux), and the panic that follows, inside a
//! destructor, aborts the process. The probe crashed there until its destructor stopped using a
//! thread-local. A DOM object's `Drop` may well use one (the counts of this module's neighbour,
//! `live.rs`, had to be made numbers with no destructor for it), so the thread must not leave it
//! to chance.
//!
//! # The function
//!
//! [`shut_down_thread`] is what a script thread calls, once, when it has finished with script and
//! before it ends. In this order, it:
//!
//! 1. marks the thread as shut down ([`thread_is_alive`] is `false` from here on), the
//!    counterpart of Servo's `mark_runtime_dead`: the debug guard in
//!    [`Dom::downcast`](super::Dom::downcast) fires on a DOM object that is touched after this;
//! 2. sweeps and empties the table of [`Trusted`](super::Trusted) ([`destruct_trusted`]) and
//!    the tables of the stand-in (its roots, its registered realms and the strings that it
//!    handed out), which hold handles;
//! 3. drops the `Context` it is given, and with it the realms and the tables of each world
//!    (prototypes and document) in their host data;
//! 4. runs a collection, and reads the count of live DOM objects: what is left now is what
//!    nothing frees, which is a leak (a handle in a field that a struct forgot to trace, a
//!    cycle through a `Heap`);
//! 5. calls `shutdown()` of `collector-control`, which frees everything left while all the
//!    thread's thread-locals are alive;
//! 6. returns what it found as a [`Teardown`].
//!
//! The report is read at step 4 because after step 5 the count is zero by construction:
//! `shutdown()` drops every object, a leaked one included.
//!
//! # What the caller must have done
//!
//! The function is `unsafe`, because `shutdown()` is: **no handle of this thread's heap may be
//! alive outside the heap**. That means every [`Dom`](super::Dom), [`DomRoot`](super::DomRoot),
//! [`WeakRef`](super::WeakRef), `JsObject`, `Realm` and `Context` of the thread has been dropped
//! or forgotten, or is owned by a value in the heap. The one `Context` that the thread has is
//! passed in, so that it goes at the right moment, after the tables that point into it and
//! before the collection; a thread that uses the stand-in's `Runtime` (`js::rust::Runtime`)
//! drops it first and passes `None`. A handle left in a thread-local of the thread's own is the
//! caller's to drop too. None of this can be checked here.
//!
//! # The test mode
//!
//! A thread that is in the test mode ([`set_test_mode`]) fails when the count at step 4 is above
//! zero: [`shut_down_thread`] finishes the teardown and then panics, with a message that names
//! the type of each object that was left. The names are kept in debug builds, which tests are;
//! a release build with the feature `dom-live-count` has the count and says so.
//! [`testing::on_a_thread_of_its_own`] is the helper that the tests of this crate use: it runs a
//! test on a thread of its own, in the test mode, and shuts the thread down at the end.

use std::cell::Cell;
use std::fmt;

use boa_engine::Context;

use super::live;
use super::trusted::{destruct_trusted, sweep_trusted, trusted_entries};

// Numbers with no destructor, so they can be read and written at any point in the life of the
// thread, also while the collector frees what is left as the thread ends.
thread_local! {
    static THREAD_ACTIVE: Cell<bool> = const { Cell::new(true) };
    static TEST_MODE: Cell<bool> = const { Cell::new(false) };
}

/// Whether the calling thread is still in the part of its life in which DOM objects may be
/// used: `true` until [`shut_down_thread`] starts.
///
/// Servo's `runtime_is_alive` (`script_bindings/script_runtime.rs`), which `Castable::is` asserts
/// in debug builds so that a `Drop` that runs while the runtime shuts down cannot touch DOM
/// objects. [`Dom::downcast`](super::Dom::downcast) asserts the same.
#[must_use]
pub fn thread_is_alive() -> bool {
    THREAD_ACTIVE.get()
}

/// Puts the calling thread in the test mode, or takes it out. In it, [`shut_down_thread`] panics
/// if DOM objects are left, naming their types. It is off on a new thread.
pub fn set_test_mode(on: bool) {
    TEST_MODE.set(on);
}

/// Whether the calling thread is in the test mode.
#[must_use]
pub fn test_mode() -> bool {
    TEST_MODE.get()
}

/// One kind of DOM object that was left alive, as the registry of a debug build names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveType {
    /// The name of the Rust type, with its path, as `std::any::type_name` gives it.
    pub name: &'static str,
    /// How many objects of that type were alive.
    pub count: usize,
}

/// What [`shut_down_thread`] found. The counts are those of the point after the collection and
/// before `shutdown()` (step 4 of the list in the module's documentation).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Teardown {
    /// The number of DOM objects alive, or `None` in a build that does not count (a release
    /// build without the feature `dom-live-count`). Zero is a clean end.
    pub live_objects: Option<usize>,
    /// The Rust type of each of them, in the order of the names. Empty if none is alive, and
    /// also in a build that counts but keeps no names (release with `dom-live-count`).
    pub live_types: Vec<LiveType>,
    /// The number of wrappers alive (the objects of the engine that [`wrap`](super::wrap)
    /// makes), or `None`, as for `live_objects`.
    pub live_wrappers: Option<usize>,
    /// The number of allocations of the collector that were alive, of any kind: DOM objects,
    /// wrappers, ephemerons, whatever else the thread's code allocated. `shutdown()` freed them
    /// all.
    pub live_allocations: usize,
    /// The number of entries that [`Trusted`](super::Trusted)'s table still had after the last
    /// sweep: objects that a `Trusted` somewhere kept alive when the thread ended. They were
    /// dropped by this function.
    pub trusted_entries: usize,
}

impl Teardown {
    /// Whether no DOM object was left alive. `false` in a build that does not count, which
    /// cannot say.
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.live_objects == Some(0)
    }
}

impl fmt::Display for Teardown {
    /// What the failure of the test mode says: the count, and the type of each object.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.live_objects {
            None => f.write_str(
                "this build does not count live DOM objects: test a debug build, or add --features dom-live-count",
            ),
            Some(0) => f.write_str("no DOM object was alive at the end of the thread"),
            Some(count) => {
                write!(
                    f,
                    "{count} DOM object{} still alive at the end of the thread, after the collection",
                    if count == 1 { " was" } else { "s were" }
                )?;
                if self.live_types.is_empty() {
                    f.write_str(" (the names of the types are kept in debug builds only)")?;
                }
                for LiveType { name, count } in &self.live_types {
                    write!(f, "\n  {count} x {name}")?;
                }
                Ok(())
            },
        }
    }
}

/// Ends the calling thread's use of DOM objects, in order: the one function that a thread calls
/// before it ends. The module's documentation lists what it does, and why.
///
/// `context` is the thread's Boa context, if the caller has it by value; it is dropped at the
/// right moment, with the worlds in its realms. A thread that uses the stand-in's `Runtime` has
/// dropped that already, and passes `None`.
///
/// It never panics on account of what it found, unless the thread is in the test mode
/// ([`set_test_mode`]): then, once the teardown is done, it panics if a DOM object was left,
/// with the report as its message. It does not panic while the thread is already panicking.
/// A debug build also fails, in the test mode or not, if a finalizer of the thread had brought a
/// dead object back.
///
/// # Safety
///
/// No handle to this thread's heap may be alive outside the heap: see "What the caller must have
/// done" in the module's documentation, and `boa_gc::control::shutdown`, which has the same
/// requirement and is called here.
pub unsafe fn shut_down_thread(context: Option<Context>) -> Teardown {
    THREAD_ACTIVE.set(false);

    // The tables that hold handles. `Trusted`'s first: an entry that is only waiting for a sweep
    // is not a leak, and one that a `Trusted` still holds is counted before it is dropped.
    sweep_trusted();
    let trusted_entries = trusted_entries();
    destruct_trusted();
    super::super::object::clear_thread_state();
    super::super::roots::clear();

    // The context, with the realms and the worlds in them.
    drop(context);

    boa_gc::force_collect();
    let report = Teardown {
        live_objects: live::live_objects(),
        live_types: live::live_types()
            .into_iter()
            .map(|(name, count)| LiveType { name, count })
            .collect(),
        live_wrappers: live::live_wrappers(),
        live_allocations: boa_gc::control::live_allocations(),
        trusted_entries,
    };

    // SAFETY: as for the caller. Everything of the thread that held a handle is gone: the
    // tables and the context above, and the rest is the caller's promise.
    unsafe { boa_gc::control::shutdown() };
    crate::boa::gc::debug_assert_nothing_brought_back();

    if test_mode() && !report.is_clean() && !std::thread::panicking() {
        panic!("js::dom::shut_down_thread: {report}");
    }
    report
}

/// Helpers for the tests of this crate and of the crates that test it, so that the count of live
/// objects is checked at the end of each test by one function and not by a copy in each file.
pub mod testing {
    use super::{Teardown, set_test_mode, shut_down_thread};

    /// Runs a full collection on the calling thread, for a test that looks at what it frees (with
    /// [`live_objects`](crate::boa::dom::live_objects)). It is `boa_gc::force_collect`, for the crates that
    /// test `js::dom` and have no dependency on Boa's collector of their own.
    pub fn collect() {
        boa_gc::force_collect();
    }

    /// Whether the prototype object of the interface `proto_id` in the current world has the member `name` already.
    /// The object is not asked for it, which would make its members (`js::dom::interface`). An interface that is not
    /// made yet has none.
    pub fn member_is_made(
        cx: &mut impl crate::boa::dom::ContextAccess,
        proto_id: u16,
        name: &str,
    ) -> bool {
        crate::boa::dom::world_prototype(cx, proto_id).is_some_and(|prototype| {
            prototype
                .borrow()
                .properties()
                .contains_key(&boa_engine::JsString::from(name).into())
        })
    }

    /// The prototype ids of the interfaces that the current world has made, in the order in which it made them.
    pub fn made_interfaces(cx: &mut impl crate::boa::dom::ContextAccess) -> Vec<u16> {
        crate::boa::dom::world::made_prototypes(cx)
    }

    /// The `WeakMap` in which the window of `global` keeps what it made for realms of other origins.
    pub fn cross_origin_map(
        global: crate::boa::gc::HandleObject<'_>,
    ) -> *mut crate::boa::jsapi::JSObject {
        crate::boa::dom::window_proxy::cross_origin_map(global)
    }

    /// Runs `test` on a thread of its own, so that it has a collector, a count and a table of
    /// `Trusted` of its own, in the test mode, and shuts the thread down when it returns. The
    /// thread must have no DOM object when it starts, and none when `test` is over: a count
    /// above zero fails the test, naming the types, as [`shut_down_thread`] does in the test
    /// mode. Returns the report, for a test that wants to look at more of it than the count.
    ///
    /// `test` makes whatever it needs and drops it before it returns: its handles, its context
    /// and its runtime. That is what makes the call of `shut_down_thread` sound.
    ///
    /// # Panics
    /// If the test panics, with its message; if the build does not count live DOM objects; if
    /// the thread had a DOM object when it began, or has one at the end.
    #[track_caller]
    pub fn on_a_thread_of_its_own(test: impl FnOnce() + Send + 'static) -> Teardown {
        let result = std::thread::spawn(move || {
            assert_eq!(
                super::live::live_objects(),
                Some(0),
                "a new thread has no DOM object, in a build that counts them: test a debug build, or add --features dom-live-count"
            );
            set_test_mode(true);
            // With the feature `gc-stress` the thread starts in the mode that collects at every
            // allocation (`stress.rs`); without it this does nothing.
            super::super::stress::start_thread();
            test();
            // SAFETY: `test` has returned, so what it made is dropped, as the contract of this
            // function says; nothing else on this new thread holds a handle.
            unsafe { shut_down_thread(None) }
        })
        .join();
        match result {
            Ok(report) => report,
            Err(panic) => std::panic::resume_unwind(panic),
        }
    }
}
