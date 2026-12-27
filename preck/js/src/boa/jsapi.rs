// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `js::jsapi`: the types of SpiderMonkey's C++ interface that this slice offers.
//!
//! The types are opaque or minimal. `JSClass` and `JSClassOps` have the fields of SpiderMonkey's,
//! but only `name`, `flags`, `cOps` and, in `JSClassOps`, `finalize` do anything on Boa.

use std::ffi::{CStr, c_char, c_void};

// The functions on array buffers and views that take no context (milestone 3, issue 19).
pub use super::buffers::jsapi::{
    GetArrayBufferByteLength, IsArrayBufferObject, IsDetachedArrayBufferObject,
    JS_GetArrayBufferViewByteLength, JS_GetArrayBufferViewByteOffset, JS_GetArrayBufferViewType,
    JS_GetTypedArrayLength, JS_GetTypedArraySharedness, JS_IsArrayBufferViewObject,
    JS_IsTypedArrayObject,
};
// Calling a callback (milestone 3, issue 17).
pub use super::callbacks::jsapi::{
    HandleValueArray, HideScriptedCaller, IsCallable, UnhideScriptedCaller,
};
pub use super::context::RawJSContext as JSContext;
pub use super::gc::Heap;
pub use super::jsval::Value;
// The names that the scripting crates need, one module for each issue of milestone 4 (`script/`, decision D4).
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::clone::jsapi::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::execution::jsapi::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::globals::jsapi::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::promises::jsapi::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::runtime::jsapi::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::tracing::jsapi::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::values::jsapi::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::web::jsapi::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::webapis::jsapi::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::window_proxy::jsapi::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::workers::jsapi::*;

/// The kind of element of a typed array: `js::Scalar::Type` of SpiderMonkey, with its numbers. `Int64` and
/// `Simd128` are not kinds that script can make; they are there for the `match` of code that names them.
#[repr(i32)]
#[derive(Debug, Copy, Clone, Hash, PartialEq, Eq)]
pub enum Type {
    Int8 = 0,
    Uint8 = 1,
    Int16 = 2,
    Uint16 = 3,
    Int32 = 4,
    Uint32 = 5,
    Float32 = 6,
    Float64 = 7,
    Uint8Clamped = 8,
    BigInt64 = 9,
    BigUint64 = 10,
    Float16 = 11,
    MaxTypedArrayViewType = 12,
    Int64 = 13,
    Simd128 = 14,
}

/// An object. Only ever used behind a pointer; see `object.rs` for what the pointer is.
#[repr(C)]
pub struct JSObject {
    _private: [u8; 0],
}

/// A string. Only ever used behind a pointer.
#[repr(C)]
pub struct JSString {
    _private: [u8; 0],
}

/// The tracer that SpiderMonkey's collector passes to `Traceable::trace`. Boa's collector needs
/// none, so there is nothing in it.
#[repr(C)]
pub struct JSTracer {
    _private: [u8; 0],
}

/// The context that SpiderMonkey passes to finalizers. There is nothing in it here.
#[repr(C)]
pub struct GCContext {
    _private: [u8; 0],
}

/// The kinds of thing that SpiderMonkey's collector traces, with its values. Boa's collector
/// does not ask for anything to be traced, so nothing here is used by the engine; the type is
/// there so that code that names a kind compiles (`script_bindings/trace.rs` passes
/// `TraceKind::Object`).
#[repr(i32)]
#[derive(Debug, Copy, Clone, Hash, PartialEq, Eq)]
pub enum TraceKind {
    /// An object.
    Object = 0,
    /// A big integer.
    BigInt = 1,
    /// A string.
    String = 2,
    /// A getter or setter pair.
    GetterSetter = 3,
    /// A symbol.
    Symbol = 4,
    /// A shape.
    Shape = 5,
    /// Nothing.
    Null = 6,
    /// A base shape.
    BaseShape = 7,
    /// Compiled code.
    JitCode = 8,
    /// A script.
    Script = 9,
    /// A scope.
    Scope = 10,
    /// A shared regular expression.
    RegExpShared = 11,
    /// A property map.
    PropMap = 12,
}

/// The name of a kind of traced thing, as a static C string.
///
/// This is the only one of the tracing functions that does something on Boa, and only because it
/// is a table: it is used to describe what is traced, and nothing else reads it.
///
/// # Safety
/// None needed; `unsafe` as on SpiderMonkey, where it is a foreign function.
pub unsafe fn GCTraceKindToAscii(kind: TraceKind) -> *const c_char {
    let name: &'static CStr = match kind {
        TraceKind::Object => c"Object",
        TraceKind::BigInt => c"BigInt",
        TraceKind::String => c"String",
        TraceKind::GetterSetter => c"GetterSetter",
        TraceKind::Symbol => c"Symbol",
        TraceKind::Shape => c"Shape",
        TraceKind::Null => c"Null",
        TraceKind::BaseShape => c"BaseShape",
        TraceKind::JitCode => c"JitCode",
        TraceKind::Script => c"Script",
        TraceKind::Scope => c"Scope",
        TraceKind::RegExpShared => c"RegExpShared",
        TraceKind::PropMap => c"PropMap",
    };
    name.as_ptr()
}

/// Makes the location `vp` a root until [`RemoveRawValueRoot`], as the function of the same name
/// in `mozjs`'s `js::jsapi`, which takes the raw context. See `js::rust::wrappers2` for the one
/// that takes `&JSContext`; this does the same.
///
/// # Safety
/// `vp` must point at a live `JSVal` that holds a live value, and must stay valid until the root
/// is removed or the runtime ends.
pub unsafe fn AddRawValueRoot(_cx: *mut JSContext, vp: *mut Value, _name: *const c_char) -> bool {
    // SAFETY: as for the caller.
    unsafe { super::roots::add(vp) }
}

/// Ends the root that [`AddRawValueRoot`] made at `vp`. Nothing happens if there is none.
///
/// # Safety
/// None needed beyond a live context; `unsafe` as on SpiderMonkey, where it is a foreign function.
pub unsafe fn RemoveRawValueRoot(_cx: *mut JSContext, vp: *mut Value) {
    super::roots::remove(vp);
}

/// Principals of a realm. Not used by this slice.
#[repr(C)]
pub struct JSPrincipals {
    _private: [u8; 0],
}

/// Options for a new realm. Not used by this slice.
#[derive(Default)]
pub struct RealmOptions {
    _private: (),
}

pub use boa_engine::realm::Realm;

/// Why a collection is run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GCReason {
    /// A call of the API.
    API,
    /// `TestUtils.gc()` (`GCReason::DOM_TESTUTILS` of SpiderMonkey).
    #[allow(non_camel_case_types)]
    DOM_TESTUTILS,
}

/// Whether the new-global hook of the embedding runs. Not used by this slice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnNewGlobalHookOption {
    /// Run the hook.
    FireOnNewGlobalHook,
    /// Do not.
    DontFireOnNewGlobalHook,
}

/// Whether `JS_SetPendingException` records the stack of the script that is running with the exception
/// (`JS::ExceptionStackBehavior`). Boa keeps no stack beside a pending exception, so both do the same here.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExceptionStackBehavior {
    /// Do not record the stack.
    DoNotCapture = 0,
    /// Record the stack.
    Capture = 1,
}

/// The state of a promise (`JS::PromiseState`), as `GetPromiseState` gives it.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromiseState {
    /// Neither fulfilled nor rejected yet.
    Pending = 0,
    /// Fulfilled with a value.
    Fulfilled = 1,
    /// Rejected with a reason.
    Rejected = 2,
}

/// A symbol. Only ever used behind a pointer, which a `jsid` or a `JSVal` holds.
///
/// The "pointer" is whatever Boa's `JsSymbol` is made of: the address of the symbol, or, for a well-known
/// symbol (`Symbol.iterator`), a small number that is no address. It is never read here.
#[repr(C)]
pub struct Symbol {
    _private: [u8; 0],
}

/// The key of a property (`JS::PropertyKey`): an integer from 0 to `i32::MAX`, a string, a symbol, or nothing
/// (`void`). Like a `JSVal` it is eight bytes and `Copy`, and it keeps nothing alive: a string or a symbol in it
/// is a pointer that a rooting slot (`rooted!`, an `IdVector`) holds a counted handle for.
///
/// An index above `i32::MAX` is a string key, as on SpiderMonkey, so `is_int` is true for exactly the keys that
/// it is true for there.
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct jsid {
    asBits_: u64,
}

// The kind is in the 16 bits that an address does not use (as the tag of a `JSVal` is), and not in the low
// bits, where SpiderMonkey has it: what Boa gives for a well-known symbol is a small odd number.
const ID_KIND_SHIFT: u32 = 48;
const ID_PAYLOAD_MASK: u64 = (1 << ID_KIND_SHIFT) - 1;
const ID_KIND_STRING: u64 = 0;
const ID_KIND_INT: u64 = 1;
const ID_KIND_VOID: u64 = 2;
const ID_KIND_SYMBOL: u64 = 3;

impl jsid {
    const fn build(kind: u64, payload: u64) -> jsid {
        jsid {
            asBits_: (kind << ID_KIND_SHIFT) | payload,
        }
    }

    fn kind(&self) -> u64 {
        self.asBits_ >> ID_KIND_SHIFT
    }

    fn pointer(bits: usize) -> u64 {
        let bits = bits as u64;
        assert!(
            bits != 0 && bits & !ID_PAYLOAD_MASK == 0,
            "a key holds a pointer of at most 48 bits"
        );
        bits
    }

    /// The key that is nothing (`JSID_VOID`).
    pub(crate) const fn void() -> jsid {
        jsid::build(ID_KIND_VOID, 0)
    }

    pub(crate) fn int(index: i32) -> jsid {
        assert!(index >= 0, "an integer key is not negative");
        jsid::build(ID_KIND_INT, u64::from(index as u32))
    }

    pub(crate) fn string(string: *mut JSString) -> jsid {
        jsid::build(ID_KIND_STRING, jsid::pointer(string as usize))
    }

    pub(crate) fn symbol(symbol: *mut Symbol) -> jsid {
        jsid::build(ID_KIND_SYMBOL, jsid::pointer(symbol as usize))
    }

    /// Is it nothing?
    pub fn is_void(&self) -> bool {
        self.kind() == ID_KIND_VOID
    }

    /// Is it an integer?
    pub fn is_int(&self) -> bool {
        self.kind() == ID_KIND_INT
    }

    /// The integer. Panics if it is not one.
    pub fn to_int(&self) -> i32 {
        assert!(self.is_int());
        (self.asBits_ & ID_PAYLOAD_MASK) as u32 as i32
    }

    /// Is it a string?
    pub fn is_string(&self) -> bool {
        self.kind() == ID_KIND_STRING && self.asBits_ != 0
    }

    /// The string. Panics if it is not one.
    pub fn to_string(&self) -> *mut JSString {
        assert!(self.is_string());
        (self.asBits_ & ID_PAYLOAD_MASK) as usize as *mut JSString
    }

    /// Is it a symbol?
    pub fn is_symbol(&self) -> bool {
        self.kind() == ID_KIND_SYMBOL
    }

    /// The symbol. Panics if it is not one.
    pub fn to_symbol(&self) -> *mut Symbol {
        assert!(self.is_symbol());
        (self.asBits_ & ID_PAYLOAD_MASK) as usize as *mut Symbol
    }

    /// Does it point to something that a rooting slot has to keep alive?
    pub fn is_gcthing(&self) -> bool {
        self.is_string() || self.is_symbol()
    }
}

impl Default for jsid {
    fn default() -> jsid {
        jsid::void()
    }
}

impl std::fmt::Debug for jsid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.is_int() {
            write!(f, "id {}", self.to_int())
        } else if self.is_string() {
            write!(f, "id string@{:p}", self.to_string())
        } else if self.is_symbol() {
            write!(f, "id symbol@{:p}", self.to_symbol())
        } else {
            write!(f, "id void")
        }
    }
}

/// `GetPropertyKeys`: the object's own keys only. The stand-in lists no others, so the flag must be set.
pub const JSITER_OWNONLY: u32 = 0x8;
/// `GetPropertyKeys`: the keys of properties that are not enumerable as well.
pub const JSITER_HIDDEN: u32 = 0x10;
/// `GetPropertyKeys`: the keys that are symbols as well.
pub const JSITER_SYMBOLS: u32 = 0x20;

/// A property that enumeration shows (`JSPROP_ENUMERATE`).
pub const JSPROP_ENUMERATE: u8 = 0x01;
/// A property whose value cannot be written (`JSPROP_READONLY`).
pub const JSPROP_READONLY: u8 = 0x02;
/// A property that cannot be deleted or changed (`JSPROP_PERMANENT`).
pub const JSPROP_PERMANENT: u8 = 0x04;

/// What `JS_GetOwnPropertyDescriptorById` says of a property (`JS::PropertyDescriptor`): which of its fields
/// are there, and their values. A data property has a value and says whether it is writable; an accessor has a
/// getter or a setter (null for one that is `undefined`).
///
/// It is `Copy` and keeps nothing alive, like a `JSVal`: a `rooted!` slot holds counted handles for the value,
/// the getter and the setter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PropertyDescriptor {
    pub(crate) has_configurable: bool,
    pub(crate) configurable: bool,
    pub(crate) has_enumerable: bool,
    pub(crate) enumerable: bool,
    pub(crate) has_writable: bool,
    pub(crate) writable: bool,
    pub(crate) has_value: bool,
    pub(crate) has_getter: bool,
    pub(crate) has_setter: bool,
    /// The getter, or null.
    pub getter_: *mut JSObject,
    /// The setter, or null.
    pub setter_: *mut JSObject,
    /// The value, or `undefined`.
    pub value_: Value,
}

impl Default for PropertyDescriptor {
    fn default() -> PropertyDescriptor {
        PropertyDescriptor {
            has_configurable: false,
            configurable: false,
            has_enumerable: false,
            enumerable: false,
            has_writable: false,
            writable: false,
            has_value: false,
            has_getter: false,
            has_setter: false,
            getter_: std::ptr::null_mut(),
            setter_: std::ptr::null_mut(),
            value_: Value::default(),
        }
    }
}

impl PropertyDescriptor {
    /// Does it say whether the property is configurable?
    pub fn hasConfigurable_(&self) -> bool {
        self.has_configurable
    }

    /// Is the property configurable?
    pub fn configurable_(&self) -> bool {
        self.configurable
    }

    /// Does it say whether the property is enumerable?
    pub fn hasEnumerable_(&self) -> bool {
        self.has_enumerable
    }

    /// Is the property enumerable?
    pub fn enumerable_(&self) -> bool {
        self.enumerable
    }

    /// Does it say whether the property is writable?
    pub fn hasWritable_(&self) -> bool {
        self.has_writable
    }

    /// Is the property writable?
    pub fn writable_(&self) -> bool {
        self.writable
    }

    /// Has it a value?
    pub fn hasValue_(&self) -> bool {
        self.has_value
    }

    /// Has it a getter (which may be `undefined`: `getter_` is then null)?
    pub fn hasGetter_(&self) -> bool {
        self.has_getter
    }

    /// Has it a setter (which may be `undefined`: `setter_` is then null)?
    pub fn hasSetter_(&self) -> bool {
        self.has_setter
    }
}

/// The handle through which `GetPropertyKeys` fills an `IdVector` (`JS::MutableHandleIdVector`).
pub struct MutableHandleIdVector {
    pub(crate) ptr: *mut super::rust::IdVectorData,
}

/// Class flag: the finalizer must run on the thread that owns the object. Boa's finalizers
/// always do, so the flag has no effect.
pub const JSCLASS_FOREGROUND_FINALIZE: u32 = 1 << 20;

/// A hook of a class that this slice does not call. It exists so that the fields of
/// `JSClassOps` are there; setting one to anything but `None` is accepted and ignored.
pub type UnsupportedHook = unsafe extern "C" fn();

/// The operations of a class.
#[repr(C)]
pub struct JSClassOps {
    /// Not called on Boa.
    pub addProperty: Option<UnsupportedHook>,
    /// Not called on Boa.
    pub delProperty: Option<UnsupportedHook>,
    /// Not called on Boa.
    pub enumerate: Option<UnsupportedHook>,
    /// Not called on Boa.
    pub newEnumerate: Option<UnsupportedHook>,
    /// Not called on Boa.
    pub resolve: Option<UnsupportedHook>,
    /// Not called on Boa.
    pub mayResolve: Option<UnsupportedHook>,
    /// Called when Boa frees an object made with `JS_NewObject` of this class. The first argument
    /// is null (there is no `GCContext`); the second is the dying object's address.
    pub finalize: Option<unsafe extern "C" fn(*mut GCContext, *mut JSObject)>,
    /// Not called on Boa.
    pub call: Option<UnsupportedHook>,
    /// Not called on Boa.
    pub construct: Option<UnsupportedHook>,
    /// Not called on Boa.
    pub trace: Option<UnsupportedHook>,
}

// SAFETY: a table of function pointers, as on SpiderMonkey.
unsafe impl Sync for JSClassOps {}

/// A class of objects.
#[repr(C)]
pub struct JSClass {
    /// The name.
    pub name: *const c_char,
    /// The flags.
    pub flags: u32,
    /// The operations.
    pub cOps: *const JSClassOps,
    /// Not used on Boa.
    pub spec: *const c_void,
    /// Not used on Boa.
    pub ext: *const c_void,
    /// Not used on Boa.
    pub oOps: *const c_void,
}

// SAFETY: classes are statics that nothing writes to, as on SpiderMonkey.
unsafe impl Sync for JSClass {}
