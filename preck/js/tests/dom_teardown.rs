// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `js::dom::shut_down_thread` and the teardown count (issue 14 of
//! `docs/design/boa-swap/milestone-2.md`; the plan, 4.1, "Leaving a thread in order").
//!
//! The criteria of the issue, in the order that it lists them:
//!
//! 1. the function drops the tables of the thread (`Trusted`'s, the worlds'), collects, shuts the
//!    heap down and reports the count: the tests of "What the function does";
//! 2. a count above zero fails the test, naming the types: "The test mode";
//! 3. the crash that the probe found, shown to happen without the call and not to happen with
//!    it, and the guard against touching DOM objects once the thread is shut down: "The crash of
//!    the probe" and "The guard";
//! 4. a leak on purpose, named: "A leak on purpose";
//! 5. the count is zero at the end of every test of issues 8 to 13: that is the helper
//!    `js::dom::testing::on_a_thread_of_its_own`, which each of those test files ends its tests
//!    with, and which this file uses as well.
//!
//! The crash is shown in a child process: it aborts the process that it happens in, so the test
//! runs this test binary again, for one test of its own, and reads how that ended.
//!
//! Boa only: there is no `js::dom` under the feature `spidermonkey`.

#![cfg(all(feature = "boa", target_pointer_width = "64"))]

use std::any::Any;
use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;

use boa_engine::Context;
use boa_engine::gc::{empty_trace, force_collect};
use boa_engine::prelude::{Finalize, Trace};
use js::dom::{
    Dom, DomObject, DomRoot, DomStruct, HasPrototype, Inherits, MaybeUnreflectedDom,
    PrototypeInitializer, Reflector, Trusted, install_world, live_objects, set_test_mode,
    set_world_document, shut_down_thread, test_mode, testing, thread_is_alive, trusted_entries,
};

// --- The model ----------------------------------------------------------------------------------

const THING_ID: u16 = 1;
const SUB_ID: u16 = 2;

thread_local! {
    /// The names of the objects of this thread that have been freed.
    static FREED: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
}

/// Records its name when the allocation it sits in is freed. It holds no handle.
struct Canary(&'static str);

impl Drop for Canary {
    fn drop(&mut self) {
        // When a thread ends, the collector frees what is left while the thread's other state
        // is being destroyed, and the list may be gone by then.
        let _ = FREED.try_with(|freed| freed.borrow_mut().push(self.0));
    }
}

impl Finalize for Canary {}

// SAFETY: a name holds no handle of the collector.
unsafe impl Trace for Canary {
    empty_trace!();
}

fn freed(name: &str) -> bool {
    FREED.with(|freed| freed.borrow().contains(&name))
}

/// A DOM object with a reflector, as `Trusted` and the worlds need, and a canary.
#[repr(C)]
#[derive(Trace, Finalize)]
struct Thing {
    reflector: Reflector,
    canary: Canary,
}

/// A thing that is more than a thing, so that there is a downcast to guard.
#[repr(C)]
#[derive(Trace, Finalize)]
struct Sub {
    thing: Thing,
}

// SAFETY (all the impls below): both structs are `#[repr(C)]`, aligned to 8, start with a
// `Reflector` (directly or through the parent), and are only made by `new_thing` and `new_sub`,
// which put them in the collector at once.
unsafe impl DomStruct for Thing {}
unsafe impl DomStruct for Sub {}

// SAFETY: see above.
unsafe impl DomObject for Thing {
    type ReflectorType = ();

    fn reflector(&self) -> &Reflector {
        &self.reflector
    }

    fn derives(proto_id: u16) -> bool {
        matches!(proto_id, THING_ID | SUB_ID)
    }
}

// SAFETY: as above; `Thing` is the parent of `Sub`.
unsafe impl DomObject for Sub {
    type ReflectorType = ();

    fn reflector(&self) -> &Reflector {
        self.thing.reflector()
    }

    fn derives(proto_id: u16) -> bool {
        proto_id == SUB_ID
    }
}

// SAFETY: a `Sub` starts with a `Thing`, and `is_instance` asks the object's prototype id.
unsafe impl Inherits<Thing> for Sub {
    fn is_instance(thing: &Thing) -> bool {
        Sub::derives(thing.reflector.proto_id())
    }
}

impl PrototypeInitializer for Thing {
    fn set_proto_id(&mut self, id: u16) {
        PrototypeInitializer::set_proto_id(&mut self.reflector, id);
    }
}

impl PrototypeInitializer for Sub {
    fn set_proto_id(&mut self, id: u16) {
        self.thing.set_proto_id(id);
    }
}

impl HasPrototype for Thing {
    const PROTOTYPE_ID: u16 = THING_ID;
}

impl HasPrototype for Sub {
    const PROTOTYPE_ID: u16 = SUB_ID;
}

fn thing_value(name: &'static str) -> Thing {
    Thing {
        reflector: Reflector::new(),
        canary: Canary(name),
    }
}

fn new_thing(name: &'static str) -> DomRoot<Thing> {
    MaybeUnreflectedDom::from_box(Box::new(thing_value(name))).into_root()
}

fn new_sub(name: &'static str) -> DomRoot<Sub> {
    MaybeUnreflectedDom::from_box(Box::new(Sub {
        thing: thing_value(name),
    }))
    .into_root()
}

/// The message of a panic that was caught, or an empty string if it had none.
fn message_of(panic: &(dyn Any + Send)) -> String {
    if let Some(message) = panic.downcast_ref::<String>() {
        message.clone()
    } else if let Some(message) = panic.downcast_ref::<&str>() {
        (*message).to_owned()
    } else {
        String::new()
    }
}

/// A struct that has a field that the collector is not told about, and so does not free what the
/// field holds when the struct is freed: probe check 14.
#[repr(C)]
#[derive(Trace, Finalize)]
struct Holder {
    canary: Canary,
    #[unsafe_ignore_trace]
    hidden: RefCell<Option<Dom<Leaked>>>,
}

/// What a [`Holder`] leaks: it holds itself in a field that is not traced.
#[repr(C)]
#[derive(Trace, Finalize)]
struct Leaked {
    canary: Canary,
    #[unsafe_ignore_trace]
    itself: RefCell<Option<Dom<Leaked>>>,
}

// SAFETY: both are `#[repr(C)]`, aligned to 8, and made in the call of `Dom::new` only.
unsafe impl DomStruct for Holder {}
unsafe impl DomStruct for Leaked {}

/// Makes a `Leaked` that no collection can free: it is a circle of handles that are not traced.
/// The `Holder` that also held it is dropped and collected.
fn leak_on_purpose(name: &'static str) {
    let leaked = Dom::new(Leaked {
        canary: Canary(name),
        itself: RefCell::new(None),
    });
    *leaked.itself.borrow_mut() = Some(leaked.clone());
    let holder = Dom::new(Holder {
        canary: Canary("holder"),
        hidden: RefCell::new(Some(leaked)),
    });
    drop(holder);
    force_collect();
    force_collect();
    assert!(freed("holder"));
    assert!(!freed(name), "the object that the field holds is leaked");
}

// --- What the function does ------------------------------------------------------------------------

#[test]
fn a_thread_that_has_dropped_everything_ends_clean() {
    let report = testing::on_a_thread_of_its_own(|| {
        let thing = new_thing("thing");
        let sub = new_sub("sub");
        assert_eq!(live_objects(), Some(2));
        drop((thing, sub));
    });
    assert!(report.is_clean());
    assert_eq!(report.live_objects, Some(0));
    assert!(report.live_types.is_empty());
    assert_eq!(report.live_wrappers, Some(0));
    assert_eq!(report.trusted_entries, 0);
    assert_eq!(report.live_allocations, 0);
}

/// The thread is shut down: its objects are freed, the heap is empty and can be used again.
#[test]
fn the_heap_is_empty_afterwards_and_can_be_used_again() {
    testing::on_a_thread_of_its_own(|| {
        let thing = new_thing("first");
        drop(thing);
        // Not collected: the object is in the heap, with no handle to it.
        assert_eq!(live_objects(), Some(1));
        assert!(!freed("first"));
        // SAFETY: no handle of this thread is alive outside its heap.
        let report = unsafe { shut_down_thread(None) };
        assert!(report.is_clean(), "{report}");
        assert!(freed("first"));
        assert_eq!(boa_engine::gc::control::live_allocations(), 0);
        assert_eq!(live_objects(), Some(0));

        let again = new_thing("second");
        assert_eq!(live_objects(), Some(1));
        drop(again);
        force_collect();
        assert!(freed("second"));
    });
}

/// The table of `Trusted` is dropped by the call, and what it kept alive goes with it: the
/// `Trusted` that was left alive is counted, and can no longer be rooted.
#[test]
fn the_table_of_trusted_is_dropped_and_what_it_kept_is_freed() {
    let report = testing::on_a_thread_of_its_own(|| {
        let thing = new_thing("trusted");
        let trusted = Trusted::new(&*thing);
        drop(thing);
        force_collect();
        assert!(!freed("trusted"), "the table keeps it");
        assert_eq!(trusted_entries(), 1);

        // The `Trusted` is still alive when the thread is shut down. It holds no handle of the
        // collector (its handle is in the table), so that is allowed.
        // SAFETY: no handle of this thread is alive outside its heap.
        let report = unsafe { shut_down_thread(None) };
        assert!(report.is_clean(), "{report}");
        assert_eq!(report.trusted_entries, 1, "one entry was in the table");
        assert!(freed("trusted"));
        assert_eq!(trusted_entries(), 0);

        let result = catch_unwind(AssertUnwindSafe(|| trusted.root()));
        let panic = result.err().expect("the table was emptied");
        assert!(message_of(&*panic).contains("emptied"), "{panic:?}");
    });
    // The helper shut the thread down a second time, and found nothing in the table.
    assert_eq!(report.trusted_entries, 0);
}

/// An entry that has only been waiting for a sweep is not counted: the function sweeps first.
#[test]
fn an_entry_that_only_waits_for_its_sweep_is_not_counted() {
    let report = testing::on_a_thread_of_its_own(|| {
        let thing = new_thing("waiting");
        let trusted = Trusted::new(&*thing);
        drop(thing);
        // Dropped on this thread, so that the owner has been told and has not swept.
        drop(trusted);
        assert_eq!(trusted_entries(), 1);
    });
    assert_eq!(report.trusted_entries, 0);
    assert!(report.is_clean());
}

/// The worlds' tables go with the context that is passed in: a world's document is a DOM object
/// that its realm holds, and it is freed in the same call.
#[test]
fn the_context_goes_with_its_worlds_and_what_they_hold() {
    testing::on_a_thread_of_its_own(|| {
        let mut context = Context::default();
        install_world(&mut context, 0);
        let document = new_thing("document");
        set_world_document(&mut context, &*document);
        drop(document);
        force_collect();
        assert!(!freed("document"), "the world holds the document");
        assert_eq!(live_objects(), Some(1));

        // SAFETY: the context is passed in, the one handle that the test made is dropped, and
        // the world's table is in the realm, which is in the heap.
        let report = unsafe { shut_down_thread(Some(context)) };
        assert!(report.is_clean(), "{report}");
        assert!(freed("document"));
    });
}

// --- The test mode -------------------------------------------------------------------------------

#[test]
fn a_new_thread_is_not_in_the_test_mode_and_the_helper_puts_it_there() {
    thread::spawn(|| {
        js::dom::start_thread();
        assert!(!test_mode());
        set_test_mode(true);
        assert!(test_mode());
        set_test_mode(false);
        assert!(!test_mode());
    })
    .join()
    .expect("the thread");
    testing::on_a_thread_of_its_own(|| assert!(test_mode()));
}

/// In the test mode a count above zero fails the thread, after the teardown, and the message
/// names the type.
#[test]
fn in_the_test_mode_a_leak_fails_and_names_its_type() {
    let result = thread::spawn(|| {
        js::dom::start_thread();
        set_test_mode(true);
        leak_on_purpose("leaked");
        // SAFETY: no handle of this thread is alive outside its heap.
        let report = catch_unwind(AssertUnwindSafe(|| unsafe { shut_down_thread(None) }));
        // The teardown was done before the panic.
        assert!(freed("leaked"));
        assert_eq!(live_objects(), Some(0));
        report
    })
    .join()
    .expect("the thread ends in order");
    let panic = result.expect_err("the count was above zero");
    let message = message_of(&*panic);
    assert!(
        message.starts_with("js::dom::shut_down_thread: 1 DOM object was still alive"),
        "{message}"
    );
    #[cfg(debug_assertions)]
    assert!(message.contains("1 x dom_teardown::Leaked"), "{message}");
}

/// The helper that the tests end with fails the test that leaks, with the same message.
#[test]
fn the_helper_fails_a_test_that_leaks_and_names_the_type() {
    let result = catch_unwind(|| {
        testing::on_a_thread_of_its_own(|| leak_on_purpose("leaked by a test"));
    });
    let panic = result.expect_err("the test leaves an object alive");
    let message = message_of(&*panic);
    assert!(
        message.contains("1 DOM object was still alive"),
        "{message}"
    );
    #[cfg(debug_assertions)]
    assert!(message.contains("dom_teardown::Leaked"), "{message}");
}

/// Outside the test mode the function reports and does not fail.
#[test]
fn outside_the_test_mode_a_leak_is_reported_and_does_not_fail() {
    thread::spawn(|| {
        js::dom::start_thread();
        leak_on_purpose("reported");
        // SAFETY: no handle of this thread is alive outside its heap.
        let report = unsafe { shut_down_thread(None) };
        assert!(!report.is_clean());
        assert_eq!(report.live_objects, Some(1));
    })
    .join()
    .expect("the thread ends in order");
}

// --- A leak on purpose ----------------------------------------------------------------------------

/// Probe check 14, with the count reading the leak: the target of an untraced `Dom` stays alive
/// after the collections, and the report names its type and counts one.
#[test]
fn the_count_names_the_type_of_a_leak_on_purpose() {
    thread::spawn(|| {
        js::dom::start_thread();
        leak_on_purpose("untraced");
        // SAFETY: no handle of this thread is alive outside its heap.
        let report = unsafe { shut_down_thread(None) };

        assert!(!report.is_clean());
        assert_eq!(report.live_objects, Some(1));
        // The heap held that object and nothing else of the collector's.
        assert_eq!(report.live_allocations, 1);
        let text = report.to_string();
        assert!(text.starts_with("1 DOM object was still alive"), "{text}");
        #[cfg(debug_assertions)]
        {
            assert_eq!(report.live_types.len(), 1, "{text}");
            assert!(
                report.live_types[0].name.ends_with("dom_teardown::Leaked"),
                "{text}"
            );
            assert_eq!(report.live_types[0].count, 1);
            assert!(text.contains("1 x dom_teardown::Leaked"), "{text}");
        }

        // Shutting the heap down freed it all the same.
        assert!(freed("untraced"));
        assert_eq!(live_objects(), Some(0));
    })
    .join()
    .expect("the thread ends in order");
}

/// The registry counts by type, and counts down as the collector frees.
#[cfg(debug_assertions)]
#[test]
fn the_registry_counts_by_type_and_counts_down() {
    thread::spawn(|| {
        js::dom::start_thread();
        // Two leaked objects of one type, and a holder of another type for each, which the
        // collector frees: the registry has the one and no longer the other.
        leak_on_purpose("first");
        leak_on_purpose("second");
        // SAFETY: no handle of this thread is alive outside its heap.
        let report = unsafe { shut_down_thread(None) };
        assert_eq!(report.live_objects, Some(2));
        assert_eq!(report.live_types.len(), 1, "{report}");
        assert!(report.live_types[0].name.ends_with("dom_teardown::Leaked"));
        assert_eq!(report.live_types[0].count, 2);
        // After the shutdown there is nothing to name.
        assert_eq!(live_objects(), Some(0));
        // SAFETY: as above.
        let again = unsafe { shut_down_thread(None) };
        assert!(again.is_clean() && again.live_types.is_empty(), "{again}");
    })
    .join()
    .expect("the thread ends in order");
}

// --- The crash of the probe ----------------------------------------------------------------------

thread_local! {
    /// A thread-local with a destructor, as most are.
    static NOTES: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
}

/// A value whose `Drop` uses a thread-local, as a DOM object's may.
struct UsesAThreadLocal;

impl Drop for UsesAThreadLocal {
    fn drop(&mut self) {
        // `with`, not `try_with`: if `NOTES` is gone, this panics, as most code does.
        NOTES.with(|notes| notes.borrow_mut().push("dropped"));
    }
}

impl Finalize for UsesAThreadLocal {}

// SAFETY: it holds no handle of the collector.
unsafe impl Trace for UsesAThreadLocal {
    empty_trace!();
}

#[repr(C)]
#[derive(Trace, Finalize)]
struct UsesNotes {
    uses: UsesAThreadLocal,
}

// SAFETY: `#[repr(C)]`, aligned to 1, and made in the call of `Dom::new` only.
unsafe impl DomStruct for UsesNotes {}

const CHILD: &str = "PRECK_DOM_TEARDOWN_CHILD";
const CHILD_TEST: &str = "the_thread_of_the_crash_regression_test_in_a_child_process";

/// The thread of the plan's 4.1: the heap is used first, then a thread-local whose destructor
/// runs before the heap's, and the thread ends with a DOM object alive in the heap.
fn the_thread_that_ends(with_the_call: bool) {
    thread::spawn(move || {
        js::dom::start_thread();
        // The heap's thread-local is made here, by the first allocation.
        let object = Dom::new(UsesNotes {
            uses: UsesAThreadLocal,
        });
        // This one is made after it, so on Linux its destructor runs before the heap's.
        NOTES.with(|notes| notes.borrow_mut().push("made"));
        // No handle is left, and nothing has collected: the object is in the heap at the end.
        drop(object);
        if with_the_call {
            // SAFETY: the one handle of the thread is dropped.
            let report = unsafe { shut_down_thread(None) };
            assert!(report.is_clean(), "{report}");
            assert_eq!(
                NOTES.with(|notes| notes.borrow().len()),
                2,
                "it was dropped"
            );
        }
        eprintln!("child: the body of the thread is over");
    })
    .join()
    .expect("the thread body");
    eprintln!("child: the thread has ended and been joined");
}

/// Not a test of its own: the parent test runs this binary again to run it, with `CHILD` set to
/// say what to do. Without the variable it does nothing.
#[test]
fn the_thread_of_the_crash_regression_test_in_a_child_process() {
    match std::env::var(CHILD).as_deref() {
        Ok("without") => the_thread_that_ends(false),
        Ok("with") => the_thread_that_ends(true),
        _ => {},
    }
}

#[cfg(target_os = "linux")]
fn run_the_child(what: &str) -> std::process::Output {
    std::process::Command::new(std::env::current_exe().expect("the path of this test binary"))
        .args(["--exact", CHILD_TEST, "--nocapture", "--test-threads=1"])
        .env(CHILD, what)
        .output()
        .expect("the child process runs")
}

/// The regression test for the crash that the probe found (plan, 4.1): a DOM object whose `Drop`
/// uses a thread-local, on a thread that ends without the call, takes the process down; with the
/// call, the thread ends in order.
///
/// Linux only: it depends on the order in which the thread's destructors run, which is the
/// reverse of the order of first use there. It is a plain fact of the platform, and the other
/// platforms do not promise it either way.
#[cfg(target_os = "linux")]
#[test]
fn a_thread_that_ends_without_the_call_crashes_and_with_the_call_is_clean() {
    use std::os::unix::process::ExitStatusExt;

    let without = run_the_child("without");
    let stderr = String::from_utf8_lossy(&without.stderr);
    assert!(
        stderr.contains("child: the body of the thread is over"),
        "the child did not reach the end of the thread: {stderr}"
    );
    assert!(
        !stderr.contains("child: the thread has ended and been joined"),
        "the thread ended in order without the call: {stderr}"
    );
    assert!(
        stderr.contains("Thread Local Storage") || stderr.contains("thread local"),
        "the crash is not the one of the plan: {stderr}"
    );
    assert!(!without.status.success(), "{stderr}");
    assert_eq!(
        without.status.signal(),
        Some(6),
        "the process aborts, as the probe's did: {stderr}"
    );

    let with = run_the_child("with");
    let stderr = String::from_utf8_lossy(&with.stderr);
    assert!(
        stderr.contains("child: the thread has ended and been joined"),
        "{stderr}"
    );
    assert!(with.status.success(), "{stderr}");
    assert!(
        String::from_utf8_lossy(&with.stdout).contains("1 passed"),
        "the child test did not run: {}",
        String::from_utf8_lossy(&with.stdout)
    );
}

// --- The guard ---------------------------------------------------------------------------------

/// What a DOM object's `Drop` saw of the thread while the thread was being shut down.
static SAW_THE_THREAD_ALIVE: AtomicBool = AtomicBool::new(true);
static SAW_THE_DROP: AtomicUsize = AtomicUsize::new(0);

struct LooksAtTheThread;

impl Drop for LooksAtTheThread {
    fn drop(&mut self) {
        SAW_THE_THREAD_ALIVE.store(thread_is_alive(), Ordering::SeqCst);
        SAW_THE_DROP.fetch_add(1, Ordering::SeqCst);
    }
}

impl Finalize for LooksAtTheThread {}

// SAFETY: it holds no handle of the collector.
unsafe impl Trace for LooksAtTheThread {
    empty_trace!();
}

#[repr(C)]
#[derive(Trace, Finalize)]
struct Observer {
    looks: LooksAtTheThread,
}

// SAFETY: `#[repr(C)]`, aligned to 1, and made in the call of `Dom::new` only.
unsafe impl DomStruct for Observer {}

/// Servo's `runtime_is_alive`, which `Castable::is` asserts: the thread is alive until the
/// shutdown starts, and the `Drop` of what the shutdown frees sees it dead.
#[test]
fn the_thread_is_dead_to_the_drop_of_what_the_shutdown_frees() {
    thread::spawn(|| {
        js::dom::start_thread();
        assert!(thread_is_alive());
        drop(Dom::new(Observer {
            looks: LooksAtTheThread,
        }));
        assert_eq!(SAW_THE_DROP.load(Ordering::SeqCst), 0, "not collected yet");
        // SAFETY: the one handle of the thread is dropped.
        let report = unsafe { shut_down_thread(None) };
        assert!(report.is_clean());
        assert_eq!(SAW_THE_DROP.load(Ordering::SeqCst), 1);
        assert!(
            !SAW_THE_THREAD_ALIVE.load(Ordering::SeqCst),
            "the drop saw a live thread"
        );
        assert!(!thread_is_alive());
    })
    .join()
    .expect("the thread ends in order");
    // Other threads are not affected.
    thread::spawn(|| assert!(thread_is_alive()))
        .join()
        .expect("the other thread");
}

/// The guard of `Castable::is` (`script_bindings/inheritance.rs`), as `Dom::downcast` has it: a
/// debug build refuses to look at a DOM object once the thread has shut down.
/// (`preck/dom-check/tests/inheritance.rs` tests that Servo's own is still where it was.)
#[test]
fn a_debug_build_refuses_to_downcast_after_the_thread_has_shut_down() {
    thread::spawn(|| {
        js::dom::start_thread();
        // A downcast works while the thread is alive.
        let up = DomRoot::upcast::<Thing>(new_sub("before"));
        assert!(DomRoot::downcast::<Sub>(up).is_some());

        // SAFETY: no handle of this thread is alive outside its heap.
        let report = unsafe { shut_down_thread(None) };
        assert!(report.is_clean());

        // The heap can be used again, and the guard does not forget the thread has shut down.
        let up = DomRoot::upcast::<Thing>(new_sub("after"));
        let result = catch_unwind(AssertUnwindSafe(move || DomRoot::downcast::<Sub>(up)));
        if cfg!(debug_assertions) {
            let panic = result.err().expect("the guard fires in a debug build");
            assert!(
                message_of(&*panic).contains("after the thread has shut down"),
                "{panic:?}"
            );
        } else {
            assert!(result.expect("a release build has no guard").is_some());
        }
    })
    .join()
    .expect("the thread ends in order");
}
