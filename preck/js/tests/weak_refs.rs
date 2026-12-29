// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `js::dom`: weak references (issue 12 of `docs/design/boa-swap/milestone-2.md`). The design
//! is in `docs/design/boa-swap/weak-refs.md`.
//!
//! The model is the one of `dom_handles.rs`: a `Node`, and an `Element` that is `#[repr(C)]`,
//! starts with a `Node` and is aligned to 16, which the node is not. `Node` has a field that
//! holds a weak reference, so that a cycle with a weak edge can be made.
//!
//! The first group is the criteria of the issue, one test each. The second is what `WeakRef`
//! has to offer (equality, hash, a parent type). The third is the lists that Servo's `script`
//! keeps weak references in (`MutableWeakRef`, `WeakRefVec`, `DOMTracker`), and a model of
//! `WeakRangeVec` that is written the way `script/dom/range/range.rs` writes it.
//!
//! Every test runs on a thread of its own, so that it has a collector of its own, and ends by
//! checking that it leaves no DOM object and no allocation of the collector (an ephemeron is
//! one) alive. A wrapper's case, in which the object is reflected in two worlds, is in
//! `dom_wrappers.rs`, which has the worlds.
//!
//! Boa only: there is no `js::dom` under the feature `spidermonkey`.

#![cfg(all(feature = "boa", target_pointer_width = "64"))]

use std::cell::RefCell;
use std::collections::HashSet;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use boa_engine::gc::{GcRefCell, control, empty_trace, force_collect};
use boa_engine::prelude::{Finalize, Trace};
use js::context::NoGC;
use js::dom::{
    DOMTracker, Dom, DomRoot, DomStruct, Inherits, MutableWeakRef, WeakRef, WeakRefVec,
    WeakReferenceable, testing,
};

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

#[repr(C)]
#[derive(Trace, Finalize)]
struct Node {
    canary: Canary,
    /// Strong references to the children.
    children: GcRefCell<Vec<Dom<Node>>>,
    /// A weak reference, for the edge that goes back up a tree.
    parent: GcRefCell<Option<WeakRef<Node>>>,
}

/// Makes the element more aligned than the node it starts with.
#[repr(align(16))]
struct Wide(u64);

#[repr(C)]
#[derive(Trace, Finalize)]
struct Element {
    node: Node,
    #[unsafe_ignore_trace]
    wide: Wide,
}

// SAFETY: both are `#[repr(C)]` and aligned to 16 at most, and this file only makes a value in
// the call of `Dom::new` that puts it in the collector.
unsafe impl DomStruct for Node {}
// SAFETY: as above.
unsafe impl DomStruct for Element {}

// SAFETY: an `Element` is `#[repr(C)]` and its first field is a `Node`; and this file only makes
// an `Element` as the start of an `Element`, so every node that is an element is.
unsafe impl Inherits<Node> for Element {
    fn is_instance(node: &Node) -> bool {
        node.canary.0.starts_with("element")
    }
}

// What `#[derive]`d code in Servo has: the binding generator writes these for the interfaces
// that `Bindings.conf` marks.
impl WeakReferenceable for Node {}
impl WeakReferenceable for Element {}

const _: () = assert!(align_of::<Node>() == 8 && align_of::<Element>() == 16);

fn node_value(name: &'static str) -> Node {
    Node {
        canary: Canary(name),
        children: GcRefCell::new(Vec::new()),
        parent: GcRefCell::new(None),
    }
}

fn node(name: &'static str) -> Dom<Node> {
    Dom::new(node_value(name))
}

fn element(name: &'static str) -> Dom<Element> {
    assert!(name.starts_with("element"));
    Dom::new(Element {
        node: node_value(name),
        wide: Wide(7),
    })
}

/// Runs `test` on a thread of its own, and then shuts the thread down and checks that nothing it
/// made is alive: no DOM object, and no allocation of the collector at all, an ephemeron
/// included (issue 14).
#[track_caller]
fn on_a_thread_of_its_own(test: impl FnOnce() + Send + 'static) {
    let report = testing::on_a_thread_of_its_own(test);
    assert_eq!(
        report.live_allocations, 0,
        "the test leaves an allocation of the collector alive (an ephemeron, say)"
    );
}

fn hash_of(value: &impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

thread_local! {
    /// What [`AsksWhenFreed`] asks, and what it was told.
    static ASKED: RefCell<Option<WeakRef<Node>>> = const { RefCell::new(None) };
    static TOLD: RefCell<Vec<bool>> = const { RefCell::new(Vec::new()) };
}

/// Roots [`ASKED`] as it is freed, as the `Drop` of a WebGL object roots its context.
struct AsksWhenFreed;

impl Drop for AsksWhenFreed {
    fn drop(&mut self) {
        let rooted = ASKED.with_borrow(|weak| weak.as_ref().map(|weak| weak.root().is_some()));
        if let Some(rooted) = rooted {
            TOLD.with_borrow_mut(|told| told.push(rooted));
        }
    }
}

impl Finalize for AsksWhenFreed {}

// SAFETY: it holds no handle of the collector.
unsafe impl Trace for AsksWhenFreed {
    empty_trace!();
}

#[repr(C)]
#[derive(Trace, Finalize)]
struct Asker {
    asks: AsksWhenFreed,
}

// SAFETY: `#[repr(C)]`, not over-aligned, and only made in the call of `Dom::new`.
unsafe impl DomStruct for Asker {}

/// While the collector frees objects a weak reference gives nothing, also one to an object that
/// is held: reading a handle then asserts, and ended a content process (issue #1449).
#[test]
fn a_weak_reference_roots_to_nothing_while_the_collector_frees() {
    on_a_thread_of_its_own(|| {
        let held = node("context");
        ASKED.set(Some(WeakRef::new(&*held)));
        drop(Dom::new(Asker {
            asks: AsksWhenFreed,
        }));
        force_collect();
        assert_eq!(TOLD.take(), [false]);

        let weak = ASKED.take().expect("set above");
        assert!(weak.root().is_some(), "after the collection it roots again");
    });
}

// --- The criteria of the issue ---------------------------------------------------------------

/// A weak reference to an object that is held is alive, and is rooted to a new handle.
#[test]
fn a_weak_reference_to_a_held_object_is_alive_and_roots_to_a_new_handle() {
    on_a_thread_of_its_own(|| {
        let object = node("held");
        let weak = WeakRef::new(&*object);
        assert!(weak.is_alive());

        let root: DomRoot<Node> = weak.root().expect("the object is held");
        assert!(root == DomRoot::from(object.clone()), "the same object");
        assert!(std::ptr::eq(&*root, &*object));

        // The new handle is a handle of its own: it keeps the object alive when the first one
        // is gone, and the weak reference does not.
        drop(object);
        force_collect();
        assert!(weak.is_alive() && !freed("held"));
        assert_eq!(root.canary.0, "held");
        drop(root);
        force_collect();
        assert!(freed("held") && !weak.is_alive());
    });
}

/// After the last strong handle is dropped and a collection runs, the reference is dead and
/// `root()` returns none.
#[test]
fn after_the_last_handle_is_dropped_and_a_collection_runs_it_is_dead() {
    on_a_thread_of_its_own(|| {
        let object = node("mortal");
        let weak = object.downgrade();
        let from_the_trait = WeakRef::new(&*object);
        assert!(weak == from_the_trait);

        drop(object);
        // Nothing has collected yet: an object that nothing refers to is alive until it does.
        assert!(weak.is_alive());
        force_collect();

        assert!(freed("mortal"));
        assert!(!weak.is_alive());
        assert!(weak.root().is_none());
        // SAFETY: no `JSContext` is alive on this thread.
        let no_gc = unsafe { NoGC::new() };
        assert!(weak.unrooted(&no_gc).is_none());
        assert!(!from_the_trait.is_alive() && from_the_trait.root().is_none());
    });
}

/// A dead reference does not come back to life, whatever is allocated after it and wherever.
#[test]
fn a_dead_reference_does_not_come_back_to_life() {
    on_a_thread_of_its_own(|| {
        let object = element("element-dead");
        let weak = WeakRef::new(&*object);
        let address = object.as_ptr();
        drop(object);
        force_collect();
        assert!(!weak.is_alive());

        // Allocate and free objects of the same size until one is put where the dead one was,
        // if the allocator ever does so (it may reuse the memory at once or not at all), and
        // check at each step that the dead reference is dead and is not the new object's.
        let mut reused = false;
        for round in 0..200 {
            let newcomer = element("element-newcomer");
            let new_weak = WeakRef::new(&*newcomer);
            reused |= newcomer.as_ptr() == address;
            assert!(!weak.is_alive(), "round {round}: it came back to life");
            assert!(weak.root().is_none());
            assert!(new_weak.is_alive() && new_weak.root().is_some());
            assert!(weak != new_weak, "a dead reference is not a live one's");
            assert!(weak != *newcomer);
            drop(newcomer);
            force_collect();
            assert!(!new_weak.is_alive());
        }

        // A clone of a dead reference is dead as well.
        #[allow(clippy::redundant_clone, reason = "the clone is what is tested")]
        let clone = weak.clone();
        assert!(!clone.is_alive() && clone.root().is_none());
        eprintln!("the address of the dead object was reused: {reused}");
    });
}

/// A weak reference does not keep its object alive when it is a field of another object, nor
/// when the other object is alive: a weak edge alone does not hold.
#[test]
fn a_weak_edge_alone_does_not_keep_its_target_alive() {
    on_a_thread_of_its_own(|| {
        let holder = node("holder");
        let target = node("target");
        *holder.parent.borrow_mut() = Some(WeakRef::new(&*target));

        force_collect();
        assert!(!freed("target"), "held by the handle of this function");
        drop(target);
        force_collect();
        assert!(
            freed("target"),
            "the holder's weak reference does not hold it"
        );
        assert!(!freed("holder"));
        assert!(holder.parent.borrow().as_ref().unwrap().root().is_none());
    });
}

/// A cycle with a weak edge is collected: the parent holds its child strongly, the child holds
/// the parent weakly, and neither is kept by the other.
#[test]
fn a_cycle_with_a_weak_edge_is_collected() {
    on_a_thread_of_its_own(|| {
        let parent = node("parent");
        let child = node("child");
        parent.children.borrow_mut().push(child.clone());
        *child.parent.borrow_mut() = Some(WeakRef::new(&*parent));

        // While the parent is held, the child reaches it and it reaches the child.
        let up = child
            .parent
            .borrow()
            .as_ref()
            .unwrap()
            .root()
            .expect("held");
        assert!(up == DomRoot::from(parent.clone()));
        drop(up);
        drop(child);
        force_collect();
        assert!(!freed("parent") && !freed("child"));

        drop(parent);
        force_collect();
        assert!(freed("parent") && freed("child"), "both are collected");
    });
}

/// The same tree, with the child held and the parent let go: the child's weak edge does not
/// keep the parent, which is freed with the strong edge to the child it holds.
#[test]
fn a_child_does_not_keep_its_parent_alive_through_a_weak_edge() {
    on_a_thread_of_its_own(|| {
        let parent = node("parent");
        let child = node("child");
        parent.children.borrow_mut().push(child.clone());
        *child.parent.borrow_mut() = Some(WeakRef::new(&*parent));

        drop(parent);
        force_collect();
        assert!(freed("parent"), "the weak edge does not keep it");
        assert!(!freed("child"), "the handle of this function does");
        assert!(child.parent.borrow().as_ref().unwrap().root().is_none());
    });
}

// --- What WeakRef offers ------------------------------------------------------------------------

/// Equality and hash: two references made from one object are equal and hash alike; two made
/// from two objects are not equal; a reference equals the object it was made from.
#[test]
fn equality_and_hash_follow_the_object() {
    on_a_thread_of_its_own(|| {
        let one = node("one");
        let other = node("other");
        let a = WeakRef::new(&*one);
        let b = one.downgrade();
        let c = WeakRef::new(&*other);

        assert!(a == b && a == a.clone());
        assert_eq!(hash_of(&a), hash_of(&b));
        assert!(a != c);
        assert!(a == *one && a != *other);

        let set: HashSet<WeakRef<Node>> = [a, b, c].into_iter().collect();
        assert_eq!(set.len(), 2, "a and b are one element");
    });
}

/// After the object is freed, two references made from it are still equal, still hash alike, and
/// a set that has one still finds the other: a list of weak references can be searched for a
/// dead entry. A dead reference equals no object.
#[test]
fn equality_and_hash_survive_the_death_of_the_object() {
    on_a_thread_of_its_own(|| {
        let one = node("one");
        let a = WeakRef::new(&*one);
        let b = WeakRef::new(&*one);
        let hash = hash_of(&a);
        let mut set = HashSet::new();
        set.insert(a.clone());

        let other = node("other");
        let live = WeakRef::new(&*other);

        assert!(a == *one);
        drop(one);
        force_collect();
        assert!(!a.is_alive());

        assert!(a == b, "equal, though both are dead");
        assert_eq!(hash_of(&a), hash, "the hash did not change");
        assert!(set.contains(&b));
        assert!(a != live);
        assert!(a != *other, "a dead reference equals no object");
        assert!(set.remove(&b), "and it can be removed");
    });
}

/// A weak reference to the parent type of an object: `WeakRef<Node>` made from an element's
/// node. Servo's `downgrade` panics there, because an `Rc` is found again from its exact type;
/// here the handle is found from the address of the start of the object.
#[test]
fn a_weak_reference_can_be_made_from_a_parent_type_and_roots_to_the_whole_object() {
    on_a_thread_of_its_own(|| {
        let element = element("element-a");
        let as_node: &Node = &element.node;
        let weak = WeakRef::new(as_node);
        assert!(weak.is_alive());

        let root = weak.root().expect("held");
        assert_eq!(root.canary.0, "element-a");
        assert!(std::ptr::eq(
            (&*root as *const Node).cast::<()>(),
            element.as_ptr().cast::<()>()
        ));
        // The handle is to the whole object: it can be read as the element again.
        let again: DomRoot<Element> = DomRoot::downcast(root).expect("an element");
        assert_eq!(again.wide.0, 7);
        assert!(weak == *as_node);

        // Held only through the root of the parent type, the element is alive in full.
        drop(element);
        drop(again);
        force_collect();
        assert!(freed("element-a") && !weak.is_alive());
    });
}

/// A weak reference held by a traced field is not a root of its object, and its ephemeron is
/// given back when its holder is swept: nothing of the collector is left (the harness checks).
#[test]
fn the_ephemeron_is_freed_with_the_object_that_holds_the_reference() {
    on_a_thread_of_its_own(|| {
        let holder = node("holder");
        let target = node("target");
        *holder.parent.borrow_mut() = Some(WeakRef::new(&*target));
        let before = control::live_allocations();
        assert_eq!(before, 3, "two objects and one ephemeron");
        drop(holder);
        force_collect();
        assert!(freed("holder"));
        assert_eq!(
            control::live_allocations(),
            1,
            "the holder and its ephemeron are gone; the target is held"
        );
        assert!(!freed("target"));
    });
}

/// A clone shares the ephemeron of the reference it was made from. When the object that holds
/// one of the two is swept, the sweep drops it and it gives its count back; if it did not, the
/// ephemeron would stay for good after the other one was dropped.
#[test]
fn an_object_that_is_swept_gives_back_its_count_of_a_shared_ephemeron() {
    on_a_thread_of_its_own(|| {
        let holder = node("holder");
        let target = node("target");
        let weak = WeakRef::new(&*target);
        *holder.parent.borrow_mut() = Some(weak.clone());

        drop(holder);
        force_collect();
        assert!(freed("holder"));
        assert!(
            weak.is_alive(),
            "the clone in the holder does not matter to this one"
        );
        drop(weak);
        force_collect();
        assert_eq!(
            control::live_allocations(),
            1,
            "the ephemeron is freed: only the target is left"
        );
    });
}

/// `unrooted` gives the object, as a handle, while it is alive.
#[test]
fn unrooted_gives_the_object_while_it_is_alive() {
    on_a_thread_of_its_own(|| {
        let object = node("unrooted");
        let weak = WeakRef::new(&*object);
        // SAFETY: no `JSContext` is alive on this thread.
        let no_gc = unsafe { NoGC::new() };
        let got = weak.unrooted(&no_gc).expect("alive");
        assert!(got == DomRoot::from(object.clone()));
        drop(got);
        drop(object);
        force_collect();
        assert!(weak.unrooted(&no_gc).is_none());
    });
}

/// A weak reference on the stack of a function that allocates in a loop: the collector runs by
/// itself, with the threshold of the heap, and the reference follows what it points at.
#[test]
fn a_collection_that_the_allocator_starts_changes_nothing_for_a_held_object() {
    on_a_thread_of_its_own(|| {
        let held = node("held");
        let weak = WeakRef::new(&*held);
        let before = control::collections();
        control::set_threshold(32 * 1024);
        let mut sample = Vec::new();
        for _ in 0..2000 {
            let temporary = node("temporary");
            sample.push(WeakRef::new(&*temporary));
            if sample.len() > 50 {
                sample.remove(0);
            }
        }
        assert!(control::collections() > before, "the allocator collected");
        assert!(weak.is_alive() && weak.root().is_some());
        assert!(sample.iter().filter(|weak| weak.is_alive()).count() <= 50);
    });
}

// --- The lists in `script` -------------------------------------------------------------------------

#[test]
fn a_mutable_weak_reference_follows_what_it_is_set_to() {
    on_a_thread_of_its_own(|| {
        let one = node("one");
        let two = node("two");
        let cell = MutableWeakRef::new(None);
        assert!(cell.root().is_none());

        cell.set(Some(&*one));
        assert!(cell.root().expect("alive") == DomRoot::from(one.clone()));
        cell.set(Some(&*two));
        assert!(cell.root().expect("alive") == DomRoot::from(two.clone()));

        drop(two);
        force_collect();
        assert!(freed("two") && !freed("one"));
        assert!(cell.root().is_none(), "dead: none, as Servo's says");

        cell.set(None);
        assert!(cell.root().is_none());
        let from_a_value = MutableWeakRef::new(Some(&*one));
        assert!(from_a_value.root().is_some());
    });
}

/// A `MutableWeakRef` in a field of an object in the collector: traced, not a root.
#[test]
fn a_mutable_weak_reference_in_a_field_of_a_dom_object_is_traced() {
    #[repr(C)]
    #[derive(Trace, Finalize)]
    struct Owner {
        node: Node,
        pointee: MutableWeakRef<Node>,
    }
    // SAFETY: `#[repr(C)]`, aligned to 8, and only made in `Dom::new`.
    unsafe impl DomStruct for Owner {}

    on_a_thread_of_its_own(|| {
        let target = node("target");
        let owner = Dom::new(Owner {
            node: node_value("owner"),
            pointee: MutableWeakRef::new(Some(&*target)),
        });
        let cyclic = Dom::new(Owner {
            node: node_value("cyclic"),
            pointee: MutableWeakRef::new(None),
        });
        // The owner points at itself weakly.
        owner.pointee.set(Some(&owner.node));
        cyclic.pointee.set(Some(&owner.node));

        drop(target);
        drop(cyclic);
        force_collect();
        assert!(freed("target") && freed("cyclic"));
        assert!(!freed("owner"));
        assert!(
            owner.pointee.root().is_some(),
            "to itself, while it is held"
        );
        drop(owner);
        force_collect();
        assert!(freed("owner"), "a weak self-reference does not keep it");
    });
}

#[test]
fn a_weak_reference_vector_drops_the_dead_when_it_is_updated() {
    on_a_thread_of_its_own(|| {
        let names = ["a", "b", "c", "d", "e"];
        let objects: Vec<Dom<Node>> = names.iter().map(|name| node(name)).collect();
        let mut list = WeakRefVec::new();
        for object in &objects {
            list.push(WeakRef::new(&**object));
        }
        assert_eq!(list.len(), 5);

        // Drop "b" and "d".
        let kept: Vec<Dom<Node>> = objects
            .into_iter()
            .filter(|object| !matches!(object.canary.0, "b" | "d"))
            .collect();
        force_collect();
        assert!(freed("b") && freed("d") && !freed("a"));
        assert_eq!(
            list.len(),
            5,
            "nothing is dropped from the list by a collection"
        );

        let mut visited = Vec::new();
        list.update(|entry| visited.push(entry.root().expect("alive").canary.0));
        visited.sort_unstable();
        assert_eq!(visited, ["a", "c", "e"]);
        assert_eq!(list.len(), 3, "the dead are gone");

        drop(kept);
        force_collect();
        list.retain_alive();
        assert!(list.is_empty());
    });
}

/// A list that only grows is not more than twice as long as what it holds that is alive, plus
/// 16: the substitute for Servo's cleaning when the list is traced.
#[test]
fn a_weak_reference_vector_that_only_grows_stays_short() {
    on_a_thread_of_its_own(|| {
        let mut list = WeakRefVec::new();
        let kept: Vec<Dom<Node>> = (0..10).map(|_| node("kept")).collect();
        for object in &kept {
            list.push(WeakRef::new(&**object));
        }
        let mut longest = 0;
        for round in 0..20_000 {
            let temporary = node("temporary");
            list.push(WeakRef::new(&*temporary));
            drop(temporary);
            if round % 100 == 0 {
                force_collect();
            }
            longest = longest.max(list.len());
        }
        // 10 alive for good, and at most 100 + 1 since the last collection are alive in
        // the list's eyes (not yet freed).
        eprintln!("the longest the list was: {longest}");
        assert!(longest <= 2 * (10 + 101) + 16, "the list reached {longest}");
        force_collect();
        list.retain_alive();
        assert_eq!(list.len(), 10);
    });
}

#[test]
fn a_tracker_visits_the_objects_that_are_alive() {
    on_a_thread_of_its_own(|| {
        let tracker = DOMTracker::new();
        let one = node("one");
        let two = node("two");
        let three = node("three");
        tracker.track(&*one);
        tracker.track(&*two);
        tracker.track(&*three);
        drop(two);
        force_collect();

        let mut seen = Vec::new();
        tracker.for_each(|root| seen.push(root.canary.0));
        seen.sort_unstable();
        assert_eq!(seen, ["one", "three"]);

        // Once the objects are dropped and collected, the tracker has nothing left to visit.
        drop(one);
        drop(three);
        force_collect();
        let mut seen = 0;
        tracker.for_each(|_| seen += 1);
        assert_eq!(seen, 0);
    });
}

/// `WeakRangeVec` needs no version of its own: it is a `DomRefCell<WeakRefVec<Range>>` with
/// six methods, which are written below as `script/dom/range/range.rs:1450` writes them, on
/// `GcRefCell` (what `DomRefCell` is made on) and on a `Document` that holds it and a `Range` that
/// is held by whoever made it. The `JSTraceable` impl, which cleans the list while it is
/// traced, is the one thing that is not copied: Boa's `Trace` is the one of the field.
#[test]
fn weak_range_vec_needs_no_version_of_its_own() {
    #[repr(C)]
    #[derive(Trace, Finalize)]
    struct Range {
        node: Node,
    }
    // SAFETY: `#[repr(C)]`, aligned to 8, and only made in `Dom::new`.
    unsafe impl DomStruct for Range {}
    impl WeakReferenceable for Range {}

    #[derive(Default, Trace, Finalize)]
    struct WeakRangeVec {
        cell: GcRefCell<WeakRefVec<Range>>,
    }

    impl WeakRangeVec {
        fn as_vec(&self) -> Vec<DomRoot<Range>> {
            self.cell
                .borrow()
                .iter()
                .filter_map(|range| range.root())
                .collect()
        }

        fn for_each(&self, no_gc: &NoGC, mut callback: impl FnMut(&Range)) {
            for weak_range in self.cell.borrow_mut().iter() {
                if let Some(range) = weak_range.unrooted(no_gc) {
                    callback(&range);
                }
            }
        }

        fn is_empty(&self) -> bool {
            self.cell.borrow().is_empty()
        }

        fn push(&self, weak_range: WeakRef<Range>) {
            self.cell.borrow_mut().push(weak_range);
        }

        fn remove(&self, range_to_remove: &Range) {
            self.cell
                .borrow_mut()
                .retain(|range| range != range_to_remove);
        }
    }

    #[repr(C)]
    #[derive(Trace, Finalize)]
    struct Document {
        node: Node,
        live_ranges: WeakRangeVec,
    }
    // SAFETY: `#[repr(C)]`, aligned to 8, and only made in `Dom::new`.
    unsafe impl DomStruct for Document {}

    fn range(name: &'static str) -> Dom<Range> {
        Dom::new(Range {
            node: node_value(name),
        })
    }

    on_a_thread_of_its_own(|| {
        // SAFETY: no `JSContext` is alive on this thread.
        let no_gc = unsafe { NoGC::new() };
        let document = Dom::new(Document {
            node: node_value("document"),
            live_ranges: WeakRangeVec::default(),
        });
        assert!(document.live_ranges.is_empty());

        let first = range("first");
        let second = range("second");
        let third = range("third");
        for r in [&first, &second, &third] {
            document.live_ranges.push(WeakRef::new(&**r));
        }
        assert_eq!(document.live_ranges.as_vec().len(), 3);

        // A range that is let go is not visited, and the document does not keep it.
        drop(second);
        force_collect();
        assert!(freed("second"));
        let mut names = Vec::new();
        document
            .live_ranges
            .for_each(&no_gc, |range| names.push(range.node.canary.0));
        names.sort_unstable();
        assert_eq!(names, ["first", "third"]);
        assert_eq!(document.live_ranges.as_vec().len(), 2);

        // `remove` takes out the one that is given, and leaves the dead one, as Servo's does.
        document.live_ranges.remove(&first);
        assert_eq!(document.live_ranges.as_vec().len(), 1);
        assert!(!document.live_ranges.is_empty());

        // The document goes with its list, and the ranges with the document's handles.
        drop(third);
        drop(first);
        drop(document);
        force_collect();
        assert!(freed("document") && freed("first") && freed("third"));
    });
}
