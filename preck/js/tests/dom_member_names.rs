// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Every realm has its own function objects for the members of an interface, but their names are one string for
//! all realms of a thread (issue 2459: a page has many realms, and an interface table has thousands of names).
//!
//! Boa only: there is no `js::dom` under the feature `spidermonkey`.

#![cfg(all(feature = "boa", target_pointer_width = "64"))]

use std::ptr;

use boa_engine::object::JsObject;
use boa_engine::property::PropertyKey;
use boa_engine::{Context, JsResult, JsString, JsValue, js_string};
use js::dom::interface::{Attributes, Function, Member, define_members};
use js::jsapi::OnNewGlobalHookOption;
use js::realm::AutoRealm;
use js::rooted;
use js::rust::wrappers2::JS_NewGlobalObject;
use js::rust::{JSEngine, RealmOptions, Runtime, SIMPLE_GLOBAL_CLASS};

fn nothing(_: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    Ok(JsValue::undefined())
}

const MEMBERS: &[Member] = &[
    Member {
        name: "aMethodOfTheTest",
        length: 0,
        function: Function::Method(nothing),
        attributes: Attributes::DATA,
        condition: None,
    },
    Member {
        name: "anAttributeOfTheTest",
        length: 0,
        function: Function::Accessor {
            getter: nothing,
            setter: Some(nothing),
        },
        attributes: Attributes::DATA,
        condition: None,
    },
];

/// The key of each member, and the `name` of each of its functions.
fn names(object: &JsObject, context: &mut Context) -> Vec<JsString> {
    let mut names = Vec::new();
    for key in object
        .own_property_keys(context)
        .expect("an ordinary object")
    {
        let PropertyKey::String(name) = &key else {
            panic!("a member has a string for its key");
        };
        names.push(name.clone());
        let property = object
            .borrow()
            .properties()
            .get(&key)
            .expect("an own property");
        for function in [property.value(), property.get(), property.set()]
            .into_iter()
            .flatten()
        {
            let name = function
                .as_object()
                .expect("a function")
                .get(js_string!("name"), context)
                .expect("a function has a name");
            names.push(name.as_string().expect("a string").clone());
        }
    }
    names
}

fn place(name: &JsString) -> *const u8 {
    name.as_str()
        .as_latin1()
        .expect("the names are ASCII")
        .as_ptr()
}

#[test]
fn two_realms_share_the_names_of_members() {
    let engine = JSEngine::init().expect("the engine starts once in a process");
    let mut runtime = Runtime::new(engine.handle());
    let cx = runtime.cx();
    let options = RealmOptions::default();
    let realms: Vec<_> = (0..2)
        .map(|_| {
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
            let object = JsObject::with_null_proto();
            let global_object = js::interop::context(&mut realm).global_object();
            define_members(&mut realm, &object, &global_object, MEMBERS);
            names(&object, js::interop::context(&mut realm))
        })
        .collect();

    let [first, second] = &realms[..] else {
        unreachable!("two realms were made");
    };
    // Two keys, the method's name, and `get` and `set` of the attribute.
    assert_eq!(first.len(), 5);
    assert_eq!(first, second);
    for (a, b) in first.iter().zip(second) {
        assert_eq!(place(a), place(b), "{a:?}");
    }
}
