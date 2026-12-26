// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The probe's inheritance checks (11 to 15), run on four structs that `#[dom_struct]` wrote
//! (issue 10 of `docs/design/boa-swap/milestone-2.md`).
//!
//! `preck/js/tests/dom_handles.rs` runs the same checks on two structs that the test writes the
//! `DomStruct` impls of by hand, to test the handles. Here the structs are the model of
//! `preck_dom_check::model` (an event target, a node, an element and a document), written with
//! the real `#[dom_struct]` and `#[derive(JSTraceable)]`; nothing is written by hand but `Inherits`,
//! which the binding generator writes on Boa as it writes `DerivedFrom` on SpiderMonkey, because
//! only it knows which interfaces derive from which. It is in `model.rs`, since the orphan rules
//! keep a test from writing it for the model's structs.
//!
//! The first group of tests is about what the macros wrote; the second is the probe's checks.
//!
//! Every test runs on a thread of its own, so that it has a collector and a count of its own,
//! and ends by checking that it leaves no DOM object alive.
//!
//! Boa only: there is no `js::dom` under the feature `spidermonkey`.

#![cfg(all(
    feature = "boa",
    not(feature = "spidermonkey"),
    target_pointer_width = "64"
))]
#![deny(unsafe_code)]

use std::mem::{align_of, size_of};
use std::ptr;

use boa_engine::gc::{control, force_collect};
use js::dom::{Dom, DomRoot, DomStruct, live_objects, testing};
use preck_dom_check::model::{Document, Element, EventTarget, Node, was_dropped};
use preck_dom_check::script_bindings::codegen::PrototypeList::ID;
use preck_dom_check::script_bindings::reflector::HasPrototype;
use preck_dom_check::{DomObject, HasParent, JSTraceable, Reflector};

fn live() -> usize {
    live_objects().expect(
        "this build does not count live DOM objects: test a debug build, or add --features dom-live-count",
    )
}

/// Ends the heap of this thread, which frees what is left in it.
#[expect(unsafe_code)]
fn shut_the_heap_down() {
    // SAFETY: no handle of this thread is alive outside its heap when this is called: the ones
    // that the test made are dropped.
    unsafe { control::shutdown() };
}

/// Runs `test` on a thread of its own, and then shuts the thread down and checks that nothing it
/// made is alive (issue 14).
#[track_caller]
fn on_a_thread_of_its_own(test: impl FnOnce() + Send + 'static) {
    testing::on_a_thread_of_its_own(test);
}

fn document(name: &'static str) -> Dom<Node> {
    Dom::upcast(Dom::new(Document::new_inherited(name)))
}

fn element(tag: &'static str) -> Dom<Element> {
    Dom::new(Element::new_inherited(tag))
}

// --- What the macros wrote -----------------------------------------------------------------

fn is_a_dom_struct<T: DomStruct>() {}

#[test]
fn dom_struct_wrote_dom_struct_for_each_of_the_four() {
    is_a_dom_struct::<EventTarget>();
    is_a_dom_struct::<Node>();
    is_a_dom_struct::<Element>();
    is_a_dom_struct::<Document>();
}

#[test]
fn the_first_field_of_each_struct_is_its_parent_and_is_at_offset_0() {
    let element = Element::new_inherited("div");
    // A reference to the struct is a reference to its parent, and to its parent's parent.
    let as_node: &Node = element.as_parent();
    let as_target: &EventTarget = as_node.as_parent();
    assert!(ptr::eq(
        ptr::from_ref(&element).cast::<u8>(),
        ptr::from_ref(as_node).cast::<u8>()
    ));
    assert!(ptr::eq(
        ptr::from_ref(as_node).cast::<u8>(),
        ptr::from_ref(as_target).cast::<u8>()
    ));
    // The reflector is what an event target starts with, and every struct reaches it.
    let reflector: &Reflector = element.reflector();
    assert!(ptr::eq(
        ptr::from_ref(reflector).cast::<u8>(),
        ptr::from_ref(&element).cast::<u8>()
    ));
}

#[test]
fn element_is_aligned_to_16_and_its_parents_are_not() {
    assert_eq!(align_of::<Element>(), 16);
    assert_eq!(align_of::<Node>(), 8);
    assert_eq!(align_of::<EventTarget>(), 8);
    assert!(size_of::<Element>().is_multiple_of(16));
}

#[test]
fn the_prototype_id_is_set_along_the_chain() {
    let element = Element::new_inherited("div");
    assert_eq!(element.reflector().proto_id(), ID::Element as u16);
    assert_eq!(Element::PROTOTYPE_ID, ID::Element);
    let document = Document::new_inherited("document");
    assert_eq!(document.reflector().proto_id(), ID::Document as u16);
    // A struct that nothing has set an id on has none.
    let node = Node::new_inherited("node");
    assert_eq!(node.reflector().proto_id(), ID::EventTarget as u16);
}

#[test]
fn the_equality_that_the_macro_wrote_is_that_of_the_reflector() {
    let a = Element::new_inherited("a");
    let b = Element::new_inherited("b");
    // Neither has a wrapper, so both reflectors hold the same, null, object.
    assert!(a == b);
    assert!(a.reflector() == b.reflector());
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
        *holder.extra().borrow_mut() = Some(Dom::upcast(element("only-via-extra")));
        document
            .children()
            .borrow_mut()
            .push(Dom::upcast(holder.clone()));
        drop(holder);

        force_collect();
        force_collect();
        assert!(
            !was_dropped("holder"),
            "held by the document as a Dom<Node>"
        );
        assert!(
            !was_dropped("only-via-extra"),
            "held by a field that only the Element has"
        );

        // On a collector that counts roots this much also holds when `extra` is not traced at
        // all, because an unreported handle is a root. So close a cycle through `extra` and let
        // go of it. It is freed only if `extra` was reported, as the field of the `Element` that
        // the `Dom<Node>` points at.
        let first = document.children().borrow()[0].clone();
        let only_via_extra = Dom::downcast::<Element>(first.clone())
            .expect("an element")
            .extra()
            .borrow()
            .as_ref()
            .cloned()
            .expect("the target of extra");
        only_via_extra.children().borrow_mut().push(first);
        drop(only_via_extra);
        document.children().borrow_mut().clear();

        force_collect();
        assert!(
            was_dropped("holder") && was_dropped("only-via-extra"),
            "a cycle through the Element's own field is collected"
        );
        assert!(!was_dropped("document"));
    });
}

/// Check 12.
#[test]
fn check_12_a_dom_node_can_be_read_as_its_element() {
    on_a_thread_of_its_own(|| {
        let document = document("document");
        document
            .children()
            .borrow_mut()
            .push(Dom::upcast(element("holder")));

        let first: Dom<Node> = document.children().borrow()[0].clone();
        let element: Dom<Element> = Dom::downcast(first).expect("an element");
        assert_eq!(element.tag(), "holder");
        assert_eq!(element.wide().0, 0);
        assert_eq!(element.as_parent().name(), "holder");

        // And a node that is not an element cannot.
        assert!(Dom::downcast::<Element>(document.clone()).is_none());
    });
}

/// Check 13.
#[test]
fn check_13_dropping_the_last_traced_reference_frees_the_target() {
    on_a_thread_of_its_own(|| {
        let holder = element("holder");
        *holder.extra().borrow_mut() = Some(Dom::upcast(element("only-via-extra")));

        force_collect();
        assert!(!was_dropped("only-via-extra"));

        *holder.extra().borrow_mut() = None;
        force_collect();
        assert!(was_dropped("only-via-extra"));
        assert!(!was_dropped("holder"));
    });
}

/// Check 14: an untraced handle keeps its target while its holder lives, and never dangles.
#[test]
fn check_14_an_untraced_dom_keeps_its_target_alive() {
    on_a_thread_of_its_own(|| {
        let holder = element("holder");
        *holder.hidden().borrow_mut() = Some(Dom::upcast(element("untraced")));

        force_collect();
        force_collect();
        let still_there = holder.hidden().borrow().as_ref().is_some_and(|node| {
            Dom::downcast::<Element>(node.clone())
                .is_some_and(|element| element.tag() == "untraced")
        });
        assert!(still_there && !was_dropped("untraced"));

        // Once the holder is garbage, its sweep drops the handle in `hidden`, which gives its
        // count back, and a later collection frees the target (issue #1889).
        drop(holder);
        force_collect();
        force_collect();
        assert!(was_dropped("holder"));
        assert!(
            was_dropped("untraced"),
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
        *holder.hidden().borrow_mut() = Some(Dom::upcast(element("untraced")));
        force_collect();
        assert!(!was_dropped("untraced"));

        *holder.hidden().borrow_mut() = None;
        force_collect();
        assert!(was_dropped("untraced"));
        assert!(!was_dropped("holder"));
    });
}

// --- Through the three levels --------------------------------------------------------------

#[test]
fn a_handle_goes_up_and_down_through_three_levels() {
    on_a_thread_of_its_own(|| {
        let element = element("div");
        let address = element.as_ptr();

        let node: Dom<Node> = Dom::upcast(element);
        let target: Dom<EventTarget> = Dom::upcast(node);
        assert!(ptr::eq(target.as_ptr().cast::<Element>(), address));

        // The listener slot is the target's, at the start of the object.
        assert!(target.listener().get().is_null());

        let node: Dom<Node> = Dom::downcast(target).expect("a node");
        let element: Dom<Element> = Dom::downcast(node).expect("an element");
        assert!(ptr::eq(&raw const *element, address));
        assert_eq!(element.tag(), "div");
    });
}

#[test]
fn a_document_is_a_node_and_not_an_element() {
    on_a_thread_of_its_own(|| {
        let node = document("document");
        assert!(Dom::downcast::<Element>(node.clone()).is_none());
        let as_document = Dom::downcast::<Document>(node.clone()).expect("a document");
        assert!(!as_document.loaded().get());
        // And an element is not a document.
        let as_node: Dom<Node> = Dom::upcast(element("div"));
        assert!(Dom::downcast::<Document>(as_node).is_none());
    });
}

#[test]
fn a_handle_found_from_a_reference_to_the_parent_is_to_the_whole_object() {
    on_a_thread_of_its_own(|| {
        let element = element("div");
        let address = element.as_ptr();
        // A method of `Node` that hands out `self` as a handle does this.
        let parent: &Node = HasParent::as_parent(&*element);
        let as_node: DomRoot<Node> = DomRoot::from_ref(parent);
        assert!(ptr::eq(ptr::from_ref(&*as_node).cast::<Element>(), address));
        let back = DomRoot::downcast::<Element>(as_node).expect("an element");
        assert_eq!(back.tag(), "div");
    });
}

#[test]
fn the_traced_field_of_the_event_target_is_the_first_thing_the_derive_reports() {
    // `EventTarget` derives `JSTraceable` with a `Heap` and a `Reflector`; the node, the element
    // and the document derive it with a struct as the first field. All four are traceable, which
    // `Dom::new` needs: it takes a `DomStruct`, which has `Trace` as a supertrait.
    fn is_traceable<T: JSTraceable>() {}
    is_traceable::<EventTarget>();
    is_traceable::<Node>();
    is_traceable::<Element>();
    is_traceable::<Document>();
    let _: Option<fn(&Element) -> &Reflector> = Some(|element| element.reflector());
}

// --- Servo's guard -------------------------------------------------------------------------

/// The text of a file of Servo's, relative to the root of the repository. `script_bindings` does
/// not build on Boa before milestone 3, so what a test can do about the code that stays in
/// Servo's files is to read it.
fn servo_source(path: &str) -> String {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::read_to_string(root.join(path)).unwrap_or_else(|error| panic!("{path}: {error}"))
}

/// The guard in `Castable::is` that catches a DOM object being touched from a `Drop` that runs as
/// the runtime shuts down is Servo's, and stays (issue 14 of the milestone). Boa's counterpart is
/// in `Dom::downcast` and is tested in `preck/js/tests/dom_teardown.rs`; this checks that the
/// original is where it was, which a change made for Boa could remove without a compiler or
/// another test noticing, since the file is not built here.
#[test]
fn servos_guard_in_castable_is_is_still_there() {
    let source = servo_source("components/script_bindings/inheritance.rs");
    let squeezed = source.split_whitespace().collect::<Vec<_>>().join(" ");

    let start = squeezed
        .find("fn is<T>(&self) -> bool")
        .expect("`Castable::is` is in the file");
    let end = squeezed[start..]
        .find("fn upcast<T>")
        .expect("`Castable::upcast` follows it") +
        start;
    let is = &squeezed[start..end];

    assert!(
        is.contains(
            "debug_assert!( runtime_is_alive(), \"Attempting to interact with DOM objects after JS runtime has shut down.\" );"
        ),
        "the guard is not in `Castable::is`: {is}"
    );
    // It comes before the function looks at the object.
    assert!(
        is.find("runtime_is_alive()") < is.find("proto_id()"),
        "the guard comes after the first use of the object: {is}"
    );
    assert!(squeezed.contains("use crate::script_runtime::runtime_is_alive;"));
}

/// The two ends of the guard: the flag, and the place where the script thread's runtime clears it
/// once the tables that hold DOM objects are gone.
#[test]
fn servos_runtime_is_alive_flag_is_still_set_and_cleared() {
    let flag = servo_source("components/script_bindings/script_runtime.rs");
    assert!(flag.contains("pub fn runtime_is_alive() -> bool"));
    assert!(flag.contains("pub fn mark_runtime_dead()"));
    assert!(flag.contains("THREAD_ACTIVE.with(|t| t.set(false));"));

    let runtime = servo_source("components/script/runtime/script_runtime.rs");
    let squeezed = runtime.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        squeezed.contains("LiveDOMReferences::destruct(); mark_runtime_dead();"),
        "`Runtime::drop` no longer marks the runtime dead after emptying the table of `Trusted`"
    );
}
