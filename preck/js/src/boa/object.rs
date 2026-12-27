// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What `*mut JSObject`, `*mut JSString` and `jsid` are on Boa.
//!
//! A `*mut JSObject` is the address of the object itself: the allocation that a `JsObject` is a
//! counted handle to. It comes from the fork's topic `raw-handles` (decision record 0003,
//! `boa_engine::value::raw_handles`), and so the same object always has the same pointer, with no
//! box in between and no table to find a box again. Like a SpiderMonkey pointer, it does not keep
//! anything alive. A rooting slot does, by holding a counted `JsObject` (see `gc`).
//!
//! A `*mut JSString` is the address of the string's allocation, from `JsString::into_raw`. Boa's
//! strings are counted, not collected, so something has to own a string between the call that
//! made the pointer and the call that roots it. The thread keeps the strings it has handed out in
//! a list until the next collection after them, which is what a pointer to a string of
//! SpiderMonkey is worth (see [`string_to_raw`]).
//!
//! One thing that the box of the first slice also held is not in the object: its realm. Boa says
//! the realm of a function and of no other object, so [`realm_of`] finds it as
//! `stand-in-slice-1.md`, row 7, says.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr::NonNull;

use boa_engine::object::JsObject;
use boa_engine::prelude::JsData;
use boa_engine::property::PropertyKey;
use boa_engine::realm::Realm;
use boa_engine::value::raw_handles;
use boa_engine::{Context, JsBigInt, JsString, JsSymbol, JsValue, Source};
use boa_gc::{Finalize, Trace};

use super::jsapi::{JSClass, JSObject, JSString, Symbol, jsid};

/// The data of an object made with `JS_NewObject`: its class, so that the class's finalizer can
/// be called when Boa frees the object, the realm that it was made in, and its own address, which
/// the finalizer is given.
#[derive(Trace, JsData)]
pub(crate) struct ClassData {
    #[unsafe_ignore_trace]
    class: *const JSClass,
    realm: Realm,
    #[unsafe_ignore_trace]
    this: Cell<*mut JSObject>,
}

impl ClassData {
    /// An object of `class` with `prototype`, made in `realm`.
    pub(crate) fn object(class: *const JSClass, realm: Realm, prototype: JsObject) -> JsObject {
        let object = JsObject::from_proto_and_data(
            prototype,
            ClassData {
                class,
                realm,
                this: Cell::new(std::ptr::null_mut()),
            },
        );
        if let Some(data) = object.downcast_ref::<ClassData>() {
            data.this.set(object_to_raw(&object));
        }
        object
    }
}

impl Finalize for ClassData {
    fn finalize(&self) {
        // SAFETY: a class outlives the objects made with it, as on SpiderMonkey, and is only
        // read here.
        let finalize = unsafe {
            self.class
                .as_ref()
                .and_then(|class| class.cOps.as_ref())
                .and_then(|ops| ops.finalize)
        };
        if let Some(finalize) = finalize {
            // The object is being freed, as on SpiderMonkey, and its address is still good: the
            // collector has not dropped it. Nothing of the stand-in may be called on it (a
            // counted handle to an object that is being freed would bring it back).
            // SAFETY: a finalizer of a class is written to be called by the engine.
            unsafe { finalize(std::ptr::null_mut(), self.this.get()) };
        }
    }
}

// --- Objects ------------------------------------------------------------------------------------

/// The pointer for `object`. It does not keep the object alive, and no count changes.
pub(crate) fn object_to_raw(object: &JsObject) -> *mut JSObject {
    raw_handles::object_as_raw(object).as_ptr().cast()
}

/// A counted handle to the object that `object` points at.
///
/// # Safety
/// `object` must point to a live object made by `object_to_raw`.
pub(crate) unsafe fn object_from_raw(object: NonNull<JSObject>) -> JsObject {
    // SAFETY: the caller promises that the object is alive.
    unsafe { raw_handles::object_ref_from_raw(object.cast::<c_void>()) }
}

// --- Strings ------------------------------------------------------------------------------------

/// The strings, symbols and big integers that this thread has handed out as pointers, and the number
/// of collections that the thread had made when the first of them was added.
struct Young {
    collections: usize,
    strings: Vec<JsString>,
    symbols: Vec<JsSymbol>,
    bigints: Vec<JsBigInt>,
}

thread_local! {
    static YOUNG: RefCell<Young> = const {
        RefCell::new(Young {
            collections: 0,
            strings: Vec::new(),
            symbols: Vec::new(),
            bigints: Vec::new(),
        })
    };
    static REALMS: RefCell<Option<RealmMap>> = const { RefCell::new(None) };
}

/// The pointer for `string`.
///
/// A string of SpiderMonkey is valid until a collection that nothing roots it for, and the
/// caller roots the result before anything else can allocate. Boa's strings are counted, so the
/// pointer is made valid in the same way: the thread keeps `string` in a list until the first
/// call of this function after a collection (`boa_gc::control::collections` has moved), which
/// is when a string that nothing rooted would have been freed. A rooting slot holds a count of
/// its own (`gc::Keep`). The list is not counted in the collector's bytes, so a thread that
/// makes strings and no allocation of the collector keeps them all until it makes one.
pub(crate) fn string_to_raw(string: JsString) -> *mut JSString {
    let raw = raw_string_pointer(&string);
    keep_young(|young| young.strings.push(string));
    raw
}

/// Adds to the thread's list of what was handed out as a pointer, emptying it first if there has
/// been a collection since it was begun (see [`string_to_raw`]).
fn keep_young(add: impl FnOnce(&mut Young)) {
    YOUNG.with(|young| {
        let mut young = young.borrow_mut();
        let collections = boa_gc::control::collections();
        if young.collections != collections {
            young.collections = collections;
            young.strings.clear();
            young.symbols.clear();
            young.bigints.clear();
        }
        add(&mut young);
    });
}

/// The pointer for `symbol`, valid for as long as one from [`string_to_raw`] is.
pub(crate) fn symbol_to_raw(symbol: JsSymbol) -> *mut Symbol {
    let raw = raw_handles::symbol_as_raw(&symbol).as_ptr().cast();
    keep_young(|young| young.symbols.push(symbol));
    raw
}

/// The pointer for `bigint`, valid for as long as one from [`string_to_raw`] is.
pub(crate) fn bigint_to_raw(bigint: JsBigInt) -> *mut c_void {
    let raw = raw_handles::bigint_as_raw(&bigint).as_ptr();
    keep_young(|young| young.bigints.push(bigint));
    raw
}

fn raw_string_pointer(string: &JsString) -> *mut JSString {
    let raw = string.clone().into_raw();
    // SAFETY: `raw` came from `into_raw` in the line above, and this gives back its count.
    drop(unsafe { JsString::from_raw(raw) });
    raw.as_ptr().cast()
}

/// A counted handle to the string that `string` points at.
///
/// # Safety
/// `string` must point to a live string made by `string_to_raw`.
pub(crate) unsafe fn string_from_raw(string: NonNull<JSString>) -> JsString {
    // SAFETY: the caller promises that the string is alive. The borrowed handle is not dropped,
    // so it gives back no count that it never took.
    let borrowed = std::mem::ManuallyDrop::new(unsafe { JsString::from_raw(string.cast()) });
    JsString::clone(&borrowed)
}

// --- Keys of properties -------------------------------------------------------------------------

/// The `jsid` for a key of Boa's. A string or a symbol in it is a pointer that nothing keeps alive yet (a
/// string is in the thread's list until the next collection, as after [`string_to_raw`]; a symbol is counted
/// by whatever held the key): the caller puts the result in a rooting slot, or keeps the key, before anything
/// else can allocate.
///
/// An index above `i32::MAX` becomes a string key, as on SpiderMonkey, where an integer key is an `int32`.
pub(crate) fn key_to_id(key: &PropertyKey) -> jsid {
    match key {
        PropertyKey::Index(index) => match i32::try_from(index.get()) {
            Ok(index) => jsid::int(index),
            Err(_) => jsid::string(string_to_raw(JsString::from(index.get().to_string()))),
        },
        PropertyKey::String(string) => jsid::string(string_to_raw(string.clone())),
        PropertyKey::Symbol(symbol) => {
            jsid::symbol(raw_handles::symbol_as_raw(symbol).as_ptr().cast())
        },
    }
}

/// The key of Boa's for a `jsid`. `None` for the key that is nothing (`void`).
///
/// A string that is the decimal form of an array index gives the index, as every string key of Boa's does, so
/// the two forms of a large index (see [`key_to_id`]) name the same property.
///
/// # Safety
/// A string or a symbol in `id` must be alive.
pub(crate) unsafe fn id_to_key(id: jsid) -> Option<PropertyKey> {
    if id.is_int() {
        Some(PropertyKey::from(id.to_int() as u32))
    } else if id.is_string() {
        let string = NonNull::new(id.to_string()).expect("a string key has a string");
        // SAFETY: the caller promises that the string is alive.
        Some(PropertyKey::from(unsafe { string_from_raw(string) }))
    } else if id.is_symbol() {
        let symbol = NonNull::new(id.to_symbol()).expect("a symbol key has a symbol");
        // SAFETY: the caller promises that the symbol is alive.
        Some(PropertyKey::from(unsafe {
            raw_handles::symbol_ref_from_raw(symbol.cast::<c_void>())
        }))
    } else {
        None
    }
}

// --- Realms -------------------------------------------------------------------------------------

/// What the realm map holds for a global object: its realm.
#[derive(Trace, Finalize, JsData)]
struct RealmHolder {
    realm: Realm,
}

/// The map from the global object of a realm to a [`RealmHolder`]: a JavaScript `WeakMap` that no
/// script can reach, with its `get` and `set` taken before any script runs (a script may replace
/// those of the prototype). It is weak in its keys, so a global that nothing holds is freed with
/// its realm, as on SpiderMonkey, and the map keeps nothing alive.
struct RealmMap {
    map: JsValue,
    get: JsObject,
    set: JsObject,
}

/// The map of this thread, made on first use. `None` if the engine has no `WeakMap`.
fn realm_map(ctx: &mut Context) -> Option<(JsValue, JsObject, JsObject)> {
    if let Some(found) = REALMS.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|m| (m.map.clone(), m.get.clone(), m.set.clone()))
    }) {
        return Some(found);
    }
    let map = ctx.eval(Source::from_bytes("new WeakMap()")).ok()?;
    let object = map.as_object()?;
    let get = object
        .get(boa_engine::js_string!("get"), ctx)
        .ok()?
        .as_callable()?;
    let set = object
        .get(boa_engine::js_string!("set"), ctx)
        .ok()?
        .as_callable()?;
    REALMS.with(|slot| {
        *slot.borrow_mut() = Some(RealmMap {
            map: map.clone(),
            get: get.clone(),
            set: set.clone(),
        });
    });
    Some((map, get, set))
}

/// Remembers that `global` is the global object of `realm`, so that `AutoRealm::new` on it, or on an object with
/// its `Object.prototype`, enters `realm` from any other realm. Two entries for each realm, none for each object,
/// and they go with the realm.
pub(crate) fn register_realm(ctx: &mut Context, global: &JsObject, realm: &Realm) {
    let Some((map, _, set)) = realm_map(ctx) else {
        return;
    };
    let holder = JsObject::from_proto_and_data(
        Option::<JsObject>::None,
        RealmHolder {
            realm: realm.clone(),
        },
    );
    // The `Object.prototype` of the realm stands for its plain objects (`realm_of_prototypes`).
    let object_prototype = realm.intrinsics().constructors().object().prototype();
    for key in [global.clone(), object_prototype] {
        let _ = set.call(
            &map,
            &[JsValue::from(key), JsValue::from(holder.clone())],
            ctx,
        );
    }
}

/// The realm to enter for `object`, which `AutoRealm::new` is asked to enter. In order: the realm
/// of a wrapper, which records its world's; the realm that an object made with `JS_NewObject`
/// was made in; the realm of a function, which Boa says (`GetFunctionRealm`: it follows bound
/// functions and proxies); the realm of a global object that this thread made or started with,
/// or of the first one whose global object or `Object.prototype` is in the object's chain of
/// prototypes (a plain object of another page, a revoked proxy); the current realm, for an
/// object with neither. An object whose prototype script set to another realm's is taken for
/// that realm's (`stand-in-slice-1.md`, row 7).
pub(crate) fn realm_of(ctx: &mut Context, object: &JsObject) -> Realm {
    #[cfg(target_pointer_width = "64")]
    if let Some(realm) = super::dom::wrapper_realm(object) {
        return realm;
    }
    // A window proxy's object has the realm of the window it points at.
    #[cfg(target_pointer_width = "64")]
    if let Some(global) = super::dom::proxied_global(object) {
        return realm_of(ctx, &global);
    }
    if let Some(data) = object.downcast_ref::<ClassData>() {
        return data.realm.clone();
    }
    if object.is_callable() {
        // A revoked proxy is the one function that Boa gives no realm for: see below.
        if let Ok(realm) = object.get_function_realm(ctx) {
            return realm;
        }
    }
    realm_of_prototypes(ctx, object).unwrap_or_else(|| ctx.realm().clone())
}

/// How far [`realm_of_prototypes`] follows a chain: a bound, so that no chain that a page builds can hold it.
const PROTOTYPES_FOLLOWED: usize = 1000;

/// The realm of the first object that the realm map knows, among `object` and the chain of its prototypes: a
/// global object, or the `Object.prototype` of its realm. Only the stored slot is read, so no script runs. Boa
/// puts the `Object.prototype` of the realm that makes a proxy in that slot, which no operation of a proxy reads
/// and revoking leaves, so this finds the realm of a revoked proxy too.
///
/// The walk ends with nothing at a window proxy or a `Location`: the slot of such a proxy has the
/// `Object.prototype` of whatever realm was current when it was made, which need not be its window's.
fn realm_of_prototypes(ctx: &mut Context, object: &JsObject) -> Option<Realm> {
    let (map, get, _) = realm_map(ctx)?;
    let mut next = Some(object.clone());
    for _ in 0..PROTOTYPES_FOLLOWED {
        let object = next?;
        #[cfg(target_pointer_width = "64")]
        if super::dom::is_window_guarded(&object) {
            return None;
        }
        let found = get.call(&map, &[JsValue::from(object.clone())], ctx).ok()?;
        if let Some(holder) = found.as_object() {
            return holder
                .downcast_ref::<RealmHolder>()
                .map(|h| h.realm.clone());
        }
        next = object.prototype();
    }
    None
}

/// The realm that `AutoRealm::new` and `EnterRealm` enter for `object`: [`realm_of`] it, but the current realm for a
/// window proxy whose window the current realm may not reach, so that entering never gives what a read would not.
pub(crate) fn realm_to_enter(ctx: &mut Context, object: &JsObject) -> Realm {
    #[cfg(target_pointer_width = "64")]
    if super::dom::is_unreachable_window_proxy(ctx, object) {
        return ctx.realm().clone();
    }
    realm_of(ctx, object)
}

/// Forgets what the thread holds outside Boa's heap for the pointers: the strings that were
/// handed out and the map of realms. Called when a runtime ends, before the thread's other
/// state goes.
pub(crate) fn clear_thread_state() {
    YOUNG.with(|young| young.borrow_mut().strings.clear());
    REALMS.with(|slot| slot.borrow_mut().take());
}
