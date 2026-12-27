// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Indexed and named properties on Boa (issue 20 of `docs/design/boa-swap/milestone-3.md`): the proxy that script
//! sees for an object of `TestIndexed` (an indexed getter and setter and `length`) and `TestNamed` (a named getter,
//! setter and deleter, and the supported names) (`codegen/tests/webidls/`).
//!
//! As in `unforgeable.rs` the generated glue is written by hand **in the text that the generator writes**
//! (`BoaProxy` in `codegen/boa.py`, which the goldens under `codegen/tests/golden/boa/` record and the build of
//! the 589 files compiles), less the `<D>`: the five operations as functions over `generic_proxy_getter`,
//! `generic_proxy_setter`, `generic_proxy_deleter`, `generic_proxy_length` and `generic_proxy_names` of
//! `proxyhandler.rs`, the table `PROXY`, the eight traps over `js::dom::proxy`, and `CreateInterfaceObjects` ending
//! with `create_proxy_handler`. What these tests run is the library's own (`js::dom::proxy`, `wrap`, `unwrap_dom`)
//! and the crate's `proxyhandler.rs`; the algorithm of the traps, with the standard's invariants, is tested in
//! `preck/js/tests/dom_proxies.rs`.
//!
//! Every test runs on a thread of its own that ends in order and fails if a DOM object is still alive, with or
//! without `gc-stress`.

#![allow(non_snake_case, unused_variables, clippy::let_unit_value)]

use std::cell::RefCell;

use js::context::{JSContext, NoGC};
use js::conversions::{ConversionResult, FromJSValConvertible, ToJSValConvertible};
use js::dom::interface::{
    Attributes, Context, Function, JsObject, JsResult, JsValue, Member, PrototypeBase,
};
use js::dom::testing::collect;
use js::dom::{DomObject, DomRoot, HasPrototype, PrototypeInitializer, wrap_object};
use js::error::throw_type_error;
use js::interop::object_to_pointer;
use js::rooted;
use js::rust::HandleObject;
use script_bindings::codegen::Globals::Globals;
use script_bindings::codegen::PrototypeList;
use script_bindings::domstring::DOMString;
use script_bindings::interface::{
    InterfaceInit, ProtoOrIfaceIndex, create_interface, create_proxy_handler, define_dom_interface,
    is_exposed_in,
};
use script_bindings::proxyhandler::{
    generic_proxy_deleter, generic_proxy_getter, generic_proxy_length, generic_proxy_names,
    generic_proxy_setter,
};
use script_bindings::root::MaybeUnreflectedDom;
use script_bindings::utils::{generic_getter, generic_method};

use crate::dom::types::{TestIndexed, TestNamed};
use crate::with_page;

// --- What the glue calls on the embedder, as a test double -----------------------------------------

thread_local! {
    static ITEMS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static NAMES: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
}

impl TestIndexed {
    fn Length(&self) -> u32 {
        ITEMS.with(|items| items.borrow().len() as u32)
    }

    fn Describe(&self) -> DOMString {
        DOMString::from(format!("list of {}", self.Length()))
    }

    fn IndexedGetter(&self, index: u32) -> Option<DOMString> {
        ITEMS.with(|items| {
            items
                .borrow()
                .get(index as usize)
                .map(|item| DOMString::from(item.clone()))
        })
    }

    fn IndexedSetter(&self, index: u32, value: DOMString) {
        ITEMS.with(|items| {
            let mut items = items.borrow_mut();
            if index as usize >= items.len() {
                items.resize(index as usize + 1, String::new());
            }
            items[index as usize] = value.to_string();
        });
    }
}

impl TestNamed {
    fn NamedGetter(&self, name: DOMString) -> Option<DOMString> {
        let name = name.to_string();
        NAMES.with(|names| {
            names
                .borrow()
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, value)| DOMString::from(value.clone()))
        })
    }

    fn NamedSetter(&self, name: DOMString, value: DOMString) {
        NAMES.with(|names| {
            let mut names = names.borrow_mut();
            let (name, value) = (name.to_string(), value.to_string());
            match names.iter_mut().find(|(n, _)| *n == name) {
                Some(row) => row.1 = value,
                None => names.push((name, value)),
            }
        });
    }

    fn NamedDeleter(&self, name: DOMString) {
        let name = name.to_string();
        NAMES.with(|names| names.borrow_mut().retain(|(n, _)| *n != name));
    }

    fn SupportedPropertyNames(&self, no_gc: &NoGC) -> Vec<DOMString> {
        NAMES.with(|names| {
            names
                .borrow()
                .iter()
                .map(|(n, _)| DOMString::from(n.clone()))
                .collect()
        })
    }
}

// --- The glue of `TestIndexed` ---------------------------------------------------------------------

mod test_indexed {
    use super::*;

    fn describe(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        generic_method::<TestIndexed>(this, args, context, 0, |cx, this, args, rval| {
            let argc = args.argc();
            let result: DOMString = this.Describe();

            (result).to_jsval(cx, rval);
            true
        })
    }

    fn get_length(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        generic_getter::<TestIndexed>(this, args, context, |cx, this, rval| {
            let result: u32 = this.Length();

            (result).to_jsval(cx, rval);
            true
        })
    }

    fn proxy_indexed_getter(
        context: &mut Context,
        target: &JsObject,
        index: u32,
    ) -> JsResult<Option<JsValue>> {
        generic_proxy_getter::<TestIndexed>(context, target, |cx, this, mut rval, found| {
            let result: Option<DOMString> = this.IndexedGetter(index);

            if let Some(result) = result {
                (result).to_jsval(cx, rval.reborrow());
                *found = true;
            }
            true
        })
    }

    fn proxy_indexed_setter(
        context: &mut Context,
        target: &JsObject,
        index: u32,
        value: &JsValue,
    ) -> JsResult<()> {
        generic_proxy_setter::<TestIndexed>(context, target, value, |cx, this, value_in| {
            rooted!(&in(cx) let value = value_in.get());
            let value: DOMString = match FromJSValConvertible::from_jsval(
                cx,
                value.handle(),
                script_bindings::conversions::StringificationBehavior::Default,
            ) {
                Ok(ConversionResult::Success(value)) => value,
                Ok(ConversionResult::Failure(error)) => {
                    throw_type_error(cx, error.as_ref());
                    return false;
                },
                _ => {
                    return false;
                },
            };
            let result: () = this.IndexedSetter(index, value);

            true
        })
    }

    fn proxy_length(context: &mut Context, target: &JsObject) -> JsResult<u32> {
        generic_proxy_length::<TestIndexed>(context, target, |cx, this| this.Length())
    }

    /// `BindingTables::<D>::MEMBERS`.
    const MEMBERS: &[Member] = &[
        Member {
            name: "describe",
            length: 0,
            function: Function::Method(describe),
            attributes: Attributes::OPERATION,
            condition: None,
        },
        Member {
            name: "length",
            length: 0,
            function: Function::Accessor {
                getter: get_length,
                setter: None,
            },
            attributes: Attributes::ATTRIBUTE,
            condition: None,
        },
    ];

    /// `BindingTables::<D>::PROXY`.
    const PROXY: &js::dom::proxy::ProxyOperations = &js::dom::proxy::ProxyOperations {
        indexed_getter: Some(proxy_indexed_getter),
        indexed_setter: Some(proxy_indexed_setter),
        named_getter: None,
        named_setter: None,
        named_deleter: None,
        length: Some(proxy_length),
        supported_names: None,
        unenumerable_named_properties: false,
        override_builtins: false,
    };

    pub fn DefineDOMInterface(cx: &mut JSContext, global: HandleObject) {
        define_dom_interface(
            cx,
            global,
            ProtoOrIfaceIndex::ID(PrototypeList::ID::TestIndexed),
            CreateInterfaceObjects,
            ConstructorEnabled,
        )
    }

    pub fn ConstructorEnabled(cx: &mut JSContext, aObj: HandleObject) -> bool {
        is_exposed_in(cx, aObj, Globals::WINDOW)
    }

    fn CreateInterfaceObjects(cx: &mut JSContext, global: HandleObject) {
        create_interface(
            cx,
            global,
            InterfaceInit {
                name: "TestIndexed",
                base: PrototypeBase::Object,
                parent_prototype: None,
                parent_interface: None,
                prototype_id: PrototypeList::ID::TestIndexed,
                constructor_id: None,
                has_interface_object: true,
                length: 0,
                constructor: None,
                factory_functions: &[],
                members: MEMBERS,
                static_members: &[],
                constants: &[],
            },
        );
        create_proxy_handler(cx, PrototypeList::ID::TestIndexed, PROXY);
    }
}

// --- The glue of `TestNamed` ---------------------------------------------------------------------

mod test_named {
    use super::*;

    fn proxy_named_getter(
        context: &mut Context,
        target: &JsObject,
        name: &js::dom::proxy::JsString,
    ) -> JsResult<Option<JsValue>> {
        generic_proxy_getter::<TestNamed>(context, target, |cx, this, mut rval, found| {
            let name = DOMString::from(name.to_std_string_lossy());
            let result: Option<DOMString> = this.NamedGetter(name);

            if let Some(result) = result {
                (result).to_jsval(cx, rval.reborrow());
                *found = true;
            }
            true
        })
    }

    fn proxy_named_setter(
        context: &mut Context,
        target: &JsObject,
        name: &js::dom::proxy::JsString,
        value: &JsValue,
    ) -> JsResult<()> {
        generic_proxy_setter::<TestNamed>(context, target, value, |cx, this, value_in| {
            let name = DOMString::from(name.to_std_string_lossy());
            rooted!(&in(cx) let value = value_in.get());
            let value: DOMString = match FromJSValConvertible::from_jsval(
                cx,
                value.handle(),
                script_bindings::conversions::StringificationBehavior::Default,
            ) {
                Ok(ConversionResult::Success(value)) => value,
                Ok(ConversionResult::Failure(error)) => {
                    throw_type_error(cx, error.as_ref());
                    return false;
                },
                _ => {
                    return false;
                },
            };
            let result: () = this.NamedSetter(name, value);

            true
        })
    }

    fn proxy_named_deleter(
        context: &mut Context,
        target: &JsObject,
        name: &js::dom::proxy::JsString,
    ) -> JsResult<()> {
        generic_proxy_deleter::<TestNamed>(context, target, |cx, this| {
            let name = DOMString::from(name.to_std_string_lossy());
            let result: () = this.NamedDeleter(name);

            true
        })
    }

    fn proxy_supported_names(
        context: &mut Context,
        target: &JsObject,
    ) -> JsResult<Vec<js::dom::proxy::JsString>> {
        generic_proxy_names::<TestNamed>(context, target, |cx, this| {
            this.SupportedPropertyNames(cx.no_gc())
        })
    }

    /// `BindingTables::<D>::PROXY`.
    const PROXY: &js::dom::proxy::ProxyOperations = &js::dom::proxy::ProxyOperations {
        indexed_getter: None,
        indexed_setter: None,
        named_getter: Some(proxy_named_getter),
        named_setter: Some(proxy_named_setter),
        named_deleter: Some(proxy_named_deleter),
        length: None,
        supported_names: Some(proxy_supported_names),
        unenumerable_named_properties: false,
        override_builtins: false,
    };

    pub fn DefineDOMInterface(cx: &mut JSContext, global: HandleObject) {
        define_dom_interface(
            cx,
            global,
            ProtoOrIfaceIndex::ID(PrototypeList::ID::TestNamed),
            CreateInterfaceObjects,
            ConstructorEnabled,
        )
    }

    pub fn ConstructorEnabled(cx: &mut JSContext, aObj: HandleObject) -> bool {
        is_exposed_in(cx, aObj, Globals::WINDOW)
    }

    fn CreateInterfaceObjects(cx: &mut JSContext, global: HandleObject) {
        create_interface(
            cx,
            global,
            InterfaceInit {
                name: "TestNamed",
                base: PrototypeBase::Object,
                parent_prototype: None,
                parent_interface: None,
                prototype_id: PrototypeList::ID::TestNamed,
                constructor_id: None,
                has_interface_object: true,
                length: 0,
                constructor: None,
                factory_functions: &[],
                members: &[],
                static_members: &[],
                constants: &[],
            },
        );
        create_proxy_handler(cx, PrototypeList::ID::TestNamed, PROXY);
    }
}

// --- The page ------------------------------------------------------------------------------------

/// A new struct of the test build, in the collector and as a root, with no wrapper.
fn made<T>(value: T) -> DomRoot<T>
where
    T: DomObject + PrototypeInitializer + HasPrototype,
{
    MaybeUnreflectedDom::from_box(Box::new(value)).into_root()
}

/// Defines the two interfaces in the page's world, with two items and two names behind them, and makes the objects
/// that the tests use as properties of the global: `list`, `other` (two `TestIndexed`) and `names` (a `TestNamed`).
fn with_the_interfaces(test: impl FnOnce(&mut crate::harness::Page<'_>) + Send + 'static) {
    with_page(|page| {
        ITEMS.with(|items| *items.borrow_mut() = vec!["a".to_owned(), "b".to_owned()]);
        NAMES.with(|names| {
            *names.borrow_mut() = vec![
                ("x".to_owned(), "1".to_owned()),
                ("y".to_owned(), "2".to_owned()),
            ]
        });
        let global = page.global_handle();
        page.in_the_realm(|realm| {
            test_indexed::DefineDOMInterface(realm, global);
            test_named::DefineDOMInterface(realm, global);
        });
        let (roots, objects) = page.in_the_realm(|realm| {
            let list = made(TestIndexed::for_a_test());
            let other = made(TestIndexed::for_a_test());
            let names = made(TestNamed::for_a_test());
            let objects = vec![
                ("list", {
                    let wrapper = wrap_object(&*list, realm);
                    object_to_pointer(realm, &wrapper)
                }),
                ("other", {
                    let wrapper = wrap_object(&*other, realm);
                    object_to_pointer(realm, &wrapper)
                }),
                ("names", {
                    let wrapper = wrap_object(&*names, realm);
                    object_to_pointer(realm, &wrapper)
                }),
            ];
            ((list, other, names), objects)
        });
        for (name, object) in objects {
            page.define_object(name, object);
        }
        drop(roots);
        test(page);
    });
}

// --- The tests -----------------------------------------------------------------------------------

#[test]
fn an_index_reads_the_indexed_getter_and_the_attributes_of_the_prototype_still_read() {
    with_the_interfaces(|page| {
        page.check("return list[0] === 'a' && list[1] === 'b' && list['1'] === 'b';");
        // Out of range is `undefined`, and not an error, and goes on to the prototype chain.
        page.check("return list[2] === undefined && !(2 in list) && !Object.hasOwn(list, 2);");
        // `length` and `describe` are the interface's own, on the prototype object, and are called with the
        // proxy as `this`: the library's `unwrap_dom` finds the DOM object behind it.
        page.check(
            "return list.length === 2 && list.describe() === 'list of 2' &&
                !Object.hasOwn(list, 'length') && Object.hasOwn(TestIndexed.prototype, 'length');",
        );
        // An index is an own property, enumerable and configurable, and the keys are the indices.
        page.check(
            "const d = Object.getOwnPropertyDescriptor(list, 1);
            return d.value === 'b' && d.enumerable && d.configurable && d.writable &&
                Object.keys(list).join() === '0,1' && JSON.stringify(list) === '{\"0\":\"a\",\"1\":\"b\"}';",
        );
        // The proxy has the prototype of its interface, and is the same object each time it is asked for.
        page.check(
            "return Object.getPrototypeOf(list) === TestIndexed.prototype && list instanceof TestIndexed &&
                list !== other && list === list;",
        );
    });
}

#[test]
fn an_indexed_setter_sets_and_a_value_that_does_not_convert_is_the_exception_of_the_conversion() {
    with_the_interfaces(|page| {
        page.check(
            "list[1] = 'x'; list[3] = 7;
            return list[1] === 'x' && list[3] === '7' && list.length === 4 && list[2] === '';",
        );
        // `defineProperty` with a data descriptor calls the setter; an accessor descriptor is refused.
        page.check(
            "Object.defineProperty(list, 0, { value: 'w', writable: true, enumerable: true, configurable: true });
            return list[0] === 'w';",
        );
        assert!(page.throws(
            "TypeError",
            "Object.defineProperty(list, 0, { get() { return 1; }, configurable: true });"
        ));
        // A symbol does not convert to a string: the `TypeError` of the conversion reaches script, and the
        // object is as it was.
        assert!(page.throws("TypeError", "list[0] = Symbol('s');"));
        page.check("return list[0] !== undefined && list.length === 4;");
        // Strict mode and a trap that refuses: deleting a supported index throws, an unsupported one is fine.
        assert!(page.throws(
            "TypeError",
            "(function () { 'use strict'; delete list[0]; })();"
        ));
        page.check("return delete list[9] && Reflect.deleteProperty(list, 9);");
    });
}

#[test]
fn a_named_getter_setter_and_deleter_and_the_supported_names() {
    with_the_interfaces(|page| {
        page.check(
            "return names.x === '1' && names.y === '2' && names.z === undefined && 'x' in names;",
        );
        page.check(
            "const d = Object.getOwnPropertyDescriptor(names, 'x');
            return d.value === '1' && d.enumerable && d.configurable && d.writable &&
                Object.keys(names).join() === 'x,y' && Object.hasOwn(names, 'y');",
        );
        page.check(
            "names.z = 3; names.x = 'changed';
            return names.z === '3' && names.x === 'changed' && Object.keys(names).join() === 'x,y,z';",
        );
        page.check(
            "return delete names.y && names.y === undefined && Object.keys(names).join() === 'x,z' &&
                !('y' in names);",
        );
        // Names that the prototype chain has are not hidden by an ordinary interface's names (that is
        // `[LegacyOverrideBuiltIns]`'s), and the object's own properties are what script put there.
        page.check(
            "names.expando = 1;
            return Object.keys(names).join() === 'x,z,expando' && names.hasOwnProperty('expando') &&
                names.toString === Object.prototype.toString;",
        );
    });
}

#[test]
fn the_wrappers_of_one_interface_share_nothing_that_script_puts_on_them_and_survive_collection() {
    with_the_interfaces(|page| {
        page.check(
            "list.mark = 'm'; names.mark = 'n';
            return list.mark === 'm' && other.mark === undefined && Object.keys(list).join() === '0,1,mark' &&
                names.mark === 'n';",
        );
        // The objects are alive only through script now (the roots were dropped), across collections.
        page.in_the_realm(|realm| {
            for _ in 0..3 {
                collect();
            }
        });
        page.check(
            "return list.mark === 'm' && list[1] === 'b' && list.length === 2 && names.mark === 'n' &&
                names.x === '1' && list.describe() === 'list of 2';",
        );
        // A method of the prototype called on something else is the interface's `TypeError`, and one called on the
        // proxy of another interface too.
        assert!(page.throws("TypeError", "TestIndexed.prototype.describe.call({});"));
        assert!(page.throws("TypeError", "TestIndexed.prototype.describe.call(names);"));
        assert!(page.throws(
            "TypeError",
            "Object.getOwnPropertyDescriptor(TestIndexed.prototype, 'length').get.call(names);"
        ));
    });
}

#[test]
fn a_getter_of_the_traps_reads_through_a_receiver_that_is_another_object() {
    with_the_interfaces(|page| {
        // `Reflect.get` with a receiver: the indexed getter is called on the target, whichever the receiver.
        page.check(
            "return Reflect.get(list, 1, {}) === 'b' && Reflect.get(list, 1, other) === 'b';",
        );
        // The getter of the prototype is called with the receiver, so `length` with `other` is `other`'s.
        page.check("return Reflect.get(list, 'length', other) === 2;");
        assert!(page.throws("TypeError", "Reflect.get(list, 'length', {});"));
        // `Reflect.set` with a receiver that is not the proxy does not reach the setter of the proxy.
        page.check(
            "const receiver = {}; Reflect.set(list, 0, 'q', receiver);
            return list[0] === 'a' && receiver[0] === 'q';",
        );
    });
}

#[test]
fn the_conversions_see_a_proxy_as_a_dom_proxy_and_read_the_dom_object_behind_it() {
    use script_bindings::conversions::{
        get_dom_class, is_dom_proxy, native_from_object_static, private_from_object,
    };

    with_the_interfaces(|page| {
        // `list` and `names` are the proxies in front of the wrappers of their DOM objects, held by the global.
        let list = page.eval_object("list");
        let names = page.eval_object("names");
        let plain = page.eval_object("Object.prototype");
        // SAFETY: the proxies are properties of the global, and `Object.prototype` is held by the world.
        unsafe {
            assert!(is_dom_proxy(list));
            assert!(is_dom_proxy(names));
            assert!(!is_dom_proxy(plain));

            let class = get_dom_class(list).expect("a proxy of a DOM object");
            assert_eq!(class.interface, PrototypeList::ID::TestIndexed);
            let class = get_dom_class(names).expect("a proxy of a DOM object");
            assert_eq!(class.interface, PrototypeList::ID::TestNamed);

            // The DOM object behind the proxy, at the address that the private pointer gives.
            let behind = native_from_object_static::<TestIndexed>(list)
                .expect("the DOM object behind the proxy of `list`");
            assert_eq!(behind as usize, private_from_object(list) as usize);
            assert!(!private_from_object(list).is_null());
            assert_ne!(
                private_from_object(list) as usize,
                private_from_object(names) as usize
            );
            // Not as the other interface.
            assert!(native_from_object_static::<TestNamed>(list).is_err());
            assert!(native_from_object_static::<TestIndexed>(names).is_err());
        }
    });
}
