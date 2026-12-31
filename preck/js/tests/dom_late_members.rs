// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The function objects of the members of an interface's prototype object are made when script first asks the
//! object for a property (issue 2485), and script cannot tell: the order of the keys, which members there are and
//! what `%Array.prototype%` gave them are as if all had been made with the interface.
//!
//! Boa only: there is no `js::dom` under the feature `spidermonkey`.

#![cfg(all(feature = "boa", target_pointer_width = "64"))]

use std::ptr;

use boa_engine::object::JsObject;
use boa_engine::property::{Attribute, PropertyKey};
use boa_engine::{Context, JsResult, JsValue, Source, js_string};
use js::context::JSContext;
use js::dom::install_world;
use js::dom::interface::{
    Attributes, Condition, Constant, ConstantGroup, ConstantValue, Function, ITERATOR_NAME,
    InterfaceSpec, Member, PrototypeBase, create_interface,
};
use js::jsapi::OnNewGlobalHookOption;
use js::realm::AutoRealm;
use js::rooted;
use js::rust::wrappers2::JS_NewGlobalObject;
use js::rust::{HandleObject, JSEngine, RealmOptions, Runtime, SIMPLE_GLOBAL_CLASS};

fn nothing(_: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    Ok(JsValue::undefined())
}

fn no(_: &mut JSContext, _: HandleObject, _: HandleObject) -> bool {
    false
}

const fn member(name: &'static str, function: Function, condition: Option<Condition>) -> Member {
    Member {
        name,
        length: 0,
        function,
        attributes: Attributes::DATA,
        condition,
    }
}

const MEMBERS: &[Member] = &[
    member("zeta", Function::Method(nothing), None),
    member("hidden", Function::Method(nothing), Some(no)),
    member("hiddenToo", Function::Alias("hidden"), None),
    member("forEach", Function::ArrayMethod("forEach"), None),
    member("entries", Function::Method(nothing), None),
    member(ITERATOR_NAME, Function::Alias("entries"), None),
    member(
        "alpha",
        Function::Accessor {
            getter: nothing,
            setter: None,
        },
        None,
    ),
];

const CONSTANTS: &[ConstantGroup] = &[ConstantGroup {
    condition: None,
    constants: &[Constant {
        name: "FIRST",
        value: ConstantValue::Int(1),
    }],
}];

/// Runs `test` with Boa's context in a new world, which has the interfaces `Parent` and `Child`, each with
/// [`MEMBERS`], and the globals `parent` and `child`: their prototype objects.
fn with_interfaces(test: impl FnOnce(&mut Context, &JsObject, &JsObject)) {
    let engine = JSEngine::init().expect("the engine starts once in a process");
    let mut runtime = Runtime::new(engine.handle());
    let cx = runtime.cx();
    let options = RealmOptions::default();
    // SAFETY: the class and the options outlive the call.
    let global = unsafe {
        JS_NewGlobalObject(
            cx,
            &SIMPLE_GLOBAL_CLASS,
            ptr::null_mut(),
            OnNewGlobalHookOption::FireOnNewGlobalHook,
            &*options,
        )
    };
    rooted!(&in(cx) let global = global);
    let mut realm = AutoRealm::new_from_handle(cx, global.handle());
    install_world(js::interop::context(&mut realm), 0);
    let global_object = js::interop::context(&mut realm).global_object();
    let mut spec = InterfaceSpec {
        name: "Parent",
        prototype_id: 1,
        constructor_id: None,
        parent_prototype: None,
        base: PrototypeBase::Object,
        parent_interface: None,
        members: MEMBERS,
        static_members: &[],
        constants: CONSTANTS,
        has_interface_object: true,
        length: 0,
        constructor: None,
        factory_functions: &[],
    };
    let parent = create_interface(&mut realm, &global_object, &spec).prototype;
    spec.name = "Child";
    spec.prototype_id = 2;
    spec.parent_prototype = Some(&parent);
    let child = create_interface(&mut realm, &global_object, &spec).prototype;

    let context = js::interop::context(&mut realm);
    for (name, object) in [("parent", &parent), ("child", &child)] {
        context
            .register_global_property(js_string!(name), object.clone(), Attribute::all())
            .expect("a new global");
    }
    test(context, &parent, &child);
}

/// Whether the function of the first member has been made, read without asking the object.
fn made(object: &JsObject) -> bool {
    object
        .borrow()
        .properties()
        .contains_key(&PropertyKey::from(js_string!("zeta")))
}

#[track_caller]
fn check(context: &mut Context, script: &str) {
    let value = context
        .eval(Source::from_bytes(script))
        .expect("the script runs");
    assert_eq!(value, JsValue::from(true), "{script}");
}

#[test]
fn members_are_made_when_the_prototype_object_is_asked() {
    with_interfaces(|context, parent, child| {
        assert!(!made(parent) && !made(child));
        // What is not about properties of the object makes nothing.
        check(
            context,
            "Object.getPrototypeOf(child) === parent && typeof Child === 'function'",
        );
        assert!(!made(parent) && !made(child));
        // Before the members of any interface are made, a change of `%Array.prototype%`.
        check(
            context,
            "globalThis.forEachThen = Array.prototype.forEach; Array.prototype.forEach = 1; true",
        );

        check(context, "typeof child.zeta === 'function'");
        assert!(made(child));
        assert!(!made(parent), "found before the parent was asked");

        // Members in the order of the table, then the constants and `constructor`; the symbol of the alias
        // before `Symbol.toStringTag`. The member whose condition said no and its alias are not there.
        for object in ["parent", "child"] {
            check(
                context,
                &format!(
                    "Reflect.ownKeys({object}).map(String).join() === \
                     'zeta,forEach,entries,alpha,FIRST,constructor,\
                     Symbol(Symbol.iterator),Symbol(Symbol.toStringTag)'"
                ),
            );
        }
        assert!(made(parent));
        check(
            context,
            "child.forEach === forEachThen && parent[Symbol.iterator] === parent.entries && \
             child.entries !== parent.entries && child.zeta.name === 'zeta' && child.zeta.length === 0 && \
             Object.getOwnPropertyDescriptor(child, 'alpha').get.name === 'get alpha' && \
             Object.getOwnPropertyDescriptor(child, 'alpha').set === undefined && \
             'set' in Object.getOwnPropertyDescriptor(child, 'alpha') && \
             child.constructor === Child && child.FIRST === 1",
        );
    });
}
