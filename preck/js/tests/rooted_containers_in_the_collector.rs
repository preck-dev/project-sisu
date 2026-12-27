// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The rooted containers and the raw value roots, next to objects in Boa's collector (issue 6 of
//! `docs/design/boa-swap/milestone-2.md`).
//!
//! On SpiderMonkey a `RootedTraceableBox` and a root made by `AddRawValueRoot` are roots wherever
//! they are. On Boa a handle is a root when nothing in the collector's own heap reports it, so
//! these cases look at what happens when the container, or the memory that a raw root points at,
//! is part of an object in the collector:
//!
//! 1. A `RootedTraceableBox` that is a field of an object in the collector is traced like any
//!    field: its `Heap` is not a root, so a cycle through it is freed once nothing outside holds
//!    it, and the target is freed in the same collection. (A box that did not report its
//!    contents would make them a root for as long as the owner is there, and a cycle through it
//!    would stay for good.) If the owner is swept while what its box holds lives on for another
//!    reason, the box gives its handle back, and that is freed once the reason is gone.
//! 2. The same box outside the collector is a root.
//! 3. A raw value root on the `Heap` of an object in the collector keeps the value alive after
//!    the object is freed, until the root is removed.
//! 4. A raw value root that is still there when the runtime ends is dropped with it, and the
//!    thread ends in order.
//!
//! Boa only, because it names Boa's own types. The shared suite of `preck-js-check` covers what
//! both engines do. The engine starts once per process, so the cases run one after another in
//! one test.

#![cfg(feature = "boa")]

use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use boa_engine::gc::{Gc, GcRefCell, empty_trace};
use boa_engine::object::JsObject;
use boa_engine::prelude::{Finalize, JsData, Trace};
use js::context::JSContext;
use js::gc::RootedTraceableBox;
use js::interop::object_to_pointer;
use js::jsapi::{
    AddRawValueRoot, GCReason, Heap, JSObject, OnNewGlobalHookOption, RemoveRawValueRoot,
};
use js::jsval::{JSVal, ObjectValue};
use js::realm::AutoRealm;
use js::rooted;
use js::rust::wrappers2::{JS_GC, JS_NewGlobalObject};
use js::rust::{JSEngine, RealmOptions, Runtime, SIMPLE_GLOBAL_CLASS};

/// Counts how many times it has been freed. It holds no handles, so tracing it reports nothing.
struct Canary(Arc<AtomicUsize>);

impl Canary {
    fn new(count: &Arc<AtomicUsize>) -> Canary {
        Canary(Arc::clone(count))
    }
}

impl Drop for Canary {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

impl Finalize for Canary {}

// SAFETY: a counter holds no handle of Boa's collector.
unsafe impl Trace for Canary {
    empty_trace!();
}

/// An object in the collector with a `RootedTraceableBox` as a field (case 1).
#[derive(Trace, Finalize)]
struct BoxOwner {
    boxed: RootedTraceableBox<Heap<*mut JSObject>>,
    canary: Canary,
}

/// What `SlotOwner`'s box holds: a handle of Boa's collector, and nothing of SpiderMonkey's.
#[derive(Trace, Finalize)]
struct Slot {
    held: Gc<Payload>,
}

/// An object that only a `SlotOwner` holds a handle to.
#[derive(Trace, Finalize)]
struct Payload {
    canary: Canary,
}

/// An object in the collector with a `RootedTraceableBox` of a `Slot` as a field (case 1b).
#[derive(Trace, Finalize)]
struct SlotOwner {
    boxed: RootedTraceableBox<Slot>,
    canary: Canary,
}

/// An object in the collector with a `Heap` of a value as a field (cases 2 and 3).
#[derive(Trace, Finalize)]
struct HeapOwner {
    heap: Heap<JSVal>,
    canary: Canary,
}

/// The data of the object that is pointed at. `back` is the way from it to a `BoxOwner`.
#[derive(Trace, Finalize, JsData)]
struct Target {
    back: GcRefCell<Option<Gc<BoxOwner>>>,
    canary: Canary,
}

impl Target {
    fn new(count: &Arc<AtomicUsize>) -> Target {
        Target {
            back: GcRefCell::new(None),
            canary: Canary::new(count),
        }
    }
}

fn counter() -> Arc<AtomicUsize> {
    Arc::new(AtomicUsize::new(0))
}

fn freed(count: &Arc<AtomicUsize>) -> usize {
    count.load(Ordering::SeqCst)
}

fn collect(cx: &mut JSContext) {
    // SAFETY: nothing that is not held by a handle, a root or a `rooted!` slot is used after this
    // call; the cases below keep to that.
    unsafe { JS_GC(cx, GCReason::API) };
}

/// Case 1: a `RootedTraceableBox` in an object of the collector is traced, and is not a root.
fn box_in_the_collector(cx: &mut JSContext) {
    let owner_freed = counter();
    let target_freed = counter();

    let owner = Gc::new(BoxOwner {
        boxed: RootedTraceableBox::new(Heap::default()),
        canary: Canary::new(&owner_freed),
    });
    let target = JsObject::from_proto_and_data(None, Target::new(&target_freed));
    let pointer = object_to_pointer(cx, &target);
    owner.boxed.set(pointer);
    assert_eq!(owner.boxed.handle().get(), pointer);
    // The cycle: the owner reaches the target through the box, and the target reaches the owner
    // through its data.
    {
        let data = target.downcast_ref::<Target>().expect("the target's data");
        *data.back.borrow_mut() = Some(Gc::clone(&owner));
    }

    // Everything is held from outside: nothing is freed.
    collect(cx);
    assert_eq!(freed(&owner_freed), 0, "1: the owner, held outside");
    assert_eq!(freed(&target_freed), 0, "1: the target, held outside");

    // Only the owner is held from outside. It keeps its target alive through the box.
    drop(target);
    collect(cx);
    collect(cx);
    assert_eq!(freed(&owner_freed), 0, "1: the owner, held outside");
    assert_eq!(
        freed(&target_freed),
        0,
        "1: the target is kept alive by the box of the owner"
    );
    assert_eq!(owner.boxed.handle().get(), pointer);

    // Nothing is held from outside any more. What is left is the cycle through the box.
    drop(owner);
    collect(cx);
    assert_eq!(
        freed(&owner_freed),
        1,
        "1: the owner is freed with the cycle"
    );
    assert_eq!(
        freed(&target_freed),
        1,
        "1: the target is freed with the cycle"
    );
}

/// Case 1b: the owner is swept while what its box holds is kept alive by something else. The box
/// gives its handle back then, so that the payload is freed once that something is gone. (What
/// the first case's box holds is only reachable from the owner, and dies with it whatever the box
/// does; this payload does not.)
fn box_swept_while_the_payload_lives(cx: &mut JSContext) {
    let owner_freed = counter();
    let payload_freed = counter();

    let payload = Gc::new(Payload {
        canary: Canary::new(&payload_freed),
    });
    let owner = Gc::new(SlotOwner {
        boxed: RootedTraceableBox::new(Slot {
            held: Gc::clone(&payload),
        }),
        canary: Canary::new(&owner_freed),
    });

    drop(owner);
    collect(cx);
    assert_eq!(freed(&owner_freed), 1, "1b: the owner is freed");
    assert_eq!(freed(&payload_freed), 0, "1b: the payload is held outside");

    drop(payload);
    collect(cx);
    collect(cx);
    assert_eq!(
        freed(&payload_freed),
        1,
        "1b: the box gave its handle back when the owner was swept"
    );
}

/// Case 2: the same box outside the collector is a root.
fn box_outside_the_collector(cx: &mut JSContext) {
    let target_freed = counter();

    let boxed = RootedTraceableBox::new(Heap::<*mut JSObject>::default());
    let target = JsObject::from_proto_and_data(None, Target::new(&target_freed));
    let pointer = object_to_pointer(cx, &target);
    boxed.set(pointer);
    drop(target);

    collect(cx);
    collect(cx);
    assert_eq!(
        freed(&target_freed),
        0,
        "2: a box outside the collector is a root"
    );
    assert_eq!(boxed.handle().get(), pointer);

    // The root goes with the box.
    drop(boxed);
    collect(cx);
    assert_eq!(
        freed(&target_freed),
        1,
        "2: the target is freed once the box is gone"
    );
}

/// Case 3: a raw value root on the `Heap` of an object in the collector.
fn raw_root_in_the_collector(cx: &mut JSContext) {
    let owner_freed = counter();
    let target_freed = counter();

    let owner = Gc::new(HeapOwner {
        heap: Heap::default(),
        canary: Canary::new(&owner_freed),
    });
    let target = JsObject::from_proto_and_data(None, Target::new(&target_freed));
    let pointer = object_to_pointer(cx, &target);
    owner.heap.set(ObjectValue(pointer));
    let location = owner.heap.get_unsafe();
    // SAFETY: the location is the value of a live `Heap`, which holds a live object.
    assert!(unsafe { AddRawValueRoot(cx.raw_cx_no_gc(), location, c"case 2".as_ptr()) });

    // The object is kept alive by the owner (through the `Heap`) and by the root.
    drop(target);
    collect(cx);
    assert_eq!(freed(&target_freed), 0, "3: held by the owner and the root");

    // The owner goes, and the `Heap` with it. The root, which is outside the collector, stays.
    drop(owner);
    collect(cx);
    collect(cx);
    assert_eq!(freed(&owner_freed), 1, "3: the owner is freed");
    assert_eq!(
        freed(&target_freed),
        0,
        "3: the raw value root keeps the object after the Heap that it was made on is gone"
    );

    // SAFETY: only the address is used; it is no longer read.
    unsafe { RemoveRawValueRoot(cx.raw_cx_no_gc(), location) };
    collect(cx);
    assert_eq!(freed(&target_freed), 1, "3: the object goes with the root");
}

#[test]
fn rooted_containers_next_to_the_collector() {
    let engine = JSEngine::init().expect("the engine starts once in a process");
    let target_freed = counter();
    {
        let mut runtime = Runtime::new(engine.handle());
        let context = runtime.cx();
        let options = RealmOptions::default();

        // SAFETY: the global object is rooted as soon as it is made, and the realm is entered
        // before anything is allocated in it.
        unsafe {
            rooted!(&in(context) let global = JS_NewGlobalObject(
                context,
                &SIMPLE_GLOBAL_CLASS,
                ptr::null_mut(),
                OnNewGlobalHookOption::FireOnNewGlobalHook,
                &*options,
            ));
            let mut realm = AutoRealm::new_from_handle(context, global.handle());
            box_in_the_collector(&mut realm);
            box_swept_while_the_payload_lives(&mut realm);
            box_outside_the_collector(&mut realm);
            raw_root_in_the_collector(&mut realm);

            // Case 4: a root that is not removed before the runtime ends. A slot that holds a
            // value of the object stays valid for the whole case.
            let target = JsObject::from_proto_and_data(None, Target::new(&target_freed));
            let pointer = object_to_pointer(&mut realm, &target);
            let mut slot: Box<JSVal> = Box::new(ObjectValue(pointer));
            assert!(AddRawValueRoot(
                realm.raw_cx_no_gc(),
                &raw mut *slot,
                c"case 3".as_ptr()
            ));
            drop(target);
            collect(&mut realm);
            assert_eq!(freed(&target_freed), 0, "4: held by the root");
        }
    }
    // The runtime is gone, and the root with it: the object was freed in order, by the
    // collection that ends the runtime.
    assert_eq!(freed(&target_freed), 1, "4: freed when the runtime ends");
}
