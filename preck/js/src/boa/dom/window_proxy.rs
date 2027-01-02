// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The `WindowProxy` of a window on Boa: decision D3 of `docs/design/boa-swap/milestone-5.md`.
//!
//! It is an object whose internal methods are written here (our fork's topic `host-objects`, `Exotic`): HTML's
//! algorithms, with no `Proxy` and none of its invariants. The object stores nothing and has no prototype of its
//! own. Its data says which `Window`'s global object it forwards to now, so that a navigation can change that
//! while the object keeps its identity. It is the `this` and the `globalThis` of the window's realm, and every
//! value that would be the global object of a `Window` is this object instead ([`outer_object`]; SpiderMonkey's
//! `ToWindowProxyIfWindow`), also the `this` of a getter or setter of script that a name alone reaches (our fork's
//! topic `global-accessor-this`), so that script holds no global object of a window. The getters and setters of
//! the DOM get the global object there (`dom::interface`), so that a page that was left reads its own window by a
//! name alone.
//!
//! **It is the boundary between origins.** Every internal method, and every generated member that is called on a
//! window ([`check_window_access`]), first asks whether the realm that is current may reach the window: the realm
//! of the global itself may, and any other realm when the host's check ([`set_window_access_check`]) says so. With
//! no check set, no other realm may. The realm that is current in an internal method is that of the code that
//! asks. A window that is not one of this thread's is reached by no realm.
//!
//! **Which objects these are is decided in one place** ([`host_window`], by the type of the object's data): the
//! `this` check, the refusal of private elements, the realm of an object and `unwrap_dom` all ask it.
//!
//! So the host must not ask from the window's own realm on behalf of another page. `AutoRealm::new` and
//! `EnterRealm` do not enter the realm of a window proxy that the current realm may not reach, and a callback
//! interface object that is a window proxy is called in the realm of whoever gave it
//! (`script_bindings::callback`), as SpiderMonkey's wrapper is in that page's compartment.
//!
//! **The host follows a window proxy only after the check**, also where script gives one as an argument of an
//! interface type (`unwrap_dom_of_script`): the conversion fails for a window that may not be reached, and script
//! gets a `TypeError`.
//!
//! **A `Location` is checked the same way**: it is such an object too, in front of its ordinary wrapper
//! ([`create_window_checked_handler`]), and its window is the one in whose realm it was made. Which document a
//! `Location` stands for after a navigation is its members' own question (`location.rs` of `script`, which asks
//! for the entry settings object's origin).
//!
//! **What another origin gets** is what HTML says of a window or `Location` it may not reach:
//! `[[GetPrototypeOf]]` gives `null`, `[[SetPrototypeOf]]` is `SetImmutablePrototype`, `[[IsExtensible]]` gives
//! `true` and `[[PreventExtensions]]` `false`; the members that the host names ([`set_cross_origin_properties`]
//! for a window, [`create_window_checked_handler`] for a `Location`: HTML's `CrossOriginProperties`) are read,
//! written and called; a window's child frames are found by index, and by name where the child is of the window's
//! own origin ([`set_window_named_child_hook`]); `then`, `@@toStringTag`, `@@hasInstance` and
//! `@@isConcatSpreadable` are `undefined` (`CrossOriginPropertyFallback`). `ownKeys` names these and no other.
//! Everything else is a `SecurityError`.
//!
//! **Each such function is a function of the realm that asks**, never of the asked one, so that what it converts
//! and throws is of the asking realm. The object asked keeps one for each pair of (asking realm, name), so that
//! `other.postMessage === other.postMessage`; the asking realm is held weakly (a `WeakMap`), so that a window does
//! not keep alive every page that has asked it. What is kept for a window is the `Window`'s and not the proxy's:
//! after a navigation the new window makes new ones.
//!
//! **Child frames.** An array index is the name of a child frame, which the host's [`set_window_child_hook`]
//! gives: `window[0]` is read-only and enumerable, and no index can be set or defined on a window. To another
//! origin the indices among its keys are counted ([`set_window_child_count_hook`]), so that no window is made.
//!
//! A realm's `this` is made for the realms of `Window`s only (`Globals::WINDOW`): a worker's global is its own
//! `this`. The `WindowProxy` of a browsing context whose page is in another script thread is an object of the same
//! kind ([`new_window_proxy_object`]): it points at the global object of a `DissimilarOriginWindow`, which every
//! realm is another origin to. When its browsing context navigates to a page of this thread, the realm of that page
//! takes it for its `this` ([`reuse_window_proxy`]): what another page holds and the frame's `window` are one
//! object, whichever of the two came first.

use std::cell::Cell;

use boa_engine::native_function::{NativeFunction, NativeFunctionPointer};
use boa_engine::object::builtins::JsWeakMap;
use boa_engine::object::host::{self, Exotic, HostExotic};
use boa_engine::object::{FunctionObjectBuilder, JsObject};
use boa_engine::property::{PropertyDescriptor, PropertyKey};
use boa_engine::{
    Context, JsError, JsNativeError, JsResult, JsString, JsSymbol, JsValue, js_string,
};
use boa_gc::{Finalize, GcRefCell, Trace};

use super::world::{ContextAccess, set_world_proxy_handler};
use super::wrap::own_wrapper_realm;
use crate::boa::context::JSContext;
use crate::boa::gc::HandleObject;
use crate::boa::jsapi::JSObject;
use crate::boa::object::{object_from_raw, object_to_raw};
use crate::boa::value::set_pending;

/// The data of a window proxy's object.
#[derive(Trace, Finalize)]
pub(super) struct WindowProxyData {
    /// The global object of the `Window` that the proxy forwards to.
    target: GcRefCell<Option<JsObject>>,
    /// Whether a `WindowProxy` has taken the proxy (`window_proxy_object`).
    #[unsafe_ignore_trace]
    taken: Cell<bool>,
}

/// The data of a `Location`'s object.
#[derive(Trace, Finalize)]
pub(super) struct LocationData {
    /// The ordinary wrapper, with the DOM object and the object's own properties.
    wrapper: JsObject,
    /// What realms of other origins reach.
    cross_origin: CrossOriginMembers,
}

/// What a world keeps as the "handler" of an interface whose objects are checked like a window (`Location`).
#[derive(Trace, Finalize, boa_engine::JsData)]
struct WindowChecked {
    #[unsafe_ignore_trace]
    properties: &'static [CrossOriginProperty],
    /// `%Object.prototype.valueOf%`, taken before script ran in the realm.
    value_of: JsValue,
}

/// What an object that stands in front of a window holds.
pub(super) enum HostWindow {
    /// A window proxy, with the global object that it forwards to.
    Proxy(Option<JsObject>),
    /// A `Location`, with its ordinary wrapper.
    Location(JsObject),
}

/// Whether `object` is a window proxy or a `Location`, and what it holds. The one place that decides it. No
/// script runs.
pub(super) fn host_window(object: &JsObject) -> Option<HostWindow> {
    if let Some(data) = object.downcast_ref::<Exotic<WindowProxyData>>() {
        return Some(HostWindow::Proxy(data.host().target.borrow().clone()));
    }
    let data = object.downcast_ref::<Exotic<LocationData>>()?;
    Some(HostWindow::Location(data.host().wrapper.clone()))
}

/// A new window proxy's object. `taken` says that a `WindowProxy` has it from the start.
fn window_object(target: Option<JsObject>, taken: bool) -> JsObject {
    Exotic::object(
        None,
        WindowProxyData {
            target: GcRefCell::new(target),
            taken: Cell::new(taken),
        },
    )
}

/// The `Location` object in front of `wrapper`, if `handler` is that of an interface that is checked like a window.
/// The current realm is the wrapper's: what is made here has its prototypes.
pub(super) fn window_checked_object(
    ctx: &mut Context,
    handler: &JsObject,
    wrapper: &JsObject,
) -> Option<JsObject> {
    let (properties, value_of) = {
        let checked = handler.downcast_ref::<WindowChecked>()?;
        (checked.properties, checked.value_of.clone())
    };
    // HTML's `[[DefaultProperties]]`, so that script cannot make a `Location` a primitive by a way of its own.
    for (key, value) in [
        (PropertyKey::from(js_string!("valueOf")), value_of),
        (
            PropertyKey::from(JsSymbol::to_primitive()),
            JsValue::undefined(),
        ),
    ] {
        wrapper.insert_property(
            key,
            PropertyDescriptor::builder()
                .value(value)
                .writable(false)
                .enumerable(false)
                .configurable(false)
                .build(),
        );
    }
    Some(Exotic::object(
        None,
        LocationData {
            wrapper: wrapper.clone(),
            cross_origin: CrossOriginMembers {
                properties,
                made: JsWeakMap::new(ctx),
            },
        },
    ))
}

/// What a realm that `reflect_as_window_global` made has in its host data: its global object and the proxy that
/// is its `this`.
#[derive(Trace, Finalize, boa_engine::JsData)]
struct WindowRealm {
    global: JsObject,
    proxy: JsObject,
}

/// The `this` of a window's realm that is being made.
pub(crate) struct WindowThis {
    /// The proxy.
    pub(crate) proxy: JsObject,
    /// Whether it is new, and so forwards to nothing yet.
    new: bool,
}

/// Makes the `this` of a window's realm that is about to be made. It gets its target when the realm exists
/// ([`install_window_this`]).
pub(super) fn new_window_this() -> WindowThis {
    WindowThis {
        proxy: window_object(None, false),
        new: true,
    }
}

/// The `this` for the next window's realm when it is an existing proxy (a browsing context that navigates keeps
/// its `WindowProxy`, and the new `Window`'s realm has it as its `this`). Also the object of a `WindowProxy` that
/// was made for a page of another script thread ([`new_window_proxy_object`]), when the browsing context comes to
/// this one. `None` if `proxy` is not the object of a window proxy.
pub(super) fn existing_window_this(proxy: JsObject) -> Option<WindowThis> {
    proxy
        .is::<Exotic<WindowProxyData>>()
        .then_some(WindowThis { proxy, new: false })
}

/// Records in the realm that is current (the new one, before any script has run in it) that `this.proxy` is its
/// `this`. A new proxy forwards to `global`; an existing one forwards where it did until
/// [`set_window_proxy_target`] says otherwise.
pub(super) fn install_window_this(ctx: &mut Context, this: WindowThis, global: &JsObject) {
    if this.new {
        set_target(&this.proxy, global.clone());
    }
    let replaced = ctx.realm().host_defined_mut().insert(WindowRealm {
        global: global.clone(),
        proxy: this.proxy,
    });
    assert!(
        replaced.is_none(),
        "the realm has an object for a window proxy already"
    );
}

fn set_target(proxy: &JsObject, global: JsObject) {
    let data = proxy
        .downcast_ref::<Exotic<WindowProxyData>>()
        .expect("the object is not a window proxy's");
    *data.host().target.borrow_mut() = Some(global);
}

/// The `WindowRealm` of the realm of `object`, if `object` is the global object of a window.
fn realm_of_window_global(object: &JsObject) -> Option<JsObject> {
    // Not `wrapper_realm`: every object that goes to script comes through here, and a global is no proxy.
    let realm = own_wrapper_realm(object)?;
    let host = realm.host_defined();
    let window = host.get::<WindowRealm>()?;
    JsObject::equals(&window.global, object).then(|| window.proxy.clone())
}

/// `object` as script is to see it: the window proxy for the global object of a window, any other object as it is.
pub(crate) fn outer_object(object: JsObject) -> JsObject {
    realm_of_window_global(&object).unwrap_or(object)
}

/// The host's answer to whether the current realm may reach the window whose global object is `target`, which is
/// not the current realm's: `Ok`, or the exception to throw, made in the current realm. `None` is a window that is
/// not one of this thread's, which no realm may reach.
pub type WindowAccessCheck = fn(&mut Context, Option<&JsObject>) -> JsResult<()>;

thread_local! {
    static ACCESS_CHECK: Cell<Option<WindowAccessCheck>> = const { Cell::new(None) };
}

/// Sets the host's check for this thread. Until it is called, a window is reached from its own realm only.
pub fn set_window_access_check(check: WindowAccessCheck) {
    ACCESS_CHECK.set(Some(check));
}

/// Whether the current realm may reach the window whose global object is `window`, `None` for a window that is not
/// one of this thread's.
fn may_access(ctx: &mut Context, window: Option<&JsObject>) -> JsResult<()> {
    if window.is_some_and(|global| JsObject::equals(&ctx.global_object(), global)) {
        return Ok(());
    }
    match ACCESS_CHECK.get() {
        Some(check) => check(ctx, window),
        None => Err(type_error(ctx, "this window may not be reached from here")),
    }
}

/// A `TypeError` of the realm that is current now, wherever it is caught.
pub(crate) fn type_error(ctx: &mut Context, message: &'static str) -> JsError {
    let error = JsNativeError::typ().with_message(message).into_opaque(ctx);
    JsError::from_opaque(error.into())
}

/// The global object of the window in whose realm the wrapper `object` was made, if that is a window's.
fn window_of_wrapper(object: &JsObject) -> Option<JsObject> {
    let realm = own_wrapper_realm(object)?;
    let host = realm.host_defined();
    host.get::<WindowRealm>()
        .map(|window| window.global.clone())
}

/// `global`, if it is the global object of a window of this thread (and not that of a `DissimilarOriginWindow`).
fn local_window(global: JsObject) -> Option<JsObject> {
    realm_of_window_global(&global).is_some().then_some(global)
}

/// The window that says who may use `object`, if `object` is a window proxy or a `Location`: its global object,
/// or `None` for a window that no realm reaches.
fn guarded_window(object: &JsObject) -> Option<Option<JsObject>> {
    Some(match host_window(object)? {
        HostWindow::Proxy(target) => target.and_then(local_window),
        HostWindow::Location(wrapper) => window_of_wrapper(&wrapper),
    })
}

/// Whether `object` is a window proxy or a `Location`. `realm_of` does not follow a chain of prototypes past one,
/// and it can be given no private element.
pub(crate) fn is_window_guarded(object: &JsObject) -> bool {
    host_window(object).is_some()
}

/// Says that the objects of the interface `proto_id` in the current world are ones that only a realm that may
/// reach their window may use (`Location`): each that [`wrap`](super::wrap) makes after this is checked as a
/// window proxy is. `properties` are what a realm of another origin reaches all the same. Call it before an object
/// of the interface can be wrapped, and before script has run in the realm.
///
/// # Panics
/// If the realm is not a world.
pub fn create_window_checked_handler(
    cx: &mut impl ContextAccess,
    proto_id: u16,
    properties: &'static [CrossOriginProperty],
) {
    let ctx = cx.boa_context();
    let value_of = ctx
        .intrinsics()
        .constructors()
        .object()
        .prototype()
        .get(js_string!("valueOf"), ctx)
        .expect("`Object.prototype` of a realm that no script has run in");
    let handler = JsObject::from_proto_and_data(
        None::<JsObject>,
        WindowChecked {
            properties,
            value_of,
        },
    )
    .upcast();
    set_world_proxy_handler(cx, proto_id, &handler);
}

/// What the generated members do with their `this` before they run: if it is a window proxy, a `Location` or the
/// global object of a window, the realm that is current (the member's own) must be allowed to reach that window.
/// `false`, with the exception of the check pending, if it is not.
pub fn check_window_access(cx: &mut JSContext, object: &JsObject) -> bool {
    match access_to(cx.boa_context(), object) {
        Ok(()) => true,
        Err(error) => {
            set_pending(cx, error);
            false
        },
    }
}

fn access_to(ctx: &mut Context, object: &JsObject) -> JsResult<()> {
    if let Some(window) = guarded_window(object) {
        return may_access(ctx, window.as_ref());
    }
    if realm_of_window_global(object).is_some() {
        return may_access(ctx, Some(object));
    }
    Ok(())
}

/// The first step of every internal method: the object to forward to, if the current realm may reach the window,
/// and otherwise the exception that says that it may not. No borrow of the object is held afterwards, since what
/// is forwarded to can run script that navigates.
fn reach(object: &JsObject, ctx: &mut Context) -> JsResult<JsObject> {
    let (window, forward) = match host_window(object) {
        Some(HostWindow::Proxy(target)) => {
            let window = target.and_then(local_window);
            (window.clone(), window)
        },
        Some(HostWindow::Location(wrapper)) => (window_of_wrapper(&wrapper), Some(wrapper)),
        None => (None, None),
    };
    may_access(ctx, window.as_ref())?;
    match forward {
        Some(forward) if window.is_some() => Ok(forward),
        // A check that lets a realm reach a window that is not there.
        _ => Err(type_error(ctx, "this window is not one of this thread's")),
    }
}

/// A member of a window or a `Location` that a realm of another origin reaches (HTML's `CrossOriginProperties`).
pub struct CrossOriginProperty {
    /// The name of the property.
    pub name: &'static str,
    /// What it is.
    pub kind: CrossOriginKind,
}

/// What a [`CrossOriginProperty`] is. None of its functions refuses a `this` of another origin.
pub enum CrossOriginKind {
    /// An operation, with its `length`.
    Operation {
        length: usize,
        function: NativeFunctionPointer,
    },
    /// An attribute: the getter and the setter that another origin is given.
    Attribute {
        get: Option<NativeFunctionPointer>,
        set: Option<NativeFunctionPointer>,
    },
}

/// What an object keeps for realms of other origins (HTML's `[[CrossOriginPropertyDescriptorMap]]`): a window's in
/// the realm of its global object, a `Location`'s in itself.
#[derive(Clone, Trace, Finalize, boa_engine::JsData)]
struct CrossOriginMembers {
    #[unsafe_ignore_trace]
    properties: &'static [CrossOriginProperty],
    /// From the global object of an asking realm to an object, which script never holds, with the descriptors that
    /// were made for that realm.
    made: JsWeakMap,
}

/// Says which members of the window whose global object is `global` a realm of another origin reaches.
///
/// # Panics
/// If `global` is not the global object of a realm that was made for a DOM object.
pub fn set_cross_origin_properties(
    cx: &mut impl ContextAccess,
    global: HandleObject<'_>,
    properties: &'static [CrossOriginProperty],
) {
    let global = std::ptr::NonNull::new(global.get()).expect("the global is not null");
    // SAFETY: the handle holds a live object.
    let global = unsafe { object_from_raw(global) };
    let realm = own_wrapper_realm(&global).expect("the global object of a window has a realm");
    let made = JsWeakMap::new(cx.boa_context());
    realm
        .host_defined_mut()
        .insert(CrossOriginMembers { properties, made });
}

/// The `WeakMap` of what the window whose global object is `global` made for realms of other origins, for a test:
/// null if [`set_cross_origin_properties`] was not called for it. Script never holds it.
///
/// # Panics
/// If `global` is not the global object of a window.
pub(super) fn cross_origin_map(global: HandleObject<'_>) -> *mut JSObject {
    let global = std::ptr::NonNull::new(global.get()).expect("the global is not null");
    // SAFETY: the handle holds a live object.
    let global = unsafe { object_from_raw(global) };
    let realm = own_wrapper_realm(&global).expect("the global object of a window has a realm");
    let host = realm.host_defined();
    host.get::<CrossOriginMembers>()
        .and_then(|members| JsValue::from(members.made.clone()).as_object())
        .map_or(std::ptr::null_mut(), |map| object_to_raw(&map))
}

/// What `object`, a window proxy or a `Location`, keeps for other origins.
fn cross_origin_members(object: &JsObject) -> Option<CrossOriginMembers> {
    if let Some(data) = object.downcast_ref::<Exotic<LocationData>>() {
        return Some(data.host().cross_origin.clone());
    }
    // Also the window of another script thread, which has no `WindowRealm`.
    let realm = own_wrapper_realm(&proxied_global(object)?)?;
    let host = realm.host_defined();
    host.get::<CrossOriginMembers>().cloned()
}

/// A function of the current realm for a member of another origin's object.
fn asking_function(
    ctx: &mut Context,
    name: &str,
    length: usize,
    function: NativeFunctionPointer,
) -> JsObject {
    FunctionObjectBuilder::new(ctx.realm(), NativeFunction::from_fn_ptr(function))
        .name(JsString::from(name))
        .length(length)
        .build()
        .into()
}

/// The descriptor that the current realm, which may not reach `object`, gets for `key`, if `key` names a member
/// that other origins reach.
fn cross_origin_member(
    object: &JsObject,
    key: &PropertyKey,
    ctx: &mut Context,
) -> JsResult<Option<PropertyDescriptor>> {
    let PropertyKey::String(name) = key else {
        return Ok(None);
    };
    let Some(members) = cross_origin_members(object) else {
        return Ok(None);
    };
    let Some(property) = members
        .properties
        .iter()
        .find(|property| *name == property.name)
    else {
        return Ok(None);
    };

    let asking = ctx.global_object();
    let descriptors = match members.made.get(&asking, ctx)?.as_object() {
        Some(descriptors) => descriptors,
        None => {
            let descriptors = JsObject::with_null_proto();
            members.made.set(&asking, descriptors.clone().into(), ctx)?;
            descriptors
        },
    };
    if let Some(found) = descriptors.borrow().properties().get(key) {
        return Ok(Some(found));
    }
    let builder = PropertyDescriptor::builder()
        .enumerable(false)
        .configurable(true);
    let descriptor = match property.kind {
        CrossOriginKind::Operation { length, function } => builder
            .value(asking_function(ctx, property.name, length, function))
            .writable(false)
            .build(),
        CrossOriginKind::Attribute { get, set } => {
            let get =
                get.map(|get| asking_function(ctx, &format!("get {}", property.name), 0, get));
            let set =
                set.map(|set| asking_function(ctx, &format!("set {}", property.name), 1, set));
            builder
                .get(get.map_or_else(JsValue::undefined, JsValue::from))
                .set(set.map_or_else(JsValue::undefined, JsValue::from))
                .build()
        },
    };
    descriptors.insert_property(key.clone(), descriptor.clone());
    Ok(Some(descriptor))
}

/// A read-only property whose value is a child's window proxy.
fn child_descriptor(child: JsValue, enumerable: bool) -> PropertyDescriptor {
    PropertyDescriptor::builder()
        .value(child)
        .writable(false)
        .enumerable(enumerable)
        .configurable(true)
        .build()
}

/// What a window or `Location` of another origin has as its own property `key`: a child frame by its index, a
/// member for other origins, a child frame by its name, or what [`cross_origin_fallback`] says.
fn cross_origin_property(
    object: &JsObject,
    key: &PropertyKey,
    denied: &JsError,
    ctx: &mut Context,
) -> JsResult<PropertyDescriptor> {
    let window = proxied_global(object);
    if let (Some(window), Some(index)) = (&window, array_index(key)) {
        return match child_window(ctx, window, index)? {
            Some(child) => Ok(child_descriptor(child, true)),
            None => Err(denied.clone()),
        };
    }
    if let Some(descriptor) = cross_origin_member(object, key, ctx)? {
        return Ok(descriptor);
    }
    if let (Some(window), PropertyKey::String(name)) = (&window, key) &&
        let Some(child) = named_child_window(ctx, window, name)?
    {
        return Ok(child_descriptor(child, false));
    }
    cross_origin_fallback(key, denied)
}

/// HTML's `CrossOriginGet`.
fn cross_origin_get(
    object: &JsObject,
    key: &PropertyKey,
    receiver: &JsValue,
    denied: &JsError,
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let descriptor = cross_origin_property(object, key, denied, ctx)?;
    if let Some(value) = descriptor.value() {
        return Ok(value.clone());
    }
    match descriptor.get().and_then(JsValue::as_object) {
        Some(getter) => getter.call(receiver, &[], ctx),
        None => Err(denied.clone()),
    }
}

/// HTML's `CrossOriginSet`.
fn cross_origin_set(
    object: &JsObject,
    key: &PropertyKey,
    value: JsValue,
    receiver: &JsValue,
    denied: JsError,
    ctx: &mut Context,
) -> JsResult<bool> {
    let descriptor = cross_origin_property(object, key, &denied, ctx)?;
    match descriptor.set().and_then(JsValue::as_object) {
        Some(setter) => setter.call(receiver, &[value], ctx).map(|_| true),
        None => Err(denied),
    }
}

/// HTML's `CrossOriginOwnPropertyKeys`, after a window's child frame indices.
fn cross_origin_own_keys(object: &JsObject, ctx: &mut Context) -> JsResult<Vec<PropertyKey>> {
    let mut keys = Vec::new();
    if let Some(window) = proxied_global(object) {
        // The count, where the host has one: asking for each window would make them all.
        if let Some(count) = CHILD_COUNT_HOOK.get() {
            keys.extend((0..count(ctx, &window)?).map(PropertyKey::from));
        } else {
            for index in 0..u32::MAX {
                if child_window(ctx, &window, index)?.is_none() {
                    break;
                }
                keys.push(PropertyKey::from(index));
            }
        }
    }
    if let Some(members) = cross_origin_members(object) {
        keys.extend(
            members
                .properties
                .iter()
                .map(|property| PropertyKey::from(JsString::from(property.name))),
        );
    }
    keys.push(PropertyKey::from(js_string!("then")));
    keys.extend(
        [
            JsSymbol::to_string_tag(),
            JsSymbol::has_instance(),
            JsSymbol::is_concat_spreadable(),
        ]
        .map(PropertyKey::from),
    );
    Ok(keys)
}

/// HTML's `CrossOriginPropertyFallback`: whether `key` is one that reads as `undefined` on a window of another
/// origin.
fn is_cross_origin_fallback(key: &PropertyKey) -> bool {
    match key {
        PropertyKey::String(name) => *name == js_string!("then"),
        PropertyKey::Symbol(symbol) => [
            JsSymbol::to_string_tag(),
            JsSymbol::has_instance(),
            JsSymbol::is_concat_spreadable(),
        ]
        .contains(symbol),
        PropertyKey::Index(_) => false,
    }
}

fn cross_origin_fallback(key: &PropertyKey, denied: &JsError) -> JsResult<PropertyDescriptor> {
    if !is_cross_origin_fallback(key) {
        return Err(denied.clone());
    }
    Ok(PropertyDescriptor::builder()
        .value(JsValue::undefined())
        .writable(false)
        .enumerable(false)
        .configurable(true)
        .build())
}

/// HTML's `SetImmutablePrototype`: only the prototype that the object has.
pub(super) fn set_immutable_prototype(
    current: Option<JsObject>,
    prototype: Option<JsObject>,
) -> JsResult<bool> {
    Ok(match (current, prototype) {
        (Some(current), Some(prototype)) => JsObject::equals(&current, &prototype),
        (current, prototype) => current.is_none() && prototype.is_none(),
    })
}

/// The index that `key` is, if it is an array index.
fn array_index(key: &PropertyKey) -> Option<u32> {
    match key {
        PropertyKey::Index(index) => Some(index.get()),
        _ => None,
    }
}

/// The internal methods that a window proxy and a `Location` have in common (HTML's
/// `[[GetPrototypeOf]]` to `[[PreventExtensions]]` of both).
macro_rules! prototype_and_extensibility {
    () => {
        fn get_prototype_of(object: &JsObject, ctx: &mut Context) -> JsResult<Option<JsObject>> {
            match reach(object, ctx) {
                Ok(forward) => host::get_prototype_of(&forward, ctx),
                Err(_) => Ok(None),
            }
        }

        fn set_prototype_of(
            object: &JsObject,
            prototype: Option<JsObject>,
            ctx: &mut Context,
        ) -> JsResult<bool> {
            let current = Self::get_prototype_of(object, ctx)?;
            set_immutable_prototype(current, prototype)
        }

        fn is_extensible(_: &JsObject, _: &mut Context) -> JsResult<bool> {
            Ok(true)
        }

        fn prevent_extensions(_: &JsObject, _: &mut Context) -> JsResult<bool> {
            Ok(false)
        }
    };
}

impl HostExotic for WindowProxyData {
    prototype_and_extensibility!();

    fn get_own_property(
        object: &JsObject,
        key: &PropertyKey,
        ctx: &mut Context,
    ) -> JsResult<Option<PropertyDescriptor>> {
        let window = match reach(object, ctx) {
            Ok(window) => window,
            Err(denied) => return cross_origin_property(object, key, &denied, ctx).map(Some),
        };
        let Some(index) = array_index(key) else {
            return host::get_own_property(&window, key, ctx);
        };
        Ok(child_window(ctx, &window, index)?.map(|child| {
            PropertyDescriptor::builder()
                .value(child)
                .writable(false)
                .enumerable(true)
                .configurable(true)
                .build()
        }))
    }

    fn define_own_property(
        object: &JsObject,
        key: &PropertyKey,
        descriptor: PropertyDescriptor,
        ctx: &mut Context,
    ) -> JsResult<bool> {
        let window = reach(object, ctx)?;
        if array_index(key).is_some() {
            return Ok(false);
        }
        host::define_own_property(&window, key, descriptor, ctx)
    }

    fn has_property(object: &JsObject, key: &PropertyKey, ctx: &mut Context) -> JsResult<bool> {
        let window = match reach(object, ctx) {
            Ok(window) => window,
            Err(denied) => return cross_origin_property(object, key, &denied, ctx).map(|_| true),
        };
        if let Some(index) = array_index(key) &&
            child_window(ctx, &window, index)?.is_some()
        {
            return Ok(true);
        }
        host::has_property(&window, key, ctx)
    }

    fn get(
        object: &JsObject,
        key: &PropertyKey,
        receiver: JsValue,
        ctx: &mut Context,
    ) -> JsResult<JsValue> {
        let window = match reach(object, ctx) {
            Ok(window) => window,
            Err(denied) => return cross_origin_get(object, key, &receiver, &denied, ctx),
        };
        if let Some(index) = array_index(key) &&
            let Some(child) = child_window(ctx, &window, index)?
        {
            return Ok(child);
        }
        host::get(&window, key, receiver, ctx)
    }

    fn set(
        object: &JsObject,
        key: PropertyKey,
        value: JsValue,
        receiver: JsValue,
        ctx: &mut Context,
    ) -> JsResult<bool> {
        let window = match reach(object, ctx) {
            Ok(window) => window,
            Err(denied) => {
                return cross_origin_set(object, &key, value, &receiver, denied, ctx);
            },
        };
        if array_index(&key).is_some() {
            return Ok(false);
        }
        host::set(&window, key, value, receiver, ctx)
    }

    fn delete(object: &JsObject, key: &PropertyKey, ctx: &mut Context) -> JsResult<bool> {
        let window = reach(object, ctx)?;
        if let Some(index) = array_index(key) {
            return Ok(child_window(ctx, &window, index)?.is_none());
        }
        host::delete(&window, key, ctx)
    }

    /// The indices of the child frames, then the global object's own keys.
    fn own_property_keys(object: &JsObject, ctx: &mut Context) -> JsResult<Vec<PropertyKey>> {
        let window = match reach(object, ctx) {
            Ok(window) => window,
            Err(_) => return cross_origin_own_keys(object, ctx),
        };
        let mut keys = Vec::new();
        for index in 0..u32::MAX {
            if child_window(ctx, &window, index)?.is_none() {
                break;
            }
            keys.push(PropertyKey::from(index));
        }
        keys.extend(host::own_property_keys(&window, ctx)?);
        Ok(keys)
    }

    /// The names of the interfaces that the window has not made yet. `own_property_keys` gives them only to a realm
    /// that may reach the window; any other one has names that a window defines itself.
    fn is_late_name(object: &JsObject, key: &PropertyKey) -> bool {
        match host_window(object) {
            Some(HostWindow::Proxy(target)) => target
                .and_then(local_window)
                .is_some_and(|window| host::is_late_name(&window, key)),
            _ => false,
        }
    }
}

impl HostExotic for LocationData {
    prototype_and_extensibility!();

    fn get_own_property(
        object: &JsObject,
        key: &PropertyKey,
        ctx: &mut Context,
    ) -> JsResult<Option<PropertyDescriptor>> {
        match reach(object, ctx) {
            Ok(wrapper) => host::get_own_property(&wrapper, key, ctx),
            Err(denied) => cross_origin_property(object, key, &denied, ctx).map(Some),
        }
    }

    fn define_own_property(
        object: &JsObject,
        key: &PropertyKey,
        descriptor: PropertyDescriptor,
        ctx: &mut Context,
    ) -> JsResult<bool> {
        let wrapper = reach(object, ctx)?;
        host::define_own_property(&wrapper, key, descriptor, ctx)
    }

    fn has_property(object: &JsObject, key: &PropertyKey, ctx: &mut Context) -> JsResult<bool> {
        match reach(object, ctx) {
            Ok(wrapper) => host::has_property(&wrapper, key, ctx),
            Err(denied) => cross_origin_property(object, key, &denied, ctx).map(|_| true),
        }
    }

    fn get(
        object: &JsObject,
        key: &PropertyKey,
        receiver: JsValue,
        ctx: &mut Context,
    ) -> JsResult<JsValue> {
        match reach(object, ctx) {
            Ok(wrapper) => host::get(&wrapper, key, receiver, ctx),
            Err(denied) => cross_origin_get(object, key, &receiver, &denied, ctx),
        }
    }

    fn set(
        object: &JsObject,
        key: PropertyKey,
        value: JsValue,
        receiver: JsValue,
        ctx: &mut Context,
    ) -> JsResult<bool> {
        match reach(object, ctx) {
            Ok(wrapper) => host::set(&wrapper, key, value, receiver, ctx),
            Err(denied) => cross_origin_set(object, &key, value, &receiver, denied, ctx),
        }
    }

    fn delete(object: &JsObject, key: &PropertyKey, ctx: &mut Context) -> JsResult<bool> {
        let wrapper = reach(object, ctx)?;
        host::delete(&wrapper, key, ctx)
    }

    fn own_property_keys(object: &JsObject, ctx: &mut Context) -> JsResult<Vec<PropertyKey>> {
        match reach(object, ctx) {
            Ok(wrapper) => host::own_property_keys(&wrapper, ctx),
            Err(_) => cross_origin_own_keys(object, ctx),
        }
    }
}

/// The host's answer to which child frame of the window whose global object is `target` has the index `index`:
/// the object of its `WindowProxy`, or `None` if the window has no child at that index.
pub type WindowChildHook = fn(&mut Context, &JsObject, u32) -> JsResult<Option<*mut JSObject>>;

thread_local! {
    static CHILD_HOOK: Cell<Option<WindowChildHook>> = const { Cell::new(None) };
}

/// Sets the host's answer for this thread. Until it is called, no window has child frames.
pub fn set_window_child_hook(hook: WindowChildHook) {
    CHILD_HOOK.set(Some(hook));
}

/// The host's answer to how many child frames the window whose global object is `target` has.
pub type WindowChildCountHook = fn(&mut Context, &JsObject) -> JsResult<u32>;

thread_local! {
    static CHILD_COUNT_HOOK: Cell<Option<WindowChildCountHook>> = const { Cell::new(None) };
}

/// Sets the host's answer for this thread. Until it is called, the keys of a window of another origin are
/// those indices at which the child hook gives a window.
pub fn set_window_child_count_hook(hook: WindowChildCountHook) {
    CHILD_COUNT_HOOK.set(Some(hook));
}

fn child_window(ctx: &mut Context, global: &JsObject, index: u32) -> JsResult<Option<JsValue>> {
    let Some(hook) = CHILD_HOOK.get() else {
        return Ok(None);
    };
    Ok(hook(ctx, global, index)?
        .and_then(std::ptr::NonNull::new)
        // SAFETY: the host gives a live object, and no script has run since.
        .map(|child| unsafe { object_from_raw(child) }.into()))
}

/// The host's answer to which child frame of the window whose global object is `target` another origin finds by
/// `name` (HTML's "document-tree child navigable target name property set"): the object of its `WindowProxy`, or
/// `None`.
pub type WindowNamedChildHook =
    fn(&mut Context, &JsObject, &JsString) -> JsResult<Option<*mut JSObject>>;

thread_local! {
    static NAMED_CHILD_HOOK: Cell<Option<WindowNamedChildHook>> = const { Cell::new(None) };
}

/// Sets the host's answer for this thread. Until it is called, no child frame is found by name.
pub fn set_window_named_child_hook(hook: WindowNamedChildHook) {
    NAMED_CHILD_HOOK.set(Some(hook));
}

fn named_child_window(
    ctx: &mut Context,
    global: &JsObject,
    name: &JsString,
) -> JsResult<Option<JsValue>> {
    let Some(hook) = NAMED_CHILD_HOOK.get() else {
        return Ok(None);
    };
    Ok(hook(ctx, global, name)?
        .and_then(std::ptr::NonNull::new)
        // SAFETY: the host gives a live object, and no script has run since.
        .map(|child| unsafe { object_from_raw(child) }.into()))
}

/// The window proxy that is the `this` of the current realm, which `reflect_as_window_global` made or was given:
/// the object that the `WindowProxy` of the realm's window is. SpiderMonkey's `NewWindowProxy` makes the object;
/// here the realm did.
///
/// # Panics
/// If the current realm is not that of a window's global, or a `WindowProxy` has taken the object already (a
/// browsing context has one).
pub fn window_proxy_object(cx: &mut impl ContextAccess) -> *mut JSObject {
    let ctx = cx.boa_context();
    let proxy = {
        let host = ctx.realm().host_defined();
        host.get::<WindowRealm>()
            .expect(
                "the current realm is not that of a window's global (`reflect_as_window_global`)",
            )
            .proxy
            .clone()
    };
    let data = proxy
        .downcast_ref::<Exotic<WindowProxyData>>()
        .expect("the realm's this is a window proxy");
    assert!(
        !data.host().taken.replace(true),
        "a WindowProxy has taken the realm's this already"
    );
    object_to_raw(&proxy)
}

/// A window proxy's object that is no realm's `this` yet, pointed at the global object `window`. It is what the
/// `WindowProxy` of a browsing context of another script thread is (SpiderMonkey's `NewWindowProxy` over a
/// `DissimilarOriginWindow`). When the browsing context navigates to a page of this thread, the new realm has it
/// as its `this` ([`reuse_window_proxy`]) and [`set_window_proxy_target`] points it at the `Window`.
///
/// # Panics
/// If `window` is null.
pub fn new_window_proxy_object(window: HandleObject<'_>) -> *mut JSObject {
    let window = std::ptr::NonNull::new(window.get()).expect("the window is not null");
    // SAFETY: the handle holds a live object.
    let window = unsafe { object_from_raw(window) };
    object_to_raw(&window_object(Some(window), true))
}

/// The global object that `object` points at, if it is a window proxy's object. `realm_of` asks it: the realm of a
/// window proxy is that of the `Window` it points at, as on SpiderMonkey, so that the global of a `WindowProxy`
/// is that window's and not whatever is current.
pub(crate) fn proxied_global(object: &JsObject) -> Option<JsObject> {
    match host_window(object)? {
        HostWindow::Proxy(target) => target,
        HostWindow::Location(_) => None,
    }
}

/// Whether `object` is a window proxy's object, or a `Location`, whose window the current realm may not reach. No
/// realm is entered for such an object (`realm_to_enter`): the window's own realm would pass the check that the
/// current one fails.
pub(crate) fn is_unreachable_window_proxy(ctx: &mut Context, object: &JsObject) -> bool {
    guarded_window(object).is_some_and(|window| may_access(ctx, window.as_ref()).is_err())
}

/// Whether `object` is a window proxy's object or a `Location`. A callback interface object that is one is called
/// in the realm of whoever gave it (`script_bindings::callback`), as a cross-compartment wrapper is on SpiderMonkey.
pub fn is_window_proxy(object: *mut JSObject) -> bool {
    std::ptr::NonNull::new(object).is_some_and(|object| {
        // SAFETY: the caller of a callback's API holds it rooted.
        let object = unsafe { object_from_raw(object) };
        is_window_guarded(&object)
    })
}

/// The global object of the `Window` that the window proxy `proxy` points at, or null if `proxy` is not a window
/// proxy's object. SpiderMonkey's `GetProxyPrivate` of the proxy gives the target; so does this.
pub fn window_proxy_target(proxy: HandleObject<'_>) -> *mut JSObject {
    window_proxy_global(proxy.get())
}

/// [`window_proxy_target`] of an object that the caller holds and has no handle to: what reads which
/// `WindowProxy` script gave. No realm is asked.
pub fn window_proxy_global(proxy: *mut JSObject) -> *mut JSObject {
    let Some(pointer) = std::ptr::NonNull::new(proxy) else {
        return std::ptr::null_mut();
    };
    // SAFETY: the caller holds the object.
    let object = unsafe { object_from_raw(pointer) };
    proxied_global(&object).map_or(std::ptr::null_mut(), |global| object_to_raw(&global))
}

/// Points the window proxy `proxy` at the global object of a `Window`: what a navigation does when a browsing
/// context gets a new `Window`, with the proxy keeping its identity (SpiderMonkey transplants the proxy to the new
/// global). The old window is not kept alive by it any longer.
///
/// # Panics
/// If `proxy` is not the object of a window proxy, or `window` is null.
pub fn set_window_proxy_target(proxy: HandleObject<'_>, window: HandleObject<'_>) {
    let proxy = std::ptr::NonNull::new(proxy.get()).expect("the proxy is not null");
    let window = std::ptr::NonNull::new(window.get()).expect("the window is not null");
    // SAFETY: the handles hold live objects.
    let (proxy, window) = unsafe { (object_from_raw(proxy), object_from_raw(window)) };
    set_target(&proxy, window);
}

/// Makes `proxy`, the window proxy of a browsing context that is about to get a new `Window`, the `this` of the
/// realm that the next `reflect_as_window_global` makes. Anything that is not a window proxy is ignored.
pub fn reuse_window_proxy(cx: &mut impl ContextAccess, proxy: HandleObject<'_>) {
    let Some(pointer) = std::ptr::NonNull::new(proxy.get()) else {
        return;
    };
    // SAFETY: the handle holds a live object.
    let proxy = unsafe { object_from_raw(pointer) };
    let hooks = crate::boa::jobs::hooks_of(cx.boa_context())
        .expect("the context is a runtime's, whose host hooks make a window's `this`");
    *hooks.reused_window_this.borrow_mut() = Some(proxy);
}
