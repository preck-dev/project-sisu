// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Tests of generated glue, in a build of `script_bindings` made with the small set of WebIDL files
//! (issue 7 of `docs/design/boa-swap/milestone-3.md`, decision D8, b).
//!
//! The crate is built with the feature `generator-tests`: `build.rs` then reads `codegen/tests/webidls/` (the
//! set of the generator's own tests, issue 2) and `tests/webidls/` (the 13 interfaces that the crate's own code
//! names, and what they need) with `tests/Bindings.conf`, and not the 589 files of `webidls/`. Run it with
//!
//! ```text
//! cargo test -p servo-script-bindings --no-default-features --features boa,generator-tests
//! cargo test -p servo-script-bindings --no-default-features --features boa,generator-tests,gc-stress
//! cargo test -p servo-script-bindings --no-default-features --features spidermonkey,generator-tests
//! ```
//!
//! The first line is Boa (the crate's default), the second is Boa with a collection at every allocation, and the
//! third is SpiderMonkey. `harness.rs` starts a runtime, runs script in it and ends the thread in order, under
//! either engine; each later issue of the milestone adds its tests to this file.

#![cfg(feature = "generator-tests")]

mod harness;

// The test `DomTypes`: DOM structs written with `#[dom_struct]`, the traits that `DomTypes` asks of them, and the
// generated `DomTypeHolder` over them, on both engines (on Boa since issue 21, the last of what it needed:
// `DomObjectIteratorWrap::ITER_WRAP`). What `#[dom_struct]` and `#[derive(JSTraceable)]` write names `JSTraceable`
// and `MallocSizeOf` of these two crates, on both engines, so they are in scope on both.
#[macro_use]
extern crate jstraceable_derive;
#[macro_use]
extern crate malloc_size_of_derive;

#[cfg(feature = "spidermonkey")]
mod dom;
// On Boa, `dom_boa.rs` is the same miniature: the DOM structs, the generated identity of each interface (issue 8,
// which `identity.rs` tests) and now the generated glue of every interface.
#[cfg(not(feature = "spidermonkey"))]
#[path = "dom_boa.rs"]
mod dom;
// The strings that a method borrows (`borrowed_strings` of `Bindings.conf`), on both engines.
mod borrowed_strings;
mod helpers;
mod methods;
// The memory files on Boa (issue 6): the handles, the cells, the reflector and what `#[dom_struct]` writes, with
// DOM structs of their own, which need no `DomTypes`.
#[cfg(not(feature = "spidermonkey"))]
mod memory;
// The generated identity (issue 8): the prototype ids, `IDLInterface`, `derives`, `Inherits`, on the generated
// `ConcreteInheritTypes.rs` and the structs of `dom_boa.rs`.
#[cfg(not(feature = "spidermonkey"))]
mod conversions;
#[cfg(not(feature = "spidermonkey"))]
mod identity;
// The first interface (issue 9): the native functions, the table of members and the prototype object made from it,
// with an interface written by hand in the text that the generator writes.
#[cfg(not(feature = "spidermonkey"))]
mod interface;
// Errors, overloads, optional arguments and enums (issue 12), with interfaces written by hand in the generated text.
#[cfg(not(feature = "spidermonkey"))]
mod arguments;
// The interface objects and prototype objects (issue 10): the chain of prototypes, the constants, `Symbol.toStringTag`,
// the conditions, the exposure, a second world.
#[cfg(not(feature = "spidermonkey"))]
mod interface_objects;
// The constructors (issue 11): `new X()`, `new.target`, subclassing, legacy factory functions, HTML constructors.
#[cfg(not(feature = "spidermonkey"))]
mod constructors;
// Dictionaries (issue 14): the generated dictionaries of the set, and an interface written by hand that takes them.
#[cfg(not(feature = "spidermonkey"))]
mod dictionaries;
// Buffer sources (issue 19): an interface written by hand in the generated text, over `js::typedarray`, with the
// detaching and resizing of buffers.
#[cfg(not(feature = "spidermonkey"))]
mod buffers;
// Callback functions and callback interfaces (issue 17): the callbacks of the test set and an interface that calls
// them and keeps them, written by hand in the generated text, with the realm that a call is made in.
#[cfg(not(feature = "spidermonkey"))]
mod callbacks;
// Unforgeable members (issue 16): `Event.isTrusted` and the like, as properties of each wrapper that script cannot
// delete or redefine, with interfaces written by hand in the generated text.
#[cfg(not(feature = "spidermonkey"))]
mod unforgeable;
// Indexed and named properties (issue 20): the proxy of an interface with an indexed getter and setter, and of one
// with a named getter, setter and deleter, written by hand in the generated text over `proxyhandler.rs`.
#[cfg(not(feature = "spidermonkey"))]
mod proxies;
// Observable arrays (issue 20): the attributes of an interface with `ObservableArray<DOMString>` and
// `ObservableArray<EventTarget>` types, written by hand in the generated text over `observablearray.rs`.
#[cfg(not(feature = "spidermonkey"))]
mod observable_arrays;
// Promises (issue 18): an interface written by hand in the generated text, with a promise type of the test build
// and the runtime's job executor and rejection hook (`js::jobs`).
#[cfg(not(feature = "spidermonkey"))]
mod promises;
#[cfg(not(feature = "spidermonkey"))]
mod small_members;
// Global interfaces and namespaces (issue 22): the realm that a global is, its own properties, the interface objects
// that it exposes (a window's, a worker's), and the members of a namespace, written by hand in the generated text.
#[cfg(not(feature = "spidermonkey"))]
mod globals;
// Sequences, records, `object` and `any` (issue 15): an interface written by hand in the generated text, over the
// conversions of the library.
#[cfg(not(feature = "spidermonkey"))]
mod sequences;
// Unions (issue 15): the generated unions of the set, one for each rule of the conversion, and an interface and
// two unions with an interface among their members, written by hand in the generated text.
#[cfg(not(feature = "spidermonkey"))]
mod unions;
// Iterable, maplike and setlike declarations (issue 21): the generated glue of `Headers`, `TestMaplike`,
// `TestSetOfNames` and `DOMTokenList`, in a page whose global the generated `Wrap` of `Window` makes.
#[cfg(not(feature = "spidermonkey"))]
mod iterables;
// JSON and the code units of a string (issue 10 of milestone 4): `serialize_jsval_to_json_utf8` and
// `js_string_to_code_units` of `str.rs`, whose text is the same under both engines.
#[cfg(not(feature = "spidermonkey"))]
mod json_and_code_units;
// The realm and the page world of a window (issue 5 of milestone 4, decision D6): two same-origin windows are both
// `PAGE_WORLD`, a node has one wrapper for both, only an isolated world has a number of its own, and the principals
// of a realm are in its host data.
#[cfg(not(feature = "spidermonkey"))]
mod page_world;
// The `WindowProxy` of a window (issue 6 of milestone 4): the object that is the `this` of the window's realm,
// the window it points at, a second window's own, and the realms that have none.
#[cfg(not(feature = "spidermonkey"))]
mod window_proxy;

// What the generated text and `#[dom_struct]` take from the root of the crate that they are in, as `script`'s
// `lib.rs` gives them.
pub(crate) use dom::bindings::codegen::DomTypeHolder::DomTypeHolder;
use harness::with_page;
pub(crate) use js::gc::Traceable as JSTraceable;
pub(crate) use script_bindings::DomTypes;
use script_bindings::codegen::PrototypeList::ID;
pub(crate) use script_bindings::inheritance::HasParent;
pub(crate) use script_bindings::reflector::{DomObject, MutDomObject, Reflector};
// What the derive of `JSTraceable` reports a field to, on Boa: `script`'s `lib.rs` has it at its root as well.
#[cfg(not(feature = "spidermonkey"))]
pub(crate) use script_bindings::trace::CustomTraceable;

/// The harness: the crate has been built with the set (the interfaces that the crate's own code names are in the
/// generated list of prototypes), a runtime starts, a global exists in the page's world, the interface objects of
/// the set are defined on it where the engine has them, script runs in it and an error that script throws is seen
/// by script.
#[test]
fn the_harness_starts_a_runtime_with_a_global_and_runs_script() {
    // The crate was built with the set: each of the 13 interfaces that its own code names has a prototype id, and
    // so has `Document`, which `callback.rs` reaches through the type of `Window::Document`.
    let names = <ID as strum::VariantNames>::VARIANTS;
    for interface in [
        "Document",
        "GlobalScope",
        "Promise",
        "WindowProxy",
        "Window",
        "NodeList",
        "Location",
        "HTMLOptionsCollection",
        "HTMLFormControlsCollection",
        "HTMLCollection",
        "FileList",
        "EventTarget",
        "Element",
        "DOMTokenList",
    ] {
        assert!(
            names.contains(&interface),
            "the test build has no interface {interface}"
        );
    }
    // And not the 589 files of the browser: `HTMLElement` is not in the set.
    assert!(!names.contains(&"HTMLElement"));

    with_page(|page| {
        page.check("return typeof globalThis === 'object' && globalThis === this;");
        assert_eq!(page.eval_number("1 + 2"), 3.0);
        page.check("return [1, 2, 3].map(n => n * 2).join() === '2,4,6';");
        // A global has the language's own objects.
        page.check("return typeof Object === 'function' && typeof Promise === 'function';");
        // On Boa the page's realm is a world, the page's (`PAGE_WORLD`, 0), which `install_world` makes: every
        // wrapper of a DOM object needs one. SpiderMonkey has no worlds.
        #[cfg(not(feature = "spidermonkey"))]
        assert_eq!(page.world_number(), Some(js::dom::PAGE_WORLD));
        // The interface objects of the set are on the global where the engine defines them (`with_page`): the
        // generated `DefineDOMInterface` defines them on SpiderMonkey's page, and on Boa's plain page the tests of
        // hand-written glue define the interfaces that they need (`interface_objects.rs`), so there are none here
        // (`with_window_page` is the page that has them all, `iterables.rs`). An interface that has
        // `LegacyNoInterfaceObject` has none on either engine.
        #[cfg(feature = "spidermonkey")]
        page.check(
            "return typeof EventTarget === 'function' && typeof Node === 'function' &&
                typeof Element === 'function' && Element.prototype instanceof Node &&
                Node.prototype instanceof EventTarget && typeof TestNoInterfaceObject === 'undefined';",
        );
        #[cfg(not(feature = "spidermonkey"))]
        page.check("return typeof EventTarget === 'undefined' && typeof Window === 'undefined';");
        assert!(page.throws("TypeError", "null.x;"));
        assert!(!page.throws("TypeError", "1 + 1;"));
        // The page is usable after an error.
        assert_eq!(page.eval_number("6 * 7"), 42.0);
    });
}

/// The test `DomTypes` has a type, written with `#[dom_struct]`, for each of the 13 interfaces that the crate's own
/// code names. That `DomTypeHolder` is a `DomTypes` at all is checked by the compiler, which is the point of the
/// build: every bound of every associated type is met, and the generated traits (`…Methods`, `IDLInterface`,
/// `Castable`) are implementable by a type that is not Servo's.
#[test]
fn the_test_dom_types_has_a_dom_struct_for_each_interface_that_the_crate_names() {
    fn is_named<T>(suffix: &str) {
        let name = std::any::type_name::<T>();
        assert!(name.ends_with(suffix), "{name} does not end with {suffix}");
    }
    is_named::<<DomTypeHolder as DomTypes>::GlobalScope>("globalscope::GlobalScope");
    is_named::<<DomTypeHolder as DomTypes>::Promise>("promise::Promise");
    is_named::<<DomTypeHolder as DomTypes>::WindowProxy>("windowproxy::WindowProxy");
    is_named::<<DomTypeHolder as DomTypes>::Window>("window::Window");
    is_named::<<DomTypeHolder as DomTypes>::NodeList>("nodelist::NodeList");
    is_named::<<DomTypeHolder as DomTypes>::Location>("location::Location");
    is_named::<<DomTypeHolder as DomTypes>::HTMLOptionsCollection>(
        "htmloptionscollection::HTMLOptionsCollection",
    );
    is_named::<<DomTypeHolder as DomTypes>::HTMLFormControlsCollection>(
        "htmlformcontrolscollection::HTMLFormControlsCollection",
    );
    is_named::<<DomTypeHolder as DomTypes>::HTMLCollection>("htmlcollection::HTMLCollection");
    is_named::<<DomTypeHolder as DomTypes>::FileList>("filelist::FileList");
    is_named::<<DomTypeHolder as DomTypes>::EventTarget>("eventtarget::EventTarget");
    is_named::<<DomTypeHolder as DomTypes>::Element>("element::Element");
    is_named::<<DomTypeHolder as DomTypes>::DOMTokenList>("domtokenlist::DOMTokenList");
}
