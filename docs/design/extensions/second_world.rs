// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The trial of issue #2703 (`docs/design/extensions.md`, section 2): a second world whose global object is
//! another wrapper of the page's own `Window`, and two ways in which an object made for a content script reaches
//! the page today. It is evidence and not part of the browser's tests. To run it again, copy it to
//! `components/script_bindings/tests/generator_tests/`, add `mod second_world;` to `main.rs` there, and add this to
//! `preck/js/src/boa/dom/wrap.rs` (and its name to the list of `pub use self::wrap` in `mod.rs`):
//!
//! ```ignore
//! pub fn isolated_global_of<T: DomObject>(
//!     dom: &T,
//!     cx: &mut impl ContextAccess,
//!     exposure: u32,
//! ) -> JsObject {
//!     let same = MaybeUnreflectedDom {
//!         dom: Dom::from_ref(dom),
//!     };
//!     same.reflect_as_isolated_global(cx, exposure).1
//! }
//! ```
//!
//! Then `cargo test -p servo-script-bindings --no-default-features --features boa,generator-tests second_world`.
//!
//! Step A2 of issue #2752 mended what the second test shows, so that test fails on a newer tree. The rule is tested
//! in `generator_tests/page_world.rs`.

use std::ptr::NonNull;

use js::dom::{
    PAGE_WORLD, existing_wrapper, isolated_global_of, unwrap_dom, world_number, wrap_object,
};
use js::interop::object_to_pointer;
use js::jsapi::JSObject;
use js::realm::AutoRealm;
use js::rooted;
use script_bindings::codegen::Globals::Globals;
use script_bindings::interface::define_all_exposed_interfaces;
use script_bindings::reflector::{DomObject, reflect_dom_object, reflect_dom_object_with_proto};

use crate::DomTypeHolder;
use crate::dom::types::{Element, Event, Window};
use crate::harness::{Page, with_window_page};

/// A realm of world 1 whose global object is a second wrapper of `window`, with every interface defined in it.
fn content_world(page: &mut Page<'_>, window: &Window) -> NonNull<JSObject> {
    let cx = page.cx();
    let global = isolated_global_of(window, cx, u32::from(Globals::WINDOW.bits()));
    let global = object_to_pointer(cx, &global);
    rooted!(&in(cx) let rooted_global = global);
    let mut realm = AutoRealm::new_from_handle(cx, rooted_global.handle());
    define_all_exposed_interfaces::<DomTypeHolder>(&mut realm, rooted_global.handle());
    NonNull::new(global).expect("a global")
}

/// Runs `f` with a page whose script runs in the content script's realm.
fn in_content<R>(
    page: &mut Page<'_>,
    global: NonNull<JSObject>,
    f: impl FnOnce(&mut Page<'_>) -> R,
) -> R {
    let cx = page.cx();
    rooted!(&in(cx) let rooted_global = global.as_ptr());
    f(&mut Page::in_global(cx, rooted_global.handle()))
}

/// What section 2 recommends: one `Window`, two global objects.
#[test]
fn one_window_has_a_global_object_in_each_world() {
    with_window_page(|page, window| {
        let page_global = existing_wrapper(window, PAGE_WORLD).expect("the page's global");
        let content = content_world(page, window);
        assert_ne!(page_global, content);
        assert_eq!(
            window.reflector().get_jsobject().get(),
            page_global.as_ptr(),
            "the page's slot has not changed"
        );
        in_content(page, content, |content| {
            assert_eq!(content.world_number(), Some(1));
            let same = unwrap_dom::<Window>(&content.global_object()).expect("a window");
            assert!(std::ptr::eq(&*same, window), "the same `Window`");
        });
        assert_eq!(page.in_the_realm(|realm| world_number(realm)), Some(0));

        // An element that the page has: one DOM object, two wrappers.
        let element = reflect_dom_object::<DomTypeHolder, Element, Window>(
            page.cx(),
            Box::new(Element::for_a_test()),
            window,
        );
        page.define_object("theElement", element.reflector().get_jsobject().get());
        page.check(
            "theElement.mark = 'page'; Element.prototype.patched = true; globalThis.secret = 'page';
             return true;",
        );
        in_content(page, content, |content| {
            let wrapper = content.in_the_realm(|realm| {
                let object = wrap_object(&*element, realm);
                object_to_pointer(realm, &object)
            });
            assert_ne!(wrapper, element.reflector().get_jsobject().get());
            content.define_object("theElement", wrapper);
            content.check(
                "return Object.getPrototypeOf(theElement) === Element.prototype
                     && theElement instanceof Node
                     && theElement.mark === undefined && theElement.patched === undefined
                     && typeof secret === 'undefined';",
            );
            content.check("theElement.mark = 'content'; return true;");
        });
        page.check("return theElement.mark === 'page';");
    });
}

/// The constructor of an interface gives `reflect_dom_object_with_proto` the prototype of `new.target`, and that
/// function makes the page's wrapper with it. In a second world this is the content script's prototype: a page that
/// is given the event (by `dispatchEvent`) has the content script's `Function` and with it its global object.
#[test]
fn an_event_that_a_content_script_makes_hands_its_global_to_the_page() {
    with_window_page(|page, window| {
        let content = content_world(page, window);
        // What `new Event('x')` has as its `new.target.prototype` in the content script's world.
        let prototype = in_content(page, content, |content| {
            content.check("globalThis.secret = 'the vault is open'; return true;");
            content.eval_object("Event.prototype")
        });
        let cx = page.cx();
        rooted!(&in(cx) let prototype = prototype);
        let event = reflect_dom_object_with_proto::<DomTypeHolder, Event, Window>(
            cx,
            Box::new(Event::for_a_test()),
            window,
            Some(prototype.handle()),
        );
        page.define_object("theEvent", event.reflector().get_jsobject().get());
        // This is the fault. With the rule of section 2.3 the first line is `true` and the second throws.
        page.check("return Object.getPrototypeOf(theEvent) !== Event.prototype;");
        page.check(
            "return theEvent.constructor.constructor('return globalThis.secret')() === 'the vault is open';",
        );
    });
}

/// A value that a DOM object keeps (`CustomEvent.detail`, an error, an `onclick`) is the same object in each world:
/// whoever reads it has the other world's `Function`.
#[test]
fn a_kept_object_hands_over_the_world_that_it_is_from() {
    with_window_page(|page, window| {
        let content = content_world(page, window);
        let detail = in_content(page, content, |content| {
            content.check(
                "globalThis.secret = 'the vault is open'; globalThis.detail = { ok: true }; return true;",
            );
            content.eval_object("detail")
        });
        page.define_object("detail", detail);
        page.check(
            "return !(detail instanceof Object)
                 && detail.constructor.constructor('return globalThis.secret')() === 'the vault is open';",
        );
    });
}
