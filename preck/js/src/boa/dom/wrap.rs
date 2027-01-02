// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Wrappers: the object of the engine that script sees for a DOM object, one for each world.
//!
//! A wrapper is a `JsObject` whose Rust data is a [`WrapperData`]: a handle to the DOM object
//! (read as a handle to its [`ReflectorBase`], so that one type serves every interface), the
//! realm it was made in, and the number of its world. The DOM object holds its wrappers in its
//! [`Reflector`](super::Reflector). The two hold each other, which is harmless to a tracing
//! collector (probe check 16): the DOM object lives as long as any world's wrapper is reachable,
//! and every wrapper lives as long as the DOM object does, so a property that a script put on a
//! wrapper is there the next time the script looks the node up (probe check 7).
//!
//! `wrap` finds the world in the current realm's host data, returns the wrapper that the object
//! has in that world if it has one, and otherwise makes it with the prototype that the world
//! has for the object's prototype id. A wrapper made for one world is never handed to another.
//!
//! `wrap_with_proto` and `reflect_dom_object_with_proto` make the wrapper with a prototype that
//! the caller gives: the `prototype` of the `new.target` of a constructor, so that an object that
//! script made with `new A()` for a `class A extends Foo {}` has `A.prototype` and not
//! `Foo.prototype` (decision D4 of milestone 2, milestone 3 issue 11). `None` is `wrap`.
//!
//! # Unforgeable members (milestone 3, issue 16)
//!
//! An interface that has `[LegacyUnforgeable]` members (`Event.isTrusted`) gives each wrapper those members as
//! own properties that are not configurable. The world has one holder for the interface, made once when the
//! interface's objects are (`interface::create_unforgeable_holder`), and a new wrapper is given the holder's
//! properties as it is made: the same getter and setter function objects for every wrapper of the interface in the
//! world, and a property storage of the wrapper's own. The holder is the one of the object's own interface (its
//! prototype id), not of the `new.target` that gave the prototype, as SpiderMonkey's
//! `CopyLegacyUnforgeablePropertiesToInstance` takes the canonical prototype's.
//!
//! # The realm of a wrapper
//!
//! The stand-in cannot say which realm an object of Boa belongs to (`stand-in-slice-1.md`, row 7)
//! and records the realm where it made or first met the object. A wrapper is made here and
//! recorded here, with the current realm, which is its world's; so `AutoRealm::new` on a
//! pointer to a wrapper enters the realm of the wrapper's world, wherever the pointer was
//! asked for. The data of the wrapper holds the realm too ([`wrapper_realm`]), and the test of
//! the second and third world compares the two.

use std::cell::OnceCell;
use std::ptr::NonNull;
use std::rc::Rc;

use boa_engine::builtins::error::StackTrace;
use boa_engine::context::intrinsics::Intrinsics;
use boa_engine::object::{JsObject, ObjectInitializer};
use boa_engine::realm::Realm;
use boa_engine::value::JsValue;
use boa_engine::{Context, js_string};
use boa_gc::{Finalize, Trace, Tracer};

use super::handle::{Dom, DomRoot};
use super::late_interfaces::make_prototype;
use super::live;
use super::proxy::{object_in_front, proxy_target};
use super::reflector::{DomObject, HasPrototype, PAGE_WORLD, PrototypeInitializer, ReflectorBase};
use super::window_proxy::{
    existing_window_this, install_window_this, is_unreachable_window_proxy, new_window_this,
};
use super::world::{ContextAccess, WorldData, downcast_base, world_number};
use crate::boa::context::JSContext;
use crate::boa::gc::HandleObject;
use crate::boa::jsapi::JSObject;
use crate::boa::object::{object_from_raw, object_to_raw, register_realm};
use crate::boa::realm::AutoRealm;

/// The data of a wrapper.
#[derive(Trace, Finalize, boa_engine::JsData)]
pub(super) struct WrapperData {
    /// The DOM object, as the start of every DOM object.
    base: Dom<ReflectorBase>,
    /// The realm the wrapper was made in. A global object is made before its realm exists (the engine asks the
    /// host for the object and makes the realm around it), so the slot is filled afterwards.
    realm: RealmSlot,
    #[unsafe_ignore_trace]
    world: u32,
    /// The `[[Stack]]` of an object that is an error (`DOMException`): `None` for every other object, and for
    /// the copy of an error that had none. In a box, so that a wrapper pays one word for it.
    error_stack: Option<Box<StackTrace>>,
    /// Counts the wrapper while it is alive.
    _counted: CountedWrapper,
}

/// The realm of a wrapper, set once. It is the size of a realm, so a wrapper pays nothing for the slot being
/// fillable late (`docs/design/boa-swap/unforgeable-members.md` counts the bytes of a wrapper).
struct RealmSlot(OnceCell<Realm>);

impl RealmSlot {
    fn new(realm: Realm) -> RealmSlot {
        RealmSlot(OnceCell::from(realm))
    }

    fn empty() -> RealmSlot {
        RealmSlot(OnceCell::new())
    }
}

impl Finalize for RealmSlot {
    boa_gc::empty_finalize!();
}

// SAFETY: the only thing in the slot that the collector must know of is the realm, and each method hands the call
// on to it, as the derived implementation of a struct with one field does.
unsafe impl Trace for RealmSlot {
    unsafe fn trace(&self, tracer: &mut Tracer) {
        if let Some(realm) = self.0.get() {
            // SAFETY: as for the caller, which is the collector.
            unsafe { Trace::trace(realm, tracer) }
        }
    }

    unsafe fn trace_non_roots(&self) {
        if let Some(realm) = self.0.get() {
            // SAFETY: as above.
            unsafe { Trace::trace_non_roots(realm) }
        }
    }

    fn run_finalizer(&self) {
        if let Some(realm) = self.0.get() {
            Trace::run_finalizer(realm);
        }
    }
}

/// Counts a wrapper from the time it is made until it is dropped. It is a field of its own,
/// because a struct that derives `Trace` cannot have a `Drop` (the derive writes one).
struct CountedWrapper;

impl CountedWrapper {
    fn new() -> CountedWrapper {
        live::wrapper_made();
        CountedWrapper
    }
}

impl Finalize for CountedWrapper {
    boa_gc::empty_finalize!();
}

// SAFETY: it holds nothing.
unsafe impl Trace for CountedWrapper {
    boa_gc::empty_trace!();
}

impl Drop for CountedWrapper {
    fn drop(&mut self) {
        live::wrapper_freed();
    }
}

impl WrapperData {
    fn new(base: Dom<ReflectorBase>, realm: Realm, world: u32) -> WrapperData {
        WrapperData {
            base,
            realm: RealmSlot::new(realm),
            world,
            error_stack: None,
            _counted: CountedWrapper::new(),
        }
    }
}

/// Makes the realm of a new isolated world of a page whose global object is another wrapper of `window`, the DOM object
/// that the page's own global object is the wrapper of (issue 2752, `docs/design/extensions.md`, section 2.2). The
/// page's wrapper does not change. The realm has no interfaces, principals or policy yet.
///
/// # Panics
/// If `window` has no wrapper in the page's world, or as [`MaybeUnreflectedDom::reflect_as_global`].
pub fn isolated_global_of<T: DomObject>(
    window: &T,
    cx: &mut impl ContextAccess,
    exposure: u32,
) -> JsObject {
    assert!(
        existing_wrapper(window, PAGE_WORLD).is_some(),
        "an isolated world is made beside the page's"
    );
    let same = MaybeUnreflectedDom {
        dom: Dom::from_ref(window),
    };
    same.reflect_as_isolated_global(cx, exposure).1
}

/// The pointer to the wrapper that `dom` has in the world of the current realm, made if it has
/// none. `given` is the prototype of the wrapper if it is made: the `prototype` of the `new.target` of a
/// constructor (`class A extends Foo {}` makes `A.prototype`, which has `Foo.prototype` in its chain); `None` is
/// the world's prototype for the interface. A wrapper that exists is returned as it is.
fn wrapper_in<T: DomObject>(
    ctx: &mut Context,
    dom: &T,
    given: Option<&JsObject>,
) -> NonNull<JSObject> {
    let base: &ReflectorBase = dom.reflector().base();
    let of_the_world = |ctx: &Context| {
        let host = ctx.realm().host_defined();
        let world = host.get::<WorldData>().expect(
            "the current realm is not a world: `install_world` makes a realm one, before an object is wrapped in it",
        );
        // First, because nearly every call is for an object that has one, and the tables are searched row by row.
        if let Some(existing) = NonNull::new(base.wrapper(world.number)) {
            return Err(existing);
        }
        Ok((
            world.number,
            world.prototype(base.proto_id()),
            world.unforgeable_holder(base.proto_id()),
            world.proxy_handler(base.proto_id()),
        ))
    };
    let mut found = match of_the_world(ctx) {
        Ok(found) => found,
        Err(existing) => return existing,
    };
    // An interface that this world has not needed before. The holder and the handler are made with the prototype.
    if found.1.is_none() && make_prototype(ctx, base.proto_id()) {
        found = match of_the_world(ctx) {
            Ok(found) => found,
            Err(existing) => return existing,
        };
    }
    let (number, prototype, holder, handler) = found;
    let prototype = match given {
        Some(given) => given.clone(),
        None => prototype.unwrap_or_else(|| {
            panic!(
                "world {number} has no prototype for the interface {}: `set_world_prototype` first",
                base.proto_id()
            )
        }),
    };

    let handle = Dom::from_ref(dom);
    // SAFETY: a DOM object starts with its `Reflector`, which starts with a `ReflectorBase`
    // (`DomObject`), both aligned to 8, and the allocation is traced as what it was made as.
    let base_handle = unsafe { Dom::cast_unchecked::<ReflectorBase>(handle) };
    let realm = ctx.realm().clone();
    let mut data = WrapperData::new(base_handle, realm, number);
    if is_error_interface(base.proto_id()) {
        // The calls of now: a `DOMException` is wrapped by what makes it.
        data.error_stack = Some(Box::new(StackTrace::capture(ctx)));
    }
    // On a shared shape (the one of an ordinary object with this prototype), not on a shape of its own: a
    // wrapper that has own properties, the unforgeable members of its interface or what script puts on it, then
    // pays for their slots, and the key table of the shape is shared by every wrapper that has the same ones.
    // `from_proto_and_data` makes a shape for each object, with a table that costs about 320 bytes once the
    // first property is defined (`docs/design/boa-swap/unforgeable-members.md`).
    let object = ObjectInitializer::with_native_data_and_proto(data, prototype, ctx).build();
    // The object's own address is the pointer; its data records the world's realm (`object.rs`). An interface
    // with indexed or named properties has another object in front of the wrapper (issue 20): script sees that one,
    // which is the pointer, and the wrapper is its target, which holds the DOM object, the unforgeable members and
    // whatever script puts on the object.
    if let Some(holder) = holder {
        copy_unforgeable_properties(ctx, &holder, &object);
    }
    let pointer = match handler {
        Some(handler) => object_to_raw(&object_in_front(ctx, &object, &handler)),
        None => object_to_raw(&object),
    };
    base.set_wrapper(number, pointer);
    NonNull::new(pointer).expect("an object's address is not null")
}

/// Gives `wrapper` the properties of `holder`, in the holder's order, each with the attributes that the holder
/// has: what SpiderMonkey's `CopyLegacyUnforgeablePropertiesToInstance` does with
/// `JS_InitializePropertiesFromCompatibleNativeObject`. The properties are not configurable, so script cannot
/// delete or redefine them; the functions of an accessor are the holder's, so every wrapper of the interface in
/// the world has the same getter object. The wrapper is new and ordinary, and the holder has only the properties
/// that `create_unforgeable_holder` defined on it, so no step can fail.
fn copy_unforgeable_properties(ctx: &mut Context, holder: &JsObject, wrapper: &JsObject) {
    let keys = holder
        .own_property_keys(ctx)
        .expect("the holder is an ordinary object");
    for key in keys {
        let descriptor = holder
            .borrow()
            .properties()
            .get(&key)
            .expect("a key of the holder is a property of it");
        wrapper
            .define_property_or_throw(key, descriptor, ctx)
            .expect("a new wrapper is an ordinary object that can have these properties");
    }
}

/// The wrapper of `dom` for the world of the current realm, as the pointer that the rest of the
/// stand-in uses. It is made if it does not exist, with the prototype that the world has for the
/// object's prototype id.
///
/// The pointer keeps nothing alive; the DOM object does, through its reflector. Asking again,
/// in the same world, gives the same pointer, for as long as the DOM object lives.
///
/// # Panics
/// If the current realm is not a world (`install_world`), or the world has no prototype for the
/// object's prototype id (`set_world_prototype`).
pub fn wrap<T: DomObject>(dom: &T, cx: &mut impl ContextAccess) -> *mut JSObject {
    wrapper_in(cx.boa_context(), dom, None).as_ptr()
}

/// The wrapper that `dom` has in the world `world`, if it has one: nothing is made. A global's wrapper in its own
/// world is the global object, which is how a test finds the global of a realm that `reflect_as_global` made.
pub fn existing_wrapper<T: DomObject>(dom: &T, world: u32) -> Option<NonNull<JSObject>> {
    NonNull::new(dom.reflector().base().wrapper(world))
}

/// The same as [`wrap`], as Boa's own object, for code that is written for Boa.
pub fn wrap_object<T: DomObject>(dom: &T, cx: &mut impl ContextAccess) -> JsObject {
    wrap_object_with_proto(dom, None, cx)
}

/// [`wrap`] with the prototype of the wrapper given: what a constructor passes when script made the object with
/// `new` on a class that extends the interface (`new.target.prototype`), and `None` for the world's prototype of
/// the interface, as `wrap` has it. If the object has a wrapper in this world already, that wrapper is returned and
/// `proto` is not read: the prototype of a wrapper is decided when it is made.
pub fn wrap_with_proto<T: DomObject>(
    dom: &T,
    proto: Option<&JsObject>,
    cx: &mut impl ContextAccess,
) -> *mut JSObject {
    wrapper_in(cx.boa_context(), dom, proto).as_ptr()
}

/// The same as [`wrap_with_proto`], as Boa's own object.
pub fn wrap_object_with_proto<T: DomObject>(
    dom: &T,
    proto: Option<&JsObject>,
    cx: &mut impl ContextAccess,
) -> JsObject {
    let pointer = wrapper_in(cx.boa_context(), dom, proto);
    // SAFETY: the DOM object holds the wrapper in its reflector, and the caller holds the DOM
    // object (it has a reference to it).
    unsafe { object_from_raw(pointer) }
}

/// The DOM object that a wrapper stands for, as a `T`, if the object is a wrapper and its
/// prototype id says it is a `T` or derived from one.
///
/// `T` can be an ancestor of the object's own interface: a `Node` method that is called on the
/// wrapper of an `Element` gets the element as a `Node`.
pub fn unwrap_dom<T: DomObject>(object: &JsObject) -> Option<DomRoot<T>> {
    let base = with_wrapper_data(object, |data| data.base.clone())?;
    downcast_base(base)
}

/// Reads the data of the wrapper that `object` is, or of the wrapper that is behind it (an interface with indexed or
/// named properties, issue 20): no script runs.
fn with_wrapper_data<R>(object: &JsObject, read: impl FnOnce(&WrapperData) -> R) -> Option<R> {
    if let Some(data) = object.downcast_ref::<WrapperData>() {
        return Some(read(&data));
    }
    let target = proxy_target(object)?;
    let data = target.downcast_ref::<WrapperData>()?;
    Some(read(&data))
}

/// The same as [`unwrap_dom`], for a value that script passed.
pub fn unwrap_dom_value<T: DomObject>(value: &JsValue) -> Option<DomRoot<T>> {
    let object = value.as_object()?;
    unwrap_dom(&object)
}

/// [`unwrap_dom`] of an object that script gave to the host, as an argument of an interface type: a window proxy is
/// followed to its `Window` only if the realm that is current may reach that window, and otherwise it is no `T`,
/// with no exception left pending (SpiderMonkey's `CheckedUnwrap`). `unwrap_dom` itself asks nothing.
pub fn unwrap_dom_of_script<T: DomObject>(
    cx: &mut impl ContextAccess,
    object: &JsObject,
) -> Option<DomRoot<T>> {
    if is_unreachable_window_proxy(cx.boa_context(), object) {
        return None;
    }
    unwrap_dom(object)
}

/// The number of the world that `object` was made a wrapper in, if it is a wrapper (or the proxy of one).
pub fn wrapper_world(object: &JsObject) -> Option<u32> {
    with_wrapper_data(object, |data| data.world)
}

/// The realm that `object` was made a wrapper in, if it is a wrapper (or the proxy of one).
pub fn wrapper_realm(object: &JsObject) -> Option<Realm> {
    with_wrapper_data(object, |data| data.realm.0.get().cloned()).flatten()
}

/// [`wrapper_realm`] of a wrapper itself, never of a proxy's target.
pub(super) fn own_wrapper_realm(object: &JsObject) -> Option<Realm> {
    object.downcast_ref::<WrapperData>()?.realm.0.get().cloned()
}

/// Calls `read` with the realm of a wrapper itself, never of a proxy's target. It must not change `object`.
pub(super) fn with_own_realm<R>(object: &JsObject, read: impl FnOnce(&Realm) -> R) -> Option<R> {
    object
        .downcast_ref::<WrapperData>()?
        .realm
        .0
        .get()
        .map(read)
}

/// A DOM object that has been put into the collector and may not have a wrapper yet. Servo's
/// `MaybeUnreflectedDom`.
///
/// # A pointer to the box is no longer valid
///
/// `from_box` and `from_rc` **move** the value into the collector, as `Dom::new` does. In Servo
/// they keep the box (`Box::leak`) or the `Rc` (`Rc::into_raw`), so a pointer taken to the value
/// before the call is the pointer to the object afterwards. Here the value is copied to a new
/// place, and a pointer taken before the call points at memory that is freed, or reused. Take
/// the pointer after, with [`MaybeUnreflectedDom::as_ptr`] or from the handle that `reflect_in`
/// returns. The pull request lists the places in `script` that take one first.
pub struct MaybeUnreflectedDom<T: DomObject> {
    dom: Dom<T>,
}

impl<T> MaybeUnreflectedDom<T>
where
    T: DomObject + PrototypeInitializer + HasPrototype,
{
    /// Moves the value into the collector, with its prototype id set. Servo's `from_box`.
    // The signature is Servo's: generated code passes a `Box`, and moving out of it is the point.
    #[expect(clippy::boxed_local)]
    pub fn from_box(mut value: Box<T>) -> Self {
        value.set_proto_id(T::PROTOTYPE_ID);
        MaybeUnreflectedDom {
            dom: Dom::new(*value),
        }
    }

    /// Moves the value out of its `Rc` into the collector, with its prototype id set. Servo's
    /// `from_rc`.
    ///
    /// # Panics
    /// If the `Rc` is not the only owner, and no `Weak` of it exists: Servo's `Rc::get_mut`
    /// fails in the same two cases, "Could not set reflector".
    pub fn from_rc(mut value: Rc<T>) -> Self {
        Rc::get_mut(&mut value)
            .expect("Could not set reflector")
            .set_proto_id(T::PROTOTYPE_ID);
        let Ok(value) = Rc::try_unwrap(value) else {
            panic!("Could not set reflector");
        };
        MaybeUnreflectedDom {
            dom: Dom::new(value),
        }
    }
}

impl<T: DomObject> MaybeUnreflectedDom<T> {
    /// The address of the object in the collector. It does not move.
    pub fn as_ptr(&self) -> *const T {
        self.dom.as_ptr()
    }

    /// Makes the page world's wrapper in the current realm, which must be the page world's, and
    /// counts the associated memory. Returns the object as a root.
    ///
    /// This is where Servo's `reflect_with` calls `init_reflector`.
    ///
    /// # Panics
    /// If the current realm is not the page world, or the object has a wrapper in it.
    pub fn reflect_in_realm(self, cx: &mut impl ContextAccess) -> DomRoot<T> {
        self.reflect_in_realm_with_proto(cx, None)
    }

    /// [`MaybeUnreflectedDom::reflect_in_realm`] with the prototype of the wrapper given
    /// (`new.target.prototype` of a constructor); `None` is the world's prototype of the interface.
    pub fn reflect_in_realm_with_proto(
        self,
        cx: &mut impl ContextAccess,
        proto: Option<&JsObject>,
    ) -> DomRoot<T> {
        let ctx = cx.boa_context();
        assert_eq!(
            world_number(ctx),
            Some(PAGE_WORLD),
            "the current realm is not the page world"
        );
        assert!(
            self.dom.reflector().base().wrapper(PAGE_WORLD).is_null(),
            "the object is reflected already"
        );
        wrapper_in(ctx, &*self.dom, proto);
        self.dom.reflector().count_memory(&*self.dom);
        self.dom.into()
    }

    /// Enters the realm of `global`, which must be the page world's global, and reflects the
    /// object there (see [`MaybeUnreflectedDom::reflect_in_realm`]).
    pub fn reflect_in(self, cx: &mut JSContext, global: HandleObject<'_>) -> DomRoot<T> {
        self.reflect_in_with_proto(cx, global, None)
    }

    /// [`MaybeUnreflectedDom::reflect_in`] with the prototype of the wrapper given: Servo's
    /// `reflect_with_proto`, the object of `new.target.prototype` that `get_desired_proto` found, or `None` for
    /// the world's prototype of the interface.
    ///
    /// If an isolated world asks (the realm that is current at the call), the prototype is one of that world's, and
    /// the page's wrapper must not have it: a page that is given the object (an event, by `dispatchEvent`) would
    /// reach the other world's global object through it. So the page's wrapper has the page's prototype, and the
    /// world that asks gets its own wrapper here, with `proto` (issue 2752, step A2).
    pub fn reflect_in_with_proto(
        self,
        cx: &mut JSContext,
        global: HandleObject<'_>,
        proto: Option<HandleObject<'_>>,
    ) -> DomRoot<T> {
        let target = NonNull::new(global.get()).expect("the global is not null");
        let proto = proto.map(|proto| {
            let pointer = NonNull::new(proto.get()).expect("the prototype is not null");
            // SAFETY: the handle holds an object that something keeps alive.
            unsafe { object_from_raw(pointer) }
        });
        if proto.is_some() && world_number(cx).is_some_and(|number| number != PAGE_WORLD) {
            let object = {
                let mut realm = AutoRealm::new(cx, target);
                self.reflect_in_realm_with_proto(&mut realm, None)
            };
            wrapper_in(cx.boa_context(), &*object, proto.as_ref());
            return object;
        }
        let mut realm = AutoRealm::new(cx, target);
        self.reflect_in_realm_with_proto(&mut realm, proto.as_ref())
    }

    /// The object as a root, with no wrapper. For an object that is wrapped in a world later,
    /// or made in a world that is not the page's.
    pub fn into_root(self) -> DomRoot<T> {
        self.dom.into()
    }

    /// Makes a realm whose global object is this DOM object's wrapper, and makes the realm a world (issue 22 of
    /// `docs/design/boa-swap/milestone-3.md`): `Context::create_realm` asks the host for the global object, and
    /// the host (`js::jobs::Hooks`) gives it the data of a wrapper, which holds this object. SpiderMonkey's
    /// `create_global_object` makes a `JSClass` that is a global and a DOM global, and keeps the object in a
    /// reserved slot; here the global is the wrapper like any other, so `unwrap_dom` finds the object in it.
    ///
    /// The world's number is [`PAGE_WORLD`], for every page global and every worker's global (decision D6 of
    /// `docs/design/boa-swap/milestone-4.md`): the `Window`s of one page, a same-origin frame's and the next
    /// document's among them, share one wrapper for each DOM object (identity and expandos), as the frames of one
    /// origin do in a browser, and `Reflector::get_jsobject`, which reads the page world's slot, is not null for
    /// the objects of any of them. Two realms of one world have two sets of prototypes: a wrapper is made with the
    /// prototypes of the realm that is current when it is made, which is the realm of the global that the object
    /// was reflected in ([`MaybeUnreflectedDom::reflect_in`] enters it), and is then the object's one wrapper in
    /// every realm of the world. A world's exposure (what `Exposed=` is checked against) is `exposure`. The
    /// realm is left as it was found: the caller enters the new one (`AutoRealm`) to define what the global has.
    /// Returns the object as a root and the global object, which the object's wrapper holds alive.
    ///
    /// # Panics
    /// If the context is not a runtime's (`js::rust::Runtime`), whose host hooks make the global object.
    pub fn reflect_as_global(
        self,
        cx: &mut impl ContextAccess,
        exposure: u32,
    ) -> (DomRoot<T>, JsObject) {
        self.reflect_as_global_in_world(cx, exposure, PAGE_WORLD, false)
    }

    /// [`MaybeUnreflectedDom::reflect_as_global`] for the global of a `Window`: the realm's `this` is not the global
    /// object but a window proxy's object that points at it, which the `WindowProxy` of the window is made from
    /// ([`window_proxy_object`](super::window_proxy::window_proxy_object); issue 6 of
    /// `docs/design/boa-swap/milestone-4.md`). Boa takes a realm's `this` from the host's hook when the realm is
    /// made, so the object is made with it.
    ///
    /// # Panics
    /// As [`MaybeUnreflectedDom::reflect_as_global`].
    pub fn reflect_as_window_global(
        self,
        cx: &mut impl ContextAccess,
        exposure: u32,
    ) -> (DomRoot<T>, JsObject) {
        self.reflect_as_global_in_world(cx, exposure, PAGE_WORLD, true)
    }

    /// [`MaybeUnreflectedDom::reflect_as_global`] for the realm of an isolated world of the page (a content script's,
    /// milestone 9): the world's number is the next that this thread has given to an isolated world, 1, 2 and so on,
    /// and the DOM objects that the realm sees are wrapped again in it, with its own prototypes. It is the only way a
    /// global gets a number other than [`PAGE_WORLD`].
    ///
    /// # Panics
    /// As [`MaybeUnreflectedDom::reflect_as_global`].
    pub fn reflect_as_isolated_global(
        self,
        cx: &mut impl ContextAccess,
        exposure: u32,
    ) -> (DomRoot<T>, JsObject) {
        self.reflect_as_global_in_world(cx, exposure, next_isolated_world(), false)
    }

    fn reflect_as_global_in_world(
        self,
        cx: &mut impl ContextAccess,
        exposure: u32,
        world: u32,
        window_proxy: bool,
    ) -> (DomRoot<T>, JsObject) {
        let ctx = cx.boa_context();
        let base = {
            let handle = Dom::from_ref(&*self.dom);
            // SAFETY: as in `wrapper_in`: a DOM object starts with its `Reflector`, which starts with a
            // `ReflectorBase`, and the allocation is traced as what it was made as.
            unsafe { Dom::cast_unchecked::<ReflectorBase>(handle) }
        };
        let hooks = crate::boa::jobs::hooks_of(ctx)
            .expect("the context is a runtime's, whose host hooks make a global object");
        let mut window_this = None;
        *hooks.pending_global.borrow_mut() = Some(PendingGlobal {
            base: base.clone(),
            world,
        });
        if window_proxy {
            let this = hooks
                .reused_window_this
                .borrow_mut()
                .take()
                .and_then(existing_window_this)
                .unwrap_or_else(new_window_this);
            *hooks.window_this.borrow_mut() = Some(this.proxy.clone());
            window_this = Some(this);
        }
        let created = ctx.create_realm();
        let unused = hooks.pending_global.borrow_mut().take();
        assert!(
            unused.is_none(),
            "the engine did not ask the host for the global object"
        );
        assert!(
            hooks.window_this.borrow_mut().take().is_none(),
            "the engine did not ask the host for the realm's this"
        );
        let realm = created.expect("the engine makes a realm");
        let before = ctx.enter_realm(realm.clone());
        let global = ctx.global_object();
        {
            let data = global
                .downcast_ref::<WrapperData>()
                .expect("the host made the global object, with the data of a wrapper");
            assert!(
                data.realm.0.set(realm.clone()).is_ok(),
                "the global object has a realm already"
            );
        }
        register_realm(ctx, &global, &realm);
        remove_shared_memory(ctx, &global);
        if let Some(this) = window_this {
            install_window_this(ctx, this, &global);
        }
        super::world::install_world(ctx, world);
        super::world::set_world_exposure(ctx, exposure);
        ctx.enter_realm(before);
        base.set_wrapper(world, object_to_raw(&global));
        self.dom.reflector().count_memory(&*self.dom);
        (self.dom.into(), global)
    }
}

/// Takes `SharedArrayBuffer` and `Atomics` off the global object of a new realm, which must be the current one. A page
/// has no shared memory: on SpiderMonkey `create_global_object` makes the realm without it
/// (`sharedMemoryAndAtomics_ = false`), and both names are absent. `Atomics.waitAsync` also needs jobs that wait,
/// which the page's job queue does not run (`js::jobs`).
fn remove_shared_memory(ctx: &mut Context, global: &JsObject) {
    for name in [js_string!("SharedArrayBuffer"), js_string!("Atomics")] {
        global
            .delete_property_or_throw(name, ctx)
            .expect("the name of a built-in of a new realm can be deleted");
    }
}

/// What the host's `create_global_object` needs to make the global object of the realm that
/// [`MaybeUnreflectedDom::reflect_as_global`] is making: the DOM object that the global object is the wrapper of,
/// and the number of the world.
pub(crate) struct PendingGlobal {
    base: Dom<ReflectorBase>,
    world: u32,
}

/// The global object of a realm that is made for a DOM object: an ordinary object with the data of a wrapper, whose
/// realm is set when the engine has made it. The engine's own global object is the same, with no data.
pub(crate) fn global_object(intrinsics: &Intrinsics, pending: PendingGlobal) -> JsObject {
    JsObject::from_proto_and_data(
        intrinsics.constructors().object().prototype(),
        WrapperData {
            base: pending.base,
            realm: RealmSlot::empty(),
            world: pending.world,
            error_stack: None,
            _counted: CountedWrapper::new(),
        },
    )
}

thread_local! {
    /// The prototype ids of the interfaces of this thread whose objects are errors: those with
    /// `[ExceptionClass]` (`DOMException`) and those that inherit from one.
    static ERROR_INTERFACES: std::cell::RefCell<Vec<u16>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Says that the objects of the interface `prototype_id` are errors.
pub(super) fn note_error_interface(prototype_id: u16) {
    ERROR_INTERFACES.with_borrow_mut(|ids| {
        if !ids.contains(&prototype_id) {
            ids.push(prototype_id);
        }
    });
}

/// Whether `object` is the wrapper of a DOM object that has an `[[ErrorData]]` internal slot, as Web
/// IDL gives it to a `DOMException`. A script cannot change the answer: the prototype chain is not asked.
pub(crate) fn is_error_wrapper(object: &JsObject) -> bool {
    object
        .downcast_ref::<WrapperData>()
        .is_some_and(|data| is_error_interface(data.base.proto_id()))
}

fn is_error_interface(prototype_id: u16) -> bool {
    ERROR_INTERFACES.with_borrow(|ids| ids.contains(&prototype_id))
}

/// `None` if `object` is not the wrapper of an error ([`is_error_wrapper`]), and else its stack.
pub(crate) fn error_stack(object: &JsObject) -> Option<Option<StackTrace>> {
    let data = object.downcast_ref::<WrapperData>()?;
    is_error_interface(data.base.proto_id()).then(|| data.error_stack.as_deref().cloned())
}

/// Gives the wrapper of an error another stack. `false` if `object` is no such wrapper.
pub(crate) fn set_error_stack(object: &JsObject, stack: Option<StackTrace>) -> bool {
    if !is_error_wrapper(object) {
        return false;
    }
    let Some(mut data) = object.downcast_mut::<WrapperData>() else {
        return false;
    };
    data.error_stack = stack.map(Box::new);
    true
}

thread_local! {
    /// How many isolated worlds this thread has made with `reflect_as_isolated_global`.
    static ISOLATED_WORLDS_MADE: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// The number of the next isolated world: the first is 1, because [`PAGE_WORLD`] (0) is the page's, which every page
/// global and worker global is in (decision D6). A number is never given twice on a thread, so a DOM object that is
/// wrapped in two isolated worlds has two wrappers.
fn next_isolated_world() -> u32 {
    ISOLATED_WORLDS_MADE.with(|made| {
        let number = made.get() + 1;
        made.set(number);
        number
    })
}

/// Reflects a new DOM object in the page world of `global`. Servo's `reflect_dom_object`, with the
/// global's handle in the place of the `GlobalScope`.
pub fn reflect_dom_object<T>(
    cx: &mut JSContext,
    obj: Box<T>,
    global: HandleObject<'_>,
) -> DomRoot<T>
where
    T: DomObject + PrototypeInitializer + HasPrototype,
{
    MaybeUnreflectedDom::from_box(obj).reflect_in(cx, global)
}

/// [`reflect_dom_object`] with the prototype of the wrapper given: Servo's `reflect_dom_object_with_proto`, which
/// a constructor calls with the `prototype` of its `new.target` so that `class A extends Foo {}` gives an object
/// whose prototype is `A.prototype`. `None` is the world's prototype of the interface.
pub fn reflect_dom_object_with_proto<T>(
    cx: &mut JSContext,
    obj: Box<T>,
    global: HandleObject<'_>,
    proto: Option<HandleObject<'_>>,
) -> DomRoot<T>
where
    T: DomObject + PrototypeInitializer + HasPrototype,
{
    MaybeUnreflectedDom::from_box(obj).reflect_in_with_proto(cx, global, proto)
}
