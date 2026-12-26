// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! WebIDL's named properties object (<https://webidl.spec.whatwg.org/#named-properties-object>) on Boa: decision D4
//! of `docs/design/boa-swap/milestone-5.md`. It stands on the prototype chain between `Window.prototype` and
//! `EventTarget.prototype`, so that a name which nothing before it has is asked of the host: an element of the
//! document or a frame, by its name.
//!
//! It is Boa's `Proxy` of an ordinary object whose prototype is the parent's prototype object and whose one own
//! property is `@@toStringTag`. The host's getter is asked only for a name that is *visible*: one that no object
//! of the chain from this one upwards has (`[LegacyOverrideBuiltIns]` is not `Window`'s). What the global object
//! and `Window.prototype` have hides a name only because a lookup that starts at the global finds it first; a
//! lookup that starts at `Window.prototype` or here is given the named property all the same. WebIDL's text asks
//! the global too; SpiderMonkey's build, the browsers and WPT do not. A named
//! property is writable and configurable and not enumerable (`[LegacyUnenumerableNamedProperties]`), and is no own
//! key: `Reflect.ownKeys` gives the ordinary object's. Defining, deleting and `preventExtensions` give `false`,
//! and the prototype cannot be changed. There is no `set` trap: the ordinary object's `[[Set]]` does the same, and
//! an assignment of a name ends as a property of the receiver.
//!
//! The traps are functions of the window's realm. They check no origin: script reaches this object only through
//! a window that it may reach (`window_proxy`), as it reaches `EventTarget.prototype`.

use boa_engine::native_function::NativeFunction;
use boa_engine::object::{FunctionObjectBuilder, JsObject};
use boa_engine::property::{PropertyDescriptor, PropertyKey};
use boa_engine::{Context, JsResult, JsString, JsSymbol, JsValue, js_string};
use boa_gc::{Finalize, Trace};

use super::proxy::{descriptor_object, key_value, make_proxy};
use super::world::ContextAccess;
use crate::boa::gc::HandleObject;
use crate::boa::jsapi::JSObject;
use crate::boa::object::{object_from_raw, object_to_raw};

/// The host's answer for a name: the value of the named property of the window whose global object is given, or
/// `None` if the name is not a supported one.
pub type WindowNamedGetter = fn(&mut Context, &JsObject, &JsString) -> JsResult<Option<JsValue>>;

/// What the traps have besides their arguments.
#[derive(Clone, Trace, Finalize)]
struct Named {
    /// The global object whose prototype chain the object is on.
    global: JsObject,
    /// `Reflect.get` of the realm, taken before script runs in it.
    reflect_get: JsObject,
    #[unsafe_ignore_trace]
    getter: WindowNamedGetter,
}

type Trap = fn(&mut Context, &Named, &JsObject, &[JsValue]) -> JsResult<JsValue>;

/// A [`Trap`] as a capture of a native function: there is nothing in it for the collector.
#[derive(Clone, Trace, Finalize)]
struct TrapPointer(#[unsafe_ignore_trace] Trap);

/// A named properties object for the global object of the current realm, with the prototype `parent`.
///
/// # Panics
/// If `parent` is null.
pub fn new_named_properties_object(
    cx: &mut impl ContextAccess,
    parent: HandleObject<'_>,
    class: &str,
    getter: WindowNamedGetter,
) -> *mut JSObject {
    let parent = std::ptr::NonNull::new(parent.get()).expect("the parent is not null");
    // SAFETY: the handle holds a live object.
    let parent = unsafe { object_from_raw(parent) };
    let ctx = cx.boa_context();

    let target = JsObject::from_proto_and_data(parent, ());
    target.insert_property(
        JsSymbol::to_string_tag(),
        PropertyDescriptor::builder()
            .value(JsString::from(class))
            .writable(false)
            .enumerable(false)
            .configurable(true)
            .build(),
    );

    let reflect_get = ctx
        .intrinsics()
        .objects()
        .reflect()
        .get(js_string!("get"), ctx)
        .ok()
        .and_then(|value| value.as_object())
        .expect("`Reflect` has the functions of ECMAScript");
    let named = Named {
        global: ctx.global_object(),
        reflect_get,
        getter,
    };

    let handler = JsObject::with_null_proto();
    let traps: [(_, usize, Trap); 7] = [
        (
            js_string!("getOwnPropertyDescriptor"),
            2,
            get_own_property_descriptor,
        ),
        (js_string!("has"), 2, has),
        (js_string!("get"), 3, get),
        (js_string!("defineProperty"), 3, refuse),
        (js_string!("deleteProperty"), 2, refuse),
        (js_string!("preventExtensions"), 1, refuse),
        (js_string!("setPrototypeOf"), 2, set_prototype_of),
    ];
    for (name, length, trap) in traps {
        let function = NativeFunction::from_copy_closure_with_captures(
            |_, args, (named, trap): &(Named, TrapPointer), ctx| {
                let target = args
                    .first()
                    .and_then(JsValue::as_object)
                    .expect("the target of a trap is an object");
                (trap.0)(ctx, named, &target, args.get(1..).unwrap_or_default())
            },
            (named.clone(), TrapPointer(trap)),
        );
        let function = FunctionObjectBuilder::new(ctx.realm(), function)
            .name(name.clone())
            .length(length)
            .build();
        handler.insert_property(
            name,
            PropertyDescriptor::builder()
                .value(function)
                .writable(false)
                .enumerable(false)
                .configurable(false)
                .build(),
        );
    }
    object_to_raw(&make_proxy(ctx, &target, &handler))
}

fn key_of(args: &[JsValue], ctx: &mut Context) -> JsResult<PropertyKey> {
    args.first()
        .cloned()
        .unwrap_or_default()
        .to_property_key(ctx)
}

/// The value of the named property `key`, if the name is visible and the host supports it: WebIDL's named property
/// visibility algorithm and its named getter.
fn named_value(
    ctx: &mut Context,
    named: &Named,
    target: &JsObject,
    key: &PropertyKey,
) -> JsResult<Option<JsValue>> {
    let name = match key {
        PropertyKey::String(name) => name.clone(),
        // An index is a name here: `Window` has no indexed getter in its WebIDL.
        PropertyKey::Index(index) => JsString::from(index.get().to_string()),
        PropertyKey::Symbol(_) => return Ok(None),
    };
    if target.has_property(key.clone(), ctx)? {
        return Ok(None);
    }
    (named.getter)(ctx, &named.global, &name)
}

fn get_own_property_descriptor(
    ctx: &mut Context,
    named: &Named,
    target: &JsObject,
    args: &[JsValue],
) -> JsResult<JsValue> {
    let key = key_of(args, ctx)?;
    let descriptor = match named_value(ctx, named, target, &key)? {
        Some(value) => Some(
            PropertyDescriptor::builder()
                .value(value)
                .writable(true)
                .enumerable(false)
                .configurable(true)
                .build(),
        ),
        None => target.borrow().properties().get(&key),
    };
    Ok(match descriptor {
        Some(descriptor) => descriptor_object(ctx, &descriptor).into(),
        None => JsValue::undefined(),
    })
}

fn has(ctx: &mut Context, named: &Named, target: &JsObject, args: &[JsValue]) -> JsResult<JsValue> {
    let key = key_of(args, ctx)?;
    if target.has_property(key.clone(), ctx)? {
        return Ok(true.into());
    }
    Ok(named_value(ctx, named, target, &key)?.is_some().into())
}

fn get(ctx: &mut Context, named: &Named, target: &JsObject, args: &[JsValue]) -> JsResult<JsValue> {
    let key = key_of(args, ctx)?;
    if let Some(value) = named_value(ctx, named, target, &key)? {
        return Ok(value);
    }
    let receiver = args.get(1).cloned().unwrap_or_default();
    named.reflect_get.call(
        &JsValue::undefined(),
        &[target.clone().into(), key_value(&key), receiver],
        ctx,
    )
}

/// `[[DefineOwnProperty]]`, `[[Delete]]` and `[[PreventExtensions]]`.
fn refuse(_: &mut Context, _: &Named, _: &JsObject, _: &[JsValue]) -> JsResult<JsValue> {
    Ok(false.into())
}

/// `SetImmutablePrototype`: only the prototype that the object has.
fn set_prototype_of(
    _: &mut Context,
    _: &Named,
    target: &JsObject,
    args: &[JsValue],
) -> JsResult<JsValue> {
    let current = target.prototype().map_or(JsValue::null(), JsValue::from);
    Ok(current
        .strict_equals(args.first().unwrap_or(&JsValue::undefined()))
        .into())
}
