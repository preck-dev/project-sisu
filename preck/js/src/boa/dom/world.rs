// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Worlds: a realm with host data.
//!
//! A world is a realm of Boa's context with a [`WorldData`] in its host data: the world's number,
//! its prototypes (a table from a prototype id to the object that wrappers of that interface
//! have as their prototype in this world), and its document. This is the probe's `WorldInfo`
//! (`docs/design/boa-swap/probe/src/bin/worlds.rs`), with the prototype of `Node` made a table
//! so that every interface can have one, and the document typed as any DOM object.
//!
//! [`wrap`](super::wrap) reads the number to choose the wrapper of an object and the table to
//! choose its prototype. The number is the key of the table in each object's
//! [`Reflector`](super::Reflector): [`PAGE_WORLD`] has a slot of its own, every other number a
//! row in a small table. Two realms with one number share wrappers. Decision D6 of
//! `docs/design/boa-swap/milestone-4.md`: **every page global and every worker's global is
//! [`PAGE_WORLD`]** (`MaybeUnreflectedDom::reflect_as_global`), so the `Window`s of one page
//! share one wrapper for each DOM object, as same-origin frames do in a browser, and an object
//! that is adopted from one document into another keeps its wrapper; only an isolated world of
//! a page (a content script's, milestone 9, `reflect_as_isolated_global`) gets a number of its
//! own, 1, 2 and so on. A realm's prototypes are its own: a wrapper has the prototypes of the
//! realm that was current when it was made, which is the realm of the global the object was
//! reflected in.
//!
//! A world also has the interface objects of the realm (a table from a constructor id to the
//! object that script finds by the interface's name) and the set of globals it is exposed as
//! (an integer that the binding generator's `Globals` flags are made from), which is what
//! `Exposed=` is checked against. Both are filled when the interfaces are defined in the
//! realm (`js::dom::interface`, issue 10 of `docs/design/boa-swap/milestone-3.md`).
//!
//! Anything of Boa's that a world's host data holds is traced by the realm, so a world's
//! prototypes, interface objects and document live as long as its realm does.

use std::any::Any;
use std::ops::DerefMut;
use std::rc::Rc;

use boa_engine::object::JsObject;
use boa_engine::object::builtins::JsWeakMap;
use boa_engine::{Context, JsString, JsValue};
use boa_gc::{Finalize, Gc, GcRefCell, Trace};

use super::handle::{Dom, DomRoot};
use super::late_interfaces::Waiting;
use super::proxy::{LengthAttribute, Reflect};
use super::reflector::{DomObject, PAGE_WORLD, ReflectorBase};
use crate::boa::context::JSContext;
use crate::boa::realm::{AutoRealm, CurrentRealm};

/// What the functions of this module and of [`wrap`](super::wrap) can be called with: Boa's own
/// context, or the stand-in's `JSContext` and the guards that stand for it.
///
/// It is the way to write one function that a script thread (which has a `JSContext`) and a
/// native function of Boa (which has a `&mut Context`) both call.
pub trait ContextAccess {
    /// Boa's context, for as long as `self` is borrowed.
    fn boa_context(&mut self) -> &mut Context;
}

impl ContextAccess for Context {
    fn boa_context(&mut self) -> &mut Context {
        self
    }
}

impl ContextAccess for JSContext {
    fn boa_context(&mut self) -> &mut Context {
        &mut self.state().ctx
    }
}

impl ContextAccess for AutoRealm<'_> {
    fn boa_context(&mut self) -> &mut Context {
        DerefMut::deref_mut(self).boa_context()
    }
}

impl ContextAccess for CurrentRealm<'_> {
    fn boa_context(&mut self) -> &mut Context {
        DerefMut::deref_mut(self).boa_context()
    }
}

/// One row of a world's table of prototypes.
#[derive(Trace, Finalize)]
struct Prototype {
    #[unsafe_ignore_trace]
    id: u16,
    object: JsObject,
}

/// One row of a world's table of `length` attributes.
#[derive(Trace, Finalize)]
struct Length {
    #[unsafe_ignore_trace]
    id: u16,
    attribute: Gc<LengthAttribute>,
}

/// A function of `%Array.prototype%` that the prototype objects of interfaces share.
#[derive(Trace, Finalize)]
struct ArrayMethod {
    #[unsafe_ignore_trace]
    name: &'static str,
    function: JsValue,
}

/// The functions that a [`Function::ArrayMethod`](super::interface::Function::ArrayMethod) can name.
const ARRAY_METHODS: [&str; 4] = ["entries", "forEach", "keys", "values"];

/// What a realm knows about the world it is. It sits in the realm's host data.
#[derive(Trace, Finalize, boa_engine::JsData)]
pub(super) struct WorldData {
    #[unsafe_ignore_trace]
    pub(super) number: u32,
    prototypes: GcRefCell<Vec<Prototype>>,
    /// The interface objects (and the objects of callback interfaces and namespaces), by constructor id.
    interfaces: GcRefCell<Vec<Prototype>>,
    /// The holders of `[LegacyUnforgeable]` members, by prototype id: one object for each interface that has
    /// such members, made once for the realm. Every wrapper of that interface in this world gets its own
    /// properties from the one holder (issue 16 of `docs/design/boa-swap/milestone-3.md`).
    holders: GcRefCell<Vec<Prototype>>,
    /// What the objects of interfaces that have indexed or named properties are made with, by prototype id: one
    /// object for each such interface, made once for the realm (issue 20).
    handlers: GcRefCell<Vec<Prototype>>,
    /// The attribute `length` of each interface whose prototype object has one among the members that are made at
    /// their first use, by prototype id (issue 2649).
    lengths: GcRefCell<Vec<Length>>,
    /// The functions of `Reflect` that the traps of observable arrays hand ordinary work to, taken
    /// when the world is made so that script cannot change them.
    reflect: Reflect,
    /// The observable arrays of the realm (issue 20): the traps that every array of the world shares, and for
    /// each observable array attribute the cache from an object to its array.
    pub(super) observables: GcRefCell<Observables>,
    #[unsafe_ignore_trace]
    exposure: std::cell::Cell<u32>,
    document: GcRefCell<Option<Dom<ReflectorBase>>>,
    /// The functions of `%Array.prototype%` that interfaces share, taken when the world is made: an interface can be
    /// made after a script has changed them.
    array_methods: Box<[ArrayMethod]>,
    /// The interfaces that are made when a script first names them, if the global object has any (issue 2679).
    #[unsafe_ignore_trace]
    pub(super) waiting: std::cell::OnceCell<Waiting>,
    /// The principals of the realm (`script_bindings::principals::ServoJSPrincipals` on Boa): what SpiderMonkey keeps
    /// in the realm itself (`SetRealmPrincipals`). The stand-in does not know the type, and the collector has nothing
    /// to find in it: it is an origin.
    #[unsafe_ignore_trace]
    principals: std::cell::RefCell<Option<Rc<dyn Any>>>,
    /// The content security policy of an isolated world, which holds in place of the page's. As with the principals, the
    /// stand-in does not know the type, and there is nothing in it for the collector.
    #[unsafe_ignore_trace]
    policy: std::cell::RefCell<Option<Rc<dyn Any>>>,
}

/// What the world keeps for its observable arrays (`observable_array.rs`), made when the first array is.
#[derive(Trace, Finalize, Default)]
pub(super) struct Observables {
    /// The object that is the prototype of every array's handler, with the eight traps as its properties.
    pub(super) traps: Option<JsObject>,
    /// One cache for each observable array attribute: a `WeakMap` from the object that script sees to its array.
    pub(super) caches: Vec<ObservableCache>,
}

/// The cache of one observable array attribute.
#[derive(Trace, Finalize)]
pub(super) struct ObservableCache {
    /// The prototype id of the interface and the index of the attribute among its observable arrays.
    #[unsafe_ignore_trace]
    pub(super) key: (u16, u16),
    pub(super) map: JsWeakMap,
}

impl WorldData {
    /// The prototype that wrappers of the interface `proto_id` have in this world.
    pub(super) fn prototype(&self, proto_id: u16) -> Option<JsObject> {
        self.prototypes
            .borrow()
            .iter()
            .find(|row| row.id == proto_id)
            .map(|row| row.object.clone())
    }

    /// The holder of the unforgeable members of the interface `proto_id`, if it has any.
    pub(super) fn unforgeable_holder(&self, proto_id: u16) -> Option<JsObject> {
        self.holders
            .borrow()
            .iter()
            .find(|row| row.id == proto_id)
            .map(|row| row.object.clone())
    }

    /// The handler of the proxies of the interface `proto_id`, if it has indexed or named properties.
    pub(super) fn proxy_handler(&self, proto_id: u16) -> Option<JsObject> {
        self.handlers
            .borrow()
            .iter()
            .find(|row| row.id == proto_id)
            .map(|row| row.object.clone())
    }

    /// The functions of `Reflect` that the traps use.
    pub(super) fn reflect(&self) -> Reflect {
        self.reflect.clone()
    }
}

/// Makes the current realm a world, with number `number`.
///
/// # Panics
/// If the current realm is a world already.
pub fn install_world(cx: &mut impl ContextAccess, number: u32) {
    let ctx = cx.boa_context();
    let reflect = Reflect::new(ctx);
    let array_prototype = ctx.intrinsics().constructors().array().prototype();
    let array_methods = ARRAY_METHODS
        .iter()
        .map(|&name| ArrayMethod {
            name,
            function: array_prototype
                .get(JsString::from(name), ctx)
                .expect("`%Array.prototype%` has its methods"),
        })
        .collect();
    let replaced = ctx.realm().host_defined_mut().insert(WorldData {
        number,
        prototypes: GcRefCell::new(Vec::new()),
        interfaces: GcRefCell::new(Vec::new()),
        holders: GcRefCell::new(Vec::new()),
        handlers: GcRefCell::new(Vec::new()),
        lengths: GcRefCell::new(Vec::new()),
        reflect,
        observables: GcRefCell::new(Observables::default()),
        exposure: std::cell::Cell::new(0),
        document: GcRefCell::new(None),
        array_methods,
        waiting: std::cell::OnceCell::new(),
        principals: std::cell::RefCell::new(None),
        policy: std::cell::RefCell::new(None),
    });
    assert!(replaced.is_none(), "the current realm is a world already");
}

/// The number of the world that the current realm is, or `None` if it is not one.
pub fn world_number(cx: &mut impl ContextAccess) -> Option<u32> {
    let ctx = cx.boa_context();
    ctx.realm()
        .host_defined()
        .get::<WorldData>()
        .map(|world| world.number)
}

/// The function `name` that `%Array.prototype%` of the current world had when the world was made, or `None` if it is
/// not one of those that interfaces share.
pub(super) fn world_array_method(cx: &mut impl ContextAccess, name: &str) -> Option<JsValue> {
    let ctx = cx.boa_context();
    let host = ctx.realm().host_defined();
    host.get::<WorldData>()?
        .array_methods
        .iter()
        .find(|method| method.name == name)
        .map(|method| method.function.clone())
}

/// Sets the prototype that wrappers of the interface `proto_id` have in the current world, in
/// place of an earlier one.
///
/// # Panics
/// If the current realm is not a world.
pub fn set_world_prototype(cx: &mut impl ContextAccess, proto_id: u16, prototype: &JsObject) {
    let ctx = cx.boa_context();
    let host = ctx.realm().host_defined();
    let world = host
        .get::<WorldData>()
        .expect("the current realm is not a world");
    let mut rows = world.prototypes.borrow_mut();
    match rows.iter_mut().find(|row| row.id == proto_id) {
        Some(row) => row.object = prototype.clone(),
        None => rows.push(Prototype {
            id: proto_id,
            object: prototype.clone(),
        }),
    }
}

/// The prototype that wrappers of the interface `proto_id` have in the current world.
pub fn world_prototype(cx: &mut impl ContextAccess, proto_id: u16) -> Option<JsObject> {
    let ctx = cx.boa_context();
    let host = ctx.realm().host_defined();
    host.get::<WorldData>()?.prototype(proto_id)
}

/// The ids of the prototypes that the current world has, in the order in which they were set.
pub(super) fn made_prototypes(cx: &mut impl ContextAccess) -> Vec<u16> {
    let ctx = cx.boa_context();
    let host = ctx.realm().host_defined();
    host.get::<WorldData>().map_or_else(Vec::new, |world| {
        world.prototypes.borrow().iter().map(|row| row.id).collect()
    })
}

/// Sets the holder of the `[LegacyUnforgeable]` members of the interface `proto_id` in the current world, in place
/// of an earlier one. A wrapper of that interface that is made in this world after the call has the holder's
/// properties as its own (`wrap`); one that was made before it has not, so the holder is made with the interface's
/// other objects, before any wrapper of the interface can exist.
///
/// # Panics
/// If the current realm is not a world.
pub fn set_world_unforgeable_holder(cx: &mut impl ContextAccess, proto_id: u16, holder: &JsObject) {
    let ctx = cx.boa_context();
    let host = ctx.realm().host_defined();
    let world = host
        .get::<WorldData>()
        .expect("the current realm is not a world");
    let mut rows = world.holders.borrow_mut();
    match rows.iter_mut().find(|row| row.id == proto_id) {
        Some(row) => row.object = holder.clone(),
        None => rows.push(Prototype {
            id: proto_id,
            object: holder.clone(),
        }),
    }
}

/// The holder of the `[LegacyUnforgeable]` members of the interface `proto_id` in the current world, if the
/// interface has any and its objects have been made.
pub fn world_unforgeable_holder(cx: &mut impl ContextAccess, proto_id: u16) -> Option<JsObject> {
    let ctx = cx.boa_context();
    let host = ctx.realm().host_defined();
    host.get::<WorldData>()?.unforgeable_holder(proto_id)
}

/// Sets the handler of the proxies of the interface `proto_id` in the current world (what `create_proxy_handler`
/// calls). A wrapper of that interface that is made in this world after the call is a proxy with this handler
/// (`wrap`); one that was made before it is not.
///
/// # Panics
/// If the current realm is not a world.
pub(super) fn set_world_proxy_handler(
    cx: &mut impl ContextAccess,
    proto_id: u16,
    handler: &JsObject,
) {
    let ctx = cx.boa_context();
    let host = ctx.realm().host_defined();
    let world = host
        .get::<WorldData>()
        .expect("the current realm is not a world");
    let mut rows = world.handlers.borrow_mut();
    match rows.iter_mut().find(|row| row.id == proto_id) {
        Some(row) => row.object = handler.clone(),
        None => rows.push(Prototype {
            id: proto_id,
            object: handler.clone(),
        }),
    }
}

/// The handler of the proxies of the interface `proto_id` in the current world, if the interface has indexed or
/// named properties and its objects have been made.
pub fn world_proxy_handler(cx: &mut impl ContextAccess, proto_id: u16) -> Option<JsObject> {
    let ctx = cx.boa_context();
    let host = ctx.realm().host_defined();
    host.get::<WorldData>()?.proxy_handler(proto_id)
}

/// Sets the attribute `length` of the interface `proto_id` in the current world, in place of an earlier one.
///
/// # Panics
/// If the current realm is not a world.
pub(super) fn set_world_length_attribute(
    cx: &mut impl ContextAccess,
    proto_id: u16,
    attribute: &Gc<LengthAttribute>,
) {
    let ctx = cx.boa_context();
    let host = ctx.realm().host_defined();
    let world = host
        .get::<WorldData>()
        .expect("the current realm is not a world");
    let mut rows = world.lengths.borrow_mut();
    match rows.iter_mut().find(|row| row.id == proto_id) {
        Some(row) => row.attribute = attribute.clone(),
        None => rows.push(Length {
            id: proto_id,
            attribute: attribute.clone(),
        }),
    }
}

/// The attribute `length` that [`set_world_length_attribute`] was given for the interface `proto_id`, if any.
pub(super) fn world_length_attribute(
    cx: &mut impl ContextAccess,
    proto_id: u16,
) -> Option<Gc<LengthAttribute>> {
    let ctx = cx.boa_context();
    let host = ctx.realm().host_defined();
    host.get::<WorldData>()?
        .lengths
        .borrow()
        .iter()
        .find(|row| row.id == proto_id)
        .map(|row| row.attribute.clone())
}

/// Sets the interface object (or the object of a callback interface or a namespace) with the constructor id
/// `constructor_id` in the current world, in place of an earlier one. `GetConstructorObject` of the generated
/// bindings reads it.
///
/// # Panics
/// If the current realm is not a world.
pub fn set_world_interface_object(
    cx: &mut impl ContextAccess,
    constructor_id: u16,
    object: &JsObject,
) {
    let ctx = cx.boa_context();
    let host = ctx.realm().host_defined();
    let world = host
        .get::<WorldData>()
        .expect("the current realm is not a world");
    let mut rows = world.interfaces.borrow_mut();
    match rows.iter_mut().find(|row| row.id == constructor_id) {
        Some(row) => row.object = object.clone(),
        None => rows.push(Prototype {
            id: constructor_id,
            object: object.clone(),
        }),
    }
}

/// The interface object with the constructor id `constructor_id` in the current world, if it has been made.
pub fn world_interface_object(
    cx: &mut impl ContextAccess,
    constructor_id: u16,
) -> Option<JsObject> {
    let ctx = cx.boa_context();
    let host = ctx.realm().host_defined();
    let world = host.get::<WorldData>()?;
    world
        .interfaces
        .borrow()
        .iter()
        .find(|row| row.id == constructor_id)
        .map(|row| row.object.clone())
}

/// Says which globals the current world is exposed as: the bits of the generator's `Globals` flags, as a number.
/// `Exposed=` of an interface is checked against it (`Globals::contains`), as SpiderMonkey checks the `global` of
/// the class of the global object. A world that has not been told has none, and exposes no interface.
///
/// # Panics
/// If the current realm is not a world.
pub fn set_world_exposure(cx: &mut impl ContextAccess, globals: u32) {
    let ctx = cx.boa_context();
    let host = ctx.realm().host_defined();
    let world = host
        .get::<WorldData>()
        .expect("the current realm is not a world");
    world.exposure.set(globals);
}

/// The globals that the current world is exposed as (see [`set_world_exposure`]), or 0 if the realm is not a
/// world.
pub fn world_exposure(cx: &mut impl ContextAccess) -> u32 {
    let ctx = cx.boa_context();
    let host = ctx.realm().host_defined();
    host.get::<WorldData>()
        .map_or(0, |world| world.exposure.get())
}

/// Sets the document of the current world: the DOM object that its global's `document` is.
///
/// # Panics
/// If the current realm is not a world.
pub fn set_world_document<T: DomObject>(cx: &mut impl ContextAccess, document: &T) {
    let handle = Dom::from_ref(document);
    // SAFETY: a DOM object starts with its `Reflector`, which starts with a `ReflectorBase`
    // (`DomObject`), both aligned to 8, and the allocation is traced as what it was made as.
    let base = unsafe { Dom::cast_unchecked::<ReflectorBase>(handle) };
    let ctx = cx.boa_context();
    let host = ctx.realm().host_defined();
    let world = host
        .get::<WorldData>()
        .expect("the current realm is not a world");
    *world.document.borrow_mut() = Some(base);
}

/// The document of the current world, if it has one and it is a `T`.
pub fn world_document<T: DomObject>(cx: &mut impl ContextAccess) -> Option<DomRoot<T>> {
    let ctx = cx.boa_context();
    let base = {
        let host = ctx.realm().host_defined();
        let world = host.get::<WorldData>()?;
        let document = world.document.borrow();
        document.clone()?
    };
    downcast_base(base)
}

/// Sets the principals of the current realm, in place of earlier ones: what SpiderMonkey's `SetRealmPrincipals`
/// does. The value is `script_bindings::principals::ServoJSPrincipals` (an origin), which the stand-in has no type for:
/// it keeps one `Rc` of anything, in the realm's host data, and [`world_principals`] gives it back as the type that
/// the caller says. The realm drops it with the realm.
///
/// # Panics
/// If the current realm is not a world.
pub fn set_world_principals(cx: &mut impl ContextAccess, principals: Rc<dyn Any>) {
    let ctx = cx.boa_context();
    let host = ctx.realm().host_defined();
    let world = host
        .get::<WorldData>()
        .expect("the current realm is not a world");
    *world.principals.borrow_mut() = Some(principals);
}

/// The principals of the current realm as a `T`, if it has some and they are a `T`.
pub fn world_principals<T: Any>(cx: &mut impl ContextAccess) -> Option<Rc<T>> {
    let ctx = cx.boa_context();
    let host = ctx.realm().host_defined();
    let principals = host.get::<WorldData>()?.principals.borrow().clone()?;
    principals.downcast::<T>().ok()
}

/// Sets the content security policy of the current realm, an isolated world, in place of an earlier one. The value must
/// hold nothing of the collector's.
///
/// # Panics
/// If the current realm is not an isolated world: the policy of a page is its document's.
pub fn set_world_policy(cx: &mut impl ContextAccess, policy: Rc<dyn Any>) {
    let ctx = cx.boa_context();
    let host = ctx.realm().host_defined();
    let world = host
        .get::<WorldData>()
        .expect("the current realm is not a world");
    assert_ne!(world.number, PAGE_WORLD, "a page has its document's policy");
    *world.policy.borrow_mut() = Some(policy);
}

/// The policy that [`set_world_policy`] gave the current realm, as a `T`, if it has one and it is a `T`.
pub fn world_policy<T: Any>(cx: &mut impl ContextAccess) -> Option<Rc<T>> {
    let ctx = cx.boa_context();
    let host = ctx.realm().host_defined();
    let policy = host.get::<WorldData>()?.policy.borrow().clone()?;
    policy.downcast::<T>().ok()
}

/// Reads a handle to a base as a handle to a `T`, if the object is one.
pub(super) fn downcast_base<T: DomObject>(base: Dom<ReflectorBase>) -> Option<DomRoot<T>> {
    if !T::derives(base.proto_id()) {
        return None;
    }
    // SAFETY: the object says it is a `T` or derived from one (`derives`, which is a promise of
    // `DomObject`), and a `T` is at offset 0 of the allocation, as its base is.
    Some(unsafe { Dom::cast_unchecked::<T>(base) }.into())
}
