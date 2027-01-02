// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Names of `mozjs` for issue 10 of `docs/design/boa-swap/milestone-4.md` (JSON, the console, form controls,
//! WebDriver, and the debugger left out). Each submodule is re-exported, with a glob, by the module of `js` of
//! the same name (decision D4), so a name added here is found at the path that `mozjs` gives it.
//!
//! | `mozjs` path | Names | Used by |
//! | --- | --- | --- |
//! | `js::jsapi` | `JSONWriteCallback`; `ESClass`; `JSType`; `RegExpFlags` and the `RegExpFlag_` constants; `JSFunction`; `JS_GetFunctionArity`; `JS_DeprecatedStringHasLatin1Chars` | `script_bindings/str.rs`, `console.rs`, `webdriver_handlers.rs`, `htmlinputelement.rs` |
//! | `js::rust` | `ToNumber` | `console.rs` |
//! | `js::gc` | `HandleObject::null()`; `RootedGuard::take` for a slot of an `Option` | `script_bindings/str.rs`, `console.rs`; `fetch/body.rs` |
//! | `js::rust::wrappers2` | JSON: `ToJSON`, `JS_Stringify`. Strings: `JS_GetTwoByteStringCharsAndLength`, `JS_NewUCStringCopyN`. Values: `JS_ValueToSource`, `GetBuiltinClass`, `JS_TypeOfValue`, `IsArgumentsObject`. Objects: `JS_GetElement`, `JS_CallFunctionName`, `MapEntries`, `MapSize`. Functions: `JS_ValueToFunction`, `JS_GetFunctionId`, `JS_GetFunctionDisplayId`. Regular expressions: `NewUCRegExpObject`, `CheckRegExpSyntax`, `ObjectIsRegExp`, `ExecuteRegExpNoStatics` | the same files |
//!
//! # Where SpiderMonkey's behaviour is not matched exactly
//!
//! - **`ToJSON`, `JS_Stringify`** call the `stringify` that the realm's `JSON` has when they are called, which
//!   script can have replaced (SpiderMonkey's cannot be), as `JS_ParseJSON` of `values.rs` does with `parse`: Boa
//!   does not offer the function itself to an embedder.
//! - **`JS_ValueToSource`** is written here, from what SpiderMonkey prints, with Boa's public interface, and
//!   the test file compares the two engines on values of every kind below. Where they differ: a function is
//!   the text of `Function.prototype.toString` (SpiderMonkey also puts a function expression in parentheses);
//!   an error has its name and message and no file or line, which Boa does not record; an object of no class
//!   of its own is `({key:value, …})` of its own enumerable data properties with string keys (SpiderMonkey
//!   also writes accessors, as `get key() {…}`, and symbol keys; neither engine calls a getter).
//! - **`GetBuiltinClass`** says `Other` for a map iterator and a set iterator, whose types Boa keeps to itself,
//!   and `Object` for the objects that Boa makes as ordinary ones and SpiderMonkey gives a class of their own
//!   (`Math`, `JSON`).
//! - **`IsArgumentsObject`** (and `ESClass::Arguments`) asks Boa's `Object.prototype.toString` for the built-in
//!   tag, which is the one place where Boa tells an arguments object from another. So an arguments object that
//!   has, or inherits, a `Symbol.toStringTag`, or has a proxy, a window proxy or a `Location` among its
//!   prototypes, is not recognised: reading the tag would run script, which this function must not.
//! - **`JS_GetFunctionId` and `JS_GetFunctionDisplayId`** both give the function's own `name` property, which
//!   holds the name that the standard infers (`var f = function () {}` is named `f`); SpiderMonkey's first
//!   function gives only a name that was written in the function itself. **`JS_GetFunctionArity`** is the
//!   function's own `length`, which leaves out a parameter with a default and a rest parameter;
//!   SpiderMonkey's counts every parameter.
//! - **`ExecuteRegExpNoStatics`** starts at the beginning of the text only: a start index that is not 0 is
//!   refused with a `RangeError`. A regular expression with the `g` or `y` flag starts at its `lastIndex` and
//!   moves it, as `exec` does.
//! - **`JS_GetTwoByteStringCharsAndLength`** gives null for a string that Boa keeps as Latin-1
//!   (`JS_DeprecatedStringHasLatin1Chars`), where SpiderMonkey must not be asked at all.

use std::ptr::NonNull;

use boa_engine::builtins::error::Error as ErrorObject;
use boa_engine::builtins::object::OrdinaryObject;
use boa_engine::builtins::proxy::Proxy;
use boa_engine::object::JsObject;
use boa_engine::object::builtins::{JsDate, JsRegExp};
use boa_engine::property::PropertyKey;
use boa_engine::{Context, JsNativeError, JsResult, JsString, JsSymbol, JsValue, js_string};

use crate::boa::context::JSContext;
use crate::boa::gc::HandleObject;
use crate::boa::jsapi::JSObject;
use crate::boa::object::{object_from_raw, object_to_raw};
use crate::boa::value::set_pending;

/// The object that a handle holds.
///
/// # Safety
/// The handle must hold a live object, which is not null.
unsafe fn object_of(handle: HandleObject) -> JsObject {
    let pointer = NonNull::new(handle.get()).expect("the object is not null");
    // SAFETY: as for the caller.
    unsafe { object_from_raw(pointer) }
}

/// What `JSON.stringify(value, replacer, space)` gives: the text, or `None` where it gives `undefined` (a
/// function, `undefined` itself). `Err(())`, with the exception pending, if it throws (a cycle, a `toJSON` that
/// throws).
fn stringify(
    cx: &mut JSContext,
    value: JsValue,
    replacer: JsValue,
    space: JsValue,
) -> Result<Option<JsString>, ()> {
    let ctx = &mut cx.state().ctx;
    let json = ctx.intrinsics().objects().json();
    let text = json
        .get(js_string!("stringify"), ctx)
        .and_then(|stringify| match stringify.as_callable() {
            Some(stringify) => {
                stringify.call(&JsValue::from(json.clone()), &[value, replacer, space], ctx)
            },
            None => Err(JsNativeError::typ()
                .with_message("JSON.stringify is not a function")
                .into()),
        });
    match text {
        Ok(text) => Ok(text.as_string()),
        Err(error) => {
            set_pending(cx, error);
            Err(())
        },
    }
}

/// Whether `object` is an arguments object. No script runs: see the module's list of differences for the
/// objects that are not recognised for that reason.
fn is_arguments(ctx: &mut Context, object: &JsObject) -> bool {
    // An arguments object has data of its own, so it is no ordinary object, no array and no function.
    if object.is_ordinary() || object.is_array() || object.is_callable() {
        return false;
    }
    // `Object.prototype.toString` reads `Symbol.toStringTag`, which runs script if a proxy is asked or the
    // property is an accessor, and hides the built-in tag if it is a string. So it is called only when the
    // object and its prototypes have no such property, which the property maps say without a context.
    let tag = PropertyKey::from(JsSymbol::to_string_tag());
    let mut link = Some(object.clone());
    while let Some(current) = link {
        if current.is::<Proxy>() || current.borrow().properties().get(&tag).is_some() {
            return false;
        }
        // A window proxy, a `Location` and an object with indexed or named properties answer for their tag
        // themselves, and a getter of the page can be there.
        #[cfg(target_pointer_width = "64")]
        if crate::boa::dom::is_window_guarded(&current) ||
            crate::boa::dom::is_legacy_platform_object(&current)
        {
            return false;
        }
        link = current.prototype();
    }
    OrdinaryObject::to_string(&JsValue::from(object.clone()), &[], ctx)
        .ok()
        .and_then(|text| text.as_string())
        .is_some_and(|text| text == "[object Arguments]")
}

/// The deepest nesting of objects that [`value_source`] follows; past it the text is a `RangeError`, where a
/// recursion without a limit would end the process.
const SOURCE_DEPTH: usize = 200;

fn push_text(out: &mut Vec<u16>, text: &str) {
    out.extend(text.encode_utf16());
}

/// Appends `units` as SpiderMonkey quotes a string: in `quote`s, with a backslash before the quote and the
/// backslash, the short escapes of the control characters, printable ASCII as it is, and every other code unit
/// as `\xNN` or `\uNNNN`.
fn push_quoted(out: &mut Vec<u16>, units: impl Iterator<Item = u16>, quote: char) {
    out.push(quote as u16);
    for unit in units {
        match unit {
            unit if unit == quote as u16 => {
                out.push(u16::from(b'\\'));
                out.push(unit);
            },
            0x5C => push_text(out, "\\\\"),
            0x08 => push_text(out, "\\b"),
            0x0C => push_text(out, "\\f"),
            0x0A => push_text(out, "\\n"),
            0x0D => push_text(out, "\\r"),
            0x09 => push_text(out, "\\t"),
            0x0B => push_text(out, "\\v"),
            0x20..=0x7E => out.push(unit),
            0..=0xFF => push_text(out, &format!("\\x{unit:02X}")),
            _ => push_text(out, &format!("\\u{unit:04X}")),
        }
    }
    out.push(quote as u16);
}

/// Appends a number as script writes it; negative zero is `-0`, which `ToString` writes as `0`.
fn push_number(out: &mut Vec<u16>, number: f64, ctx: &mut Context) -> JsResult<()> {
    if number == 0.0 && number.is_sign_negative() {
        push_text(out, "-0");
    } else {
        out.extend(JsValue::from(number).to_string(ctx)?.iter());
    }
    Ok(())
}

/// Whether a key can be written without quotes: a letter, `_` or `$`, then letters, digits, `_` and `$`.
fn is_identifier(key: &JsString) -> bool {
    let Ok(key) = key.to_std_string() else {
        return false;
    };
    let mut characters = key.chars();
    characters
        .next()
        .is_some_and(|first| first.is_alphabetic() || first == '_' || first == '$') &&
        characters.all(|next| next.is_alphanumeric() || next == '_' || next == '$')
}

/// The value of the own property `key` of `object` if it is an enumerable data property: `None` for an
/// accessor, for a property that is not enumerable and for none.
fn enumerable_data_property(
    ctx: &mut Context,
    object: &JsObject,
    key: &PropertyKey,
) -> JsResult<Option<JsValue>> {
    // Boa's own `Object.getOwnPropertyDescriptor`, called from Rust: the descriptor is a new, ordinary object
    // with data properties only, so reading it runs no script.
    let found = OrdinaryObject::get_own_property_descriptor(
        &JsValue::undefined(),
        &[JsValue::from(object.clone()), JsValue::from(key)],
        ctx,
    )?;
    let Some(descriptor) = found.as_object() else {
        return Ok(None);
    };
    if !descriptor.get(js_string!("enumerable"), ctx)?.to_boolean() ||
        !descriptor.has_own_property(js_string!("value"), ctx)?
    {
        return Ok(None);
    }
    descriptor.get(js_string!("value"), ctx).map(Some)
}

/// Appends the source text of `value` (see [`wrappers2::JS_ValueToSource`]). `seen` holds the objects that are
/// being written, outermost first.
fn value_source(
    ctx: &mut Context,
    value: &JsValue,
    seen: &mut Vec<*mut JSObject>,
    out: &mut Vec<u16>,
) -> JsResult<()> {
    if value.is_undefined() {
        push_text(out, "(void 0)");
    } else if value.is_null() {
        push_text(out, "null");
    } else if let Some(boolean) = value.as_boolean() {
        push_text(out, if boolean { "true" } else { "false" });
    } else if let Some(number) = value.as_number() {
        push_number(out, number, ctx)?;
    } else if let Some(string) = value.as_string() {
        push_quoted(out, string.iter(), '"');
    } else if let Some(symbol) = value.as_symbol() {
        push_text(out, "Symbol(");
        if let Some(description) = symbol.description() {
            push_quoted(out, description.iter(), '"');
        }
        push_text(out, ")");
    } else if let Some(big) = value.as_bigint() {
        push_text(out, &big.to_string());
        push_text(out, "n");
    } else if let Some(object) = value.as_object() {
        object_source(ctx, &object, seen, out)?;
    }
    Ok(())
}

fn object_source(
    ctx: &mut Context,
    object: &JsObject,
    seen: &mut Vec<*mut JSObject>,
    out: &mut Vec<u16>,
) -> JsResult<()> {
    let address = object_to_raw(object);
    let is_array = object.is_array();
    // An object inside itself is written empty, as SpiderMonkey writes it.
    if seen.contains(&address) {
        push_text(out, if is_array { "[]" } else { "{}" });
        return Ok(());
    }
    if seen.len() >= SOURCE_DEPTH {
        return Err(JsNativeError::range()
            .with_message("too much recursion")
            .into());
    }

    if object.is_callable() {
        // The text of the function, by the `toString` of the realm's `Function.prototype`.
        let prototype = ctx.intrinsics().constructors().function().prototype();
        let to_string = prototype.get(js_string!("toString"), ctx)?;
        let Some(to_string) = to_string.as_callable() else {
            return Err(JsNativeError::typ()
                .with_message("Function.prototype.toString is not a function")
                .into());
        };
        let text = to_string.call(&JsValue::from(object.clone()), &[], ctx)?;
        out.extend(text.to_string(ctx)?.iter());
        return Ok(());
    }

    if is_array {
        seen.push(address);
        let written = array_source(ctx, object, seen, out);
        seen.pop();
        return written;
    }

    if let Ok(date) = JsDate::from_object(object.clone()) {
        let time = date.get_time(ctx)?.as_number().unwrap_or(f64::NAN);
        push_text(out, "new Date(");
        push_number(out, time, ctx)?;
        push_text(out, ")");
        return Ok(());
    }

    if let Ok(regexp) = JsRegExp::from_object(object.clone()) {
        push_text(out, &regexp.to_string(ctx)?);
        return Ok(());
    }

    if object.is::<ErrorObject>() {
        let name = object.get(js_string!("name"), ctx)?.to_string(ctx)?;
        let message = object.get(js_string!("message"), ctx)?.to_string(ctx)?;
        push_text(out, "(new ");
        out.extend(name.iter());
        push_text(out, "(");
        push_quoted(out, message.iter(), '"');
        push_text(out, "))");
        return Ok(());
    }

    // The objects that hold a primitive value. Each value is copied out before anything else is called.
    let boolean = object.downcast_ref::<bool>().map(|boolean| *boolean);
    if let Some(boolean) = boolean {
        push_text(
            out,
            if boolean {
                "new Boolean(true)"
            } else {
                "new Boolean(false)"
            },
        );
        return Ok(());
    }
    let number = object.downcast_ref::<f64>().map(|number| *number);
    if let Some(number) = number {
        push_text(out, "new Number(");
        push_number(out, number, ctx)?;
        push_text(out, ")");
        return Ok(());
    }
    let string = object
        .downcast_ref::<JsString>()
        .map(|string| JsString::clone(&string));
    if let Some(string) = string {
        push_text(out, "new String(");
        push_quoted(out, string.iter(), '"');
        push_text(out, ")");
        return Ok(());
    }

    seen.push(address);
    let written = properties_source(ctx, object, seen, out);
    seen.pop();
    written
}

/// `[1, 2, , 4]`: the items in order, nothing for a hole, and one more comma if the last item is a hole.
fn array_source(
    ctx: &mut Context,
    array: &JsObject,
    seen: &mut Vec<*mut JSObject>,
    out: &mut Vec<u16>,
) -> JsResult<()> {
    let length = array.get(js_string!("length"), ctx)?.to_length(ctx)?;
    push_text(out, "[");
    for index in 0..length {
        let hole = !array.has_property(index, ctx)?;
        if !hole {
            let item = array.get(index, ctx)?;
            value_source(ctx, &item, seen, out)?;
        }
        if index + 1 != length {
            push_text(out, ", ");
        } else if hole {
            push_text(out, ",");
        }
    }
    push_text(out, "]");
    Ok(())
}

/// `({a:1, 'b c':2})`: the own enumerable data properties with string keys, in the order of the standard.
fn properties_source(
    ctx: &mut Context,
    object: &JsObject,
    seen: &mut Vec<*mut JSObject>,
    out: &mut Vec<u16>,
) -> JsResult<()> {
    let keys = object.own_property_keys(ctx)?;
    push_text(out, "({");
    let mut first = true;
    for key in &keys {
        if matches!(key, PropertyKey::Symbol(_)) {
            continue;
        }
        let Some(value) = enumerable_data_property(ctx, object, key)? else {
            continue;
        };
        if !first {
            push_text(out, ", ");
        }
        first = false;
        match key {
            PropertyKey::Index(index) => push_text(out, &index.get().to_string()),
            PropertyKey::String(name) if is_identifier(name) => out.extend(name.iter()),
            PropertyKey::String(name) => push_quoted(out, name.iter(), '\''),
            PropertyKey::Symbol(_) => {},
        }
        push_text(out, ":");
        value_source(ctx, &value, seen, out)?;
    }
    push_text(out, "})");
    Ok(())
}

/// The own property `name` of a function as its property map has it, without a context: its value if it is a
/// data property.
fn own_data_property(function: &JsObject, name: JsString) -> Option<JsValue> {
    function
        .borrow()
        .properties()
        .get(&PropertyKey::from(name))
        .and_then(|descriptor| descriptor.value().cloned())
}

/// Re-exported by `js::jsapi`.
pub mod jsapi {
    use std::ffi::c_void;
    use std::ptr::NonNull;

    use boa_engine::js_string;
    use boa_engine::string::JsStrVariant;

    use crate::boa::jsapi::{JSObject, JSString};
    use crate::boa::object::{object_from_raw, string_from_raw};

    /// A function, as a pointer names it (`JSFunction`). On Boa a function is an object like any other, so the
    /// pointer to one is the pointer to the object, and a slot or a handle of one is that of an object.
    pub type JSFunction = JSObject;

    /// The function that `ToJSON` and `JS_Stringify` give the text to: the `len` UTF-16 code units at `buf`, and
    /// the `data` that the caller passed. It returns false to stop with an error.
    pub type JSONWriteCallback =
        Option<unsafe extern "C" fn(buf: *const u16, len: u32, data: *mut c_void) -> bool>;

    /// The class of a built-in object, as the standard's internal slots tell it (`js::ESClass`), with the
    /// numbers of `mozjs`.
    #[repr(i32)]
    #[derive(Debug, Copy, Clone, Hash, PartialEq, Eq)]
    pub enum ESClass {
        /// A plain object.
        Object = 0,
        /// An array.
        Array = 1,
        /// A `Number` object.
        Number = 2,
        /// A `String` object.
        String = 3,
        /// A `Boolean` object.
        Boolean = 4,
        /// A regular expression.
        RegExp = 5,
        /// An array buffer.
        ArrayBuffer = 6,
        /// A shared array buffer.
        SharedArrayBuffer = 7,
        /// A date.
        Date = 8,
        /// A set.
        Set = 9,
        /// A map.
        Map = 10,
        /// A promise.
        Promise = 11,
        /// The iterator of a map. Not given on Boa (the module's list of differences).
        MapIterator = 12,
        /// The iterator of a set. Not given on Boa.
        SetIterator = 13,
        /// An arguments object.
        Arguments = 14,
        /// An error.
        Error = 15,
        /// A `BigInt` object.
        BigInt = 16,
        /// A function.
        Function = 17,
        /// None of the above.
        Other = 18,
    }

    /// What `typeof` says of a value (`JSType`), with the numbers of `mozjs`.
    #[repr(u32)]
    #[derive(Debug, Copy, Clone, Hash, PartialEq, Eq)]
    pub enum JSType {
        /// `"undefined"`.
        JSTYPE_UNDEFINED = 0,
        /// `"object"`, which `null` is too.
        JSTYPE_OBJECT = 1,
        /// `"function"`.
        JSTYPE_FUNCTION = 2,
        /// `"string"`.
        JSTYPE_STRING = 3,
        /// `"number"`.
        JSTYPE_NUMBER = 4,
        /// `"boolean"`.
        JSTYPE_BOOLEAN = 5,
        /// `"symbol"`.
        JSTYPE_SYMBOL = 6,
        /// `"bigint"`.
        JSTYPE_BIGINT = 7,
        /// The number of types.
        JSTYPE_LIMIT = 8,
    }

    /// The type of the bits of [`RegExpFlags`].
    pub type RegExpFlags_Flag = u8;
    /// `d`: the result of a match has the indices of the groups.
    pub const RegExpFlag_HasIndices: u8 = 64;
    /// `g`: find every match.
    pub const RegExpFlag_Global: u8 = 2;
    /// `i`: ignore the case of letters.
    pub const RegExpFlag_IgnoreCase: u8 = 1;
    /// `m`: `^` and `$` match at the lines of the text.
    pub const RegExpFlag_Multiline: u8 = 4;
    /// `s`: `.` matches a line end too.
    pub const RegExpFlag_DotAll: u8 = 32;
    /// `u`: the pattern and the text are code points.
    pub const RegExpFlag_Unicode: u8 = 16;
    /// `v`: as `u`, with the sets of the `v` flag.
    pub const RegExpFlag_UnicodeSets: u8 = 128;
    /// `y`: match at `lastIndex` only.
    pub const RegExpFlag_Sticky: u8 = 8;
    /// No flag.
    pub const RegExpFlag_NoFlags: u8 = 0;
    /// Every flag.
    pub const RegExpFlag_AllFlags: u8 = 255;

    /// The flags of a regular expression (`JS::RegExpFlags`): the `RegExpFlag_` constants, combined with `|`.
    #[repr(C)]
    #[derive(Debug, Copy, Clone, PartialEq)]
    pub struct RegExpFlags {
        /// The bits.
        pub flags_: RegExpFlags_Flag,
    }

    /// Whether the engine keeps the string as Latin-1, one byte for each code unit, and not as UTF-16. A
    /// string of either kind can hold the same text; this says only how to read its code units.
    ///
    /// # Safety
    /// `str_` must point to a live string.
    pub unsafe fn JS_DeprecatedStringHasLatin1Chars(str_: *mut JSString) -> bool {
        let pointer = NonNull::new(str_).expect("the string is not null");
        // SAFETY: the caller promises that the string is alive.
        let string = unsafe { string_from_raw(pointer) };
        matches!(string.variant(), JsStrVariant::Latin1(_))
    }

    /// The number of parameters of a function: on Boa its own `length`, which leaves out a parameter with a
    /// default and a rest parameter (the module's list of differences). 0 for a function whose `length` is not
    /// a number (script can redefine it), and for null.
    ///
    /// # Safety
    /// `fun` must be null or point to a live function.
    pub unsafe fn JS_GetFunctionArity(fun: *mut JSFunction) -> u16 {
        let Some(pointer) = NonNull::new(fun) else {
            return 0;
        };
        // SAFETY: the caller promises that the function is alive.
        let function = unsafe { object_from_raw(pointer) };
        super::own_data_property(&function, js_string!("length"))
            .and_then(|length| length.as_number())
            .map_or(0, |length| length.clamp(0.0, f64::from(u16::MAX)) as u16)
    }
}

/// Re-exported by `js::rust::wrappers2`.
pub mod wrappers2 {
    use std::ffi::{CStr, c_char, c_void};
    use std::ptr::NonNull;

    use boa_engine::builtins::array_buffer::{ArrayBuffer, SharedArrayBuffer};
    use boa_engine::builtins::date::Date;
    use boa_engine::builtins::error::Error as ErrorObject;
    use boa_engine::builtins::map::ordered_map::OrderedMap;
    use boa_engine::builtins::promise::Promise;
    use boa_engine::builtins::proxy::Proxy;
    use boa_engine::builtins::regexp::RegExp;
    use boa_engine::builtins::set::ordered_set::OrderedSet;
    use boa_engine::object::JsObject;
    use boa_engine::object::builtins::{JsMap, JsRegExp};
    use boa_engine::string::JsStrVariant;
    use boa_engine::{JsBigInt, JsNativeError, JsString, JsValue, js_string};

    use super::jsapi::{
        ESClass, JSFunction, JSONWriteCallback, JSType, RegExpFlag_DotAll, RegExpFlag_Global,
        RegExpFlag_HasIndices, RegExpFlag_IgnoreCase, RegExpFlag_Multiline, RegExpFlag_Sticky,
        RegExpFlag_Unicode, RegExpFlag_UnicodeSets, RegExpFlags,
    };
    use super::{is_arguments, object_of, own_data_property, stringify, value_source};
    use crate::boa::callbacks::jsapi::HandleValueArray;
    use crate::boa::context::{JSContext, with_thread_context};
    use crate::boa::gc::{HandleObject, HandleValue, MutableHandleString, MutableHandleValue};
    use crate::boa::jsapi::{JSObject, JSString};
    use crate::boa::jsval::{BooleanValue, NullValue, ObjectValue, UndefinedValue};
    use crate::boa::object::{object_to_raw, string_from_raw, string_to_raw};
    use crate::boa::value::{from_jsval, set_pending, set_pending_type_error, to_jsval};

    /// Gives `text` to `callback`, in one call.
    ///
    /// # Safety
    /// `callback` must be a function that may be called with `data`.
    unsafe fn write(
        cx: &mut JSContext,
        callback: JSONWriteCallback,
        text: &[u16],
        data: *mut c_void,
    ) -> bool {
        let Some(callback) = callback else {
            set_pending_type_error(cx, "the JSON text has nowhere to be written to");
            return false;
        };
        let length = u32::try_from(text.len()).expect("a string has fewer than 2^32 code units");
        // SAFETY: the caller promises that the callback may be called with `data`.
        unsafe { callback(text.as_ptr(), length, data) }
    }

    /// The value of a handle to an object that may be null, as `JSON.stringify` takes a replacer: `undefined`
    /// for null.
    ///
    /// # Safety
    /// The handle must hold null or a live object.
    unsafe fn object_or_undefined(handle: HandleObject) -> JsValue {
        match NonNull::new(handle.get()) {
            // SAFETY: the caller promises that the object is alive.
            Some(_) => JsValue::from(unsafe { object_of(handle) }),
            None => JsValue::undefined(),
        }
    }

    /// `JSON.stringify(value, replacer, space)`, with the text given to `callback` in one call, as UTF-16 code
    /// units, with `data` (`JS::ToJSON`). Where `JSON.stringify` gives `undefined` (a function, `undefined`),
    /// the callback is not called and the result is true. Returns false, with an exception pending, if
    /// stringifying throws, and false if the callback does.
    ///
    /// # Safety
    /// The handles must hold live values (`replacer` may be null), and `callback` must be a function that may
    /// be called with `data`.
    pub unsafe fn ToJSON(
        cx: &mut JSContext,
        value: HandleValue,
        replacer: HandleObject,
        space: HandleValue,
        callback: JSONWriteCallback,
        data: *mut c_void,
    ) -> bool {
        // SAFETY: the handles hold live values.
        let (value, replacer, space) = unsafe {
            (
                from_jsval(value.get()),
                object_or_undefined(replacer),
                from_jsval(space.get()),
            )
        };
        match stringify(cx, value, replacer, space) {
            // SAFETY: as for the caller.
            Ok(Some(text)) => unsafe { write(cx, callback, &text.to_vec(), data) },
            Ok(None) => true,
            Err(()) => false,
        }
    }

    /// As [`ToJSON`], with SpiderMonkey's older rule for a value that `JSON.stringify` gives `undefined` for:
    /// the callback is given the text `null`. `value` is a mutable handle because SpiderMonkey writes what a
    /// `toJSON` method returned into it; the stand-in leaves it as it is.
    ///
    /// # Safety
    /// As for [`ToJSON`].
    pub unsafe fn JS_Stringify(
        cx: &mut JSContext,
        value: MutableHandleValue,
        replacer: HandleObject,
        space: HandleValue,
        callback: JSONWriteCallback,
        data: *mut c_void,
    ) -> bool {
        // SAFETY: the handles hold live values.
        let (value, replacer, space) = unsafe {
            (
                from_jsval(value.get()),
                object_or_undefined(replacer),
                from_jsval(space.get()),
            )
        };
        let text = match stringify(cx, value, replacer, space) {
            Ok(Some(text)) => text.to_vec(),
            Ok(None) => "null".encode_utf16().collect(),
            Err(()) => return false,
        };
        // SAFETY: as for the caller.
        unsafe { write(cx, callback, &text, data) }
    }

    /// The UTF-16 code units of a string that the engine keeps as UTF-16, and their number in `*length`. The
    /// pointer is into the string and is good for as long as the string is alive. Null, with a length of 0,
    /// for a string that is kept as Latin-1 (`JS_DeprecatedStringHasLatin1Chars`), which has none.
    ///
    /// # Safety
    /// `str_` must point to a live string and `length` must be writable.
    pub unsafe fn JS_GetTwoByteStringCharsAndLength(
        _cx: &JSContext,
        str_: *mut JSString,
        length: *mut usize,
    ) -> *const u16 {
        let pointer = NonNull::new(str_).expect("the string is not null");
        // SAFETY: the caller promises that the string is alive.
        let string = unsafe { string_from_raw(pointer) };
        // The code units are in the string's own allocation, which the caller's string keeps alive after this
        // handle to it is dropped.
        let (units, count) = match string.variant() {
            JsStrVariant::Utf16(units) => (units.as_ptr(), units.len()),
            JsStrVariant::Latin1(_) => (std::ptr::null(), 0),
        };
        // SAFETY: the caller promises a writable `length`.
        unsafe { *length = count };
        units
    }

    /// A new string of these UTF-16 code units, as they are: a lone surrogate stays one.
    ///
    /// The string is not rooted: the caller puts it in a rooting slot before anything else can allocate.
    ///
    /// # Safety
    /// `s` must point to `n` readable code units (it is not read if `n` is 0).
    pub unsafe fn JS_NewUCStringCopyN(
        _cx: &mut JSContext,
        s: *const u16,
        n: usize,
    ) -> *mut JSString {
        let units = if n == 0 {
            &[]
        } else {
            // SAFETY: the caller promises `n` readable code units.
            unsafe { std::slice::from_raw_parts(s, n) }
        };
        string_to_raw(JsString::from(units))
    }

    /// The text that makes the value again when it is evaluated, as far as that can be written
    /// (`JS_ValueToSource`): `(void 0)` for `undefined`, a string in double quotes with its escapes, `-0` for
    /// negative zero, the text of a function, `[1, 2]` for an array, `new Date(0)`, `/a/g`,
    /// `(new TypeError("message"))`, `new Number(1)`, and `({a:1, 'b c':2})` for any other object. An object
    /// inside itself is written `{}` or `[]`. The module's list of differences says where SpiderMonkey writes
    /// more.
    ///
    /// The string is not rooted: the caller puts it in a rooting slot before anything else can allocate. Null,
    /// with an exception pending, if reading the value throws (a getter, a proxy's trap) or the objects are
    /// nested more than 200 deep.
    ///
    /// # Safety
    /// `v` must hold a live value.
    pub unsafe fn JS_ValueToSource(cx: &mut JSContext, v: HandleValue) -> *mut JSString {
        // SAFETY: the handle holds a live value.
        let value = unsafe { from_jsval(v.get()) };
        let mut seen = Vec::new();
        let mut text = Vec::new();
        match value_source(&mut cx.state().ctx, &value, &mut seen, &mut text) {
            Ok(()) => string_to_raw(JsString::from(text.as_slice())),
            Err(error) => {
                set_pending(cx, error);
                std::ptr::null_mut()
            },
        }
    }

    /// The class of the built-in object `obj`, in `*cls` (`JS::GetBuiltinClass`): `Other` for an object of the
    /// embedder (the wrapper of a DOM object) and for a proxy that script made, as on SpiderMonkey. Returns
    /// true: on Boa asking cannot fail.
    ///
    /// # Safety
    /// `obj` must hold a live object and `cls` must be writable.
    pub unsafe fn GetBuiltinClass(
        cx: &mut JSContext,
        obj: HandleObject,
        cls: *mut ESClass,
    ) -> bool {
        // SAFETY: the handle holds a live object.
        let object = unsafe { object_of(obj) };
        let class = if object.is::<Proxy>() {
            ESClass::Other
        } else if object.is_array() {
            ESClass::Array
        } else if object.is_callable() {
            ESClass::Function
        } else if object.is_ordinary() {
            ESClass::Object
        } else if object.is::<ErrorObject>() {
            ESClass::Error
        } else if object.is::<bool>() {
            ESClass::Boolean
        } else if object.is::<f64>() {
            ESClass::Number
        } else if object.is::<JsString>() {
            ESClass::String
        } else if object.is::<JsBigInt>() {
            ESClass::BigInt
        } else if object.is::<Date>() {
            ESClass::Date
        } else if object.is::<RegExp>() {
            ESClass::RegExp
        } else if object.is::<OrderedMap<JsValue>>() {
            ESClass::Map
        } else if object.is::<OrderedSet>() {
            ESClass::Set
        } else if object.is::<Promise>() {
            ESClass::Promise
        } else if object.is::<ArrayBuffer>() {
            ESClass::ArrayBuffer
        } else if object.is::<SharedArrayBuffer>() {
            ESClass::SharedArrayBuffer
        } else if is_arguments(&mut cx.state().ctx, &object) {
            ESClass::Arguments
        } else {
            ESClass::Other
        };
        // SAFETY: the caller promises a writable `cls`.
        unsafe { *cls = class };
        true
    }

    /// What `typeof` says of the value (`JS_TypeOfValue`).
    ///
    /// # Safety
    /// `v` must hold a live value.
    pub unsafe fn JS_TypeOfValue(_cx: &JSContext, v: HandleValue) -> JSType {
        // SAFETY: the handle holds a live value.
        let value = unsafe { from_jsval(v.get()) };
        match value.type_of() {
            "undefined" => JSType::JSTYPE_UNDEFINED,
            "function" => JSType::JSTYPE_FUNCTION,
            "string" => JSType::JSTYPE_STRING,
            "number" => JSType::JSTYPE_NUMBER,
            "boolean" => JSType::JSTYPE_BOOLEAN,
            "symbol" => JSType::JSTYPE_SYMBOL,
            "bigint" => JSType::JSTYPE_BIGINT,
            _ => JSType::JSTYPE_OBJECT,
        }
    }

    /// Whether `obj` is the `arguments` object of a function (`JS::IsArgumentsObject`). The module's list of
    /// differences says which arguments objects are not recognised. False on a thread that has no runtime.
    ///
    /// # Safety
    /// `obj` must hold a live object, and the thread's context must not be in use during the call: the
    /// function is given none, as on SpiderMonkey, and uses the thread's. It runs no script.
    pub unsafe fn IsArgumentsObject(obj: HandleObject) -> bool {
        // SAFETY: the handle holds a live object.
        let object = unsafe { object_of(obj) };
        // SAFETY: the caller promises that the context is not in use, and `is_arguments` runs no script.
        unsafe { with_thread_context(|ctx| is_arguments(ctx, &object)) }.unwrap_or(false)
    }

    /// Reads the item at `index`: the property whose key is that array index. Returns false, with an exception
    /// pending, if reading fails.
    ///
    /// # Safety
    /// `obj` must hold a live object and `vp` must be the handle of a rooted slot.
    pub unsafe fn JS_GetElement(
        cx: &mut JSContext,
        obj: HandleObject,
        index: u32,
        mut vp: MutableHandleValue,
    ) -> bool {
        // SAFETY: the handle holds a live object.
        let object = unsafe { object_of(obj) };
        match object.get(index, &mut cx.state().ctx) {
            Ok(value) => match to_jsval(cx, &value) {
                Some(value) => {
                    vp.set(value);
                    true
                },
                None => false,
            },
            Err(error) => {
                set_pending(cx, error);
                false
            },
        }
    }

    /// Calls the method `name` of `obj` with the values of `args`, and `obj` as `this`, and stores what it
    /// returns in `rval`. Returns false, with an exception pending, if reading the method or the call throws,
    /// or if the property is not a function.
    ///
    /// # Safety
    /// `name` must be a valid C string, `obj` and the values of `args` must be live, `args` must point at
    /// `length_` values, and `rval` must be the handle of a rooted slot.
    pub unsafe fn JS_CallFunctionName(
        cx: &mut JSContext,
        obj: HandleObject,
        name: *const c_char,
        args: *const HandleValueArray,
        mut rval: MutableHandleValue,
    ) -> bool {
        // SAFETY: the caller promises a valid C string, live values and `length_` values at `args`.
        let (object, key, args) = unsafe {
            let list = &*args;
            let values: Vec<JsValue> = if list.length_ == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts(list.elements_, list.length_)
                    .iter()
                    .map(|value| from_jsval(*value))
                    .collect()
            };
            let name = CStr::from_ptr(name);
            (
                object_of(obj),
                JsString::from(name.to_string_lossy().as_ref()),
                values,
            )
        };
        let ctx = &mut cx.state().ctx;
        let returned = object
            .get(key, ctx)
            .and_then(|method| match method.as_callable() {
                Some(method) => method.call(&JsValue::from(object.clone()), &args, ctx),
                None => Err(JsNativeError::typ()
                    .with_message("the property that is called is not a function")
                    .into()),
            });
        match returned {
            Ok(value) => match to_jsval(cx, &value) {
                Some(value) => {
                    rval.set(value);
                    true
                },
                None => false,
            },
            Err(error) => {
                set_pending(cx, error);
                false
            },
        }
    }

    /// An iterator over the entries of the map `obj`, each an array of the key and the value, in `rval`
    /// (`JS::MapEntries`, which is `Map.prototype.entries`). Returns false, with an exception pending, if `obj`
    /// is not a map.
    ///
    /// # Safety
    /// `obj` must hold a live object and `rval` must be the handle of a rooted slot.
    pub unsafe fn MapEntries(
        cx: &mut JSContext,
        obj: HandleObject,
        mut rval: MutableHandleValue,
    ) -> bool {
        // SAFETY: the handle holds a live object.
        let object = unsafe { object_of(obj) };
        let entries = JsMap::from_object(object).and_then(|map| map.entries(&mut cx.state().ctx));
        match entries {
            Ok(entries) => {
                rval.set(ObjectValue(object_to_raw(&JsObject::from(entries))));
                true
            },
            Err(error) => {
                set_pending(cx, error);
                false
            },
        }
    }

    /// The number of entries of the map `obj` (`JS::MapSize`); 0 if `obj` is not a map.
    ///
    /// # Safety
    /// `obj` must hold a live object.
    pub unsafe fn MapSize(_cx: &JSContext, obj: HandleObject) -> u32 {
        // SAFETY: the handle holds a live object.
        let object = unsafe { object_of(obj) };
        object
            .downcast_ref::<OrderedMap<JsValue>>()
            .map_or(0, |map| u32::try_from(map.len()).unwrap_or(u32::MAX))
    }

    /// The function that the value is (`JS_ValueToFunction`). The result is not rooted: root it before
    /// anything else can allocate. Null, with a `TypeError` pending, if the value is not a function.
    ///
    /// # Safety
    /// `v` must hold a live value.
    pub unsafe fn JS_ValueToFunction(cx: &mut JSContext, v: HandleValue) -> *mut JSFunction {
        // SAFETY: the handle holds a live value.
        let value = unsafe { from_jsval(v.get()) };
        match value.as_callable() {
            Some(function) => object_to_raw(&function),
            None => {
                set_pending_type_error(cx, "the value is not a function");
                std::ptr::null_mut()
            },
        }
    }

    /// The name of a function, in `name`: its own `name` property, or null if that is not a string or is
    /// empty (the module's list of differences). Returns true: on Boa asking cannot fail.
    ///
    /// # Safety
    /// `fun` must hold a live function, and `name` must be the handle of a rooted slot.
    pub unsafe fn JS_GetFunctionId(
        _cx: &JSContext,
        fun: HandleObject,
        mut name: MutableHandleString,
    ) -> bool {
        // SAFETY: the handle holds a live function.
        let function = unsafe { object_of(fun) };
        let found = own_data_property(&function, js_string!("name"))
            .and_then(|name| name.as_string())
            .filter(|name| !name.is_empty());
        name.set(found.map_or(std::ptr::null_mut(), string_to_raw));
        true
    }

    /// The name of a function as a debugger shows it, in `name`. On Boa the same as [`JS_GetFunctionId`]:
    /// the function's own `name` already holds the name that the standard infers.
    ///
    /// # Safety
    /// As for [`JS_GetFunctionId`].
    pub unsafe fn JS_GetFunctionDisplayId(
        cx: &JSContext,
        fun: HandleObject,
        name: MutableHandleString,
    ) -> bool {
        // SAFETY: as for the caller.
        unsafe { JS_GetFunctionId(cx, fun, name) }
    }

    /// The letters of the flags, in the order in which `RegExp.prototype.flags` writes them.
    fn flag_letters(flags: RegExpFlags) -> JsString {
        let mut letters = String::new();
        for (bit, letter) in [
            (RegExpFlag_HasIndices, 'd'),
            (RegExpFlag_Global, 'g'),
            (RegExpFlag_IgnoreCase, 'i'),
            (RegExpFlag_Multiline, 'm'),
            (RegExpFlag_DotAll, 's'),
            (RegExpFlag_Unicode, 'u'),
            (RegExpFlag_UnicodeSets, 'v'),
            (RegExpFlag_Sticky, 'y'),
        ] {
            if flags.flags_ & bit != 0 {
                letters.push(letter);
            }
        }
        JsString::from(letters.as_str())
    }

    /// The pattern at `chars`.
    ///
    /// # Safety
    /// `chars` must point at `length` code units (it may be null if `length` is 0).
    unsafe fn pattern_of(chars: *const u16, length: usize) -> JsString {
        if length == 0 {
            return JsString::from("");
        }
        // SAFETY: the caller promises `length` code units at `chars`.
        JsString::from(unsafe { std::slice::from_raw_parts(chars, length) })
    }

    /// A new regular expression with the pattern of the `length` UTF-16 code units at `chars` and `flags`, as
    /// `new RegExp(pattern, flags)` makes it in the current realm (`JS::NewUCRegExpObject`). The result is not
    /// rooted: root it before anything else can allocate. Null, with a `SyntaxError` pending, if the pattern is
    /// not one that the flags allow.
    ///
    /// # Safety
    /// `chars` must point at `length` code units (it may be null if `length` is 0).
    pub unsafe fn NewUCRegExpObject(
        cx: &mut JSContext,
        chars: *const u16,
        length: usize,
        flags: RegExpFlags,
    ) -> *mut JSObject {
        // SAFETY: as for the caller.
        let pattern = unsafe { pattern_of(chars, length) };
        match JsRegExp::new(pattern, flag_letters(flags), &mut cx.state().ctx) {
            Ok(regexp) => object_to_raw(&JsObject::from(regexp)),
            Err(error) => {
                set_pending(cx, error);
                std::ptr::null_mut()
            },
        }
    }

    /// Whether the pattern is one that the flags allow (`JS::CheckRegExpSyntax`). If it is, `error` is
    /// `undefined`; if it is not, `error` is the `SyntaxError` and no exception is pending. Both return true.
    /// Returns false, with an exception pending, only if the error cannot be given as a value.
    ///
    /// # Safety
    /// `chars` must point at `length` code units (it may be null if `length` is 0), and `error` must be the
    /// handle of a rooted slot.
    pub unsafe fn CheckRegExpSyntax(
        cx: &mut JSContext,
        chars: *const u16,
        length: usize,
        flags: RegExpFlags,
        mut error: MutableHandleValue,
    ) -> bool {
        // SAFETY: as for the caller.
        let pattern = unsafe { pattern_of(chars, length) };
        // Boa checks a pattern by making the regular expression, which is dropped again here.
        let refused = match JsRegExp::new(pattern, flag_letters(flags), &mut cx.state().ctx) {
            Ok(_) => {
                error.set(UndefinedValue());
                return true;
            },
            Err(refused) => refused,
        };
        match refused.into_opaque(&mut cx.state().ctx) {
            Ok(value) => match to_jsval(cx, &value) {
                Some(value) => {
                    error.set(value);
                    true
                },
                None => false,
            },
            Err(failed) => {
                set_pending(cx, failed);
                false
            },
        }
    }

    /// Whether `obj` is a regular expression, in `*isRegExp`. Returns true: on Boa asking cannot fail.
    ///
    /// # Safety
    /// `obj` must hold a live object and `isRegExp` must be writable.
    pub unsafe fn ObjectIsRegExp(
        _cx: &mut JSContext,
        obj: HandleObject,
        isRegExp: *mut bool,
    ) -> bool {
        // SAFETY: the handle holds a live object, and the caller promises a writable `isRegExp`.
        unsafe { *isRegExp = object_of(obj).is::<RegExp>() };
        true
    }

    /// Matches the regular expression `reobj` against the `length` UTF-16 code units at `chars`, by the
    /// engine's own `exec` and not the `exec` that script can put on the object
    /// (`JS::ExecuteRegExpNoStatics`). No match: `rval` is `null`. A match: `*indexp` is the index after it,
    /// and `rval` is `true` if `test` is set and the array that `exec` gives if it is not. `RegExp.$1` and the
    /// other legacy statics stay as the page's last match left them.
    ///
    /// `*indexp` must be 0 at the call (the module's list of differences). Returns false, with an exception
    /// pending, if it is not, if `reobj` is not a regular expression, or if matching throws.
    ///
    /// # Safety
    /// `reobj` must hold a live object, `chars` must point at `length` code units (it may be null if `length`
    /// is 0), `indexp` must be readable and writable, and `rval` must be the handle of a rooted slot.
    pub unsafe fn ExecuteRegExpNoStatics(
        cx: &mut JSContext,
        reobj: HandleObject,
        chars: *const u16,
        length: usize,
        indexp: *mut usize,
        test: bool,
        mut rval: MutableHandleValue,
    ) -> bool {
        // SAFETY: the handle holds a live object, and the caller promises the text and a readable `indexp`.
        let (object, text, start) =
            unsafe { (object_of(reobj), pattern_of(chars, length), *indexp) };
        if start != 0 {
            set_pending(
                cx,
                JsNativeError::range()
                    .with_message("the stand-in matches a regular expression from index 0 only")
                    .into(),
            );
            return false;
        }
        let ctx = &mut cx.state().ctx;
        let matched = JsRegExp::from_object(object).and_then(|regexp| {
            let Some(found) = regexp.exec_without_statics(text, ctx)? else {
                return Ok(None);
            };
            // The array of a match has the index of its start and, at 0, the text that matched.
            let found = JsObject::from(found);
            let index = found.get(js_string!("index"), ctx)?.to_length(ctx)?;
            let whole = found.get(0, ctx)?.to_string(ctx)?;
            let index = usize::try_from(index).unwrap_or(usize::MAX);
            Ok(Some((found, index.saturating_add(whole.len()))))
        });
        match matched {
            Ok(None) => {
                rval.set(NullValue());
                true
            },
            Ok(Some((found, end))) => {
                // SAFETY: the caller promises a writable `indexp`.
                unsafe { *indexp = end };
                if test {
                    rval.set(BooleanValue(true));
                } else {
                    rval.set(ObjectValue(object_to_raw(&found)));
                }
                true
            },
            Err(error) => {
                set_pending(cx, error);
                false
            },
        }
    }
}

/// Re-exported by `js::glue`.
pub mod glue {}

/// Re-exported by `js::jsval`.
pub mod jsval {}

/// Re-exported by `js::rust`.
pub mod rust {
    use crate::boa::context::JSContext;
    use crate::boa::gc::HandleValue;
    use crate::boa::value::{from_jsval, set_pending};

    /// `ToNumber` of ECMAScript (`mozjs::rust::ToNumber`): the number that the value converts to, or `Err(())`
    /// with the exception pending if the conversion throws (an object whose `valueOf` throws).
    ///
    /// # Safety
    /// `v` must hold a live value, as every handle does.
    // The error is the pending exception of the context, and the signature copies mozjs's `ToNumber`.
    #[allow(clippy::result_unit_err)]
    pub unsafe fn ToNumber(cx: &mut JSContext, v: HandleValue) -> Result<f64, ()> {
        // SAFETY: a handle holds a live value.
        let value = unsafe { from_jsval(v.get()) };
        match value.to_number(&mut cx.state().ctx) {
            Ok(number) => Ok(number),
            Err(error) => {
                set_pending(cx, error);
                Err(())
            },
        }
    }
}

/// Re-exported by `js::gc`.
pub mod gc {
    use crate::boa::gc::{Handle, Rootable, RootedGuard};
    use crate::boa::jsapi::JSObject;

    impl<'a, T: 'a + Rootable> RootedGuard<'a, Option<T>> {
        /// Takes the value out of the slot and leaves `None` (`mozjs`'s `RootedGuard::take`):
        /// `handler.take()` on a `rooted!(… let mut handler = Some(..))`, which is how `script` hands a
        /// rooted promise handler on (`fetch/body.rs`, the streams). `mozjs` has this method and no
        /// `DerefMut`, so neither has the stand-in: what compiles here compiles there.
        ///
        /// Only for a `Rootable`: what such a value points at is kept alive by its own `Heap` fields, which
        /// go with it, so the slot holds no handle that it would have to give up.
        pub fn take(&mut self) -> Option<T> {
            // SAFETY: the slot is alive for `'a` and `self` is borrowed mutably; nothing runs during the
            // call, so no collection reads the slot while it is changed.
            unsafe { (*self.as_ptr()).take() }
        }
    }

    /// The null pointer that [`Handle::null`] points at.
    struct NullObject(*mut JSObject);

    // SAFETY: the pointer is null and is never written, so every thread may read it.
    unsafe impl Sync for NullObject {}

    static NULL_OBJECT: NullObject = NullObject(std::ptr::null_mut());

    impl Handle<'static, *mut JSObject> {
        /// A handle to no object, for an argument that is not there (`mozjs`'s `HandleObject::null()`): the
        /// replacer of `ToJSON`, say.
        #[must_use]
        pub fn null() -> Self {
            // SAFETY: a static is a location that lives for ever, and a read-only handle never looks for a
            // counted handle beside the value; null points at nothing.
            unsafe { Handle::from_marked_location(&raw const NULL_OBJECT.0) }
        }
    }
}
