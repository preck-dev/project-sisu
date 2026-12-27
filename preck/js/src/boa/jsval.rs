// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `js::jsval`: the 64-bit value that SpiderMonkey code passes around.
//!
//! Like SpiderMonkey's, `JSVal` is `Copy`, eight bytes wide and tagged: a number is stored as
//! itself and everything else in the unused bit patterns of a `NaN`. A `JSVal` does not keep
//! what it points to alive; a `rooted!` slot or a `Heap` does (see `gc`).

use std::ffi::c_void;
use std::fmt;

use super::jsapi::{JSObject, JSString, Symbol};
// The names that the scripting crates need, one module for each issue of milestone 4 (`script/`, decision D4).
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::clone::jsval::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::execution::jsval::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::globals::jsval::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::promises::jsval::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::runtime::jsval::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::tracing::jsval::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::values::jsval::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::web::jsval::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::webapis::jsval::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::window_proxy::jsval::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::workers::jsval::*;

// The tag is the upper 16 bits and the payload the lower 48: a user address on aarch64 Linux has 48 bits
// (issue #1476), one more than on x86-64. The highest bits of a double that is not tagged are those of
// -infinity (`0xFFF0`), because every `NaN` is made the canonical one, so the fifteen tags above it are free.
const TAG_SHIFT: u32 = 48;
const TAG_MAX_DOUBLE: u64 = 0xFFF0;
const TAG_INT32: u64 = TAG_MAX_DOUBLE | 1;
const TAG_BOOLEAN: u64 = TAG_MAX_DOUBLE | 2;
const TAG_UNDEFINED: u64 = TAG_MAX_DOUBLE | 3;
const TAG_NULL: u64 = TAG_MAX_DOUBLE | 4;
const TAG_STRING: u64 = TAG_MAX_DOUBLE | 6;
const TAG_SYMBOL: u64 = TAG_MAX_DOUBLE | 7;
const TAG_BIGINT: u64 = TAG_MAX_DOUBLE | 9;
const TAG_OBJECT: u64 = TAG_MAX_DOUBLE | 0xC;
const PAYLOAD_MASK: u64 = (1 << TAG_SHIFT) - 1;

/// A JavaScript value: undefined, null, a boolean, a 32-bit integer, a double, a string, a symbol,
/// a big integer or an object.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(transparent)]
pub struct JSVal {
    /// The bits of the value, by the name that `mozjs` gives the field. Two values with the same bits are the
    /// same value (the same object, the same string of the engine), which is what `script` reads them for:
    /// the console and WebDriver keep the objects that they are inside of, to stop at a cycle. A value is
    /// made by the functions of this module, not from bits.
    pub asBits_: u64,
}

/// The same type, under the name that `js::jsapi` gives it.
pub type Value = JSVal;

const fn build(tag: u64, payload: u64) -> JSVal {
    JSVal {
        asBits_: (tag << TAG_SHIFT) | payload,
    }
}

/// `null` and `undefined` at an address that lives for ever, for the handles `HandleValue::null()` and
/// `HandleValue::undefined()`.
pub(crate) static NULL_VALUE: JSVal = build(TAG_NULL, 0);
pub(crate) static UNDEFINED_VALUE: JSVal = build(TAG_UNDEFINED, 0);

/// `null`.
pub fn NullValue() -> JSVal {
    build(TAG_NULL, 0)
}

/// `undefined`.
pub fn UndefinedValue() -> JSVal {
    build(TAG_UNDEFINED, 0)
}

/// A 32-bit integer.
pub fn Int32Value(i: i32) -> JSVal {
    build(TAG_INT32, u64::from(i as u32))
}

/// A double. Every `NaN` becomes the one canonical `NaN`, as in SpiderMonkey.
pub fn DoubleValue(f: f64) -> JSVal {
    let f = if f.is_nan() { f64::NAN } else { f };
    JSVal {
        asBits_: f.to_bits(),
    }
}

/// An unsigned 32-bit integer: an int32 if it fits, a double if it does not.
pub fn UInt32Value(ui: u32) -> JSVal {
    match i32::try_from(ui) {
        Ok(i) => Int32Value(i),
        Err(_) => DoubleValue(f64::from(ui)),
    }
}

/// A boolean.
pub fn BooleanValue(b: bool) -> JSVal {
    build(TAG_BOOLEAN, u64::from(b))
}

fn pointer_payload(p: *const u8) -> u64 {
    let bits = p as usize as u64;
    assert!(
        bits & !PAYLOAD_MASK == 0,
        "pointer does not fit in 48 bits: {p:p}"
    );
    bits
}

/// A string. The string must be kept alive by a root or a `Heap` while the value is in use.
pub fn StringValue(s: &JSString) -> JSVal {
    build(TAG_STRING, pointer_payload((s as *const JSString).cast()))
}

/// A symbol. The symbol must be kept alive by a root or a `Heap` while the value is in use.
pub(crate) fn SymbolValue(symbol: *mut Symbol) -> JSVal {
    // Not always an address: Boa's well-known symbols are small numbers, which fit too.
    build(TAG_SYMBOL, pointer_payload(symbol.cast_const().cast()))
}

/// A big integer, by the address that `raw_handles` gives it. It must be kept alive by a root or a
/// `Heap` while the value is in use.
pub(crate) fn BigIntValue(bigint: *mut c_void) -> JSVal {
    build(TAG_BIGINT, pointer_payload(bigint.cast_const().cast()))
}

/// An object. The object must be kept alive by a root or a `Heap` while the value is in use.
pub fn ObjectValue(o: *mut JSObject) -> JSVal {
    build(TAG_OBJECT, pointer_payload(o.cast()))
}

/// An object, or `null` if the pointer is null.
pub fn ObjectOrNullValue(o: *mut JSObject) -> JSVal {
    if o.is_null() {
        NullValue()
    } else {
        ObjectValue(o)
    }
}

impl JSVal {
    /// The raw bits of the value.
    pub fn asBits(&self) -> u64 {
        self.asBits_
    }

    fn tag(&self) -> u64 {
        self.asBits_ >> TAG_SHIFT
    }

    /// Is it `undefined`?
    pub fn is_undefined(&self) -> bool {
        self.tag() == TAG_UNDEFINED
    }

    /// Is it `null`?
    pub fn is_null(&self) -> bool {
        self.tag() == TAG_NULL
    }

    /// Is it `null` or `undefined`?
    pub fn is_null_or_undefined(&self) -> bool {
        self.is_null() || self.is_undefined()
    }

    /// Is it a boolean?
    pub fn is_boolean(&self) -> bool {
        self.tag() == TAG_BOOLEAN
    }

    /// Is it a 32-bit integer?
    pub fn is_int32(&self) -> bool {
        self.tag() == TAG_INT32
    }

    /// Is it a double?
    pub fn is_double(&self) -> bool {
        self.tag() <= TAG_MAX_DOUBLE
    }

    /// Is it an int32 or a double?
    pub fn is_number(&self) -> bool {
        self.is_int32() || self.is_double()
    }

    /// Is it a string?
    pub fn is_string(&self) -> bool {
        self.tag() == TAG_STRING
    }

    /// Is it a symbol?
    pub fn is_symbol(&self) -> bool {
        self.tag() == TAG_SYMBOL
    }

    /// Is it a big integer?
    pub fn is_bigint(&self) -> bool {
        self.tag() == TAG_BIGINT
    }

    /// Is it an object?
    pub fn is_object(&self) -> bool {
        self.tag() == TAG_OBJECT
    }

    /// Is it an object or `null`?
    pub fn is_object_or_null(&self) -> bool {
        self.is_object() || self.is_null()
    }

    /// Is it anything but an object?
    pub fn is_primitive(&self) -> bool {
        !self.is_object()
    }

    /// Does it point to something the collector manages?
    pub fn is_gcthing(&self) -> bool {
        self.is_string() || self.is_symbol() || self.is_bigint() || self.is_object()
    }

    /// The boolean. Panics if it is not one.
    pub fn to_boolean(&self) -> bool {
        assert!(self.is_boolean());
        self.asBits_ & PAYLOAD_MASK != 0
    }

    /// The integer. Panics if it is not an int32.
    pub fn to_int32(&self) -> i32 {
        assert!(self.is_int32());
        (self.asBits_ & 0xFFFF_FFFF) as u32 as i32
    }

    /// The double. Panics if it is not a double.
    pub fn to_double(&self) -> f64 {
        assert!(self.is_double());
        f64::from_bits(self.asBits_)
    }

    /// The number, whichever kind it is. Panics if it is not a number.
    pub fn to_number(&self) -> f64 {
        assert!(self.is_number());
        if self.is_double() {
            self.to_double()
        } else {
            f64::from(self.to_int32())
        }
    }

    /// The string. Panics if it is not one.
    pub fn to_string(&self) -> *mut JSString {
        assert!(self.is_string());
        (self.asBits_ & PAYLOAD_MASK) as usize as *mut JSString
    }

    /// The symbol. Panics if it is not one.
    pub(crate) fn to_symbol(self) -> *mut Symbol {
        assert!(self.is_symbol());
        (self.asBits_ & PAYLOAD_MASK) as usize as *mut Symbol
    }

    /// The big integer. Panics if it is not one.
    pub(crate) fn to_bigint(self) -> *mut c_void {
        assert!(self.is_bigint());
        (self.asBits_ & PAYLOAD_MASK) as usize as *mut c_void
    }

    /// The object. Panics if it is not one.
    pub fn to_object(&self) -> *mut JSObject {
        assert!(self.is_object());
        (self.asBits_ & PAYLOAD_MASK) as usize as *mut JSObject
    }

    /// The object, or a null pointer for `null`. Panics for anything else.
    pub fn to_object_or_null(&self) -> *mut JSObject {
        assert!(self.is_object_or_null());
        (self.asBits_ & PAYLOAD_MASK) as usize as *mut JSObject
    }
}

impl Default for JSVal {
    fn default() -> JSVal {
        UndefinedValue()
    }
}

impl fmt::Debug for JSVal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_undefined() {
            write!(f, "undefined")
        } else if self.is_null() {
            write!(f, "null")
        } else if self.is_boolean() {
            write!(f, "{}", self.to_boolean())
        } else if self.is_int32() {
            write!(f, "{}i32", self.to_int32())
        } else if self.is_double() {
            write!(f, "{}f64", self.to_double())
        } else if self.is_string() {
            write!(f, "string@{:p}", self.to_string())
        } else if self.is_symbol() {
            write!(f, "symbol@{:p}", self.to_symbol())
        } else if self.is_bigint() {
            write!(f, "bigint@{:p}", self.to_bigint())
        } else {
            write!(f, "object@{:p}", self.to_object())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_eight_bytes_and_round_trip() {
        assert_eq!(size_of::<JSVal>(), 8);
        assert!(UndefinedValue().is_undefined());
        assert!(NullValue().is_null());
        assert!(BooleanValue(true).to_boolean());
        assert!(!BooleanValue(false).to_boolean());
        assert_eq!(Int32Value(-7).to_int32(), -7);
        assert_eq!(DoubleValue(0.5).to_double(), 0.5);
        assert!(DoubleValue(f64::NAN).is_double());
        assert!(DoubleValue(f64::INFINITY).is_number());
        assert_eq!(UInt32Value(u32::MAX).to_number(), f64::from(u32::MAX));
        assert!(UInt32Value(5).is_int32());
        assert!(!Int32Value(1).is_double());
        assert!(!DoubleValue(1.0).is_int32());
        assert!(DoubleValue(f64::NEG_INFINITY).is_double());
        assert!(DoubleValue(-f64::NAN).is_double());
    }

    /// The highest address of a 48-bit user space, as aarch64 Linux gives to the heap and to stacks. The
    /// pointers are made of numbers and never followed, so this also runs where no address is that high.
    #[test]
    fn a_pointer_of_48_bits_round_trips() {
        let address = 0xFFFF_FFFF_FFF0_usize;

        let object = ObjectValue(address as *mut JSObject);
        assert!(object.is_object() && !object.is_double());
        assert_eq!(object.to_object() as usize, address);
        assert_eq!(object.to_object_or_null() as usize, address);

        let private = PrivateValue(address as *const std::ffi::c_void);
        assert!(private.is_double());
        assert_eq!(private.to_private() as usize, address);
    }
}
