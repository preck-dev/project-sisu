// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Indexed and named properties: the object that script sees for an object of an interface that declares
//! `getter`, `setter` or `deleter` operations (milestone 3, issue 20 of `docs/design/boa-swap/milestone-3.md`,
//! decision D6). 36 interfaces of the 589 files have them (`NodeList`, `HTMLCollection`, `DOMTokenList`,
//! `Storage`, `Document`, and so on). The design and the cost are in `docs/design/boa-swap/proxies.md`.
//!
//! # What script sees
//!
//! The object that script sees ([`wrap`](super::wrap)) is one whose internal methods are written here (our fork's
//! topic `host-objects`, `Exotic`), WebIDL's algorithms for legacy platform objects
//! (<https://webidl.spec.whatwg.org/#legacy-platform-object>):
//!
//! - **Behind it is the ordinary wrapper** that every other interface has, its *target*, with the DOM object in its
//!   data and, as its own properties, the `[LegacyUnforgeable]` members that the interface has (issue 16) and
//!   whatever script puts on the object (the *expando* of SpiderMonkey's proxies). `list.foo = 1` makes `foo` on the
//!   target.
//! - **What the interface says is a table** that the binding generator writes, [`ProxyOperations`]: the indexed and
//!   named getters, setters and deleters as function pointers, the length and the supported names, and the two
//!   extended attributes that decide how names behave. The world keeps it for each interface
//!   ([`create_proxy_handler`]).
//!
//! It was a `Proxy` of ECMAScript until issue #1998. Every read then made a list of arguments, called a trap as a
//! function and checked the invariants of a proxy, and what the interface does not answer itself (`list.length`)
//! went through `Reflect.get` as well. Section 5 of the design has what a read cost then and costs now.
//!
//! # The realm
//!
//! The internal methods of such an object run with the realm of the code that asks. What the interface's operations
//! make (the wrapper of a node that no script has seen yet) belongs to the realm of the object, so each method enters
//! that realm first ([`with_object`]).
//!
//! # `unwrap_dom` sees through it
//!
//! A method that script calls on the object (`list.item(0)`) has it as its `this`. [`proxy_target`] gives the target
//! without a context and without running any of the methods, and `unwrap_dom`, `wrapper_world` and `wrapper_realm`
//! use it.
//!
//! # `DOMProxyShadowsResult`
//!
//! SpiderMonkey's `DOMProxyShadowsResult` is a hint to its compilers, which can skip a trap when the object does
//! not shadow a property. Boa has no such compiler, and the question that it answers (does the object itself
//! have this property, before the prototype chain is asked) is answered by the code below as it is asked:
//! [`named_property_visible`] is the whole of it. It is not needed.

use std::collections::HashSet;

pub use boa_engine::JsString;
use boa_engine::object::host::{self, Exotic, HostExotic};
use boa_engine::object::{JsObject, ObjectInitializer};
use boa_engine::property::{Attribute, PropertyDescriptor, PropertyKey};
use boa_engine::realm::Realm;
use boa_engine::{Context, JsError, JsResult, JsValue, js_string};
use boa_gc::{Finalize, Gc, GcRefCell, Trace};

use super::window_proxy::{HostWindow, host_window, window_checked_object};
use super::world::{
    ContextAccess, WorldData, set_world_proxy_handler, world_length_attribute, world_prototype,
};

/// `getter` with an unsigned long: the value at an index, or `None` if the index is not supported.
pub type IndexedGetter = fn(&mut Context, &JsObject, u32) -> JsResult<Option<JsValue>>;
/// `setter` with an unsigned long, and `[[DefineOwnProperty]]` of a data descriptor at an index.
pub type IndexedSetter = fn(&mut Context, &JsObject, u32, &JsValue) -> JsResult<()>;
/// `getter` with a DOMString: the value for a name, or `None` if the name is not supported.
pub type NamedGetter = fn(&mut Context, &JsObject, &JsString) -> JsResult<Option<JsValue>>;
/// `setter` with a DOMString.
pub type NamedSetter = fn(&mut Context, &JsObject, &JsString, &JsValue) -> JsResult<()>;
/// `deleter` with a DOMString.
pub type NamedDeleter = fn(&mut Context, &JsObject, &JsString) -> JsResult<()>;
/// The `length` of an object that has an indexed getter: the indices are `0..length`.
pub type Length = fn(&mut Context, &JsObject) -> JsResult<u32>;
/// `SupportedPropertyNames`.
pub type SupportedNames = fn(&mut Context, &JsObject) -> JsResult<Vec<JsString>>;

/// What an interface says about its indexed and named properties, as the function pointers that the binding
/// generator writes (`BindingTables::<D>::PROXY`) and the two extended attributes that change what the methods do.
/// Each function gets the target, the ordinary wrapper that has the DOM object.
#[derive(Clone, Copy)]
pub struct ProxyOperations {
    pub indexed_getter: Option<IndexedGetter>,
    pub indexed_setter: Option<IndexedSetter>,
    pub named_getter: Option<NamedGetter>,
    pub named_setter: Option<NamedSetter>,
    pub named_deleter: Option<NamedDeleter>,
    pub length: Option<Length>,
    pub supported_names: Option<SupportedNames>,
    /// `[LegacyUnenumerableNamedProperties]`: the named properties are not enumerable.
    pub unenumerable_named_properties: bool,
    /// `[LegacyOverrideBuiltIns]`: a named property is visible even where the prototype chain has a property of
    /// that name (the object's own properties still hide it).
    pub override_builtins: bool,
}

// --- The object and its target -----------------------------------------------------------------

/// The data of an object with indexed or named properties.
#[derive(Trace, Finalize)]
struct LegacyPlatformObject {
    /// The ordinary wrapper, with the DOM object and the object's own properties.
    target: JsObject,
    /// The realm that the object was made in.
    realm: Realm,
    #[unsafe_ignore_trace]
    operations: &'static ProxyOperations,
    /// What a read of `length` needs for its short way (`short_length`), if the interface has one.
    length: Option<Gc<LengthAttribute>>,
}

/// What a world keeps as the "handler" of an interface with indexed or named properties.
#[derive(Trace, Finalize, boa_engine::JsData)]
struct InterfaceOperations {
    #[unsafe_ignore_trace]
    operations: &'static ProxyOperations,
    length: Option<Gc<LengthAttribute>>,
}

/// The attribute `length` of an interface in one world, as it was made.
#[derive(Trace, Finalize)]
pub(super) struct LengthAttribute {
    /// The interface's prototype object.
    prototype: JsObject,
    /// The getter of its own property `length`; `None` until the members of the prototype object are made.
    getter: GcRefCell<Option<JsObject>>,
}

impl LengthAttribute {
    /// The attribute of `prototype`, whose members are not made yet.
    pub(super) fn not_made(prototype: &JsObject) -> Gc<LengthAttribute> {
        Gc::new(LengthAttribute {
            prototype: prototype.clone(),
            getter: GcRefCell::new(None),
        })
    }

    /// The members are made, and `getter` is the one of `length`.
    pub(super) fn made(&self, getter: JsObject) {
        *self.getter.borrow_mut() = Some(getter);
    }

    fn is_of(&self, prototype: &JsObject) -> bool {
        JsObject::equals(&self.prototype, prototype)
    }

    fn has_getter(&self, getter: &JsObject) -> bool {
        self.getter
            .borrow()
            .as_ref()
            .is_some_and(|made| JsObject::equals(made, getter))
    }
}

/// Whether `object` is one of an interface with indexed or named properties. No script runs.
pub(crate) fn is_legacy_platform_object(object: &JsObject) -> bool {
    object.is::<Exotic<LegacyPlatformObject>>()
}

/// The target of `object`, if it is an object with indexed or named properties, the wrapper behind it if it is a
/// `Location`, or the global object that it forwards to if it is a window proxy (`super::window_proxy`). No script
/// runs.
pub fn proxy_target(object: &JsObject) -> Option<JsObject> {
    if let Some(data) = object.downcast_ref::<Exotic<LegacyPlatformObject>>() {
        return Some(data.host().target.clone());
    }
    match host_window(object) {
        Some(HostWindow::Proxy(target)) => target,
        Some(HostWindow::Location(wrapper)) => Some(wrapper),
        None => None,
    }
}

/// The object that script sees for the ordinary wrapper `target`, whose interface has `handler` in the current world.
/// The current realm is the wrapper's.
pub(super) fn object_in_front(
    context: &mut Context,
    target: &JsObject,
    handler: &JsObject,
) -> JsObject {
    // An interface that is checked like a window (`Location`) has another kind of handler.
    if let Some(object) = window_checked_object(context, handler, target) {
        return object;
    }
    let (operations, length) = {
        let handler = handler
            .downcast_ref::<InterfaceOperations>()
            .expect("`create_proxy_handler` made the handler");
        (handler.operations, handler.length.clone())
    };
    Exotic::object(
        None,
        LegacyPlatformObject {
            target: target.clone(),
            realm: context.realm().clone(),
            operations,
            length,
        },
    )
}

/// The functions of `Reflect` that the traps of an observable array hand ordinary work to, taken
/// when the world is made (`install_world`, before script runs in the realm, so that script cannot change them).
#[derive(Clone, boa_gc::Trace, boa_gc::Finalize)]
pub(super) struct Reflect {
    pub(super) get: JsObject,
    pub(super) set: JsObject,
    pub(super) define_property: JsObject,
    pub(super) delete_property: JsObject,
}

impl Reflect {
    pub(super) fn new(context: &mut Context) -> Reflect {
        let reflect = context.intrinsics().objects().reflect();
        let function = |name: JsString, context: &mut Context| {
            reflect
                .get(name, context)
                .ok()
                .and_then(|value| value.as_object())
                .expect("`Reflect` has the functions of ECMAScript")
        };
        Reflect {
            get: function(js_string!("get"), context),
            set: function(js_string!("set"), context),
            define_property: function(js_string!("defineProperty"), context),
            delete_property: function(js_string!("deleteProperty"), context),
        }
    }
}

/// Says that the objects of the interface `prototype_id` in the current world (the realm that is current, which must
/// be one) have the indexed and named properties of `operations`: each that [`wrap`](super::wrap) makes after this
/// is such an object. Call it with the interface's other objects (`create_interface`), before an object of the
/// interface can be wrapped and before script can reach the interface's prototype object: the getter that its own
/// `length` has now, or gets when its members are made, is taken to be the one that gives what `operations.length`
/// gives.
///
/// # Panics
/// If the realm is not a world.
pub fn create_proxy_handler(
    cx: &mut impl ContextAccess,
    prototype_id: u16,
    operations: &'static ProxyOperations,
) {
    let length = length_attribute(cx, prototype_id, operations);
    let handler =
        JsObject::from_proto_and_data(None::<JsObject>, InterfaceOperations { operations, length })
            .upcast();
    set_world_proxy_handler(cx, prototype_id, &handler);
}

/// The `length` of the interface's own prototype object, if reads of it can take the short way: the interface has an
/// indexed getter's `length`, the prototype object has an accessor of that name itself (one that is inherited
/// could have been changed by script before this interface was made), and no name of the interface can hide it.
///
/// It does not ask the prototype object for the property: that would make all its members (issue 2649). If they are
/// not made yet, `create_interface` has noted the attribute, and gets the getter when it makes them.
fn length_attribute(
    cx: &mut impl ContextAccess,
    prototype_id: u16,
    operations: &ProxyOperations,
) -> Option<Gc<LengthAttribute>> {
    if operations.length.is_none() ||
        (operations.override_builtins && operations.named_getter.is_some())
    {
        return None;
    }
    let prototype = world_prototype(cx, prototype_id)?;
    if let Some(length) = world_length_attribute(cx, prototype_id) {
        return Some(length);
    }
    let getter = prototype
        .borrow()
        .properties()
        .get(&js_string!("length").into())?
        .get()?
        .as_object()?;
    let length = LengthAttribute::not_made(&prototype);
    length.made(getter);
    Some(length)
}

/// The getter of the own property `key` of `object`, an ordinary object, if it is an accessor. No script runs.
fn own_getter(object: &JsObject, key: &PropertyKey, context: &mut Context) -> Option<JsObject> {
    host::get_own_property(object, key, context)
        .ok()??
        .get()?
        .as_object()
}

/// A read of `length` without the general way (issue #2267): `None` unless it is certain that the general way
/// would call the getter that the interface's prototype object was made with, on this object and in this realm.
/// Then the answer is the operation's, with no search for a name, no walk of the chain and no call of a function.
///
/// Script can change what the read finds in three places, and each is looked at every time: a property `length`
/// of the object's own, the object's prototype, and the property of that prototype.
fn short_length(
    object: &JsObject,
    key: &PropertyKey,
    receiver: &JsValue,
    context: &mut Context,
) -> JsResult<Option<JsValue>> {
    let PropertyKey::String(name) = key else {
        return Ok(None);
    };
    if *name != js_string!("length") {
        return Ok(None);
    }
    let (target, length, accessor) = {
        let data = object
            .downcast_ref::<Exotic<LegacyPlatformObject>>()
            .expect("the methods are those of an object with this data");
        let data = data.host();
        let (Some(length), Some(accessor)) = (data.operations.length, &data.length) else {
            return Ok(None);
        };
        // Another realm, and a `Reflect.get` with another receiver, are the general way's.
        if *context.realm() != data.realm ||
            !receiver
                .as_object()
                .is_some_and(|receiver| JsObject::equals(&receiver, object))
        {
            return Ok(None);
        }
        (data.target.clone(), length, accessor.clone())
    };
    // The target is an ordinary object, and so is the prototype object once it is known to be that one.
    if target.has_own_property(key.clone(), context)? ||
        !target
            .prototype()
            .is_some_and(|prototype| accessor.is_of(&prototype)) ||
        // This read makes the members, if they are not made, and so gives `accessor` its getter.
        !own_getter(&accessor.prototype, key, context)
            .is_some_and(|getter| accessor.has_getter(&getter))
    {
        return Ok(None);
    }
    length(context, &target).map(|length| Some(length.into()))
}

// --- Keys and the properties that the interface has -------------------------------------------

/// The key as the value that `Reflect` takes (an index is its decimal string, as a key of ECMAScript is).
pub(super) fn key_value(key: &PropertyKey) -> JsValue {
    match key {
        PropertyKey::Index(index) => JsString::from(index.get().to_string()).into(),
        PropertyKey::String(string) => string.clone().into(),
        PropertyKey::Symbol(symbol) => symbol.clone().into(),
    }
}

/// The name that a key is, to a named getter: a string, and an index too for an interface that has no indexed
/// getter (`element["0"]` on a collection of named things is a name; where an indexed getter exists an index
/// is never one).
fn name_of(key: &PropertyKey, ops: &ProxyOperations) -> Option<JsString> {
    match key {
        PropertyKey::String(string) => Some(string.clone()),
        PropertyKey::Index(index) if ops.indexed_getter.is_none() => {
            Some(JsString::from(index.get().to_string()))
        },
        _ => None,
    }
}

/// WebIDL's named property visibility algorithm, less the question of whether the name is supported: the object's
/// own properties hide a name, so do the properties of the prototype chain unless the interface has
/// `[LegacyOverrideBuiltIns]`.
/// <https://webidl.spec.whatwg.org/#dfn-named-property-visibility>
pub fn named_property_visible(
    context: &mut Context,
    target: &JsObject,
    key: &PropertyKey,
    ops: &ProxyOperations,
) -> JsResult<bool> {
    if target.has_own_property(key.clone(), context)? {
        return Ok(false);
    }
    if ops.override_builtins {
        return Ok(true);
    }
    match target.prototype() {
        Some(prototype) => Ok(!prototype.has_property(key.clone(), context)?),
        None => Ok(true),
    }
}

/// Which of the interface's properties a key is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Indexed,
    Named,
}

/// The property that the interface itself gives `key` (an index that the indexed getter supports, a name that is
/// visible and that the named getter supports), as WebIDL's `LegacyPlatformObjectGetOwnProperty` finds it before
/// it looks at the object's own properties.
fn interface_property(
    context: &mut Context,
    target: &JsObject,
    key: &PropertyKey,
    ops: &ProxyOperations,
) -> JsResult<Option<(JsValue, Kind)>> {
    if let (PropertyKey::Index(index), Some(getter)) = (key, ops.indexed_getter) {
        // An index that is not supported is not a name either.
        return Ok(getter(context, target, index.get())?.map(|value| (value, Kind::Indexed)));
    }
    if let (Some(getter), Some(name)) = (ops.named_getter, name_of(key, ops)) &&
        named_property_visible(context, target, key, ops)?
    {
        return Ok(getter(context, target, &name)?.map(|value| (value, Kind::Named)));
    }
    Ok(None)
}

fn writable(kind: Kind, ops: &ProxyOperations) -> bool {
    match kind {
        Kind::Indexed => ops.indexed_setter.is_some(),
        Kind::Named => ops.named_setter.is_some(),
    }
}

/// A descriptor as the object that a trap returns.
pub(super) fn descriptor_object(
    context: &mut Context,
    descriptor: &PropertyDescriptor,
) -> JsObject {
    let mut init = ObjectInitializer::new(context);
    if let Some(value) = descriptor.value() {
        init.property(js_string!("value"), value.clone(), Attribute::all());
    }
    if let Some(writable) = descriptor.writable() {
        init.property(js_string!("writable"), writable, Attribute::all());
    }
    if let Some(get) = descriptor.get() {
        init.property(js_string!("get"), get.clone(), Attribute::all());
    }
    if let Some(set) = descriptor.set() {
        init.property(js_string!("set"), set.clone(), Attribute::all());
    }
    if let Some(enumerable) = descriptor.enumerable() {
        init.property(js_string!("enumerable"), enumerable, Attribute::all());
    }
    if let Some(configurable) = descriptor.configurable() {
        init.property(js_string!("configurable"), configurable, Attribute::all());
    }
    init.build()
}

pub(super) fn reflect_of(context: &mut Context) -> Reflect {
    let host = context.realm().host_defined();
    let world = host
        .get::<WorldData>()
        .expect("a trap of an observable array runs in a world's realm");
    world.reflect()
}

// --- The internal methods ----------------------------------------------------------------------

/// Runs `method` with the target of `object` and the operations of its interface, in the realm of `object`. No borrow
/// of the object is held meanwhile: the operations can run script.
fn with_object<R>(
    object: &JsObject,
    context: &mut Context,
    method: impl FnOnce(&mut Context, &JsObject, &ProxyOperations) -> JsResult<R>,
) -> JsResult<R> {
    let (target, operations, other_realm) = {
        let data = object
            .downcast_ref::<Exotic<LegacyPlatformObject>>()
            .expect("the methods are those of an object with this data");
        let data = data.host();
        let other_realm = (*context.realm() != data.realm).then(|| data.realm.clone());
        (data.target.clone(), data.operations, other_realm)
    };
    in_realm(context, other_realm, |context| {
        method(context, &target, operations)
    })
}

/// Runs `method` in the realm `other`, or in the current one if there is no other. An error is of the realm that it
/// was thrown in.
pub(super) fn in_realm<R>(
    context: &mut Context,
    other: Option<Realm>,
    method: impl FnOnce(&mut Context) -> JsResult<R>,
) -> JsResult<R> {
    let Some(realm) = other else {
        return method(context);
    };
    let asking = context.enter_realm(realm);
    let result = method(context).map_err(|error| {
        // An error of the engine becomes an object where it is caught, of the realm there. This one is of the realm
        // that it was thrown in.
        if error.as_native().is_none() {
            return error;
        }
        match error.into_opaque(context) {
            Ok(value) => JsError::from_opaque(value),
            Err(error) => error,
        }
    });
    context.enter_realm(asking);
    result
}

/// `[[HasProperty]]`: the object's own and inherited properties, and the interface's index or name.
fn has(
    context: &mut Context,
    target: &JsObject,
    key: &PropertyKey,
    ops: &ProxyOperations,
) -> JsResult<bool> {
    if let (PropertyKey::Index(index), Some(getter)) = (key, ops.indexed_getter) {
        // An index that the getter does not support can still be on the prototype chain, but is not a name.
        return Ok(getter(context, target, index.get())?.is_some() ||
            host::has_property(target, key, context)?);
    }
    if host::has_property(target, key, context)? {
        return Ok(true);
    }
    if let (Some(getter), Some(name)) = (ops.named_getter, name_of(key, ops)) {
        // Not on the object and not on its chain, so only the visibility of the override is left to ask.
        if ops.override_builtins || named_property_visible(context, target, key, ops)? {
            return Ok(getter(context, target, &name)?.is_some());
        }
    }
    Ok(false)
}

/// The value that a descriptor gives a property with a setter of the interface, or `None` for an accessor, which
/// such a property cannot be.
fn data_value(descriptor: &PropertyDescriptor) -> Option<JsValue> {
    if descriptor.get().is_some() || descriptor.set().is_some() {
        return None;
    }
    Some(descriptor.value().cloned().unwrap_or_default())
}

impl HostExotic for LegacyPlatformObject {
    fn get_prototype_of(object: &JsObject, context: &mut Context) -> JsResult<Option<JsObject>> {
        with_object(object, context, |context, target, _| {
            host::get_prototype_of(target, context)
        })
    }

    /// The target's, which is always an ordinary object.
    fn prototype_if_ordinary(object: &JsObject) -> Option<Option<JsObject>> {
        let data = object.downcast_ref::<Exotic<LegacyPlatformObject>>()?;
        Some(data.host().target.prototype())
    }

    /// The target's, which looks for itself on the new chain and not for the object that script sees: so that one is
    /// looked for here. Without this, `Object.setPrototypeOf(list, list)` made a circle (issue #2030).
    fn set_prototype_of(
        object: &JsObject,
        prototype: Option<JsObject>,
        context: &mut Context,
    ) -> JsResult<bool> {
        if host::would_make_a_circle(object, &prototype) {
            return Ok(false);
        }
        with_object(object, context, |context, target, _| {
            host::set_prototype_of(target, prototype, context)
        })
    }

    fn is_extensible(object: &JsObject, context: &mut Context) -> JsResult<bool> {
        with_object(object, context, |context, target, _| {
            host::is_extensible(target, context)
        })
    }

    /// Always `false`, so that `Object.preventExtensions`, `Object.seal` and `Object.freeze` throw a `TypeError`, as
    /// WebIDL says.
    fn prevent_extensions(_: &JsObject, _: &mut Context) -> JsResult<bool> {
        Ok(false)
    }

    /// A data property for the interface's index or name (configurable; enumerable, except that a name of an
    /// interface with `[LegacyUnenumerableNamedProperties]` is not; writable if there is a setter), and otherwise the
    /// target's own property.
    fn get_own_property(
        object: &JsObject,
        key: &PropertyKey,
        context: &mut Context,
    ) -> JsResult<Option<PropertyDescriptor>> {
        with_object(object, context, |context, target, ops| {
            if let Some((value, kind)) = interface_property(context, target, key, ops)? {
                let descriptor = PropertyDescriptor::builder()
                    .value(value)
                    .writable(writable(kind, ops))
                    .enumerable(kind == Kind::Indexed || !ops.unenumerable_named_properties)
                    .configurable(true)
                    .build();
                return Ok(Some(descriptor));
            }
            host::get_own_property(target, key, context)
        })
    }

    /// For an index that the interface has a getter for, the indexed setter is called with the value of a data
    /// descriptor, and a descriptor of another kind, or no setter, refuses; for a name, the named setter, or a
    /// refusal if the name is supported and there is none; anything else is defined on the target.
    fn define_own_property(
        object: &JsObject,
        key: &PropertyKey,
        descriptor: PropertyDescriptor,
        context: &mut Context,
    ) -> JsResult<bool> {
        with_object(object, context, |context, target, ops| {
            if let (PropertyKey::Index(index), Some(_)) = (key, ops.indexed_getter) {
                let (Some(setter), Some(value)) = (ops.indexed_setter, data_value(&descriptor))
                else {
                    return Ok(false);
                };
                setter(context, target, index.get(), &value)?;
                return Ok(true);
            }
            if let (Some(getter), Some(name)) = (ops.named_getter, name_of(key, ops)) &&
                // The object's own properties keep their names unless the interface overrides built-ins.
                (ops.override_builtins || !target.has_own_property(key.clone(), context)?)
            {
                let supported = getter(context, target, &name)?.is_some();
                if let Some(setter) = ops.named_setter {
                    let Some(value) = data_value(&descriptor) else {
                        return Ok(false);
                    };
                    setter(context, target, &name, &value)?;
                    return Ok(true);
                }
                if supported {
                    return Ok(false);
                }
            }
            host::define_own_property(target, key, descriptor, context)
        })
    }

    fn has_property(object: &JsObject, key: &PropertyKey, context: &mut Context) -> JsResult<bool> {
        with_object(object, context, |context, target, ops| {
            has(context, target, key, ops)
        })
    }

    /// The interface's property for an index or a name, and otherwise what the ordinary object does (the target's own
    /// properties, then the prototype chain, with `receiver` as the `this` of a getter).
    fn get(
        object: &JsObject,
        key: &PropertyKey,
        receiver: JsValue,
        context: &mut Context,
    ) -> JsResult<JsValue> {
        if let Some(length) = short_length(object, key, &receiver, context)? {
            return Ok(length);
        }
        with_object(
            object,
            context,
            |context, target, ops| match interface_property(context, target, key, ops)? {
                Some((value, _)) => Ok(value),
                None => host::get(target, key, receiver, context),
            },
        )
    }

    /// `has_property` and `get` in one, which asks the interface's getter once for what it supports.
    fn try_get(
        object: &JsObject,
        key: &PropertyKey,
        receiver: JsValue,
        context: &mut Context,
    ) -> JsResult<Option<JsValue>> {
        with_object(object, context, |context, target, ops| {
            if let Some((value, _)) = interface_property(context, target, key, ops)? {
                return Ok(Some(value));
            }
            if !host::has_property(target, key, context)? {
                return Ok(None);
            }
            host::get(target, key, receiver, context).map(Some)
        })
    }

    /// The setters of the interface when the receiver is the object itself, and otherwise the ordinary algorithm. A
    /// property that the interface gives and that cannot be set (no setter) is refused.
    fn set(
        object: &JsObject,
        key: PropertyKey,
        value: JsValue,
        receiver: JsValue,
        context: &mut Context,
    ) -> JsResult<bool> {
        let same_object = receiver
            .as_object()
            .is_some_and(|receiver| JsObject::equals(&receiver, object));
        with_object(object, context, |context, target, ops| {
            if same_object {
                if let (PropertyKey::Index(index), Some(setter)) = (&key, ops.indexed_setter) {
                    setter(context, target, index.get(), &value)?;
                    return Ok(true);
                }
                if let (Some(setter), Some(name)) = (ops.named_setter, name_of(&key, ops)) {
                    setter(context, target, &name, &value)?;
                    return Ok(true);
                }
            }
            if let Some((_, kind)) = interface_property(context, target, &key, ops)? {
                // An own data property: not writable without a setter. With one, and a receiver that is another
                // object, the ordinary algorithm creates the property on the receiver.
                if !writable(kind, ops) {
                    return Ok(false);
                }
                return match receiver.as_object() {
                    Some(receiver) => receiver.create_data_property(key, value, context),
                    None => Ok(false),
                };
            }
            host::set(target, key, value, receiver, context)
        })
    }

    /// A supported index (no indexed deleter: refused), a visible name (the named deleter, or refused without one),
    /// and otherwise the target's own property, if it is configurable.
    fn delete(object: &JsObject, key: &PropertyKey, context: &mut Context) -> JsResult<bool> {
        with_object(object, context, |context, target, ops| {
            if let (PropertyKey::Index(index), Some(getter)) = (key, ops.indexed_getter) {
                return Ok(getter(context, target, index.get())?.is_none());
            }
            if let (Some(getter), Some(name)) = (ops.named_getter, name_of(key, ops)) &&
                named_property_visible(context, target, key, ops)? &&
                getter(context, target, &name)?.is_some()
            {
                let Some(deleter) = ops.named_deleter else {
                    return Ok(false);
                };
                deleter(context, target, &name)?;
                return Ok(true);
            }
            host::delete(target, key, context)
        })
    }

    /// The indices, ascending, then the visible supported names, then the target's own keys (the unforgeable members
    /// and what script put on the object).
    fn own_property_keys(object: &JsObject, context: &mut Context) -> JsResult<Vec<PropertyKey>> {
        with_object(object, context, |context, target, ops| {
            let mut keys: Vec<PropertyKey> = Vec::new();
            if let (Some(_), Some(length)) = (ops.indexed_getter, ops.length) {
                keys.extend((0..length(context, target)?).map(PropertyKey::from));
            }
            let mut seen: HashSet<JsString> = HashSet::new();
            if let (Some(_), Some(names)) = (ops.named_getter, ops.supported_names) {
                for name in names(context, target)? {
                    let key = PropertyKey::from(name.clone());
                    // An index is not a name of an interface that has an indexed getter, and a name is listed once.
                    if (matches!(key, PropertyKey::Index(_)) && ops.indexed_getter.is_some()) ||
                        !seen.insert(name) ||
                        !named_property_visible(context, target, &key, ops)?
                    {
                        continue;
                    }
                    keys.push(key);
                }
            }
            keys.extend(host::own_property_keys(target, context)?);
            Ok(keys)
        })
    }
}
