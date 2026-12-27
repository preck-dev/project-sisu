// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `js::dom::new_named_properties_object`: WebIDL's named properties object (decision D4 of
//! `docs/design/boa-swap/milestone-5.md`), here on the chain `globalThis` → `proto` (the stand-in for
//! `Window.prototype`) → `named` → `parent` (for `EventTarget.prototype`). The host's getter supports the names
//! that start with `n`, the index 7, and `currentGlobal`, which is the global object of the realm that it runs in.
//!
//! Boa only: there is no `js::dom` under the feature `spidermonkey`.

#![cfg(all(feature = "boa", target_pointer_width = "64"))]

use std::ptr::{self, NonNull};

use boa_engine::object::JsObject;
use boa_engine::property::Attribute;
use boa_engine::{Context, JsResult, JsString, JsValue, Source, js_string};
use js::dom::interface::value_of;
use js::dom::new_named_properties_object;
use js::jsapi::OnNewGlobalHookOption;
use js::jsval::ObjectValue;
use js::realm::AutoRealm;
use js::rooted;
use js::rust::wrappers2::JS_NewGlobalObject;
use js::rust::{JSEngine, RealmOptions, Runtime, SIMPLE_GLOBAL_CLASS};

fn getter(context: &mut Context, _: &JsObject, name: &JsString) -> JsResult<Option<JsValue>> {
    let name = name.to_std_string_escaped();
    if name == "currentGlobal" {
        return Ok(Some(context.global_object().into()));
    }
    Ok((name.starts_with('n') || name == "7")
        .then(|| JsString::from(format!("value of {name}")).into()))
}

/// Every line is a script that must give `true`, run in turn in one realm.
const CHECKS: &[&str] = &[
    // Reading a name, alone, on the global object and by `in`.
    "n1 === 'value of n1' && globalThis.n2 === 'value of n2' && 'n3' in globalThis",
    "globalThis[7] === 'value of 7'",
    "typeof other === 'undefined' && !('other' in globalThis) && named.other === undefined",
    // Not an own property of the global object; the named object's own answer.
    "!Object.prototype.hasOwnProperty.call(globalThis, 'n1') && Object.getOwnPropertyDescriptor(globalThis, 'n1') === undefined",
    "{ const d = Object.getOwnPropertyDescriptor(named, 'n1');
       d.value === 'value of n1' && d.writable === true && d.enumerable === false && d.configurable === true }",
    "Reflect.ownKeys(named).length === 1 && Reflect.ownKeys(named)[0] === Symbol.toStringTag",
    "Object.prototype.toString.call(named) === '[object WindowProperties]'",
    "{ const d = Object.getOwnPropertyDescriptor(named, Symbol.toStringTag);
       !d.writable && !d.enumerable && d.configurable }",
    // The prototype chain, and what it has, comes first: from below and from above the object.
    "Object.getPrototypeOf(named) === parent && named instanceof Object",
    "globalThis.nParent = undefined; delete globalThis.nParent; parent.nParent = 'parent';
     nParent === 'parent' && named.nParent === 'parent' && Object.getOwnPropertyDescriptor(named, 'nParent') === undefined",
    "Object.prototype.nObject = 'object'; const o = nObject === 'object' && named.nObject === 'object';
     delete Object.prototype.nObject; o && nObject === 'value of nObject'",
    // What is before the object hides a name from the global object only, not from a lookup that starts there.
    "proto.nProto = 'proto'; nProto === 'proto' && proto.nProto === 'proto' && named.nProto === 'value of nProto'
     && 'nProto' in named && Object.getOwnPropertyDescriptor(named, 'nProto').value === 'value of nProto'",
    "var nVar = 'var'; nVar === 'var' && proto.nVar === 'value of nVar' && named.nVar === 'value of nVar'",
    // A getter after the object runs with the receiver that was asked.
    "this.thisOfGetter === globalThis && named.thisOfGetter === named",
    // Nothing is defined or deleted on it, and its prototype stays.
    "!Reflect.defineProperty(named, 'x', { value: 1 }) && !Reflect.defineProperty(named, 'n1', { value: 1 })",
    "!Reflect.deleteProperty(named, 'n1') && !Reflect.deleteProperty(named, 'x') && n1 === 'value of n1'",
    "!Reflect.preventExtensions(named) && Reflect.isExtensible(named)",
    "Reflect.setPrototypeOf(named, parent) && !Reflect.setPrototypeOf(named, {}) && !Reflect.setPrototypeOf(named, null)",
    // It is on the chain that a look for a circle follows, from its parent and from what stands before it.
    "!Reflect.setPrototypeOf(parent, named) && !Reflect.setPrototypeOf(parent, proto) && !Reflect.setPrototypeOf(parent, Object.create(named))",
    "Object.getPrototypeOf(parent) === Object.prototype && typeof other === 'undefined'",
    "!Reflect.set(named, 'n1', 1) && !Reflect.set(named, 'x', 1)",
    "!Reflect.set(named, Symbol.toStringTag, 'x') && !Reflect.set(named, Symbol.toStringTag, 'x', {})",
    // A setter after the object runs, with the receiver.
    "thisOfSetter = 1; parent.seen === globalThis && !Object.prototype.hasOwnProperty.call(globalThis, 'thisOfSetter')",
    // An assignment makes a property of the receiver.
    "n4 = 'set'; globalThis.n5 = 'set'; n4 === 'set' && Object.prototype.hasOwnProperty.call(globalThis, 'n5')",
    "delete globalThis.n4; n4 === 'value of n4'",
    // A symbol is no name.
    "named[Symbol('n')] === undefined && !(Symbol.iterator in named)",
];

#[test]
fn the_named_properties_object() {
    let engine = JSEngine::init().expect("the engine starts once in a process");
    let mut runtime = Runtime::new(engine.handle());
    let cx = runtime.cx();
    let options = RealmOptions::default();
    // SAFETY: the global is rooted before anything else can allocate.
    rooted!(&in(cx) let global = unsafe {
        JS_NewGlobalObject(
            cx,
            &SIMPLE_GLOBAL_CLASS,
            ptr::null_mut(),
            OnNewGlobalHookOption::FireOnNewGlobalHook,
            &*options,
        )
    });
    let target = NonNull::new(global.get()).expect("a global");
    let mut realm = AutoRealm::new(cx, target);
    let cx = &mut *realm;

    let context = js::interop::context(cx);
    let parent = context
        .eval(Source::from_bytes(
            "var parent = { get thisOfGetter() { return this; }, set thisOfSetter(_) { parent.seen = this; } }; parent",
        ))
        .expect("the parent")
        .as_object()
        .expect("an object");
    let pointer = js::interop::object_to_pointer_in(context, &parent);
    rooted!(&in(cx) let proto = pointer);
    let named = new_named_properties_object(cx, proto.handle(), "WindowProperties", getter);
    rooted!(&in(cx) let named = ObjectValue(named));
    let named = value_of(named.handle());

    let context = js::interop::context(cx);
    context
        .register_global_property(js_string!("named"), named.clone(), Attribute::all())
        .expect("a global takes a property");
    context
        .eval(Source::from_bytes(
            "var proto = {}; Object.setPrototypeOf(proto, named); Object.setPrototypeOf(globalThis, proto);",
        ))
        .expect("the chain");
    for check in CHECKS {
        let block = format!("{{ {check}\n}}");
        let value = context
            .eval(Source::from_bytes(block.as_str()))
            .unwrap_or_else(|error| panic!("script failed: {error}\n{check}"));
        assert_eq!(value.as_boolean(), Some(true), "{check}");
    }

    // The host's getter runs in the window's realm, also when another realm asks.
    let first = context.global_object();
    drop(realm);
    let cx = runtime.cx();
    // SAFETY: the global is rooted before anything else can allocate.
    rooted!(&in(cx) let other = unsafe {
        JS_NewGlobalObject(
            cx,
            &SIMPLE_GLOBAL_CLASS,
            ptr::null_mut(),
            OnNewGlobalHookOption::FireOnNewGlobalHook,
            &*options,
        )
    });
    let target = NonNull::new(other.get()).expect("a global");
    let mut realm = AutoRealm::new(cx, target);
    let context = js::interop::context(&mut realm);
    for (name, value) in [("named", named), ("first", first.into())] {
        context
            .register_global_property(JsString::from(name), value, Attribute::all())
            .expect("a global takes a property");
    }
    let value = context
        .eval(Source::from_bytes(
            "named.currentGlobal === first && Object.getOwnPropertyDescriptor(named, 'currentGlobal').value === first \
             && first !== globalThis && 'currentGlobal' in named && named.n1 === 'value of n1'",
        ))
        .expect("the script runs");
    assert_eq!(value.as_boolean(), Some(true), "asked from another realm");
}
