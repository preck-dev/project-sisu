// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `js::dom::check_window_access`: which objects the check of a DOM member's `this` refuses (issue #1083,
//! decision D3 of `docs/design/boa-swap/milestone-5.md`). Two realms of windows, and no host's check, so that a
//! window is reached from its own realm only.
//!
//! Boa only: there is no `js::dom` under the feature `spidermonkey`.

#![cfg(all(feature = "boa", target_pointer_width = "64"))]

use std::ptr::NonNull;

use boa_engine::object::{JsObject, ObjectInitializer};
use boa_engine::prelude::{Finalize, Trace};
use boa_engine::property::Attribute;
use boa_engine::{Context, JsNativeError, JsResult, Source, js_string};
use js::context::JSContext;
use js::dom::proxy::{self, ProxyOperations};
use js::dom::{
    Dom, DomObject, DomRoot, DomStruct, HasPrototype, MaybeUnreflectedDom, PrototypeInitializer,
    Reflector, check_window_access, create_window_checked_handler, new_window_proxy_object,
    set_window_access_check, set_world_prototype, testing, world_proxy_handler, wrap_object,
};
use js::jsval::ObjectValue;
use js::realm::AutoRealm;
use js::rooted;
use js::rust::wrappers2::{JS_ClearPendingException, JS_IsExceptionPending};
use js::rust::{JSEngine, Runtime};
use js::structured_clone::{self, CloneError, NoHost};

const WINDOW_ID: u16 = 1;
const LOCATION_ID: u16 = 2;
const LIST_ID: u16 = 3;

/// Every object of the model: a reflector and nothing else.
#[repr(C)]
#[derive(Trace, Finalize)]
struct Thing {
    reflector: Reflector,
}

// SAFETY: `#[repr(C)]`, aligned to 8, starts with a `Reflector`, and is put in the collector by the functions of
// `MaybeUnreflectedDom` and `Dom::new` at once.
unsafe impl DomStruct for Thing {}

// SAFETY: as above.
unsafe impl DomObject for Thing {
    type ReflectorType = ();

    fn reflector(&self) -> &Reflector {
        &self.reflector
    }

    fn derives(proto_id: u16) -> bool {
        matches!(proto_id, WINDOW_ID | LOCATION_ID | LIST_ID)
    }
}

impl PrototypeInitializer for Thing {
    fn set_proto_id(&mut self, id: u16) {
        PrototypeInitializer::set_proto_id(&mut self.reflector, id);
    }
}

impl HasPrototype for Thing {
    const PROTOTYPE_ID: u16 = WINDOW_ID;
}

/// The properties of an interface that no test asks for: the check asks for none.
const NEVER_ASKED: ProxyOperations = ProxyOperations {
    indexed_getter: Some(|_, _, _| panic!("the check asked for a property")),
    indexed_setter: None,
    named_getter: Some(|_, _, _| panic!("the check asked for a property")),
    named_setter: None,
    named_deleter: None,
    length: None,
    supported_names: None,
    unenumerable_named_properties: false,
    override_builtins: false,
};

fn thing(id: u16) -> DomRoot<Thing> {
    let mut value = Thing {
        reflector: Reflector::new(),
    };
    value.set_proto_id(id);
    Dom::new(value).into()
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

fn in_realm<R>(cx: &mut JSContext, global: &JsObject, f: impl FnOnce(&mut JSContext) -> R) -> R {
    let pointer = js::interop::object_to_pointer(cx, global);
    let mut realm = AutoRealm::new(cx, NonNull::new(pointer).expect("a global"));
    f(&mut realm)
}

fn eval(cx: &mut JSContext, code: &str) -> JsObject {
    js::interop::context(cx)
        .eval(Source::from_bytes(code))
        .expect("the script runs")
        .as_object()
        .expect("an object")
}

/// What the check answers in the current realm. A refusal leaves an exception pending, an answer of yes none.
fn may_reach(cx: &mut JSContext, object: &JsObject) -> bool {
    let allowed = check_window_access(cx, object);
    // SAFETY: a live context.
    unsafe {
        assert_eq!(JS_IsExceptionPending(cx), !allowed);
        JS_ClearPendingException(cx);
    }
    allowed
}

fn yes_to_a_window_that_is_there(_: &mut Context, window: Option<&JsObject>) -> JsResult<()> {
    match window {
        Some(_) => Ok(()),
        None => Err(JsNativeError::typ().into()),
    }
}

#[test]
fn another_realm_is_refused_a_window_and_a_location_and_nothing_else() {
    let report = testing::on_a_thread_of_its_own(|| {
        let engine = JSEngine::init().expect("the engine starts once in a process");
        let mut runtime = Runtime::new(engine.handle());
        let cx = runtime.cx();
        a_place_that_has_seen_other_objects_asks_the_window(cx);
        let asked = new_window(cx);
        let asking = new_window(cx);

        // Objects of the asked window's realm: those that only it may use, and those that any realm may.
        let (guarded, open) = in_realm(cx, &asked, |cx| {
            let context = js::interop::context(cx);
            let location_prototype = ObjectInitializer::new(context).build();
            set_world_prototype(context, LOCATION_ID, &location_prototype);
            let list_prototype = ObjectInitializer::new(context).build();
            set_world_prototype(context, LIST_ID, &list_prototype);
            create_window_checked_handler(context, LOCATION_ID, &[]);
            proxy::create_proxy_handler(context, LIST_ID, &NEVER_ASKED);
            let location = wrap_object(&*thing(LOCATION_ID), context);
            let list = wrap_object(&*thing(LIST_ID), context);
            let handler = world_proxy_handler(context, LOCATION_ID).expect("a handler");

            rooted!(&in(cx) let global = js::interop::object_to_pointer(cx, &asked));
            let pointer = new_window_proxy_object(global.handle());
            // SAFETY: nothing has allocated since the object was made.
            let other_proxy = unsafe {
                js::interop::pointer_to_object(NonNull::new(pointer).expect("a window proxy"))
            };
            let guarded = [
                ("the global object", asked.clone()),
                ("the window's `this`", eval(cx, "this")),
                ("a window proxy that is no realm's `this`", other_proxy),
                ("a `Location`", location),
            ];
            let open = [
                ("an ordinary object", eval(cx, "({})")),
                (
                    "a proxy that script made",
                    eval(
                        cx,
                        "new Proxy({}, { get() { throw 1; }, getOwnPropertyDescriptor() { throw 1; } })",
                    ),
                ),
                ("the proxy of another interface", list),
                ("the handler of a `Location`", handler),
            ];
            (guarded, open)
        });

        in_realm(cx, &asked, |cx| {
            for (name, object) in guarded.iter().chain(&open) {
                assert!(may_reach(cx, object), "refused to its own realm: {name}");
            }
        });
        in_realm(cx, &asking, |cx| {
            for (name, object) in &guarded {
                assert!(!may_reach(cx, object), "not refused: {name}");
            }
            for (name, object) in &open {
                assert!(may_reach(cx, object), "refused: {name}");
            }
        });
        // A window proxy's object that points at what is no window of this thread is reached from no realm, not
        // even from the realm that it points at.
        set_window_access_check(yes_to_a_window_that_is_there);
        in_realm(cx, &asked, |cx| {
            let plain = eval(cx, "({})");
            rooted!(&in(cx) let target = js::interop::object_to_pointer(cx, &plain));
            let pointer = new_window_proxy_object(target.handle());
            // SAFETY: nothing has allocated since the object was made.
            let remote = unsafe {
                js::interop::pointer_to_object(NonNull::new(pointer).expect("a window proxy"))
            };
            assert!(
                !may_reach(cx, &remote),
                "not refused: a window of another thread"
            );
        });
        // Structured cloning refuses every object that stands in front of a window.
        in_realm(cx, &asked, |cx| {
            for (name, object) in &guarded[1..] {
                let pointer = js::interop::object_to_pointer(cx, object);
                rooted!(&in(cx) let value = ObjectValue(pointer));
                let written = structured_clone::write(cx, value.handle(), &mut NoHost);
                assert!(
                    matches!(written, Err(CloneError::DataClone(_))),
                    "cloned: {name}"
                );
            }
        });
        drop((guarded, open, asked, asking));
        drop(runtime);
    });
    assert_eq!(
        report.live_wrappers,
        Some(0),
        "the test leaves a wrapper alive"
    );
}

/// The engine keeps what a place in a script finds by the shape of the object. Neither an ordinary object nor the
/// page's own window that a place has seen answers there for a window or a `Location` that the page may not reach
/// (issue #2139). (Part of the test above: the engine starts once in a process.)
fn a_place_that_has_seen_other_objects_asks_the_window(cx: &mut JSContext) {
    let asked = new_window(cx);
    let asking = new_window(cx);
    let (window, location) = in_realm(cx, &asked, |cx| {
        let context = js::interop::context(cx);
        let prototype = ObjectInitializer::new(context).build();
        set_world_prototype(context, LOCATION_ID, &prototype);
        create_window_checked_handler(context, LOCATION_ID, &[]);
        let location = wrap_object(&*thing(LOCATION_ID), context);
        eval(cx, "globalThis.x = 'theirs'; ({})");
        (eval(cx, "this"), location)
    });
    in_realm(cx, &asking, |cx| {
        let context = js::interop::context(cx);
        for (name, object) in [("other", window), ("place", location)] {
            context
                .register_global_property(js_string!(name), object, Attribute::all())
                .expect("the name is free");
        }
        let seen = eval(
            cx,
            "Object.defineProperty(Object.prototype, 'y', { get() { return 1; }, set(v) {}, configurable: true });
             const uses = [
                 'o.x', 'o.y', 'o.toString', 'o.toString()', 'o.x = 1', 'o.y = 1', '\"x\" in o', 'delete o.x',
             ];
             const before = {
                 empty: () => ({}),
                 ordinary: () => ({ x: 1 }),
                 none: () => Object.create(null),
                 both: () => ({ __proto__: null, x: 1 }),
                 own: () => { globalThis.x = 'ours'; return globalThis; },
             };
             const refused = (use, o) => { try { use(o); return false; } catch (e) { return true; } };
             const wrong = [];
             let count = 0;
             for (const use of uses)
                 for (const [kind, make] of Object.entries(before))
                     for (const [name, o] of [['window', other], ['Location', place]]) {
                         // A place of its own for each.
                         const f = new Function('o', `return ${use};`);
                         for (let i = 0; i < 3; i++) refused(f, make());
                         for (let i = 0; i < 2; i++) {
                             count++;
                             if (!refused(f, o)) wrong.push(`${use} of the ${name} after ${kind}`);
                         }
                         // And the page's own objects are answered afterwards.
                         if (kind === 'own' && use === 'o.x' && f(make()) !== 'ours') wrong.push('the own window');
                     }
             ({ wrong: count + wrong.join() })",
        );
        let context = js::interop::context(cx);
        let wrong = seen
            .get(js_string!("wrong"), context)
            .expect("an ordinary property");
        assert_eq!(wrong.display().to_string(), "\"160\"");
    });

    // The same object can be reached at first and not later: a window's proxy stays when the window goes to another
    // origin. A place that was answered before is refused then.
    set_window_access_check(yes_to_a_window_that_is_there);
    in_realm(cx, &asking, |cx| {
        let answered = eval(
            cx,
            "globalThis.places = [];
             for (const use of ['o.x', 'o.x = \"new\"', 'Object.create(o).x', '\"x\" in o'])
                 for (const [name, o] of [['window', other], ['Location', place]])
                     places.push({ what: `${use} of the ${name}`, o, f: new Function('o', `return ${use};`) });
             const first = other.x;
             for (const { f, o } of places) for (let i = 0; i < 3; i++) f(o);
             ({ all: [first, other.x, places.length].join() })",
        );
        let context = js::interop::context(cx);
        let all = answered
            .get(js_string!("all"), context)
            .expect("an ordinary property");
        assert_eq!(all.display().to_string(), "\"theirs,new,8\"");
    });
    set_window_access_check(no_to_every_window);
    in_realm(cx, &asking, |cx| {
        let seen = eval(
            cx,
            "const kept = places.filter(({ f, o }) => { try { f(o); return true; } catch (e) { return false; } });
             ({ kept: kept.map(place => place.what).join() })",
        );
        let context = js::interop::context(cx);
        let kept = seen
            .get(js_string!("kept"), context)
            .expect("an ordinary property");
        assert_eq!(kept.display().to_string(), "\"\"");
    });
}

fn no_to_every_window(_: &mut Context, _: Option<&JsObject>) -> JsResult<()> {
    Err(JsNativeError::typ().into())
}
