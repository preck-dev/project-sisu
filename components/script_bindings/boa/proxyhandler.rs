// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `proxyhandler.rs` on Boa: what the generated glue of an interface with indexed or named properties calls
//! (milestone 3, issue 20 of `docs/design/boa-swap/milestone-3.md`, decision D6). `lib.rs` includes this file in
//! place of `proxyhandler.rs` under `--features boa`. The design, the order of keys and the cost of a read are in
//! `docs/design/boa-swap/proxies.md`.
//!
//! SpiderMonkey's file is 1,166 lines of the engine's own machinery for DOM proxies; 60 of its 75 names were not
//! on Boa. Most of it has no counterpart because Boa has none of what it is for, and what remains is two small
//! things: the internal methods, which are the library's (`js::dom::proxy`: the algorithm of WebIDL's legacy platform
//! objects, once, over the interface's operations), and the functions that the generated operations are written
//! around (the five below), which are to a trap's operation what `generic_getter` and `generic_method` of
//! `utils.rs` are to a getter and a method of the prototype object.
//!
//! | `proxyhandler.rs` (SpiderMonkey) | Here |
//! | --- | --- |
//! | `DOMProxyHandler`, `JSProxyHandlerOwnPropertyKeys`, `JSProxyHandlerGetOwnEnumerablePropertyKeys`, `define_property`, `delete`, `get_prototype_if_ordinary`, `is_extensible`, `prevent_extensions` | the internal methods of the object in `js::dom::proxy`, over the table that the generator writes for each interface |
//! | `ensure_expando_object`, `get_expando_object`, `set_expando` (the object that holds what script puts on the proxy) | none: the proxy's target is the wrapper, and what script sets is on it (`js::dom::proxy`, "What script sees") |
//! | `UnwrapProxy`, `GetProxyReservedSlot` (the DOM object in a reserved slot of the proxy) | `js::dom::unwrap_dom`, which sees through the proxy to the wrapper that holds the DOM object |
//! | `has_property_on_prototype`, `get_property_on_prototype`, `get_array_index_from_id`, `jsid_to_string` | `js::dom::proxy::named_property_visible` and the key (`PropertyKey::Index`, `PropertyKey::String`) that Boa gives a trap |
//! | `set_property_descriptor`, `fill_property_descriptor` | the descriptor object that the trap returns (`get_own_property_descriptor`) |
//! | `DOMProxyShadowsResult` and the `DOMProxyShadows` hook | not needed: it is a hint to SpiderMonkey's compilers, and what it answers is asked as the trap runs (`js::dom::proxy`, "DOMProxyShadowsResult") |
//! | `report_cross_origin_denial`, `is_platform_object_same_origin`, `CrossOriginProperties`, `cross_origin_*`, `maybe_cross_origin_*` | the cross-origin half is not here: a window's is `js::dom`'s window proxy, a `Location`'s its own proxy, and the members' `boa/utils.rs` |
//! | `init`, `WindowProxy`'s helpers | not here: the global is issue 22's, its proxy is `js::dom`'s window proxy |
//!
//! The five functions here do the work that is the same for every interface: unwrap the target to the interface's
//! DOM struct (a `TypeError` if it is not one, which only a hand-made call can meet), make the `JSContext` and run
//! the body under `wrap_panic` (`js::dom::interface::native_call`), root the one value that crosses, and turn what
//! the body says into the answer that the library's trap wants. Each body is the generated text of the interface's
//! own getter, setter or deleter, written with the same classes as SpiderMonkey's traps use.

use js::context::JSContext;
use js::dom::interface::{Arguments, Context, JsObject, JsResult, JsValue, native_call};
use js::dom::proxy::JsString;
use js::dom::{DomObject, DomRoot, HasPrototype, unwrap_dom, value_for_script};
use js::jsval::UndefinedValue;
use js::rooted;
use js::rust::{HandleValue, MutableHandleValue};

use crate::domstring::DOMString;
use crate::error::throw_invalid_this;

/// The `T` that the target of a proxy is, or `None` with the `TypeError` pending.
fn unwrap_target<T: DomObject + HasPrototype>(
    cx: &mut JSContext,
    target: &JsObject,
) -> Option<DomRoot<T>> {
    let unwrapped = unwrap_dom::<T>(target);
    if unwrapped.is_none() {
        throw_invalid_this(cx, T::PROTOTYPE_ID);
    }
    unwrapped
}

/// A getter of the interface (`getter` with an unsigned long or a DOMString): `body` converts the value into
/// `rval` and sets `found`, or leaves `found` false for an index or a name that is not supported, and returns
/// `true`; or it leaves an exception pending and returns `false`.
pub fn generic_proxy_getter<T: DomObject + HasPrototype>(
    context: &mut Context,
    target: &JsObject,
    body: impl FnOnce(&mut JSContext, &T, MutableHandleValue, &mut bool) -> bool,
) -> JsResult<Option<JsValue>> {
    native_call(context, |cx| {
        let this = unwrap_target::<T>(cx, target)?;
        rooted!(&in(cx) let mut rval = UndefinedValue());
        let mut found = false;
        if body(cx, &this, rval.handle_mut(), &mut found) && found {
            Some(value_for_script(cx, rval.handle()))
        } else {
            None
        }
    })
}

/// A setter of the interface, given the value that script assigned or defined: `body` converts it and calls the
/// operation, and returns `false` with an exception pending if it cannot.
pub fn generic_proxy_setter<T: DomObject + HasPrototype>(
    context: &mut Context,
    target: &JsObject,
    value: &JsValue,
    body: impl FnOnce(&mut JSContext, &T, HandleValue) -> bool,
) -> JsResult<()> {
    native_call(context, |cx| {
        let Some(this) = unwrap_target::<T>(cx, target) else {
            return;
        };
        let Some(arguments) = Arguments::new(cx, std::slice::from_ref(value), 1) else {
            return;
        };
        // A setter that returns `false` has an exception pending, and the exception is what is thrown.
        body(cx, &this, arguments.get(0));
    })
}

/// A deleter of the interface.
pub fn generic_proxy_deleter<T: DomObject + HasPrototype>(
    context: &mut Context,
    target: &JsObject,
    body: impl FnOnce(&mut JSContext, &T) -> bool,
) -> JsResult<()> {
    native_call(context, |cx| {
        let Some(this) = unwrap_target::<T>(cx, target) else {
            return;
        };
        body(cx, &this);
    })
}

/// The `length` of an interface that has an indexed getter: the indices are `0..length`.
pub fn generic_proxy_length<T: DomObject + HasPrototype>(
    context: &mut Context,
    target: &JsObject,
    body: impl FnOnce(&mut JSContext, &T) -> u32,
) -> JsResult<u32> {
    native_call(context, |cx| {
        let Some(this) = unwrap_target::<T>(cx, target) else {
            return 0;
        };
        body(cx, &this)
    })
}

/// The supported property names of an interface that has a named getter.
pub fn generic_proxy_names<T: DomObject + HasPrototype>(
    context: &mut Context,
    target: &JsObject,
    body: impl FnOnce(&mut JSContext, &T) -> Vec<DOMString>,
) -> JsResult<Vec<JsString>> {
    native_call(context, |cx| {
        let Some(this) = unwrap_target::<T>(cx, target) else {
            return Vec::new();
        };
        body(cx, &this)
            .into_iter()
            .map(|name| JsString::from(name.to_string()))
            .collect()
    })
}
