// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `js::dom`, part 1: the handles `Dom<T>` and `DomRoot<T>` (issue 8 of
//! `docs/design/boa-swap/milestone-2.md`).
//!
//! The first five tests are checks 11 to 15 of the probe behind the plan
//! (`docs/design/boa-swap/probe/src/bin/worlds.rs`), on the real handles and not on the probe's
//! own. The model is the probe's: a `Node`, and an `Element` that is `#[repr(C)]` and starts
//! with a `Node`. The element is aligned to 16 and the node to 8, which the probe did not try:
//! it is the case in which a handle has to be found from a reference to a parent that is less
//! aligned than the whole object.
//!
//! The rest covers what the handles offer, one behaviour to a test, and the count of live DOM
//! objects.
//!
//! Every test runs on a thread of its own, so that it has a collector and a count of its own,
//! and ends by checking that it leaves no DOM object alive.
//!
//! Boa only: there is no `js::dom` under the feature `spidermonkey`.

#![cfg(all(feature = "boa", target_pointer_width = "64"))]

use std::cell::RefCell;
use std::collections::HashSet;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{fmt, ptr};

use boa_engine::gc::{GcRefCell, control, empty_trace, force_collect};
use boa_engine::prelude::{Finalize, Trace};
use js::dom::{Dom, DomRoot, DomSlice, DomStruct, Inherits, live_objects, testing};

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

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Document,
    Element,
}

#[repr(C)]
#[derive(Trace, Finalize)]
struct Node {
    #[unsafe_ignore_trace]
    kind: Kind,
    canary: Canary,
    children: GcRefCell<Vec<Dom<Node>>>,
}

impl fmt::Debug for Node {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} {}", self.kind, self.canary.0)
    }
}

/// Makes the element more aligned than the node it starts with.
#[repr(align(16))]
struct Wide(u64);

#[repr(C)]
#[derive(Trace, Finalize)]
struct Element {
    node: Node,
    #[unsafe_ignore_trace]
    tag: &'static str,
    #[unsafe_ignore_trace]
    wide: Wide,
    /// A traced reference that only the derived struct has.
    extra: GcRefCell<Option<Dom<Node>>>,
    /// A reference that the collector is never told about.
    #[unsafe_ignore_trace]
    hidden: RefCell<Option<Dom<Node>>>,
    /// A handle under its other name, in a traced field.
    root: GcRefCell<Option<DomRoot<Node>>>,
}

// SAFETY: both are `#[repr(C)]` and aligned to 16 at most, and this file only makes a value in
// the call of `Dom::new` that puts it in the collector.
unsafe impl DomStruct for Node {}
// SAFETY: as above.
unsafe impl DomStruct for Element {}

// SAFETY: an `Element` is `#[repr(C)]` and its first field is a `Node`; and only `element()`
// makes a node of the kind `Element`, as the start of an `Element`.
unsafe impl Inherits<Node> for Element {
    fn is_instance(node: &Node) -> bool {
        node.kind == Kind::Element
    }
}

// The parent is less aligned than the whole object: the case that `Gc::from_ref` exists for.
const _: () = assert!(align_of::<Node>() == 8 && align_of::<Element>() == 16);

// The sizes that the module asserts for types of its own, on the types of this model.
const _: () = {
    assert!(size_of::<Dom<Node>>() == 8 && size_of::<Option<Dom<Node>>>() == 8);
    assert!(size_of::<Dom<Element>>() == 8 && size_of::<Option<Dom<Element>>>() == 8);
    assert!(size_of::<DomRoot<Node>>() == 8 && size_of::<Option<DomRoot<Node>>>() == 8);
    assert!(size_of::<DomRoot<Element>>() == 8 && size_of::<Option<DomRoot<Element>>>() == 8);
};

fn node(kind: Kind, name: &'static str) -> Node {
    Node {
        kind,
        canary: Canary(name),
        children: GcRefCell::new(Vec::new()),
    }
}

fn document(name: &'static str) -> Dom<Node> {
    Dom::new(node(Kind::Document, name))
}

fn element(tag: &'static str) -> Dom<Element> {
    Dom::new(Element {
        node: node(Kind::Element, tag),
        tag,
        wide: Wide(7),
        extra: GcRefCell::new(None),
        hidden: RefCell::new(None),
        root: GcRefCell::new(None),
    })
}

/// The count of live DOM objects. Tests are debug builds, which count; a release build of them
/// needs the feature `dom-live-count`.
fn live() -> usize {
    live_objects().expect(
        "this build does not count live DOM objects: test a debug build, or add --features dom-live-count",
    )
}

/// Runs `test` on a thread of its own, and then shuts the thread down and checks that nothing it
/// made is alive: every test must have dropped its handles by the time it returns (issue 14).
#[track_caller]
fn on_a_thread_of_its_own(test: impl FnOnce() + Send + 'static) {
    testing::on_a_thread_of_its_own(test);
}

fn hash_of(value: &impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

// --- The probe's checks 11 to 15 -----------------------------------------------------------

/// Check 11. The element is reached through a `Dom<Node>` only. What only an `Element` has
/// (`extra`) is traced all the same: its target is kept alive, and it is not kept alive as a
/// root would keep it, which a cycle through `extra` shows by being collected.
#[test]
fn check_11_an_object_held_only_as_dom_node_is_traced_as_the_element_it_is() {
    on_a_thread_of_its_own(|| {
        let document = document("document");
        let holder = element("holder");
        *holder.extra.borrow_mut() = Some(Dom::upcast(element("only-via-extra")));
        document
            .children
            .borrow_mut()
            .push(Dom::upcast(holder.clone()));
        drop(holder);

        force_collect();
        force_collect();
        assert!(!freed("holder"), "held by the document as a Dom<Node>");
        assert!(
            !freed("only-via-extra"),
            "held by a field that only the Element has"
        );

        // The probe stopped here. On a collector that counts roots this much also holds when
        // `extra` is not traced at all, because an unreported handle is a root. So close a
        // cycle through `extra` and let go of it. It is freed only if `extra` was reported, as
        // the field of the `Element` that the `Dom<Node>` points at.
        let first = document.children.borrow()[0].clone();
        let only_via_extra = Dom::downcast::<Element>(first.clone())
            .expect("an element")
            .extra
            .borrow()
            .as_ref()
            .cloned()
            .expect("the target of extra");
        only_via_extra.children.borrow_mut().push(first);
        drop(only_via_extra);
        document.children.borrow_mut().clear();

        force_collect();
        assert!(
            freed("holder") && freed("only-via-extra"),
            "a cycle through the Element's own field is collected"
        );
        assert!(!freed("document"));
    });
}

/// Check 12.
#[test]
fn check_12_a_dom_node_can_be_read_as_its_element() {
    on_a_thread_of_its_own(|| {
        let document = document("document");
        document
            .children
            .borrow_mut()
            .push(Dom::upcast(element("holder")));

        let first: Dom<Node> = document.children.borrow()[0].clone();
        let element: Dom<Element> = Dom::downcast(first).expect("an element");
        assert_eq!(element.tag, "holder");
        assert_eq!(element.wide.0, 7);
        assert_eq!(element.node.kind, Kind::Element);

        // And a node that is not an element cannot.
        assert!(Dom::downcast::<Element>(document.clone()).is_none());
    });
}

/// Check 13.
#[test]
fn check_13_dropping_the_last_traced_reference_frees_the_target() {
    on_a_thread_of_its_own(|| {
        let holder = element("holder");
        *holder.extra.borrow_mut() = Some(Dom::upcast(element("only-via-extra")));

        force_collect();
        assert!(!freed("only-via-extra"));

        *holder.extra.borrow_mut() = None;
        force_collect();
        assert!(freed("only-via-extra"));
        assert!(!freed("holder"));
    });
}

/// Check 14: an untraced handle keeps its target while its holder lives, and never dangles.
#[test]
fn check_14_an_untraced_dom_keeps_its_target_alive() {
    on_a_thread_of_its_own(|| {
        let holder = element("holder");
        *holder.hidden.borrow_mut() = Some(Dom::upcast(element("untraced")));

        force_collect();
        force_collect();
        let still_there = holder.hidden.borrow().as_ref().is_some_and(|node| {
            Dom::downcast::<Element>(node.clone()).is_some_and(|element| element.tag == "untraced")
        });
        assert!(still_there && !freed("untraced"));

        // Once the holder is garbage, its sweep drops the handle in `hidden`, which gives its
        // count back, and a later collection frees the target (issue #1889).
        drop(holder);
        force_collect();
        force_collect();
        assert!(freed("holder"));
        assert!(
            freed("untraced"),
            "the handle in a swept holder is given back"
        );
        assert_eq!(live(), 0, "and the count of live objects shows it");
    });
}

/// Check 15.
#[test]
fn check_15_clearing_the_untraced_dom_lets_the_target_go() {
    on_a_thread_of_its_own(|| {
        let holder = element("holder");
        *holder.hidden.borrow_mut() = Some(Dom::upcast(element("untraced")));
        force_collect();
        assert!(!freed("untraced"));

        *holder.hidden.borrow_mut() = None;
        force_collect();
        assert!(freed("untraced"));
        assert!(!freed("holder"));
    });
}

// --- What the handles offer ----------------------------------------------------------------

#[test]
fn new_moves_the_value_into_the_collector_where_it_stays_put() {
    on_a_thread_of_its_own(|| {
        let element = element("div");
        assert_eq!(element.tag, "div");
        assert_eq!(element.node.kind, Kind::Element);

        // `as_ptr` is the address that dereferencing gives, and the object does not move.
        let address = element.as_ptr();
        assert!(ptr::eq(address, &*element));
        force_collect();
        assert!(ptr::eq(address, element.as_ptr()));
        assert!(!freed("div"));

        drop(element);
        force_collect();
        assert!(freed("div"));
    });
}

#[test]
fn a_handle_outside_the_collector_is_a_root() {
    on_a_thread_of_its_own(|| {
        // On the stack, in a box and in a vector: none of them is traced by anything.
        let on_the_stack = document("stack");
        let in_a_box = Box::new(document("box"));
        let in_a_vector = vec![document("vector")];

        force_collect();
        force_collect();
        assert!(!freed("stack") && !freed("box") && !freed("vector"));

        drop(on_the_stack);
        drop(in_a_box);
        drop(in_a_vector);
        force_collect();
        assert!(freed("stack") && freed("box") && freed("vector"));
    });
}

#[test]
fn clone_is_another_counted_handle_to_the_same_object() {
    on_a_thread_of_its_own(|| {
        let first = document("document");
        let second = first.clone();
        assert!(ptr::eq(first.as_ptr(), second.as_ptr()));

        drop(first);
        force_collect();
        assert!(!freed("document"), "the clone alone keeps the object");
        assert_eq!(second.kind, Kind::Document);

        drop(second);
        force_collect();
        assert!(freed("document"));
    });
}

#[test]
fn from_ref_is_counted_as_a_clone_is() {
    on_a_thread_of_its_own(|| {
        let element = element("div");
        let again: Dom<Element> = Dom::from_ref(&element);
        assert!(again == element);

        drop(element);
        force_collect();
        force_collect();
        assert!(
            !freed("div"),
            "the handle from the reference alone keeps it"
        );
        assert_eq!(again.tag, "div");

        // One handle was made and one is dropped: had `from_ref` counted twice, the object
        // would never be freed.
        drop(again);
        force_collect();
        assert!(freed("div"));
    });
}

#[test]
fn from_ref_of_the_parent_finds_the_whole_object() {
    on_a_thread_of_its_own(|| {
        let element = element("div");
        let address = element.as_ptr();

        // A reference to the `Node` that the `Element` starts with, as a method of `Node` has
        // it in `self`.
        let parent: &Node = &element.node;
        let as_node: Dom<Node> = Dom::from_ref(parent);
        let as_root: DomRoot<Node> = DomRoot::from_ref(parent);
        assert!(ptr::eq(as_node.as_ptr().cast::<Element>(), address));

        drop(element);
        drop(as_root);
        force_collect();
        force_collect();
        assert!(!freed("div"), "the handle to the parent keeps the element");

        // It is the element still, and is traced and freed as one.
        let back = Dom::downcast::<Element>(as_node).expect("an element");
        assert!(ptr::eq(back.as_ptr(), address));
        assert_eq!(back.tag, "div");
        assert_eq!(back.wide.0, 7);

        drop(back);
        force_collect();
        assert!(freed("div"));
    });
}

#[test]
fn as_rooted_and_as_traced_are_new_handles_to_the_same_object() {
    on_a_thread_of_its_own(|| {
        let traced: Dom<Node> = document("document");
        let rooted: DomRoot<Node> = traced.as_rooted();
        let traced_again: Dom<Node> = rooted.as_traced();
        assert!(ptr::eq(&*rooted, traced.as_ptr()));
        assert!(traced_again == traced);

        // Each of the three keeps the object by itself.
        drop(traced);
        force_collect();
        assert!(!freed("document"));
        drop(traced_again);
        force_collect();
        assert!(!freed("document"));
        assert_eq!(rooted.kind, Kind::Document);

        drop(rooted);
        force_collect();
        assert!(freed("document"));
    });
}

#[test]
fn the_two_names_convert_without_another_handle() {
    on_a_thread_of_its_own(|| {
        let rooted: DomRoot<Node> = DomRoot::from(document("document"));
        let traced: Dom<Node> = Dom::from(rooted);
        force_collect();
        assert!(!freed("document"));

        // The one handle went from name to name. Dropping it frees the object.
        drop(traced);
        force_collect();
        assert!(freed("document"));
    });
}

#[test]
fn upcast_and_downcast_hand_the_same_handle_on() {
    on_a_thread_of_its_own(|| {
        let element = element("span");
        let address = element.as_ptr();

        // Up as a `Dom`, down as a `DomRoot`: one handle all the way.
        let node: Dom<Node> = Dom::upcast(element);
        assert!(ptr::eq(node.as_ptr().cast::<Element>(), address));
        force_collect();
        assert!(!freed("span"), "the upcast handle is still a handle");

        let root: DomRoot<Node> = node.into();
        let element: DomRoot<Element> = DomRoot::downcast(root).expect("an element");
        assert_eq!(element.tag, "span");
        let node: DomRoot<Node> = DomRoot::upcast(element);
        assert_eq!(node.kind, Kind::Element);
        force_collect();
        assert!(!freed("span"));

        // Had a cast made a handle of its own, this drop would leave the object alive.
        drop(node);
        force_collect();
        assert!(freed("span"));
    });
}

#[test]
fn downcast_refuses_an_object_of_another_type() {
    on_a_thread_of_its_own(|| {
        let document = document("document");
        assert!(Dom::downcast::<Element>(document.clone()).is_none());
        assert!(DomRoot::downcast::<Element>(document.as_rooted()).is_none());

        // The handle that a failed downcast was given is dropped, not lost.
        drop(document);
        force_collect();
        assert!(freed("document"));
    });
}

#[test]
fn equality_is_of_the_object_and_not_of_what_is_in_it() {
    on_a_thread_of_its_own(|| {
        let one = element("div");
        let other = element("div");
        assert!(one == one.clone());
        assert!(one != other, "two objects with the same contents");

        // With a reference, as `Dom<T> == &T` on SpiderMonkey.
        assert!(one == &*one);
        assert!(one != &*other);

        // Through the parent, the object is still the same one.
        let one_as_node = Dom::upcast::<Node>(one.clone());
        assert!(one_as_node == Dom::from_ref(&one.node));
        assert!(one_as_node != Dom::upcast::<Node>(other.clone()));

        // And under the other name.
        let rooted = one.as_rooted();
        assert!(rooted == one.as_rooted());
        assert!(rooted != other.as_rooted());
    });
}

#[test]
fn hash_is_of_the_object() {
    on_a_thread_of_its_own(|| {
        let one = element("div");
        let other = element("div");

        let mut set: HashSet<Dom<Node>> = HashSet::new();
        assert!(set.insert(Dom::upcast(one.clone())));
        assert!(
            !set.insert(Dom::from_ref(&one.node)),
            "a second handle to the same object is the same key"
        );
        assert!(set.insert(Dom::upcast(other.clone())));
        assert_eq!(set.len(), 2);
        assert!(set.contains(&Dom::from_ref(&other.node)));

        // Both names hash alike, and as the address does.
        assert_eq!(hash_of(&one), hash_of(&one.as_rooted()));
        assert_eq!(hash_of(&one), hash_of(&one.as_ptr()));
        assert_ne!(hash_of(&one), hash_of(&other));
    });
}

#[test]
fn debug_prints_the_object() {
    on_a_thread_of_its_own(|| {
        let document = document("document");
        assert_eq!(format!("{document:?}"), "Document document");
        assert_eq!(format!("{:?}", document.as_rooted()), "Document document");
    });
}

/// A handle in an object that is swept is taken back, so its target can be freed later: the
/// sweep drops the handle.
#[test]
fn a_handle_in_a_swept_object_is_given_back() {
    on_a_thread_of_its_own(|| {
        let target = document("target");
        let holder = element("holder");
        *holder.extra.borrow_mut() = Some(target.clone());
        *holder.root.borrow_mut() = Some(target.as_rooted());

        // The holder goes; the target is still held from here.
        drop(holder);
        force_collect();
        assert!(freed("holder"));
        assert!(!freed("target"));

        // If the holder's two handles were not given back, the target would have three owners
        // and one handle, and would never be freed.
        drop(target);
        force_collect();
        assert!(freed("target"));
    });
}

/// `DomRoot` is a name, not a kind of handle: in a traced field it is not a root (decision D3).
/// On SpiderMonkey its `trace` does nothing and this cycle would be held for good.
#[test]
fn a_domroot_in_a_traced_field_is_not_a_root() {
    on_a_thread_of_its_own(|| {
        let one = element("one");
        let other = element("other");
        *one.root.borrow_mut() = Some(DomRoot::upcast(other.as_rooted()));
        *other.root.borrow_mut() = Some(DomRoot::upcast(one.as_rooted()));

        force_collect();
        assert!(!freed("one") && !freed("other"));

        drop(one);
        force_collect();
        assert!(
            !freed("one") && !freed("other"),
            "one is held by other, which is held from here"
        );

        drop(other);
        force_collect();
        assert!(freed("one") && freed("other"), "the cycle is collected");
    });
}

fn tags_of(nodes: &[&Node]) -> Vec<&'static str> {
    nodes.iter().map(|node| node.canary.0).collect()
}

#[test]
fn as_ref_slice_reads_a_row_of_handles_as_references() {
    on_a_thread_of_its_own(|| {
        let traced: Vec<Dom<Node>> = vec![document("a"), document("b"), document("c")];
        let rooted: Vec<DomRoot<Node>> = traced.iter().map(Dom::as_rooted).collect();

        // Borrowed where a `&[&T]` is wanted, which is how a call written for SpiderMonkey
        // can read on both engines.
        assert_eq!(tags_of(&traced.as_ref_slice()), ["a", "b", "c"]);
        assert_eq!(tags_of(&rooted.as_ref_slice()), ["a", "b", "c"]);

        let references = traced.as_ref_slice();
        assert_eq!(references.len(), 3);
        for (reference, handle) in references.iter().zip(&traced) {
            assert!(ptr::eq(*reference, handle.as_ptr()));
        }

        let none: Vec<Dom<Node>> = Vec::new();
        assert!(none.as_ref_slice().is_empty());
    });
}

// --- The count of live DOM objects ---------------------------------------------------------

#[test]
fn live_objects_counts_an_object_from_new_until_the_collector_frees_it() {
    on_a_thread_of_its_own(|| {
        assert_eq!(live_objects(), Some(0));

        let document = document("document");
        assert_eq!(live_objects(), Some(1));
        let element = element("div");
        assert_eq!(live_objects(), Some(2));

        // Handles are not objects: more of them change nothing.
        let clone = element.clone();
        let node = Dom::upcast::<Node>(element.clone());
        let root = DomRoot::from_ref(&element.node);
        assert_eq!(live_objects(), Some(2));
        force_collect();
        assert_eq!(live_objects(), Some(2));

        // The count is of this thread.
        std::thread::spawn(|| assert_eq!(live_objects(), Some(0)))
            .join()
            .expect("the other thread");

        // An object that nothing refers to is counted until a collection frees it.
        drop((clone, node, root, element));
        assert!(!freed("div"));
        assert_eq!(live_objects(), Some(2));
        force_collect();
        assert!(freed("div"));
        assert_eq!(live_objects(), Some(1));

        drop(document);
        force_collect();
        assert_eq!(live_objects(), Some(0));
    });
}

/// The end of the heap frees what a collection cannot, and that is counted too.
#[test]
fn live_objects_counts_down_when_the_heap_is_shut_down() {
    on_a_thread_of_its_own(|| {
        // Two objects that hold each other through fields that are not traced: roots for good.
        let one = element("one");
        let other = element("other");
        *one.hidden.borrow_mut() = Some(Dom::upcast(other.clone()));
        *other.hidden.borrow_mut() = Some(Dom::upcast(one.clone()));
        drop((one, other));

        force_collect();
        force_collect();
        assert_eq!(live_objects(), Some(2), "a collection cannot free them");

        // SAFETY: no handle of this thread is alive outside its heap: the two that this test
        // made are dropped, and the two in `hidden` are in objects of the heap.
        unsafe { control::shutdown() };
        assert!(freed("one") && freed("other"));
        assert_eq!(live_objects(), Some(0));
    });
}

/// Counts the objects that the end of a thread has freed, for the test below. All threads
/// share it, because the thread that frees is gone when the count is read.
static FREED_AT_THE_END_OF_A_THREAD: AtomicUsize = AtomicUsize::new(0);

struct CountsItsEnd;

impl Drop for CountsItsEnd {
    fn drop(&mut self) {
        FREED_AT_THE_END_OF_A_THREAD.fetch_add(1, Ordering::SeqCst);
    }
}

impl Finalize for CountsItsEnd {}

// SAFETY: it holds no handle of the collector.
unsafe impl Trace for CountsItsEnd {
    empty_trace!();
}

#[repr(C)]
#[derive(Trace, Finalize)]
struct LeftBehind {
    counts: CountsItsEnd,
}

// SAFETY: `#[repr(C)]`, aligned to 1, and only made in the call of `Dom::new`.
unsafe impl DomStruct for LeftBehind {}

/// A thread that ends with a DOM object alive frees it as it ends, while its other state is
/// being taken down. The count goes down there too, so it has to be a number that can still be
/// written at that point. If it could not be, the thread would not end in order, and the whole
/// test program would stop here.
#[test]
fn a_thread_that_ends_with_an_object_alive_frees_it_in_order() {
    std::thread::spawn(|| {
        js::dom::start_thread();
        let object = Dom::new(LeftBehind {
            counts: CountsItsEnd,
        });
        assert_eq!(live(), 1);
        // The handle is never dropped, so the object is alive when the thread ends.
        std::mem::forget(object);
    })
    .join()
    .expect("the thread ends in order");
    assert_eq!(FREED_AT_THE_END_OF_A_THREAD.load(Ordering::SeqCst), 1);
}

/// The debug assertion of the plan's 4.1 and risk R10: a handle is cloned and dropped only on the
/// thread that owns its heap, because its count is not atomic. A handle cannot be sent (the
/// compiler refuses, see `assertions` in `handle.rs`), so the tests smuggle one, which is what
/// code that went round the compiler would do. Debug builds only, which tests are.
#[cfg(debug_assertions)]
mod on_the_thread_of_the_heap {
    use std::any::Any;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::thread;

    use super::*;

    /// A handle that is sent to another thread against the compiler's advice.
    struct Smuggled(Dom<Node>);

    // SAFETY: it is not safe, and that is what the tests are about. They run one thread at a
    // time (each joins the other), so nothing races; and the handle is given back to its own
    // thread before the test ends.
    unsafe impl Send for Smuggled {}

    fn message_of(panic: &(dyn Any + Send)) -> String {
        panic
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|s| (*s).to_owned()))
            .unwrap_or_default()
    }

    /// Runs `what` on a thread that has a heap of its own, and gives back the message of the
    /// panic that `what` ended in, with the handle.
    fn on_another_thread(
        smuggled: Smuggled,
        what: impl FnOnce(&mut Option<Smuggled>) + Send + 'static,
    ) -> (String, Option<Smuggled>) {
        thread::spawn(move || {
            js::dom::start_thread();
            let mut handle = Some(smuggled);
            let result = catch_unwind(AssertUnwindSafe(|| what(&mut handle)));
            let message = result.err().map(|panic| message_of(&*panic));
            (message.unwrap_or_default(), handle)
        })
        .join()
        .expect("the other thread ends in order")
    }

    #[test]
    fn a_handle_cloned_on_another_thread_is_refused() {
        on_a_thread_of_its_own(|| {
            let (message, handle) = on_another_thread(Smuggled(document("shared")), |handle| {
                let _ = handle.as_ref().expect("the handle").0.clone();
            });
            assert!(
                message.contains("cloned on a thread that does not own the heap"),
                "message: {message:?}"
            );
            // The handle is back on its own thread, with the count it had.
            drop(handle);
            force_collect();
            assert!(freed("shared"));
        });
    }

    #[test]
    fn a_handle_made_from_a_reference_on_another_thread_is_refused() {
        on_a_thread_of_its_own(|| {
            let (message, handle) = on_another_thread(Smuggled(document("shared")), |handle| {
                let node: &Node = &handle.as_ref().expect("the handle").0;
                let _ = Dom::from_ref(node);
            });
            assert!(
                message.contains("made from a reference on a thread that does not own the heap"),
                "message: {message:?}"
            );
            drop(handle);
            force_collect();
            assert!(freed("shared"));
        });
    }

    #[test]
    fn a_handle_dropped_on_another_thread_is_refused() {
        on_a_thread_of_its_own(|| {
            let (message, handle) = on_another_thread(Smuggled(document("shared")), |handle| {
                // The handle is taken out, so that it is dropped here and not given back.
                drop(handle.take());
            });
            assert!(
                message.contains("dropped on a thread that does not own the heap"),
                "message: {message:?}"
            );
            assert!(handle.is_none());
        });
    }

    #[test]
    fn handles_on_their_own_thread_are_never_refused() {
        on_a_thread_of_its_own(|| {
            let element = element("span");
            let node: Dom<Node> = Dom::upcast(element.clone());
            let again = Dom::from_ref(&*node);
            let root = again.as_rooted();
            drop((element, node, again, root));
            force_collect();
            assert!(freed("span"));
        });
    }
}
