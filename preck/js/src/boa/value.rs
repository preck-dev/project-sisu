// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Turning Boa's values into `JSVal` and back.

use std::ptr::NonNull;

use boa_engine::value::raw_handles;
use boa_engine::{JsError, JsNativeError, JsValue};

use super::context::JSContext;
#[cfg(target_pointer_width = "64")]
use super::dom::outer_object;
use super::jsval::{
    BigIntValue, BooleanValue, DoubleValue, Int32Value, JSVal, NullValue, ObjectValue, StringValue,
    SymbolValue, UndefinedValue,
};
use super::object::{
    bigint_to_raw, object_from_raw, object_to_raw, string_from_raw, string_to_raw, symbol_to_raw,
};

/// Stores `error` as the exception that is pending on the context.
pub(crate) fn set_pending(cx: &mut JSContext, error: JsError) {
    cx.set_pending(error);
}

/// Stores a `TypeError` with `message` as the pending exception.
pub(crate) fn set_pending_type_error(cx: &mut JSContext, message: &str) {
    set_pending(
        cx,
        JsNativeError::typ().with_message(message.to_owned()).into(),
    );
}

/// The `JSVal` for a Boa value. A string, a symbol, a big integer or an object is a pointer (see
/// `object.rs`) that nothing keeps alive yet: store the result in a rooting slot before anything else
/// can allocate.
///
/// Every value has one, so the result is always `Some`.
pub(crate) fn to_jsval(_cx: &mut JSContext, value: &JsValue) -> Option<JSVal> {
    if value.is_undefined() {
        Some(UndefinedValue())
    } else if value.is_null() {
        Some(NullValue())
    } else if let Some(b) = value.as_boolean() {
        Some(BooleanValue(b))
    } else if let Some(i) = value.as_i32() {
        Some(Int32Value(i))
    } else if let Some(d) = value.as_number() {
        Some(DoubleValue(d))
    } else if let Some(s) = value.as_string() {
        let raw = string_to_raw(s);
        // SAFETY: the pointer stays valid until the next collection: the caller roots the result
        // before anything else can allocate.
        Some(StringValue(unsafe { &*raw }))
    } else if let Some(symbol) = value.as_symbol() {
        Some(SymbolValue(symbol_to_raw(symbol)))
    } else if let Some(bigint) = value.as_bigint() {
        Some(BigIntValue(bigint_to_raw(bigint)))
    } else {
        let object = value.as_object().expect("no other kind of value is left");
        Some(ObjectValue(object_to_raw(&object)))
    }
}

/// The Boa value for a `JSVal`.
///
/// # Safety
/// What `value` points at must be alive, as on SpiderMonkey.
pub(crate) unsafe fn from_jsval(value: JSVal) -> JsValue {
    if value.is_undefined() {
        JsValue::undefined()
    } else if value.is_null() {
        JsValue::null()
    } else if value.is_boolean() {
        JsValue::from(value.to_boolean())
    } else if value.is_int32() {
        JsValue::from(value.to_int32())
    } else if value.is_double() {
        JsValue::from(value.to_double())
    } else if value.is_string() {
        let string = NonNull::new(value.to_string()).expect("a string value has a string");
        // SAFETY: the caller promises that the string is alive.
        JsValue::from(unsafe { string_from_raw(string) })
    } else if value.is_symbol() {
        let symbol = NonNull::new(value.to_symbol()).expect("a symbol value has a symbol");
        // SAFETY: the caller promises that the symbol is alive.
        JsValue::from(unsafe { raw_handles::symbol_ref_from_raw(symbol.cast()) })
    } else if value.is_bigint() {
        let bigint = NonNull::new(value.to_bigint()).expect("a big integer value has one");
        // SAFETY: the caller promises that the big integer is alive.
        JsValue::from(unsafe { raw_handles::bigint_ref_from_raw(bigint) })
    } else {
        let object = NonNull::new(value.to_object()).expect("an object value has an object");
        // SAFETY: the caller promises that the object is alive.
        // Script holds no global object of a window: it gets the window's proxy in its place.
        let object = unsafe { object_from_raw(object) };
        // The window proxy is made where the DOM is, on 64-bit targets only.
        #[cfg(target_pointer_width = "64")]
        let object = outer_object(object);
        JsValue::from(object)
    }
}
