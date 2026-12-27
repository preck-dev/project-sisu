// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Tests of the memory files of `script_bindings` on Boa (issue 6 of `docs/design/boa-swap/milestone-3.md`):
//! `root.rs`, `dom.rs`, `cell.rs`, `reflector.rs`, `weakref.rs`, `refcounted.rs`, `finalize.rs`,
//! `permanent_root.rs` and `trace.rs`, which are thin versions over `js::dom` there. The tests of `js::dom`
//! itself are in `preck/js/tests/`; these are about what the shims add: the names, the identity of the types,
//! what `#[dom_struct]` writes against them, and the rules that the shims keep (a root that reports nothing, a
//! cell that is skipped while it is borrowed).
//!
//! The DOM structs are written with `#[dom_struct]` as `script`'s are, and need no `DomTypes`: nothing here
//! calls generated glue. Every test runs on a thread of its own (`js::dom::testing`), which ends in the
//! thread's orderly shutdown and fails if a DOM object is still alive, with or without `gc-stress`.

#![allow(dead_code)]

use std::any::TypeId;
use std::cell::OnceCell;
use std::ptr::{self, NonNull};

use dom_struct::dom_struct;
use js::context::JSContext;
use js::conversions::{ConversionResult, FromJSValConvertible, ToJSValConvertible};
use js::dom::testing::{collect, on_a_thread_of_its_own};
use js::dom::{live_objects, live_wrappers};
use js::jsval::{Int32Value, ObjectValue, UndefinedValue};
use js::rooted;
use malloc_size_of::MallocSizeOf;
use script_bindings::cell::DomRefCell;
use script_bindings::dom::{MutDom, MutNullableDom};
use script_bindings::permanent_root::PermanentRoot;
use script_bindings::refcounted::{LiveDOMReferences, Trusted, sweep_trusted, trusted_entries};
use script_bindings::reflector::AssociatedMemory;
use script_bindings::root::{Dom, DomRoot, MaybeUnreflectedDom, Root};
use script_bindings::trace::CustomTraceable;
use script_bindings::weakref::{WeakRef, WeakReferenceable};
use servo_arc::Arc as ServoArc;

use crate::{DomObject, ID, MutDomObject, Reflector, with_page};

#[dom_struct]
struct EventTarget {
    reflector_: Reflector,
}

#[dom_struct]
struct Node {
    event_target: EventTarget,
    first_child: MutNullableDom<Node>,
    last_child: MutNullableDom<Node>,
    children: DomRefCell<Vec<Dom<Node>>>,
    #[custom_trace]
    cached: DomRefCell<OnceCell<Dom<Node>>>,
    #[custom_trace]
    #[ignore_malloc_size_of = "a test struct"]
    shared: DomRefCell<Option<ServoArc<Dom<Node>>>>,
}

#[dom_struct]
struct Element {
    node: Node,
}

#[dom_struct]
struct Document {
    node: Node,
}

// What `script_bindings::bridge!` writes, and what the binding generator writes for every concrete interface
// (issue 8): the ids of the descendants of each struct. SAFETY of each call: the list is every struct that
// starts with the first, as the declarations above say.
script_bindings::bridge!(unsafe EventTarget: Node, Element, Document);
script_bindings::bridge!(unsafe Node: Element, Document);
script_bindings::bridge!(unsafe Element);
script_bindings::bridge!(unsafe Document);

impl WeakReferenceable for Element {}

impl EventTarget {
    fn new_inherited() -> EventTarget {
        EventTarget {
            reflector_: Reflector::new(),
        }
    }
}

impl Node {
    fn new_inherited() -> Node {
        Node {
            event_target: EventTarget::new_inherited(),
            first_child: MutNullableDom::new(None),
            last_child: MutNullableDom::new(None),
            children: DomRefCell::new(Vec::new()),
            cached: DomRefCell::new(OnceCell::new()),
            shared: DomRefCell::new(None),
        }
    }
}

impl Element {
    /// An element in the collector, as a root. It is not wrapped: that takes a world.
    fn new() -> DomRoot<Element> {
        MaybeUnreflectedDom::from_box(Box::new(Element {
            node: Node::new_inherited(),
        }))
        .into_root()
    }
}

impl Document {
    fn new() -> DomRoot<Document> {
        MaybeUnreflectedDom::from_box(Box::new(Document {
            node: Node::new_inherited(),
        }))
        .into_root()
    }
}

/// Collects, and says how many DOM objects of this thread are alive.
fn alive() -> usize {
    collect();
    live_objects().expect("a build that counts DOM objects: a debug build, or dom-live-count")
}

// The memory files measure what they hold, as SpiderMonkey's measure (`servo-malloc-size-of`, feature `boa`):
// each type that a DOM struct holds has a `MallocSizeOf`, or `#[derive(MallocSizeOf)]` of `#[dom_struct]` would
// not compile. This names them one by one.
fn measured<T: MallocSizeOf>() {}
fn custom_traced<T: CustomTraceable>() {}

#[test]
fn the_handles_are_the_handles_of_js_dom() {
    on_a_thread_of_its_own(|| {
        assert_eq!(
            TypeId::of::<Dom<Node>>(),
            TypeId::of::<js::dom::Dom<Node>>()
        );
        assert_eq!(
            TypeId::of::<DomRoot<Node>>(),
            TypeId::of::<js::dom::DomRoot<Node>>()
        );
        assert_eq!(
            TypeId::of::<MutNullableDom<Node>>(),
            TypeId::of::<js::dom::MutNullableDom<Node>>()
        );
        assert_eq!(
            TypeId::of::<DomRefCell<u8>>(),
            TypeId::of::<js::dom::DomRefCell<u8>>()
        );
        assert_eq!(
            TypeId::of::<Reflector>(),
            TypeId::of::<js::dom::Reflector<()>>()
        );
        // The sizes of the handles are asserted when the crate is compiled (`boa/root.rs`), for an alignment of
        // 8 and of 16; these are the DOM structs of this test.
        assert_eq!(size_of::<Dom<Node>>(), 8);
        assert_eq!(size_of::<Option<Dom<Node>>>(), 8);
        assert_eq!(size_of::<DomRoot<Element>>(), 8);
        assert_eq!(size_of::<Option<DomRoot<Element>>>(), 8);
        // `Root<Dom<T>>` is what SpiderMonkey calls a `DomRoot<T>`, and the text that names it stays.
        let element = Element::new();
        let same: Root<Dom<Element>> = element.clone();
        assert!(same == element);
    });
}

#[test]
fn what_the_memory_files_hold_is_measured_and_traced() {
    measured::<Dom<Node>>();
    measured::<DomRoot<Node>>();
    measured::<MutDom<Node>>();
    measured::<MutNullableDom<Node>>();
    measured::<DomRefCell<Vec<Dom<Node>>>>();
    measured::<Reflector>();
    measured::<Reflector<AssociatedMemory>>();
    measured::<Trusted<Node>>();
    measured::<WeakRef<Element>>();
    measured::<PermanentRoot>();
    custom_traced::<DomRefCell<OnceCell<Dom<Node>>>>();
}

#[test]
fn what_dom_struct_writes_is_bridged_to_js_dom() {
    on_a_thread_of_its_own(|| {
        let element = Element::new();
        // `MaybeUnreflectedDom::from_box` set the id through `js::dom::PrototypeInitializer`, which the bridge
        // writes over `PrototypeInitializer` of this crate, that `#[dom_struct]` wrote.
        assert_eq!(element.reflector().proto_id(), ID::Element as u16);
        assert_eq!(
            <Element as js::dom::HasPrototype>::PROTOTYPE_ID,
            ID::Element as u16
        );
        assert_eq!(
            <Document as js::dom::HasPrototype>::PROTOTYPE_ID,
            ID::Document as u16
        );
        assert_eq!(
            <Element as script_bindings::reflector::HasPrototype>::PROTOTYPE_ID as u16,
            ID::Element as u16
        );
        // `derives` is the id of the struct and of each that starts with it, and no other.
        let derives = |parent: fn(u16) -> bool, id: ID| parent(id as u16);
        let event_target = <EventTarget as js::dom::DomObject>::derives;
        let node = <Node as js::dom::DomObject>::derives;
        let element_ = <Element as js::dom::DomObject>::derives;
        let document = <Document as js::dom::DomObject>::derives;
        for id in [ID::EventTarget, ID::Node, ID::Element, ID::Document] {
            assert!(
                derives(event_target, id),
                "EventTarget derives {}",
                id as u16
            );
        }
        assert!(!derives(node, ID::EventTarget));
        assert!(derives(node, ID::Node));
        assert!(derives(node, ID::Element));
        assert!(derives(node, ID::Document));
        assert!(derives(element_, ID::Element));
        assert!(!derives(element_, ID::Document), "a sibling");
        assert!(!derives(element_, ID::Node), "a parent");
        assert!(derives(document, ID::Document));
        assert!(!derives(document, ID::Element), "a sibling");
        // The reflector that js::dom reads is the one that `#[dom_struct]` made the struct start with.
        assert!(ptr::eq(
            <Element as js::dom::DomObject>::reflector(&*element),
            DomObject::reflector(&*element)
        ));
    });
}

#[test]
fn init_reflector_takes_the_type_argument_that_dom_struct_writes() {
    with_page(|page| {
        let global = page.global().get();
        let element = Element::new();
        assert!(element.reflector().get_jsobject().get().is_null());
        // The chain that `#[dom_struct]` writes, from `Element` through `Node` and `EventTarget` to the reflector,
        // each step with the type argument: `init_reflector::<Actual>(obj)` of the issue.
        // SAFETY: the global is a live object, and the element has no wrapper.
        unsafe { MutDomObject::init_reflector::<Element>(&*element, global) };
        assert_eq!(element.reflector().get_jsobject().get(), global);

        let other = Element::new();
        // SAFETY: as above.
        unsafe { other.init_reflector_without_associated_memory(global) };
        assert_eq!(other.reflector().get_jsobject().get(), global);
        assert!(*element.reflector() == *other.reflector());
    });
}

#[test]
fn cells_keep_what_they_hold_and_let_go_of_the_rest() {
    on_a_thread_of_its_own(|| {
        let parent = Element::new();
        let child = Element::new();
        assert_eq!(alive(), 2);

        parent.node.first_child.set(Some(&child.node));
        parent
            .node
            .children
            .borrow_mut()
            .push(Dom::from_ref(&child.node));
        let held = parent.node.first_child.get().expect("a child");
        assert!(ptr::eq(&*held, &child.node));
        drop(held);

        // Only the parent's cells hold the child now.
        drop(child);
        assert_eq!(alive(), 2, "a cell keeps its target alive");

        // Emptied, the cells let go: the child is held by nothing.
        parent.node.first_child.clear();
        parent.node.children.borrow_mut().clear();
        assert_eq!(alive(), 1, "the child is freed");

        // A cycle through two cells is collected: a handle in a traced field is not a root.
        let child = Element::new();
        parent
            .node
            .children
            .borrow_mut()
            .push(Dom::from_ref(&child.node));
        child
            .node
            .children
            .borrow_mut()
            .push(Dom::from_ref(&parent.node));
        assert_eq!(alive(), 2);
        drop(child);
        drop(parent);
        assert_eq!(alive(), 0, "a cycle is collected");
    });
}

#[test]
fn a_cell_that_is_borrowed_while_a_collection_runs_keeps_what_it_holds() {
    on_a_thread_of_its_own(|| {
        let parent = Element::new();
        let child = Element::new();
        parent
            .node
            .cached
            .borrow()
            .set(Dom::from_ref(&child.node))
            .map_err(|_| ())
            .expect("the cell was empty");
        drop(child);
        // Reported through `CustomTraceable` of `DomRefCell`: the child is alive for as long as the parent is.
        assert_eq!(alive(), 2);

        {
            // Borrowed mutably, the cell is left out of the tracing, and what it holds is kept as a root.
            let guard = parent.node.cached.borrow_mut();
            assert_eq!(alive(), 2);
            drop(guard);
        }
        let cleared = parent.node.cached.take();
        assert_eq!(alive(), 2, "the child is held by what was taken");
        drop(cleared);
        assert_eq!(alive(), 1);
        drop(parent);
        assert_eq!(alive(), 0);
    });
}

#[test]
fn a_cycle_through_a_custom_traced_cell_is_collected() {
    on_a_thread_of_its_own(|| {
        // `cached` is `#[custom_trace]`: `DomRefCell<OnceCell<Dom<Node>>>` is traced by `CustomTraceable for
        // DomRefCell`, which reports what the cell holds. Without that report the handles inside stay roots,
        // and a cycle through them is never collected.
        let parent = Element::new();
        let child = Element::new();
        parent
            .node
            .cached
            .borrow()
            .set(Dom::from_ref(&child.node))
            .map_err(|_| ())
            .expect("the cell was empty");
        child
            .node
            .cached
            .borrow()
            .set(Dom::from_ref(&parent.node))
            .map_err(|_| ())
            .expect("the cell was empty");
        assert_eq!(alive(), 2);
        drop(child);
        assert_eq!(alive(), 2, "the parent's cell keeps the child");
        drop(parent);
        assert_eq!(
            alive(),
            0,
            "a cycle through a custom-traced cell is collected"
        );
    });
}

#[test]
fn a_shared_owner_keeps_what_it_holds_for_each_of_its_owners() {
    on_a_thread_of_its_own(|| {
        let target = Element::new();
        let shared = ServoArc::new(Dom::from_ref(&target.node));
        drop(target);
        let (one, other) = (Element::new(), Element::new());
        *one.node.shared.borrow_mut() = Some(shared.clone());
        *other.node.shared.borrow_mut() = Some(shared.clone());
        assert_eq!(alive(), 3);

        // Both elements die, and `shared` on the stack still holds the target. If the two reported it, the
        // collector would take their reports for all the owners that there are.
        drop(one);
        drop(other);
        assert_eq!(alive(), 1, "the owner on the stack keeps the target");
        assert!(shared.children.borrow().is_empty());

        drop(shared);
        assert_eq!(alive(), 0);
    });
}

#[test]
fn a_cycle_through_a_sole_owner_is_collected() {
    on_a_thread_of_its_own(|| {
        let parent = Element::new();
        let child = Element::new();
        *parent.node.shared.borrow_mut() = Some(ServoArc::new(Dom::from_ref(&child.node)));
        *child.node.shared.borrow_mut() = Some(ServoArc::new(Dom::from_ref(&parent.node)));
        drop(child);
        assert_eq!(alive(), 2, "the parent keeps the child");
        drop(parent);
        assert_eq!(alive(), 0);
    });
}

#[test]
fn a_trusted_keeps_its_object_until_it_is_dropped_and_swept() {
    on_a_thread_of_its_own(|| {
        let element = Element::new();
        let trusted = Trusted::new(&*element);
        drop(element);
        assert_eq!(alive(), 1, "a Trusted keeps its object alive");
        assert_eq!(trusted_entries(), 1);

        let rooted = trusted.root();
        assert_eq!(rooted.reflector().proto_id(), ID::Element as u16);
        drop(rooted);
        let copy = trusted.clone();
        drop(trusted);
        assert_eq!(alive(), 1, "a clone is enough");

        drop(copy);
        // The table lets go of the entry at the next sweep, which the script thread makes at each turn.
        assert_eq!(sweep_trusted(), 1);
        assert_eq!(alive(), 0);
        assert_eq!(trusted_entries(), 0);

        // `destruct` is what the script thread calls before it ends.
        let element = Element::new();
        let trusted = Trusted::new(&*element);
        drop(element);
        LiveDOMReferences::destruct();
        assert_eq!(trusted_entries(), 0);
        assert_eq!(alive(), 0);
        drop(trusted);
    });
}

#[test]
fn a_weak_reference_does_not_keep_its_object_alive() {
    on_a_thread_of_its_own(|| {
        let element = Element::new();
        let weak = WeakRef::new(&*element);
        assert!(weak.is_alive());
        let rooted = weak.root().expect("the object is alive");
        assert!(ptr::eq(&*rooted, &*element));
        drop(rooted);

        drop(element);
        collect();
        assert!(!weak.is_alive());
        assert!(weak.root().is_none());
        assert_eq!(alive(), 0);
    });
}

#[test]
fn a_permanent_root_keeps_a_wrapper_alive_until_it_is_dropped() {
    with_page(|page| {
        // A wrapper needs a prototype for its interface in the world of the realm. Any object will do for this
        // test: the page's global.
        let global = NonNull::new(page.global().get()).expect("the page has a global");
        // SAFETY: the global is a live object.
        let prototype = unsafe { js::interop::pointer_to_object(global) };
        let element = page.in_the_realm(|realm| {
            js::dom::set_world_prototype(realm, ID::Element as u16, &prototype);
            MaybeUnreflectedDom::from_box(Box::new(Element {
                node: Node::new_inherited(),
            }))
            .reflect_in_realm(realm)
        });
        let wrapper = element.reflector().get_jsobject().get();
        assert!(!wrapper.is_null());
        assert_eq!(live_wrappers(), Some(1));

        let root = PermanentRoot::default();
        // SAFETY: the wrapper is a live object, and the root is made once.
        unsafe { root.init(page.cx(), wrapper, c"the wrapper of a test") };
        drop(element);
        // The DOM object and its wrapper hold each other, and nothing else holds either but the root.
        assert_eq!(
            alive(),
            1,
            "the root keeps the wrapper, which keeps the object"
        );
        assert_eq!(live_wrappers(), Some(1));

        drop(root);
        assert_eq!(
            alive(),
            0,
            "the wrapper and the object are freed with the root"
        );
        assert_eq!(live_wrappers(), Some(0));
        drop(prototype);
    });
}

#[test]
fn a_dom_root_goes_to_script_and_comes_back_as_what_it_is() {
    with_page(|page| {
        let global = NonNull::new(page.global().get()).expect("the page has a global");
        // SAFETY: the global is a live object.
        let prototype = unsafe { js::interop::pointer_to_object(global) };
        page.in_the_realm(|realm| {
            for id in [ID::EventTarget, ID::Node, ID::Element, ID::Document] {
                js::dom::set_world_prototype(realm, id as u16, &prototype);
            }
            let element = MaybeUnreflectedDom::from_box(Box::new(Element {
                node: Node::new_inherited(),
            }))
            .reflect_in_realm(realm);
            let cx: &mut JSContext = realm;
            rooted!(&in(cx) let mut value = UndefinedValue());

            // To script: the wrapper of the page's world, for a handle and for the reflector.
            element.to_jsval(cx, value.handle_mut());
            let wrapper = element.reflector().get_jsobject().get();
            assert_eq!(value.get().to_object(), wrapper);
            Dom::from_ref(&*element).to_jsval(cx, value.handle_mut());
            assert_eq!(value.get().to_object(), wrapper);
            element.reflector().to_jsval(cx, value.handle_mut());
            assert_eq!(value.get().to_object(), wrapper);

            // From script: as what it is, and as a parent; not as a sibling, and not a plain object.
            let back = DomRoot::<Element>::from_jsval(cx, value.handle(), ());
            let Ok(ConversionResult::Success(back)) = back else {
                panic!("the element is an element");
            };
            assert!(ptr::eq(&*back, &*element));
            assert!(matches!(
                DomRoot::<Node>::from_jsval(cx, value.handle(), ()),
                Ok(ConversionResult::Success(_))
            ));
            assert!(matches!(
                DomRoot::<Document>::from_jsval(cx, value.handle(), ()),
                Ok(ConversionResult::Failure(_))
            ));
            rooted!(&in(cx) let mut other = UndefinedValue());
            other.set(ObjectValue(global.as_ptr()));
            assert!(matches!(
                DomRoot::<Element>::from_jsval(cx, other.handle(), ()),
                Ok(ConversionResult::Failure(_))
            ));
            other.set(Int32Value(7));
            assert!(matches!(
                DomRoot::<Element>::from_jsval(cx, other.handle(), ()),
                Ok(ConversionResult::Failure(_))
            ));
        });
        drop(prototype);
    });
}
