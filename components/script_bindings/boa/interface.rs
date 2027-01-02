// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `interface.rs` on Boa: what makes an interface visible in a realm (milestone 3, issue 10 of
//! `docs/design/boa-swap/milestone-3.md`, decisions D5 and D7). `lib.rs` includes this file in place of
//! `interface.rs` under `--features boa`.
//!
//! | `interface.rs` (SpiderMonkey) | Here |
//! | --- | --- |
//! | `get_per_interface_object_handle`, `ProtoOrIfaceIndex`: the table in a reserved slot of the global | the same names, over the tables of the world (`js::dom::world_prototype`, `world_interface_object`): [`get_per_interface_object_handle`] reads them and calls the creator if the object is not there |
//! | `define_dom_interface` | [`define_dom_interface`]: the same, with `enabled` first |
//! | `create_interface` and `InterfaceInit` of `constructor.rs`, `create_interface_prototype_object`, `create_noncallback_interface_object`, `create_object`, `define_name`, `define_length`, `JS_LinkConstructorAndPrototype`, `define_on_global_object` | [`create_interface`] and [`InterfaceInit`]: the generated table and the handles of the parent go in, `js::dom::interface::create_interface` makes the prototype object and the interface object |
//! | `create_callback_interface_object`, `create_callback_interface_objects` | [`create_callback_interface_objects`] |
//! | `namespace.rs`: `create_namespace_object`, `create_namespace_interface_objects` | [`create_namespace_interface_objects`] (the common part: the object, `Symbol.toStringTag`, the constants, the name on the global; its members are in the `STATIC_MEMBERS` table that the generated entry points pass) |
//! | `is_exposed_in(global, globals)`: the `global` of the class of the global object | [`is_exposed_in`]`(cx, global, globals)`: the globals that the realm's world is exposed as (`js::dom::set_world_exposure`) |
//! | the resolve hook of the global (`resolve_global`, `enumerate_global`, `may_resolve_global`), `InterfaceObjectMap` made lazily | [`defer_all_exposed_interfaces`]: an interface is defined when a script first names it, or one of its objects is first wrapped (issue 2679) |
//! | `define_guarded_methods`, `define_guarded_properties`, `define_guarded_constants`: `Guard<&[JSFunctionSpec]>` | `js::dom::interface::define_members` and `define_constants`: each member or group has a `condition`, a function that the generator writes over [`Guard`](crate::guard::Guard) |
//! | `InitLegacyUnforgeablePropertiesOnHolder` and the holder in the prototype object's reserved slot, `CopyLegacyUnforgeablePropertiesToInstance` | [`create_unforgeable_holder`]: the world's holder for the interface, made once for the realm; `js::dom::wrap` copies its properties to each new wrapper (issue 16) |
//! | `CGDefineProxyHandler`, `RegisterProxyHandlers` and the handler in a static | [`create_proxy_handler`]: the handler of the interface's proxies in the realm, made with the other objects of the interface; `js::dom::wrap` makes the proxy (issue 20) |
//!
//! Not matched: the classes (`NonCallbackInterfaceObjectClass`, `InterfaceConstructorBehavior`, `JSClass`, the
//! `funToString` hook, which gives an interface object the text `function Node() { [native code] }` on
//! SpiderMonkey; Boa gives a native function its own), the global object (`create_global_object`,
//! `select_compartment`: [`create_global_object`] makes a realm instead), and the named properties object of a global (`js::dom`'s).

use std::cell::Cell;
use std::ptr::NonNull;

use js::context::JSContext;
use js::dom::interface::{
    ConstantGroup, FactoryFunction, InterfaceObjects, InterfaceSpec, JsObject, JsValue, Member,
    NativeFn, PrototypeBase, create_callback_interface_object,
    create_interface as create_interface_objects,
    create_interface_in_namespace as create_interface_objects_in_namespace,
    create_namespace_object, create_unforgeable_holder as create_unforgeable_holder_object,
    define_constants, define_legacy_window_aliases as define_legacy_window_aliases_of,
    define_members, define_unscopables as define_unscopables_of, prototype_of_new_target,
};
use js::dom::proxy::{ProxyOperations, create_proxy_handler as create_proxy_handler_object};
use js::dom::{
    DomObject, DomRoot, HasPrototype, LateInterfaces, MaybeUnreflectedDom, PrototypeInitializer,
    create_window_checked_handler as create_window_checked_handler_object, defer_interfaces,
    isolated_global_of, world_exposure, world_interface_object, world_prototype,
};
use js::interop::{object_to_pointer, pointer_to_object};
use js::realm::AutoRealm;
use js::rust::{HandleObject, MutableHandleObject};

use crate::codegen::Globals::Globals;
use crate::codegen::PrototypeList;
use crate::codegen::RegisterBindings::prototype_maker;
use crate::interfaces::Interface;

/// The index of an interface object or a prototype object in the table of a realm: the prototype id of the
/// interface (its prototype object) or its constructor id (its interface object; the object of a callback
/// interface or a namespace).
pub enum ProtoOrIfaceIndex {
    ID(PrototypeList::ID),
    Constructor(PrototypeList::Constructor),
}

/// The object that the current realm's world has for `id`, if it has been made.
fn find(cx: &mut JSContext, id: &ProtoOrIfaceIndex) -> Option<JsObject> {
    match id {
        ProtoOrIfaceIndex::ID(id) => world_prototype(cx, *id as u16),
        ProtoOrIfaceIndex::Constructor(constructor) => {
            world_interface_object(cx, *constructor as u16)
        },
    }
}

/// The object of a handle, as the engine's own.
#[expect(unsafe_code)]
fn object_of(handle: HandleObject) -> JsObject {
    let pointer = NonNull::new(handle.get()).expect("a handle to an object, not to null");
    // SAFETY: a handle holds an object that something keeps alive.
    unsafe { pointer_to_object(pointer) }
}

/// Gives `rval` the object that the world has for `id`, which `creator` makes (with all that goes with it: the
/// prototype object and the interface object of one interface) if it has not been made. `cx` must be in the realm
/// of `global`.
pub fn get_per_interface_object_handle(
    cx: &mut JSContext,
    global: HandleObject,
    id: ProtoOrIfaceIndex,
    creator: fn(&mut JSContext, HandleObject),
    mut rval: MutableHandleObject,
) {
    let object = match find(cx, &id) {
        Some(object) => object,
        None => {
            creator(cx, global);
            find(cx, &id).expect("the creator makes the object that it is asked for")
        },
    };
    rval.set(object_to_pointer(cx, &object));
}

/// Defines the interface `id` on `global` if `enabled` says it is exposed there: the prototype object and the
/// interface object are made, and the interface object is a property of the global. Nothing is done a second time
/// (the table of names has the aliases and the named constructors of an interface in rows of their own).
pub fn define_dom_interface(
    cx: &mut JSContext,
    global: HandleObject,
    id: ProtoOrIfaceIndex,
    creator: fn(&mut JSContext, HandleObject),
    enabled: fn(&mut JSContext, HandleObject) -> bool,
) {
    assert!(!global.get().is_null());
    if !enabled(cx, global) {
        return;
    }
    js::rooted!(&in(cx) let mut object = std::ptr::null_mut::<js::jsapi::JSObject>());
    get_per_interface_object_handle(cx, global, id, creator, object.handle_mut());
    assert!(!object.is_null());
}

/// Defines every interface of `interfaces` that `global` exposes (`Interface::define` checks `enabled`), in the
/// order given, at once. A realm of the browser gets them by name instead ([`defer_all_exposed_interfaces`]).
pub fn define_exposed_interfaces<'a>(
    cx: &mut JSContext,
    global: HandleObject,
    interfaces: impl IntoIterator<Item = &'a Interface>,
) {
    for interface in interfaces {
        (interface.define)(cx, global);
    }
}

/// Has the interfaces of `D`'s `InterfaceObjectMap` (the generated one: every interface that has an interface object,
/// the legacy aliases of the window and the legacy factory functions as rows of their own) defined on `global` when
/// they are first named: what the resolve hook does for SpiderMonkey's global. `cx` is in the realm of `global`.
pub fn defer_all_exposed_interfaces<D: crate::DomTypes>(cx: &mut JSContext, global: HandleObject) {
    let observer = DEFINITION_OBSERVER.with(Cell::get);
    if let Some(observer) = observer {
        observer(DefinitionPhase::Starting);
    }
    defer_interfaces(cx, &object_of(global), const { &late_interfaces::<D>() });
    if let Some(observer) = observer {
        observer(DefinitionPhase::Finished);
    }
}

/// `D`'s `InterfaceObjectMap`, as `js::dom` asks for it.
const fn late_interfaces<D: crate::DomTypes>() -> LateInterfaces {
    LateInterfaces {
        find: |name| interface_map::<D>().get_key(name).copied(),
        names: || interface_map::<D>().keys().copied().collect(),
        enabled: |cx, global, name| (interface_map::<D>()[name].enabled)(cx, global),
        define: |cx, global, name| (interface_map::<D>()[name].define)(cx, global),
        make_prototype: |cx, global, id| {
            js::rooted!(&in(cx) let mut prototype = std::ptr::null_mut::<js::jsapi::JSObject>());
            prototype_maker::<D>(id)(cx, global, prototype.handle_mut());
        },
        window: Globals::WINDOW.bits() as u32,
    }
}

fn interface_map<D: crate::DomTypes>() -> &'static phf::Map<&'static [u8], Interface> {
    <D as crate::interfaces::DomHelpers<D>>::interface_map()
}

/// Which end of [`defer_all_exposed_interfaces`] an observer is told about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DefinitionPhase {
    /// Nothing of the realm's interfaces is defined yet.
    Starting,
    /// The names of the interfaces are known to the realm.
    Finished,
}

thread_local! {
    static DEFINITION_OBSERVER: Cell<Option<fn(DefinitionPhase)>> = const { Cell::new(None) };
}

/// Sets the function that the thread calls at the start and at the end of [`defer_all_exposed_interfaces`] (what
/// the generated `Wrap` of a global does for the interfaces when it makes the realm), or none. For the
/// measurement of that definition inside a real page load
/// (`docs/design/boa-swap/measure/define_interfaces_real.rs`); nothing else sets one, and a thread without one pays
/// a read of a thread-local per realm.
pub fn observe_definition_of_all_interfaces(observer: Option<fn(DefinitionPhase)>) {
    DEFINITION_OBSERVER.with(|cell| cell.set(observer));
}

/// Whether an interface with exposure set `globals` is exposed in the global of the current realm. SpiderMonkey
/// reads the `global` of the class of the global object; Boa reads what the realm's world was told it is
/// (`js::dom::set_world_exposure`). `_global` is the global object of the current realm: every generated function
/// is called in its realm, and a realm has one world.
pub fn is_exposed_in(cx: &mut JSContext, _global: HandleObject, globals: Globals) -> bool {
    let world = Globals::from_bits_retain(world_exposure(cx) as _);
    // `contains` is true for the empty set: a realm that has not been told what it is exposes nothing.
    !world.is_empty() && globals.contains(world)
}

/// What `new` makes the object with: the prototype for the object of a constructor, `new_target.prototype`
/// (`GetPrototypeFromConstructor`, which is step 3 of [creating a new object implementing the
/// interface](https://heycam.github.io/webidl/#internally-create-a-new-object-implementing-the-interface)), or, if
/// that is not an object, the prototype of the interface `proto_id` in the world of `new_target`'s realm
/// (`GetFunctionRealm`, which follows bound functions and proxies). SpiderMonkey's `get_desired_proto`, less the fast
/// path for a DOM constructor (a read of `prototype` of an interface object, which is not writable and not
/// configurable, is as safe as the table).
///
/// `this` of the native constructor is `new_target` (`js::dom::interface::interface_object` makes the function a
/// constructor, and Boa passes `new.target` as `this` to a native constructor called with `new`).
///
/// # Errors
/// When reading `prototype` throws; the exception is pending on `cx`.
#[allow(clippy::result_unit_err)]
pub fn get_desired_proto(
    cx: &mut JSContext,
    new_target: &JsValue,
    proto_id: PrototypeList::ID,
    creator: fn(&mut JSContext, HandleObject),
    mut desired_proto: MutableHandleObject,
) -> Result<(), ()> {
    if let Some(prototype) = prototype_of_new_target(cx, new_target)? {
        desired_proto.set(object_to_pointer(cx, &prototype));
        return Ok(());
    }
    let new_target = new_target.as_object().expect("`new.target` is an object");
    let new_target = NonNull::new(object_to_pointer(cx, &new_target)).expect("an object");
    js::rooted!(&in(cx) let mut found = std::ptr::null_mut::<js::jsapi::JSObject>());
    let mut realm = AutoRealm::new(cx, new_target);
    let (global, realm) = realm.global_and_reborrow();
    get_per_interface_object_handle(
        realm,
        global,
        ProtoOrIfaceIndex::ID(proto_id),
        creator,
        found.handle_mut(),
    );
    desired_proto.set(found.get());
    Ok(())
}

/// What an interface is made from: the generated table, and the handles of the objects that it extends.
pub struct InterfaceInit<'a> {
    /// The name of the interface.
    pub name: &'static str,
    /// What the prototype object inherits from if the interface has no parent: `Object.prototype`, or
    /// `Error.prototype` for `[ExceptionClass]`.
    pub base: PrototypeBase,
    /// The prototype object of the parent interface, which `GetProtoObject` of the parent has made.
    pub parent_prototype: Option<HandleObject<'a>>,
    /// The interface object of the parent interface, which `GetConstructorObject` of the parent has made.
    pub parent_interface: Option<HandleObject<'a>>,
    /// The prototype id of the interface.
    pub prototype_id: PrototypeList::ID,
    /// The constructor id of the interface, if the world is to keep its interface object (an interface with
    /// descendants or an HTML constructor, as SpiderMonkey's `shouldCacheConstructor`).
    pub constructor_id: Option<PrototypeList::Constructor>,
    /// Whether it has an interface object (no `[LegacyNoInterfaceObject]`).
    pub has_interface_object: bool,
    /// The `length` of the interface object.
    pub length: u32,
    /// The function that `new` calls (issue 11): the entry point of the interface's `constructor`, which treats its
    /// `this` as `new.target`. `None` for an interface object that throws.
    pub constructor: Option<NativeFn>,
    /// The `[LegacyFactoryFunction]`s: functions that are defined on the global by their own names.
    pub factory_functions: &'static [FactoryFunction],
    /// The operations and attributes of the prototype object.
    pub members: &'static [Member],
    /// The static operations and attributes of the interface object.
    pub static_members: &'static [Member],
    /// The constants.
    pub constants: &'static [ConstantGroup],
}

/// Makes the prototype object and the interface object of an interface in the realm of `global` and defines the
/// interface object on it. See [`js::dom::interface::create_interface`] for what they have. The objects are
/// returned for what is done to them after: `Symbol.unscopables` ([`define_unscopables`]) and the aliases of the
/// interface on the global ([`define_legacy_window_aliases`]), which issue 13 writes.
pub fn create_interface(
    cx: &mut JSContext,
    global: HandleObject,
    init: InterfaceInit<'_>,
) -> InterfaceObjects {
    with_spec(init, |spec| {
        create_interface_objects(cx, &object_of(global), spec)
    })
}

/// [`create_interface`] for an interface with `[LegacyNamespace]`: its interface object is not defined on `global`.
pub fn create_interface_in_namespace(
    cx: &mut JSContext,
    global: HandleObject,
    init: InterfaceInit<'_>,
) -> InterfaceObjects {
    with_spec(init, |spec| {
        create_interface_objects_in_namespace(cx, &object_of(global), spec)
    })
}

fn with_spec<R>(init: InterfaceInit<'_>, make: impl FnOnce(&InterfaceSpec<'_>) -> R) -> R {
    let parent_prototype = init.parent_prototype.map(object_of);
    let parent_interface = init.parent_interface.map(object_of);
    make(&InterfaceSpec {
        name: init.name,
        prototype_id: init.prototype_id as u16,
        constructor_id: init.constructor_id.map(|id| id as u16),
        parent_prototype: parent_prototype.as_ref(),
        base: init.base,
        parent_interface: parent_interface.as_ref(),
        members: init.members,
        static_members: init.static_members,
        constants: init.constants,
        has_interface_object: init.has_interface_object,
        length: init.length,
        constructor: init.constructor,
        factory_functions: init.factory_functions,
    })
}

/// `Symbol.unscopables` of the prototype object of an interface, which has the names of its members that have
/// `[Unscopable]` (SpiderMonkey's `unscopable_names`, which `create_interface_prototype_object` makes the object
/// of). Called by the interface's `CreateInterfaceObjects`, after `create_interface`.
pub fn define_unscopables(cx: &mut JSContext, objects: &InterfaceObjects, names: &[&str]) {
    define_unscopables_of(cx, objects, names);
}

/// The names of the interface's `[LegacyWindowAlias]`: more properties of `global` that are its interface object
/// (SpiderMonkey's `legacy_window_alias_names`). Called by `CreateInterfaceObjects` after `create_interface`,
/// where the global is one that a window is exposed on (`is_exposed_in(cx, global, Globals::WINDOW)`).
pub fn define_legacy_window_aliases(
    cx: &mut JSContext,
    global: HandleObject,
    objects: &InterfaceObjects,
    aliases: &[&str],
) {
    let global = object_of(global);
    define_legacy_window_aliases_of(cx, &global, objects, aliases);
}

/// Makes the holder of the `[LegacyUnforgeable]` members of the interface `id` in the realm of `global`, from the
/// table that the generator writes (`BindingTables::<D>::UNFORGEABLE_MEMBERS`): SpiderMonkey's
/// `InitLegacyUnforgeablePropertiesOnHolder` followed by the store in a reserved slot of the prototype object. The
/// holder is the world's for the interface, and every wrapper of the interface that is made after this has its
/// properties (`js::dom::wrap`; SpiderMonkey's `CopyLegacyUnforgeablePropertiesToInstance`). Called by the interface's
/// `CreateInterfaceObjects`, after `create_interface`, so before a wrapper of the interface can exist.
pub fn create_unforgeable_holder(
    cx: &mut JSContext,
    global: HandleObject,
    id: PrototypeList::ID,
    members: &'static [Member],
) {
    let global = object_of(global);
    create_unforgeable_holder_object(cx, &global, id as u16, members);
}

/// Says that the objects of the interface `id` in the current realm have the indexed and named properties of
/// `operations`, the table that the generator writes (`BindingTables::<D>::PROXY`): each that `wrap` makes after this
/// answers with them (`js::dom::proxy`, issue 20). SpiderMonkey's `CGDefineProxyHandler` and the
/// `RegisterProxyHandlers` that stores it have no counterpart: nothing is registered before a realm exists. Called by
/// the interface's `CreateInterfaceObjects`, after `create_interface`, so before a wrapper of the interface can exist.
pub fn create_proxy_handler(
    cx: &mut JSContext,
    id: PrototypeList::ID,
    operations: &'static ProxyOperations,
) {
    create_proxy_handler_object(cx, id as u16, operations);
}

/// Makes the handler of the interface `id` in the current realm, whose objects refuse a realm that may not reach
/// the window that they are of (`Location`): every object of the interface that is made after it is a proxy.
pub fn create_window_checked_handler(
    cx: &mut JSContext,
    id: PrototypeList::ID,
    properties: &'static [js::dom::CrossOriginProperty],
) {
    create_window_checked_handler_object(cx, id as u16, properties);
}

/// Makes the global object of a global interface: SpiderMonkey's `create_global_object` and what the generated `Wrap`
/// of a global does with it (issue 22 of `docs/design/boa-swap/milestone-3.md`). A new realm is made whose global
/// object is the wrapper of `object` (`js::dom::MaybeUnreflectedDom::reflect_as_global`, over the host's
/// `create_global_object` hook), the realm is a world (`install_world`) with the number that is next on this thread
/// (the first is the page's), and it is exposed as `exposure`, which is what `Exposed=` of every interface is checked
/// against. `global` is given the global object, and the object is returned as a root.
///
/// What it leaves to the generated `Wrap`, which enters the new realm after it: the interface objects
/// ([`defer_all_exposed_interfaces`]), the prototype ([`set_global_prototype`]) and the global's own properties
/// ([`define_global_properties`]). The `origin` of SpiderMonkey's version, which becomes the realm's principals, is not
/// kept: Boa has no principals, and the checks of origin read the realm's principals (`window_access.rs`; `docs/design/boa-swap/global-interfaces.md`).
///
/// # Panics
/// If the context is not a runtime's (`js::rust::Runtime`).
pub fn create_global_object<T>(
    cx: &mut JSContext,
    object: Box<T>,
    exposure: Globals,
    mut global: MutableHandleObject,
) -> DomRoot<T>
where
    T: DomObject + HasPrototype + PrototypeInitializer,
{
    // The global of a `Window` has a window proxy's object for its `this`, which its `WindowProxy` is made from
    // (issue 6 of milestone 4); every other global is its own `this`.
    let object = MaybeUnreflectedDom::from_box(object);
    let (root, global_object) = if exposure.contains(Globals::WINDOW) {
        object.reflect_as_window_global(cx, u32::from(exposure.bits()))
    } else {
        object.reflect_as_global(cx, u32::from(exposure.bits()))
    };
    global.set(object_to_pointer(cx, &global_object));
    root
}

/// Makes the realm of a new isolated world beside the page of `window`, and gives `global` its global object, another
/// wrapper of the same `window` (`js::dom::isolated_global_of`, issue 2752). It leaves to the generated
/// `WrapInIsolatedWorld` what [`create_global_object`] leaves to `Wrap`.
///
/// # Panics
/// As [`create_global_object`], or if `window` is not the global of a page.
pub fn create_isolated_global_object<T: DomObject>(
    cx: &mut JSContext,
    window: &T,
    exposure: Globals,
    mut global: MutableHandleObject,
) {
    let object = isolated_global_of(window, cx, u32::from(exposure.bits()));
    global.set(object_to_pointer(cx, &object));
}

/// Makes `prototype` the prototype of the global object, which is its interface's prototype object: SpiderMonkey's
/// `JS_SetPrototype` of the generated `Wrap`. The global object itself stays ordinary (no
/// `JS_SetImmutablePrototype`): script reaches a window only through its `WindowProxy`, which refuses a new
/// prototype (`js::dom::window_proxy`). A global that is its own `this` (a worker's) has no such guard.
///
/// # Panics
/// If the global object cannot have its prototype set.
pub fn set_global_prototype(cx: &mut JSContext, global: HandleObject, prototype: HandleObject) {
    let global = object_of(global);
    let prototype = object_of(prototype);
    assert!(
        global.set_prototype(Some(prototype)),
        "the global object of a new realm has an ordinary prototype"
    );
}

/// Defines what a global interface's global object has as its own properties: the attributes and operations of the
/// interface (`members`), its constants and its `[LegacyUnforgeable]` members (which are not configurable), in the
/// order of SpiderMonkey's `Wrap`. On a global these are not on the prototype object (WebIDL's "interface
/// members of a global interface are properties of the global object") and not in a holder; `cx` must be in the
/// global's realm.
pub fn define_global_properties(
    cx: &mut JSContext,
    global: HandleObject,
    members: &'static [Member],
    constants: &'static [ConstantGroup],
    unforgeable: &'static [Member],
) {
    let global = object_of(global);
    define_members(cx, &global, &global, members);
    define_constants(cx, &global, &global, constants);
    define_members(cx, &global, &global, unforgeable);
}

/// What the object of a callback interface is made from.
pub struct CallbackInit {
    pub constants: &'static [ConstantGroup],
    pub constructor_name: PrototypeList::Constructor,
    pub name: &'static str,
}

/// Makes the object of a callback interface that has constants and defines it on `global`.
pub fn create_callback_interface_objects(
    cx: &mut JSContext,
    init: CallbackInit,
    global: HandleObject,
) {
    let global = object_of(global);
    create_callback_interface_object(
        cx,
        &global,
        init.name,
        init.constructor_name as u16,
        init.constants,
    );
}

/// What the object of a namespace is made from.
pub struct NamespaceInit {
    pub members: &'static [Member],
    pub constants: &'static [ConstantGroup],
    pub constructor_name: PrototypeList::Constructor,
    pub name: &'static str,
}

/// Makes the object of a namespace and defines it on `global`.
pub fn create_namespace_interface_objects(
    cx: &mut JSContext,
    init: NamespaceInit,
    global: HandleObject,
) {
    let global = object_of(global);
    create_namespace_object(
        cx,
        &global,
        init.name,
        init.constructor_name as u16,
        init.members,
        init.constants,
    );
}
