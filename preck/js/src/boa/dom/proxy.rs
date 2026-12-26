// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Indexed and named properties: the proxy that script sees for an object of an interface that declares
//! `getter`, `setter` or `deleter` operations (milestone 3, issue 20 of `docs/design/boa-swap/milestone-3.md`,
//! decision D6). 36 interfaces of the 589 files have them (`NodeList`, `HTMLCollection`, `DOMTokenList`,
//! `Storage`, `Document`, and so on). The design and the cost are in `docs/design/boa-swap/proxies.md`.
//!
//! # What script sees
//!
//! The wrapper of such an object ([`wrap`](super::wrap)) is a `Proxy`:
//!
//! - **The target is the ordinary wrapper** that every other interface has, with the DOM object in its data and,
//!   as its own properties, the `[LegacyUnforgeable]` members that the interface has (issue 16) and whatever
//!   script puts on the object (the *expando* of SpiderMonkey's proxies). Nothing here is a second object that
//!   holds them: `list.foo = 1` makes `foo` on the target.
//! - **The handler is made once for each interface in each world** ([`create_proxy_handler`]), with one native
//!   function for each trap, so that a proxy costs the proxy object itself and a property of its own, not the
//!   handler and the eight function objects that `JsProxyBuilder::build` makes for each (see
//!   `docs/design/boa-swap/proxies.md`, section 2).
//! - **A trap is generated glue's.** The traps are written by the binding generator for each interface, a few
//!   lines each, and call the functions of this module with the interface's [`ProxyOperations`] (the indexed
//!   and named getters, setters and deleters as function pointers, the length and the supported names, and the
//!   two extended attributes that decide how names behave). What a trap does is WebIDL's algorithm for legacy
//!   platform objects (<https://webidl.spec.whatwg.org/#legacy-platform-object>), once, here.
//!
//! # `unwrap_dom` sees through the proxy
//!
//! A method that script calls on the proxy (`list.item(0)`) has the proxy as its `this`. The proxy has no native
//! data of its own, so [`wrap`](super::wrap) puts one own property on it that no script can read or name, a
//! property keyed by a private symbol that holds the target, and [`proxy_target`] reads it without the proxy's
//! traps (the proxy object is an ordinary object under its proxy data, and `JsObject::borrow` reads the
//! properties that the object has itself). So `unwrap_dom`, `wrapper_world` and `wrapper_realm` find the wrapper
//! behind the proxy without a context and without a trap call.
//!
//! # The proxy's invariants
//!
//! Boa checks the invariants of ECMAScript for every trap (a trap that reports a property that the target does
//! not have as not configurable, or an own key twice, is a `TypeError`). The properties that WebIDL gives these
//! objects are all configurable, and the target is extensible, so a trap may report them without the target
//! having them. The two places where an invariant bites are said where they are:
//!
//! - `Object.defineProperty(list, 0, { value: x, configurable: false })` on an object with an indexed setter
//!   calls the setter in WebIDL; here Boa refuses it, as it refuses any trap that returns `true` for a
//!   descriptor that makes a property that the target does not have not configurable. A descriptor that does
//!   not say `configurable: false` is fine.
//! - `Object.preventExtensions(list)` returns `false` (WebIDL's `[[PreventExtensions]]`), so it throws.
//!
//! # `DOMProxyShadowsResult`
//!
//! SpiderMonkey's `DOMProxyShadowsResult` is a hint to its compilers, which can skip a trap when the object does
//! not shadow a property. Boa has no such compiler, and the question that it answers (does the object itself
//! have this property, before the prototype chain is asked) is answered by the code below as it is asked:
//! [`named_property_visible`] is the whole of it. It is not needed.

use std::collections::HashSet;

pub use boa_engine::JsString;
use boa_engine::native_function::{NativeFunction, NativeFunctionPointer};
use boa_engine::object::builtins::JsArray;
use boa_engine::object::{FunctionObjectBuilder, JsObject, ObjectInitializer};
use boa_engine::property::{Attribute, PropertyDescriptor, PropertyKey};
use boa_engine::realm::Realm;
use boa_engine::{Context, JsResult, JsSymbol, JsValue, js_string};

use super::window_proxy::{HostWindow, host_window, window_checked_object};
use super::world::{ContextAccess, WorldData, set_world_proxy_handler};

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
/// generator writes (`BindingTables::<D>::PROXY`) and the two extended attributes that change what the traps do.
/// Each function gets the target of the proxy, the ordinary wrapper that has the DOM object.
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

/// The eight traps of an interface, as native functions of the generated glue.
#[derive(Clone, Copy)]
pub struct ProxyTraps {
    pub get: NativeFunctionPointer,
    pub set: NativeFunctionPointer,
    pub has: NativeFunctionPointer,
    pub get_own_property_descriptor: NativeFunctionPointer,
    pub define_property: NativeFunctionPointer,
    pub delete_property: NativeFunctionPointer,
    pub own_keys: NativeFunctionPointer,
    pub prevent_extensions: NativeFunctionPointer,
}

// --- The proxy and its target ------------------------------------------------------------------

thread_local! {
    /// The key of the one property that a proxy of a wrapper has itself. A symbol that no script has: it is
    /// made here, listed by no trap, and never passed to one.
    static TARGET: JsSymbol = JsSymbol::new(Some(js_string!("preck proxy target")))
        .expect("a symbol can be made");
}

fn target_key() -> PropertyKey {
    TARGET.with(|symbol| PropertyKey::from(symbol.clone()))
}

/// The target of `object`, if it is the proxy of a wrapper that [`make_proxy`] made, the wrapper behind it if it
/// is a `Location`, or the global object that it forwards to if it is a window proxy (`super::window_proxy`). No
/// trap runs.
pub fn proxy_target(object: &JsObject) -> Option<JsObject> {
    match host_window(object) {
        Some(HostWindow::Proxy(target)) => target,
        Some(HostWindow::Location(wrapper)) => Some(wrapper),
        None => proxy_data(object),
    }
}

/// What [`set_proxy_data`] put on the proxy `object`. No trap runs.
pub(super) fn proxy_data(object: &JsObject) -> Option<JsObject> {
    let descriptor = object.borrow().properties().get(&target_key())?;
    descriptor.value()?.as_object()
}

/// Puts `held` on `proxy` itself, under a key that no script has.
fn set_proxy_data(proxy: &JsObject, held: &JsObject) {
    proxy.insert_property(
        target_key(),
        PropertyDescriptor::builder()
            .value(held.clone())
            .writable(false)
            .enumerable(false)
            .configurable(false)
            .build(),
    );
}

/// A proxy for `target` with the interface's handler, with the one property that finds the target again.
pub(super) fn make_proxy(context: &mut Context, target: &JsObject, handler: &JsObject) -> JsObject {
    // An interface that is checked like a window (`Location`) has no `Proxy`.
    if let Some(object) = window_checked_object(context, handler, target) {
        return object;
    }
    let constructor = context.intrinsics().constructors().proxy().constructor();
    let proxy = constructor
        .construct(
            &[target.clone().into(), handler.clone().into()],
            None,
            context,
        )
        .expect("a proxy of an ordinary object with an ordinary handler");
    set_proxy_data(&proxy, target);
    proxy
}

/// The functions of `Reflect` that the traps hand a property to when it is not one of the interface's, taken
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

/// Makes the handler of an interface in the current world (the realm of `global`, which must be a world): an
/// ordinary object with the eight traps as functions of the realm, kept by the world under the interface's
/// prototype id, and what [`wrap`](super::wrap) gives each new object of the interface as the handler of its
/// proxy. Call it with the interface's other objects (`create_interface`), before an object of the interface can
/// be wrapped.
///
/// # Panics
/// If the realm is not a world.
pub fn create_proxy_handler(
    cx: &mut impl ContextAccess,
    prototype_id: u16,
    traps: &ProxyTraps,
) -> JsObject {
    let context = cx.boa_context();
    let realm: Realm = context.realm().clone();
    let handler = JsObject::with_null_proto();
    let rows: [(JsString, usize, NativeFunctionPointer); 8] = [
        (js_string!("get"), 3, traps.get),
        (js_string!("set"), 4, traps.set),
        (js_string!("has"), 2, traps.has),
        (
            js_string!("getOwnPropertyDescriptor"),
            2,
            traps.get_own_property_descriptor,
        ),
        (js_string!("defineProperty"), 3, traps.define_property),
        (js_string!("deleteProperty"), 2, traps.delete_property),
        (js_string!("ownKeys"), 1, traps.own_keys),
        (js_string!("preventExtensions"), 1, traps.prevent_extensions),
    ];
    for (name, length, function) in rows {
        let function = FunctionObjectBuilder::new(&realm, NativeFunction::from_fn_ptr(function))
            .length(length)
            .build();
        handler
            .create_data_property_or_throw(name, function, context)
            .expect("a new object takes properties");
    }
    set_world_proxy_handler(context, prototype_id, &handler);
    handler
}

// --- Keys and the properties that the interface has -------------------------------------------

/// The key of a trap's argument.
fn key_of(args: &[JsValue], context: &mut Context) -> JsResult<PropertyKey> {
    args.get(1)
        .cloned()
        .unwrap_or_default()
        .to_property_key(context)
}

fn target_of(args: &[JsValue]) -> JsObject {
    args.first()
        .and_then(JsValue::as_object)
        .expect("the target of a trap is an object")
}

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
        .expect("a proxy trap runs in a world's realm");
    world.reflect()
}

// --- The traps ---------------------------------------------------------------------------------

/// `[[Get]]` of a legacy platform object: the interface's property for an index or a name, and otherwise what
/// the ordinary object does (the target's own properties, then the prototype chain, with the proxy as the
/// receiver of a getter).
///
/// # Errors
/// What a getter of the interface throws.
pub fn get(args: &[JsValue], context: &mut Context, ops: &ProxyOperations) -> JsResult<JsValue> {
    let target = target_of(args);
    let key = key_of(args, context)?;
    if let Some((value, _)) = interface_property(context, &target, &key, ops)? {
        return Ok(value);
    }
    let receiver = args.get(2).cloned().unwrap_or_default();
    let reflect = reflect_of(context);
    reflect.get.call(
        &JsValue::undefined(),
        &[target.into(), key_value(&key), receiver],
        context,
    )
}

/// `[[GetOwnProperty]]`: a data property for the interface's index or name (configurable; enumerable, except
/// that a name of an interface with `[LegacyUnenumerableNamedProperties]` is not; writable if there is a
/// setter), and otherwise the target's own property.
///
/// # Errors
/// What a getter of the interface throws.
pub fn get_own_property_descriptor(
    args: &[JsValue],
    context: &mut Context,
    ops: &ProxyOperations,
) -> JsResult<JsValue> {
    let target = target_of(args);
    let key = key_of(args, context)?;
    if let Some((value, kind)) = interface_property(context, &target, &key, ops)? {
        let descriptor = PropertyDescriptor::builder()
            .value(value)
            .writable(writable(kind, ops))
            .enumerable(kind == Kind::Indexed || !ops.unenumerable_named_properties)
            .configurable(true)
            .build();
        return Ok(descriptor_object(context, &descriptor).into());
    }
    let own = target.borrow().properties().get(&key);
    Ok(match own {
        Some(descriptor) => descriptor_object(context, &descriptor).into(),
        None => JsValue::undefined(),
    })
}

/// `[[HasProperty]]`: the object's own and inherited properties, and the interface's index or name.
///
/// # Errors
/// What a getter of the interface throws.
pub fn has(args: &[JsValue], context: &mut Context, ops: &ProxyOperations) -> JsResult<JsValue> {
    let target = target_of(args);
    let key = key_of(args, context)?;
    if let (PropertyKey::Index(index), Some(getter)) = (&key, ops.indexed_getter) {
        if getter(context, &target, index.get())?.is_some() {
            return Ok(true.into());
        }
        // An index that the getter does not support can still be on the prototype chain, but is not a name.
        return Ok(target.has_property(key, context)?.into());
    }
    if target.has_property(key.clone(), context)? {
        return Ok(true.into());
    }
    if let (Some(getter), Some(name)) = (ops.named_getter, name_of(&key, ops)) {
        // Not on the object and not on its chain, so only the visibility of the override is left to ask.
        if ops.override_builtins || named_property_visible(context, &target, &key, ops)? {
            return Ok(getter(context, &target, &name)?.is_some().into());
        }
    }
    Ok(false.into())
}

/// `[[Set]]`: the setters of the interface when the receiver is the object itself, and otherwise the ordinary
/// algorithm. A property that the interface gives and that cannot be set (no setter) is refused.
///
/// # Errors
/// What a setter of the interface throws.
pub fn set(args: &[JsValue], context: &mut Context, ops: &ProxyOperations) -> JsResult<JsValue> {
    let target = target_of(args);
    let key = key_of(args, context)?;
    let value = args.get(2).cloned().unwrap_or_default();
    let receiver = args.get(3).cloned().unwrap_or_default();
    let same_object = receiver
        .as_object()
        .and_then(|receiver| proxy_target(&receiver))
        .is_some_and(|found| JsObject::equals(&found, &target));
    if same_object {
        if let (PropertyKey::Index(index), Some(setter)) = (&key, ops.indexed_setter) {
            setter(context, &target, index.get(), &value)?;
            return Ok(true.into());
        }
        if let (Some(setter), Some(name)) = (ops.named_setter, name_of(&key, ops)) {
            setter(context, &target, &name, &value)?;
            return Ok(true.into());
        }
    }
    if let Some((_, kind)) = interface_property(context, &target, &key, ops)? {
        // An own data property: not writable without a setter. With one, and a receiver that is another object,
        // the ordinary algorithm creates the property on the receiver.
        if !writable(kind, ops) {
            return Ok(false.into());
        }
        return Ok(match receiver.as_object() {
            Some(receiver) => receiver.create_data_property(key, value, context)?,
            None => false,
        }
        .into());
    }
    let reflect = reflect_of(context);
    reflect.set.call(
        &JsValue::undefined(),
        &[target.into(), key_value(&key), value, receiver],
        context,
    )
}

/// `[[DefineOwnProperty]]`: for an index that the interface has a getter for, the indexed setter is called with
/// the value of a data descriptor, and a descriptor of another kind, or no setter, refuses; for a name, the
/// named setter, or a refusal if the name is supported and there is none; anything else is defined on the target.
///
/// # Errors
/// What a setter of the interface throws.
pub fn define_property(
    args: &[JsValue],
    context: &mut Context,
    ops: &ProxyOperations,
) -> JsResult<JsValue> {
    let target = target_of(args);
    let key = key_of(args, context)?;
    let descriptor = args.get(2).cloned().unwrap_or_default();
    let descriptor_object = descriptor.as_object();
    let is_data = |context: &mut Context| -> JsResult<bool> {
        match &descriptor_object {
            Some(object) => Ok(!(object.has_property(js_string!("get"), context)? ||
                object.has_property(js_string!("set"), context)?)),
            None => Ok(true),
        }
    };
    let value_of = |context: &mut Context| -> JsResult<JsValue> {
        match &descriptor_object {
            Some(object) => object.get(js_string!("value"), context),
            None => Ok(JsValue::undefined()),
        }
    };
    if let (PropertyKey::Index(index), Some(_)) = (&key, ops.indexed_getter) {
        let Some(setter) = ops.indexed_setter else {
            return Ok(false.into());
        };
        if !is_data(context)? {
            return Ok(false.into());
        }
        let value = value_of(context)?;
        setter(context, &target, index.get(), &value)?;
        return Ok(true.into());
    }
    if let (Some(getter), Some(name)) = (ops.named_getter, name_of(&key, ops)) {
        // The object's own properties keep their names unless the interface overrides built-ins.
        if ops.override_builtins || !target.has_own_property(key.clone(), context)? {
            let supported = getter(context, &target, &name)?.is_some();
            let Some(setter) = ops.named_setter else {
                if supported {
                    return Ok(false.into());
                }
                return forward_define(args, context, &target, &key, descriptor);
            };
            if !is_data(context)? {
                return Ok(false.into());
            }
            let value = value_of(context)?;
            setter(context, &target, &name, &value)?;
            return Ok(true.into());
        }
    }
    forward_define(args, context, &target, &key, descriptor)
}

fn forward_define(
    _args: &[JsValue],
    context: &mut Context,
    target: &JsObject,
    key: &PropertyKey,
    descriptor: JsValue,
) -> JsResult<JsValue> {
    let reflect = reflect_of(context);
    reflect.define_property.call(
        &JsValue::undefined(),
        &[target.clone().into(), key_value(key), descriptor],
        context,
    )
}

/// `[[Delete]]`: a supported index (no indexed deleter: refused), a visible name (the named deleter, or refused
/// without one), and otherwise the target's own property, if it is configurable.
///
/// # Errors
/// What a deleter of the interface throws.
pub fn delete_property(
    args: &[JsValue],
    context: &mut Context,
    ops: &ProxyOperations,
) -> JsResult<JsValue> {
    let target = target_of(args);
    let key = key_of(args, context)?;
    if let (PropertyKey::Index(index), Some(getter)) = (&key, ops.indexed_getter) {
        return Ok(getter(context, &target, index.get())?.is_none().into());
    }
    if let (Some(getter), Some(name)) = (ops.named_getter, name_of(&key, ops)) &&
        named_property_visible(context, &target, &key, ops)? &&
        getter(context, &target, &name)?.is_some()
    {
        let Some(deleter) = ops.named_deleter else {
            return Ok(false.into());
        };
        deleter(context, &target, &name)?;
        return Ok(true.into());
    }
    let reflect = reflect_of(context);
    reflect.delete_property.call(
        &JsValue::undefined(),
        &[target.into(), key_value(&key)],
        context,
    )
}

/// `[[OwnPropertyKeys]]`: the indices, ascending, then the visible supported names, then the target's own keys
/// (the unforgeable members and what script put on the object).
///
/// # Errors
/// What `length` or the supported names throw.
pub fn own_keys(
    args: &[JsValue],
    context: &mut Context,
    ops: &ProxyOperations,
) -> JsResult<JsValue> {
    let target = target_of(args);
    let mut keys: Vec<JsValue> = Vec::new();
    if let (Some(_), Some(length)) = (ops.indexed_getter, ops.length) {
        for index in 0..length(context, &target)? {
            keys.push(JsString::from(index.to_string()).into());
        }
    }
    let mut seen: HashSet<JsString> = HashSet::new();
    if let (Some(_), Some(names)) = (ops.named_getter, ops.supported_names) {
        for name in names(context, &target)? {
            let key = PropertyKey::from(name.clone());
            // An index is not a name of an interface that has an indexed getter, and a name is listed once.
            if (matches!(key, PropertyKey::Index(_)) && ops.indexed_getter.is_some()) ||
                !seen.insert(name.clone()) ||
                !named_property_visible(context, &target, &key, ops)?
            {
                continue;
            }
            keys.push(name.into());
        }
    }
    for key in target.own_property_keys(context)? {
        keys.push(key_value(&key));
    }
    Ok(JsArray::from_iter(keys, context).into())
}

/// `[[PreventExtensions]]`: always `false`, so that `Object.preventExtensions`, `Object.seal` and
/// `Object.freeze` throw `TypeError` on one of these objects, as WebIDL says.
///
/// # Errors
/// None.
pub fn prevent_extensions(
    _args: &[JsValue],
    _context: &mut Context,
    _ops: &ProxyOperations,
) -> JsResult<JsValue> {
    Ok(false.into())
}
