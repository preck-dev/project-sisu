// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The realm and the page world of a window (issue 5 of `docs/design/boa-swap/milestone-4.md`, decision D6).
//!
//! The windows here are the test set's `Window`, made by the generated `Wrap` (`harness::new_window`): a realm of
//! its own, a world, every interface that a window exposes defined on its global, and the global object the
//! wrapper of the DOM object. `script`'s `Window::new` calls the same `Wrap` and then puts the principals in the
//! realm (`script_bindings::principals`, tested at the end), so what is tested here is what `script` makes a
//! window of; `script` itself does not build as a whole on Boa before issue 14 of the milestone, and a test that
//! makes its `Window` for `about:blank` is issue 18's.
//!
//! - **Every window is the page world.** Two windows that are made on one thread are both `PAGE_WORLD`, so a DOM
//!   object has one wrapper for both (a node that is adopted from one document into the other keeps it, and
//!   `Reflector::get_jsobject` is not null for the objects of either), and the wrapper has the prototypes of the
//!   realm of the global that the object was reflected in.
//! - **Only an isolated world has a number of its own**, 1, 2 and so on, and it does not change what a window
//!   is.
//!
//! Every test runs on a thread of its own that ends in order and fails if a DOM object is still alive, with or
//! without `gc-stress`.

use std::ptr::NonNull;
use std::rc::Rc;

use js::context::JSContext;
use js::dom::{
    PAGE_WORLD, existing_wrapper, set_world_policy, unwrap_dom, world_number, world_policy,
    wrap_object, wrapper_realm, wrapper_world,
};
use js::interop::object_to_pointer;
use js::jsapi::GetScriptedCallerGlobal;
use js::realm::AutoRealm;
use js::rust::{get_object_class, is_dom_class};
use js::{JSCLASS_IS_DOMJSCLASS, JSCLASS_IS_GLOBAL, rooted};
use script_bindings::codegen::Globals::Globals;
use script_bindings::principals::{ServoJSPrincipals, realm_principals, set_realm_principals};
use script_bindings::reflector::{DomObject, reflect_dom_object, reflect_dom_object_with_proto};
use script_bindings::root::MaybeUnreflectedDom;
use servo_url::{Host, ImmutableOrigin, MutableOrigin};

use crate::DomTypeHolder;
use crate::dom::bindings::codegen::GenericBindings::WindowBinding::Window_Binding::WrapInIsolatedWorld;
use crate::dom::types::{Document, Element, Event, Node, TestNoInterfaceObject, Window};
use crate::harness::{Page, new_window, new_window_in, with_window_page, with_window_page_in};

/// The global object of a window, as a pointer: what the window's wrapper is in the page world.
fn global_of(window: &Window) -> NonNull<js::jsapi::JSObject> {
    existing_wrapper(window, PAGE_WORLD).expect("a window is its global's wrapper")
}

/// The pointer to the prototype object that `name` is in the realm of `global`.
fn interface_prototype_in(
    cx: &mut JSContext,
    global: NonNull<js::jsapi::JSObject>,
    name: &str,
) -> *mut js::jsapi::JSObject {
    rooted!(&in(cx) let rooted_global = global.as_ptr());
    let mut page = Page::in_global(cx, rooted_global.handle());
    page.eval_object(&format!("{name}.prototype"))
}

#[test]
fn two_same_origin_windows_are_both_the_page_world() {
    with_window_page_in(|page, first, origin| {
        // The second window is of the page's origin: one origin, two windows.
        let second = new_window_in(page.cx(), origin);
        let cx = page.cx();
        let first_global = global_of(first);
        let second_global = global_of(&second);
        assert_ne!(first_global, second_global, "two windows, two globals");

        // `Reflector::get_jsobject`, which reads the page world's slot, is the global of each, not null.
        assert_eq!(
            first.reflector().get_jsobject().get(),
            first_global.as_ptr()
        );
        assert_eq!(
            second.reflector().get_jsobject().get(),
            second_global.as_ptr()
        );

        // Each is the global of a realm of its own, and both realms are the page world.
        for global in [first_global, second_global] {
            let mut realm = AutoRealm::new(cx, global);
            assert_eq!(world_number(&mut realm), Some(PAGE_WORLD));
        }
        let first_object = {
            let mut realm = AutoRealm::new(cx, first_global);
            wrap_object(first, &mut realm)
        };
        let second_object = {
            let mut realm = AutoRealm::new(cx, second_global);
            wrap_object(&*second, &mut realm)
        };
        assert_ne!(first_object, second_object);
        assert_eq!(wrapper_world(&first_object), Some(PAGE_WORLD));
        assert_eq!(wrapper_world(&second_object), Some(PAGE_WORLD));
        // Each is the wrapper in its own realm: the world's number is the same, the realm is not.
        assert_ne!(wrapper_realm(&first_object), wrapper_realm(&second_object));

        // They are same-origin: principals that are made from the one origin say so for both, and a window of
        // another origin is not.
        let principals = ServoJSPrincipals::new::<DomTypeHolder>(origin);
        let stranger = new_window(cx);
        let stranger_global = global_of(&stranger);
        let origin_in = |cx: &mut JSContext, global, principals: &ServoJSPrincipals| {
            let mut realm = AutoRealm::new(cx, global);
            set_realm_principals(&mut realm, principals);
            realm_principals(&mut realm)
                .expect("the realm has principals")
                .origin()
        };
        let first_origin = origin_in(cx, first_global, &principals);
        let second_origin = origin_in(cx, second_global, &principals);
        let stranger_origin = origin_in(
            cx,
            stranger_global,
            &ServoJSPrincipals::new::<DomTypeHolder>(&MutableOrigin::new(
                ImmutableOrigin::new_opaque(),
            )),
        );
        assert!(first_origin.same_origin(&second_origin));
        assert!(first_origin.same_origin(origin));
        assert!(!first_origin.same_origin(&stranger_origin));
    });
}

/// The flags of the class that `get_object_class` gives for an object: `(is_dom_class, JSCLASS_IS_GLOBAL)`, and
/// that `is_dom_class` agrees with the flag that it tests.
fn class_flags(object: *mut js::jsapi::JSObject) -> (bool, bool) {
    // SAFETY: the object is alive (every caller holds it), and nothing else uses the thread's context.
    let class = unsafe { &*get_object_class(object) };
    let dom = is_dom_class(class);
    assert_eq!(dom, class.flags & JSCLASS_IS_DOMJSCLASS != 0);
    (dom, class.flags & JSCLASS_IS_GLOBAL != 0)
}

/// The global of the current realm (`js::rust::wrappers2::CurrentGlobalOrNull`, which `GlobalScope::current`
/// asks), null if the realm is not that of a DOM global.
fn current_global(cx: &JSContext) -> *mut js::jsapi::JSObject {
    // SAFETY: the thread's context is the one that `cx` is, and nothing else is using it.
    unsafe { js::rust::wrappers2::CurrentGlobalOrNull(cx) }
}

#[test]
fn the_class_of_an_object_says_if_it_is_a_dom_object_and_if_it_is_a_global() {
    with_window_page(|page, window| {
        let exposure = u32::from(Globals::WINDOW.bits());

        // The window's global is both, as `global_scope_from_global` asserts of it.
        let global = global_of(window).as_ptr();
        assert_eq!(class_flags(global), (true, true));
        assert_eq!(class_flags(page.global().get()), (true, true));

        // A node's wrapper is a DOM object and not a global.
        let node = reflect_dom_object::<DomTypeHolder, Node, Window>(
            page.cx(),
            Box::new(Node::for_a_test()),
            window,
        );
        assert_eq!(
            class_flags(node.reflector().get_jsobject().get()),
            (true, false)
        );

        // A plain object of the page's script, and the interface object of `Node` (a function, not a wrapper of
        // a DOM object), are neither.
        assert_eq!(class_flags(page.eval_object("({})")), (false, false));
        assert_eq!(class_flags(page.eval_object("Node")), (false, false));

        // The global of a realm that is not a window's (no DOM object stands for it) is a global and not a DOM
        // object; the objects of that realm are neither.
        page.in_another_world(1, exposure, |other| {
            assert_eq!(class_flags(other.global().get()), (false, true));
            assert_eq!(class_flags(other.eval_object("({})")), (false, false));
        });
    });
}

#[test]
fn the_current_global_is_the_window_of_the_realm_that_is_entered_and_null_in_any_other() {
    with_window_page_in(|page, first, origin| {
        let second = new_window_in(page.cx(), origin);
        let exposure = u32::from(Globals::WINDOW.bits());
        let first_global = global_of(first);
        let second_global = global_of(&second);

        // Outside the realm of a window's global (the runtime's own realm is the current one) there is none.
        assert!(current_global(page.cx()).is_null());

        // In a window's realm it is that window's global, whichever window it is, and it is null again once the
        // realm is left.
        for global in [first_global, second_global, first_global] {
            {
                let realm = AutoRealm::new(page.cx(), global);
                assert_eq!(current_global(&realm), global.as_ptr());
                // And what `GlobalScope::current` finds is a DOM global, as `class_flags` says.
                assert_eq!(class_flags(global.as_ptr()), (true, true));
            }
            assert!(current_global(page.cx()).is_null());
        }

        // In the realm of a global that no DOM object stands for it is null, though that global is a global.
        page.in_another_world(1, exposure, |other| {
            assert!(other.in_the_realm(|realm| current_global(realm)).is_null());
        });

        // No call of script is running, so there is no scripted caller: its global is null. A
        // collection that is asked for when nothing has lowered the threshold leaves the windows' wrappers alone.
        // SAFETY: the thread's context is the page's, which nothing else is using; the windows are rooted by the
        // test.
        unsafe {
            assert!(GetScriptedCallerGlobal(page.cx().raw_cx()).is_null());
            js::rust::wrappers2::JS_MaybeGC(page.cx());
        }
        assert_eq!(global_of(first), first_global);
        assert_eq!(global_of(&second), second_global);
        assert_eq!(page.world_number(), Some(PAGE_WORLD));
    });
}

#[test]
fn a_node_adopted_into_the_other_window_keeps_its_one_wrapper() {
    with_window_page_in(|page, first, origin| {
        let second = new_window_in(page.cx(), origin);
        let cx = page.cx();
        let first_global = global_of(first);
        let second_global = global_of(&second);

        // A node of the first window's document, reflected in the realm of the first window's global.
        let node = reflect_dom_object::<DomTypeHolder, Node, Window>(
            cx,
            Box::new(Node::for_a_test()),
            first,
        );
        let wrapper = node.reflector().get_jsobject().get();
        assert!(!wrapper.is_null(), "the page world's slot is filled");

        // Adopted into the second window's document: its wrapper is asked for from the second window's realm,
        // and it is the same object, not a second wrapper in the second realm.
        let in_first = {
            let mut realm = AutoRealm::new(cx, first_global);
            wrap_object(&*node, &mut realm)
        };
        let in_second = {
            let mut realm = AutoRealm::new(cx, second_global);
            wrap_object(&*node, &mut realm)
        };
        assert_eq!(in_first, in_second, "one wrapper for the two windows");
        assert_eq!(object_to_pointer(cx, &in_second), wrapper);
        assert_eq!(wrapper_world(&in_second), Some(PAGE_WORLD));
        assert_eq!(
            existing_wrapper(&*node, PAGE_WORLD).map(NonNull::as_ptr),
            Some(wrapper)
        );

        // The wrapper has the prototype of the realm that the node was reflected in: the first window's
        // `Node.prototype`, and not the second's, which is another object.
        let prototype = in_second.prototype().expect("a wrapper has a prototype");
        let prototype = object_to_pointer(cx, &prototype);
        let first_node_prototype = interface_prototype_in(cx, first_global, "Node");
        let second_node_prototype = interface_prototype_in(cx, second_global, "Node");
        assert_ne!(first_node_prototype, second_node_prototype);
        assert_eq!(prototype, first_node_prototype);

        // A node of the second window, reflected there, has the second window's prototype, and the first window
        // finds the same wrapper for it.
        let other = reflect_dom_object::<DomTypeHolder, Node, Window>(
            cx,
            Box::new(Node::for_a_test()),
            &second,
        );
        let other_wrapper = other.reflector().get_jsobject().get();
        assert!(!other_wrapper.is_null());
        let other_in_first = {
            let mut realm = AutoRealm::new(cx, first_global);
            wrap_object(&*other, &mut realm)
        };
        assert_eq!(object_to_pointer(cx, &other_in_first), other_wrapper);
        let prototype = other_in_first.prototype().expect("a prototype");
        assert_eq!(object_to_pointer(cx, &prototype), second_node_prototype);
    });
}

#[test]
fn a_window_has_its_interface_objects_and_its_nodes_have_the_prototypes_of_its_realm() {
    with_window_page(|page, window| {
        // The interfaces that a window exposes are defined once, on its global, and are not enumerable.
        for name in ["Window", "EventTarget", "Node", "Document", "Element"] {
            page.check(&format!(
                "const d = Object.getOwnPropertyDescriptor(globalThis, '{name}');
                 return typeof {name} === 'function' && d.writable === true && d.enumerable === false
                     && d.configurable === true;"
            ));
        }
        page.check("return globalThis instanceof Window && globalThis instanceof EventTarget;");

        // The document's nodes are wrapped with the prototypes of this realm.
        let document = reflect_dom_object::<DomTypeHolder, Document, Window>(
            page.cx(),
            Box::new(Document::for_a_test()),
            window,
        );
        let element = reflect_dom_object::<DomTypeHolder, Element, Window>(
            page.cx(),
            Box::new(Element::for_a_test()),
            window,
        );
        page.define_object("theDocument", document.reflector().get_jsobject().get());
        page.define_object("theElement", element.reflector().get_jsobject().get());
        page.check(
            "return Object.getPrototypeOf(theDocument) === Document.prototype
                 && Object.getPrototypeOf(theElement) === Element.prototype
                 && theDocument instanceof Node && theElement instanceof Node
                 && !(theDocument instanceof Element);",
        );
        assert_eq!(page.world_number(), Some(PAGE_WORLD));
    });
}

#[test]
fn only_an_isolated_world_has_a_number_of_its_own() {
    with_window_page(|page, window| {
        let cx = page.cx();
        let exposure = u32::from(Globals::WINDOW.bits());
        let number_of = |cx: &mut JSContext, global: NonNull<js::jsapi::JSObject>| {
            let mut realm = AutoRealm::new(cx, global);
            world_number(&mut realm)
        };

        // The page's window is the page world, and so is the next one.
        assert_eq!(number_of(cx, global_of(window)), Some(PAGE_WORLD));

        // An isolated world is 1, and the next is 2.
        let (first, first_global) = MaybeUnreflectedDom::from_box(Box::new(Window::for_a_test()))
            .reflect_as_isolated_global(cx, exposure);
        let (second, second_global) = MaybeUnreflectedDom::from_box(Box::new(Window::for_a_test()))
            .reflect_as_isolated_global(cx, exposure);
        let first_pointer = object_to_pointer(cx, &first_global);
        let second_pointer = object_to_pointer(cx, &second_global);
        assert_eq!(
            number_of(cx, NonNull::new(first_pointer).expect("a global")),
            Some(1)
        );
        assert_eq!(
            number_of(cx, NonNull::new(second_pointer).expect("a global")),
            Some(2)
        );

        // A window that is made after them is the page world again: they did not take its number.
        let later = new_window(cx);
        assert_eq!(number_of(cx, global_of(&later)), Some(PAGE_WORLD));
        // The isolated worlds keep a wrapper of their own for a DOM object, apart from the page's.
        assert_ne!(
            existing_wrapper(&*first, 1).map(NonNull::as_ptr),
            existing_wrapper(&*first, PAGE_WORLD).map(NonNull::as_ptr)
        );
        drop((first, second));
    });
}

#[test]
fn an_isolated_world_beside_a_page_has_the_same_window() {
    with_window_page(|page, window| {
        let page_global = global_of(window);
        {
            let cx = page.cx();
            rooted!(&in(cx) let mut global = std::ptr::null_mut::<js::jsapi::JSObject>());
            WrapInIsolatedWorld::<DomTypeHolder>(cx, window, global.handle_mut());
            assert_ne!(global.get(), page_global.as_ptr());
            let mut content = Page::in_global(cx, global.handle());
            assert_eq!(content.world_number(), Some(1));
            let same = unwrap_dom::<Window>(&content.global_object()).expect("a window");
            assert!(std::ptr::eq(&*same, window), "the same `Window`");
            content.check("return globalThis instanceof Window && typeof Node === 'function';");

            // It has no principals and no policy until it is given them.
            content.in_the_realm(|realm| {
                assert!(realm_principals(realm).is_none());
                assert!(world_policy::<u32>(realm).is_none());
                set_world_policy(realm, Rc::new(7u32));
                assert_eq!(world_policy::<u32>(realm).as_deref(), Some(&7));
            });
        }
        // The page's own world has not changed.
        assert_eq!(global_of(window), page_global);
        assert_eq!(page.world_number(), Some(PAGE_WORLD));
        page.in_the_realm(|realm| assert!(world_policy::<u32>(realm).is_none()));
    });
}

#[test]
fn an_object_of_the_page_makes_its_interface_in_an_isolated_world_that_has_not_named_it() {
    with_window_page(|page, window| {
        let element = reflect_dom_object::<DomTypeHolder, Element, Window>(
            page.cx(),
            Box::new(Element::for_a_test()),
            window,
        );
        let hidden = reflect_dom_object::<DomTypeHolder, TestNoInterfaceObject, Window>(
            page.cx(),
            Box::new(TestNoInterfaceObject::for_a_test()),
            window,
        );
        let cx = page.cx();
        rooted!(&in(cx) let mut global = std::ptr::null_mut::<js::jsapi::JSObject>());
        WrapInIsolatedWorld::<DomTypeHolder>(cx, window, global.handle_mut());
        let mut content = Page::in_global(cx, global.handle());
        // No generated `Wrap` runs here, and no script has named `Element`: the id of the object is all there is.
        let (element, hidden) = content.in_the_realm(|realm| {
            (
                js::dom::wrap(&*element, realm),
                js::dom::wrap(&*hidden, realm),
            )
        });
        content.define_object("theElement", element);
        content.define_object("hidden", hidden);
        content.check(
            "const proto = Object.getPrototypeOf(hidden);
             return Object.getPrototypeOf(theElement) === Element.prototype &&
                 theElement instanceof Node && theElement instanceof Object &&
                 Object.hasOwn(proto, 'name') && proto instanceof Object &&
                 typeof TestNoInterfaceObject === 'undefined';",
        );
    });
}

/// What a constructor does in an isolated world (`docs/design/extensions.md`, section 2.3, row 1): the prototype of
/// `new.target` is for the wrapper of that world alone.
#[test]
fn what_an_isolated_world_constructs_has_the_prototype_of_the_page_in_the_page() {
    with_window_page(|page, window| {
        let event = {
            let cx = page.cx();
            rooted!(&in(cx) let mut global = std::ptr::null_mut::<js::jsapi::JSObject>());
            WrapInIsolatedWorld::<DomTypeHolder>(cx, window, global.handle_mut());
            let mut content = Page::in_global(cx, global.handle());
            content.check("globalThis.Mine = class extends Event {}; return true;");
            let prototype = content.eval_object("Mine.prototype");
            let (event, wrapper) = content.in_the_realm(|realm| {
                let cx: &mut JSContext = realm;
                rooted!(&in(cx) let prototype = prototype);
                let event = reflect_dom_object_with_proto::<DomTypeHolder, Event, Window>(
                    cx,
                    Box::new(Event::for_a_test()),
                    window,
                    Some(prototype.handle()),
                );
                let wrapper = js::dom::wrap(&*event, cx);
                (event, wrapper)
            });
            assert_ne!(event.reflector().get_jsobject().get(), wrapper);
            content.define_object("theEvent", wrapper);
            content.check(
                "return Object.getPrototypeOf(theEvent) === Mine.prototype &&
                     theEvent instanceof Event;",
            );
            event
        };
        page.define_object("theEvent", event.reflector().get_jsobject().get());
        page.check(
            "return Object.getPrototypeOf(theEvent) === Event.prototype &&
                 theEvent.constructor.constructor === Function;",
        );
    });
}

#[test]
fn the_principals_of_a_realm_are_in_its_host_data_and_share_the_origin() {
    with_window_page(|page, window| {
        let cx = page.cx();
        let origin = MutableOrigin::new(ImmutableOrigin::new_opaque());
        let other = new_window(cx);
        let mut realm = AutoRealm::new(cx, global_of(window));
        // A realm that `Wrap` made has none until it is given some (`Window::new` does it).
        assert!(realm_principals(&mut realm).is_none());
        let principals = ServoJSPrincipals::new::<DomTypeHolder>(&origin);
        set_realm_principals(&mut realm, &principals);
        let found = realm_principals(&mut realm).expect("the realm has principals");
        assert!(found.origin().same_origin(&origin));

        // The principals hold the origin that they were made from, not a copy of it: `document.domain` that
        // is set later is seen through them.
        assert!(!found.origin().has_domain());
        origin.set_domain(Host::Domain("example.test".into()));
        assert!(found.origin().has_domain());
        drop(realm);

        // Each realm has its own, and a second call replaces the first.
        let mut other_realm = AutoRealm::new(cx, global_of(&other));
        assert!(realm_principals(&mut other_realm).is_none());
        let replacement = MutableOrigin::new(ImmutableOrigin::new_opaque());
        set_realm_principals(
            &mut other_realm,
            &ServoJSPrincipals::new::<DomTypeHolder>(&replacement),
        );
        set_realm_principals(
            &mut other_realm,
            &ServoJSPrincipals::new::<DomTypeHolder>(&origin),
        );
        let found = realm_principals(&mut other_realm).expect("principals");
        assert!(found.origin().same_origin(&origin));
        assert!(!found.origin().same_origin(&replacement));
        drop(principals);
    });
}

#[test]
fn an_object_of_an_interface_that_the_window_does_not_define_is_wrapped_with_its_prototype() {
    // `TestNoInterfaceObject` has no interface object, so a window never defines it by name (on
    // Boa, `defer_all_exposed_interfaces` has the interfaces that have one). The generated `Wrap` makes the
    // prototype object when the first object of the interface is wrapped in the realm, as SpiderMonkey's does
    // (`script`'s `ServoParser` and `FontFaceSetLoadEvent` with its preference off are such objects: loading any
    // page on Boa made them, and stopped with "world 0 has no prototype for the interface").
    with_window_page(|page, window| {
        let hidden = reflect_dom_object::<DomTypeHolder, TestNoInterfaceObject, Window>(
            page.cx(),
            Box::new(TestNoInterfaceObject::for_a_test()),
            window,
        );
        page.define_object("hidden", hidden.reflector().get_jsobject().get());
        page.check(
            "const proto = Object.getPrototypeOf(hidden);
             return proto !== Object.prototype && Object.hasOwn(proto, 'name') &&
                 typeof TestNoInterfaceObject === 'undefined';",
        );
    });
}
