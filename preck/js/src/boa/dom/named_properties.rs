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
//! It is an object whose internal methods are written here (our fork's topic `host-objects`, `Exotic`), with the
//! parent's prototype object as its prototype and one property of its own, `@@toStringTag`. The host's getter is asked
//! only for a name that is *visible*: one that neither the global object nor an object of its prototype chain has
//! (`[LegacyOverrideBuiltIns]` is not `Window`'s). A named property is writable and configurable and not enumerable
//! (`[LegacyUnenumerableNamedProperties]`), and is no own key: `Reflect.ownKeys` gives only `@@toStringTag`. Defining,
//! deleting and `preventExtensions` give `false`, and the prototype cannot be changed. An assignment of a name goes on
//! to the parent and so ends as a property of the receiver.
//!
//! It was a `Proxy` of ECMAScript until issue #2030. The look for a circle of prototypes ends at a `Proxy`, so
//! `Object.setPrototypeOf(EventTarget.prototype, Window.prototype)` made one.
//!
//! The methods run in the window's realm. They check no origin: script reaches this object only through a window that
//! it may reach (`window_proxy`), as it reaches `EventTarget.prototype`.

use boa_engine::object::JsObject;
use boa_engine::object::host::{self, Exotic, HostExotic};
use boa_engine::property::{PropertyDescriptor, PropertyKey};
use boa_engine::realm::Realm;
use boa_engine::{Context, JsResult, JsString, JsSymbol, JsValue};
use boa_gc::{Finalize, Trace};

use super::proxy::in_realm;
use super::window_proxy::set_immutable_prototype;
use super::world::ContextAccess;
use crate::boa::gc::HandleObject;
use crate::boa::jsapi::JSObject;
use crate::boa::object::{object_from_raw, object_to_raw};

/// The host's answer for a name: the value of the named property of the window whose global object is given, or
/// `None` if the name is not a supported one.
pub type WindowNamedGetter = fn(&mut Context, &JsObject, &JsString) -> JsResult<Option<JsValue>>;

/// The data of a named properties object.
#[derive(Trace, Finalize)]
struct NamedProperties {
    /// The global object whose prototype chain the object is on.
    global: JsObject,
    /// The window's realm.
    realm: Realm,
    #[unsafe_ignore_trace]
    getter: WindowNamedGetter,
}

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

    let named = NamedProperties {
        global: ctx.global_object(),
        realm: ctx.realm().clone(),
        getter,
    };
    let object = Exotic::object(Some(parent), named);
    object.insert_property(
        JsSymbol::to_string_tag(),
        PropertyDescriptor::builder()
            .value(JsString::from(class))
            .writable(false)
            .enumerable(false)
            .configurable(true)
            .build(),
    );
    object_to_raw(&object)
}

/// The prototype of a named properties object, which never changes.
fn parent_of(object: &JsObject) -> JsObject {
    object
        .prototype()
        .expect("the object was made with a parent")
}

/// Runs `method` with the global object and the getter of `object`, in the window's realm. No borrow of the object is
/// held meanwhile: the getter can run script.
fn with_named<R>(
    object: &JsObject,
    ctx: &mut Context,
    method: impl FnOnce(&mut Context, &JsObject, WindowNamedGetter) -> JsResult<R>,
) -> JsResult<R> {
    let (global, getter, other_realm) = {
        let data = object
            .downcast_ref::<Exotic<NamedProperties>>()
            .expect("the methods are those of an object with this data");
        let data = data.host();
        let other_realm = (*ctx.realm() != data.realm).then(|| data.realm.clone());
        (data.global.clone(), data.getter, other_realm)
    };
    in_realm(ctx, other_realm, |ctx| method(ctx, &global, getter))
}

/// The value of the named property `key`, if the name is visible and the host supports it: WebIDL's named property
/// visibility algorithm and its named getter.
fn named_value(
    ctx: &mut Context,
    object: &JsObject,
    global: &JsObject,
    getter: WindowNamedGetter,
    key: &PropertyKey,
) -> JsResult<Option<JsValue>> {
    let name = match key {
        PropertyKey::String(name) => name.clone(),
        // An index is a name here: `Window` has no indexed getter in its WebIDL.
        PropertyKey::Index(index) => JsString::from(index.get().to_string()),
        PropertyKey::Symbol(_) => return Ok(None),
    };
    if global.has_own_property(key.clone(), ctx)? {
        return Ok(None);
    }
    // The prototypes before this object, which a query of this object itself has not been through. This object is
    // not asked (that would be this function again), and what is after it is its parent's chain.
    let mut next = global.prototype();
    while let Some(prototype) = next {
        if JsObject::equals(&prototype, object) {
            break;
        }
        if prototype.has_own_property(key.clone(), ctx)? {
            return Ok(None);
        }
        next = prototype.prototype();
    }
    if host::has_property(&parent_of(object), key, ctx)? {
        return Ok(None);
    }
    getter(ctx, global, &name)
}

/// The property that the object has itself, which is not one of the names: `@@toStringTag`.
fn stored(object: &JsObject, key: &PropertyKey) -> Option<PropertyDescriptor> {
    object.borrow().properties().get(key)
}

/// The value of the object's own property `key`, a name or `@@toStringTag`.
fn own_value(
    ctx: &mut Context,
    object: &JsObject,
    global: &JsObject,
    getter: WindowNamedGetter,
    key: &PropertyKey,
) -> JsResult<Option<JsValue>> {
    if let Some(descriptor) = stored(object, key) {
        return Ok(Some(descriptor.value().cloned().unwrap_or_default()));
    }
    named_value(ctx, object, global, getter, key)
}

impl HostExotic for NamedProperties {
    fn prototype_if_ordinary(object: &JsObject) -> Option<Option<JsObject>> {
        Some(object.prototype())
    }

    fn set_prototype_of(
        object: &JsObject,
        prototype: Option<JsObject>,
        _: &mut Context,
    ) -> JsResult<bool> {
        set_immutable_prototype(object.prototype(), prototype)
    }

    fn prevent_extensions(_: &JsObject, _: &mut Context) -> JsResult<bool> {
        Ok(false)
    }

    fn get_own_property(
        object: &JsObject,
        key: &PropertyKey,
        ctx: &mut Context,
    ) -> JsResult<Option<PropertyDescriptor>> {
        if let Some(descriptor) = stored(object, key) {
            return Ok(Some(descriptor));
        }
        with_named(object, ctx, |ctx, global, getter| {
            let value = named_value(ctx, object, global, getter, key)?;
            Ok(value.map(|value| {
                PropertyDescriptor::builder()
                    .value(value)
                    .writable(true)
                    .enumerable(false)
                    .configurable(true)
                    .build()
            }))
        })
    }

    fn define_own_property(
        _: &JsObject,
        _: &PropertyKey,
        _: PropertyDescriptor,
        _: &mut Context,
    ) -> JsResult<bool> {
        Ok(false)
    }

    fn has_property(object: &JsObject, key: &PropertyKey, ctx: &mut Context) -> JsResult<bool> {
        with_named(object, ctx, |ctx, global, getter| {
            Ok(host::has_property(&parent_of(object), key, ctx)? ||
                own_value(ctx, object, global, getter, key)?.is_some())
        })
    }

    fn get(
        object: &JsObject,
        key: &PropertyKey,
        receiver: JsValue,
        ctx: &mut Context,
    ) -> JsResult<JsValue> {
        with_named(object, ctx, |ctx, global, getter| {
            match own_value(ctx, object, global, getter, key)? {
                Some(value) => Ok(value),
                None => host::get(&parent_of(object), key, receiver, ctx),
            }
        })
    }

    /// `has_property` and `get` in one, which asks the host's getter once.
    fn try_get(
        object: &JsObject,
        key: &PropertyKey,
        receiver: JsValue,
        ctx: &mut Context,
    ) -> JsResult<Option<JsValue>> {
        with_named(object, ctx, |ctx, global, getter| {
            if let Some(value) = own_value(ctx, object, global, getter, key)? {
                return Ok(Some(value));
            }
            let parent = parent_of(object);
            if !host::has_property(&parent, key, ctx)? {
                return Ok(None);
            }
            host::get(&parent, key, receiver, ctx).map(Some)
        })
    }

    /// The ordinary algorithm, without asking the host's getter: a named property is writable, so with one and
    /// without one the property is made on the receiver, unless the parent's chain decides otherwise, and then the
    /// name is not visible.
    fn set(
        object: &JsObject,
        key: PropertyKey,
        value: JsValue,
        receiver: JsValue,
        ctx: &mut Context,
    ) -> JsResult<bool> {
        if stored(object, &key).is_some() {
            return Ok(false);
        }
        with_named(object, ctx, |ctx, _, _| {
            host::set(&parent_of(object), key, value, receiver, ctx)
        })
    }

    fn delete(_: &JsObject, _: &PropertyKey, _: &mut Context) -> JsResult<bool> {
        Ok(false)
    }
}
