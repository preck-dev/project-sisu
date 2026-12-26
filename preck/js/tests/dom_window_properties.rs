// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The own properties that a `WindowProxy` reports (issue #1582): the child frames by their index, and the
//! properties of the window that are not configurable.
//!
//! Boa only: there is no `js::dom` under the feature `spidermonkey`.

#![cfg(all(feature = "boa", target_pointer_width = "64"))]

use std::cell::RefCell;
use std::ptr::NonNull;

use boa_engine::object::{FunctionObjectBuilder, JsObject};
use boa_engine::prelude::{Finalize, Trace};
use boa_engine::property::PropertyDescriptor;
use boa_engine::{Context, JsResult, JsValue, NativeFunction, Source, js_string};
use js::context::JSContext;
use js::dom::{
    MaybeUnreflectedDom, Reflector, set_window_child_hook, set_window_proxy_target, testing,
};
use js::realm::AutoRealm;
use js::rooted;
use js::rust::{JSEngine, Runtime};

/// The global object of the model: a reflector and nothing else.
#[repr(C)]
#[derive(Trace, Finalize)]
struct Thing {
    reflector: Reflector,
}

// SAFETY: `#[repr(C)]`, aligned to 8, starts with a `Reflector`, and is put in the collector by
// `MaybeUnreflectedDom` at once.
unsafe impl js::dom::DomStruct for Thing {}

// SAFETY: as above.
unsafe impl js::dom::DomObject for Thing {
    type ReflectorType = ();

    fn reflector(&self) -> &Reflector {
        &self.reflector
    }

    fn derives(proto_id: u16) -> bool {
        proto_id == 1
    }
}

impl js::dom::PrototypeInitializer for Thing {
    fn set_proto_id(&mut self, id: u16) {
        js::dom::PrototypeInitializer::set_proto_id(&mut self.reflector, id);
    }
}

impl js::dom::HasPrototype for Thing {
    const PROTOTYPE_ID: u16 = 1;
}

thread_local! {
    /// The window that has a child, and the object of the child's `WindowProxy`.
    static CHILD: RefCell<Option<(JsObject, JsObject)>> = const { RefCell::new(None) };
}

/// One child, at index 0, of the window in `CHILD`.
fn child_hook(
    context: &mut Context,
    global: &JsObject,
    index: u32,
) -> JsResult<Option<*mut js::jsapi::JSObject>> {
    let child = CHILD.with_borrow(|child| {
        child
            .as_ref()
            .filter(|(parent, _)| index == 0 && JsObject::equals(parent, global))
            .map(|(_, child)| child.clone())
    });
    js::dom::interface::native_call(context, |cx| {
        child.map(|child| js::interop::object_to_pointer(cx, &child))
    })
}

/// The global object of a new window's realm.
fn new_window(cx: &mut JSContext) -> JsObject {
    let value = Box::new(Thing {
        reflector: Reflector::new(),
    });
    MaybeUnreflectedDom::from_box(value)
        .reflect_as_window_global(cx, 1)
        .1
}

/// Runs `code` in the realm of `global`.
fn eval(cx: &mut JSContext, global: &JsObject, code: &str) -> JsValue {
    let pointer = js::interop::object_to_pointer(cx, global);
    let mut realm = AutoRealm::new(cx, NonNull::new(pointer).expect("a global"));
    js::interop::context(&mut realm)
        .eval(Source::from_bytes(code))
        .unwrap_or_else(|error| panic!("{code}: {error}"))
}

fn holds(cx: &mut JSContext, global: &JsObject, code: &str) -> bool {
    eval(cx, global, code).as_boolean() == Some(true)
}

/// Gives `global` the property `name` as a `[LegacyUnforgeable]` attribute is: a getter, not configurable.
fn unforgeable(cx: &mut JSContext, global: &JsObject, name: &str) {
    let context = js::interop::context(cx);
    let getter = FunctionObjectBuilder::new(
        context.realm(),
        NativeFunction::from_copy_closure(|_, _, _| Ok(JsValue::from(7))),
    )
    .build();
    global.insert_property(
        js_string!(name),
        PropertyDescriptor::builder()
            .get(getter)
            .enumerable(true)
            .configurable(false)
            .build(),
    );
}

fn check(cx: &mut JSContext, global: &JsObject, codes: &[&str]) {
    for code in codes {
        assert!(holds(cx, global, code), "{code}");
    }
}

#[test]
fn an_index_is_a_child_frame_and_an_unforgeable_is_not_configurable() {
    let report = testing::on_a_thread_of_its_own(|| {
        let engine = JSEngine::init().expect("the engine starts once in a process");
        let mut runtime = Runtime::new(engine.handle());
        let cx = runtime.cx();
        a_navigation_while_a_window_proxy_forwards(cx);
        set_window_child_hook(child_hook);
        let window = new_window(cx);
        let other = new_window(cx);
        let child = eval(cx, &other, "this").as_object().expect("a proxy");

        check(
            cx,
            &window,
            &[
                "this[0] === undefined && !(0 in this)",
                "Reflect.ownKeys(this).every(key => key !== '0')",
            ],
        );

        CHILD.set(Some((window.clone(), child.clone())));
        window.insert_property(
            js_string!("expected"),
            PropertyDescriptor::builder()
                .value(child)
                .writable(true)
                .enumerable(false)
                .configurable(true)
                .build(),
        );
        unforgeable(cx, &window, "fixed");

        check(
            cx,
            &window,
            &[
                "this[0] === expected && this['0'] === expected && 0 in this && this[1] === undefined",
                "Reflect.ownKeys(this)[0] === '0' && Object.keys(this)[0] === '0'",
                "(d => d.value === expected && !d.writable && d.enumerable && d.configurable)\
                 (Object.getOwnPropertyDescriptor(this, 0))",
                "Object.getOwnPropertyDescriptor(this, 1) === undefined",
                "!Reflect.set(this, 0, 1) && !Reflect.set(this, 5, 1) && this[0] === expected",
                "!Reflect.defineProperty(this, 0, { value: 1 }) && !Reflect.defineProperty(this, 5, { value: 1 })",
                "!Reflect.deleteProperty(this, 0) && Reflect.deleteProperty(this, 5)",
                "Object.getOwnPropertyDescriptor(this, 'fixed').configurable === false",
                // Again, with the copy on the target, and by the operations whose invariants look at it.
                "Object.getOwnPropertyDescriptor(this, 'fixed').configurable === false",
                "this.fixed === 7 && 'fixed' in this && Reflect.ownKeys(this).includes('fixed')",
                "!Reflect.set(this, 'fixed', 1) && !Reflect.deleteProperty(this, 'fixed')",
                // What has a value stays configurable, as the proxy reported it before.
                "Object.getOwnPropertyDescriptor(this, 'expected').configurable === true",
            ],
        );

        // The browsing context navigates: what was copied from the window that is left does not bind the next one.
        let next = new_window(cx);
        let proxy = eval(cx, &window, "this").as_object().expect("a proxy");
        let proxy = js::interop::object_to_pointer(cx, &proxy);
        let target = js::interop::object_to_pointer(cx, &next);
        rooted!(&in(cx) let proxy = proxy);
        rooted!(&in(cx) let target = target);
        set_window_proxy_target(proxy.handle(), target.handle());
        // Script of `next` reaches itself by the proxy that the browsing context has kept.
        let kept = eval(cx, &window, "this");
        next.insert_property(
            js_string!("kept"),
            PropertyDescriptor::builder()
                .value(kept)
                .writable(true)
                .enumerable(false)
                .configurable(true)
                .build(),
        );
        check(
            cx,
            &next,
            &[
                "Object.getOwnPropertyDescriptor(kept, 'fixed') === undefined",
                "!('fixed' in kept) && kept.fixed === undefined && !Reflect.ownKeys(kept).includes('fixed')",
                "kept[0] === undefined",
            ],
        );
        CHILD.set(None);
    });
    assert_eq!(report.live_objects, Some(0), "{:?}", report.live_types);
}

/// What script runs while a window proxy forwards can move the proxy to another window and use it again. No borrow
/// of the object is held there, so nothing panics, and the next operation is checked anew. (Part of the test
/// above: the engine starts once in a process.)
fn a_navigation_while_a_window_proxy_forwards(cx: &mut JSContext) {
    for operation in [
        "me.go",
        "me.go = 1",
        "Reflect.get(me, 'go')",
        "try { Reflect.defineProperty(me, 'made', { get value() { me.go; return 1; } }); \
             refused = false; } catch (e) {}",
    ] {
        let window = new_window(cx);
        let next = new_window(cx);
        let proxy = eval(cx, &window, "this").as_object().expect("a proxy");
        let proxy = js::interop::object_to_pointer(cx, &proxy);
        let target = js::interop::object_to_pointer(cx, &next);
        // The addresses only: the window holds its `this`, and `next` is held until the loop's end.
        let (proxy, target) = (proxy as usize, target as usize);
        let context = js::interop::context(cx);
        let navigate = FunctionObjectBuilder::new(
            context.realm(),
            NativeFunction::from_copy_closure(move |_, _, context| {
                js::dom::interface::native_call(context, |cx| {
                    rooted!(&in(cx) let proxy = proxy as *mut js::jsapi::JSObject);
                    rooted!(&in(cx) let target = target as *mut js::jsapi::JSObject);
                    set_window_proxy_target(proxy.handle(), target.handle());
                })?;
                Ok(JsValue::undefined())
            }),
        )
        .build();
        window.insert_property(
            js_string!("navigate"),
            PropertyDescriptor::builder()
                .value(navigate)
                .writable(true)
                .enumerable(false)
                .configurable(true)
                .build(),
        );
        check(
            cx,
            &window,
            &[&format!(
                "const me = this; let refused = false;
                 const again = () => {{ navigate(); try {{ me.navigate; }} catch (e) {{ refused = true; }} }};
                 Object.defineProperty(this, 'go', {{ get: again, set: again, configurable: true }});
                 {operation}; refused"
            )],
        );
    }
}
