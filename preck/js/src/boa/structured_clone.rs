// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `StructuredSerialize` and `StructuredDeserialize` of the HTML Standard
//! (<https://html.spec.whatwg.org/multipage/#safe-passing-of-structured-data>) for the language's own types
//! (milestone 6d of `docs/design/boa-swap.md`, section 4.4). SpiderMonkey has its own, so this is Boa's only.
//!
//! **Platform objects** are the embedder's: what is none of the language's types is offered to its [`Host`].
//!
//! **Transfer** ([`write_with_transfer`]): an `ArrayBuffer`, or a transferable object of the embedder.
//!
//! # The format
//!
//! The bytes leave the thread and the process, and IndexedDB keeps them on disk, so they are ours and have a
//! version: [`MAGIC`], then [`VERSION`] (`u32`), then one value and nothing after it. All numbers are little-endian.
//! Version 2 added the `[[Stack]]` of errors: the [`HAS_STACK`] flag and [`tag::HOST_ERROR`]. Version 1 is still
//! read. A stack from the bytes is only the string that `stack` gives: nothing parses it.
//!
//! A value is a tag and what the tag says. An object is numbered when its tag is read, before what is in it, and a
//! later [`tag::REFERENCE`] to it gives the same object again, also inside itself. A message with transfer has
//! [`tag::TRANSFER`], a count and the transferred objects before the value; they take the first numbers. A change of
//! the layout takes a new version, and [`read`] then has to read the old one or refuse it.
//!
//! **[`read`] trusts nothing:** another process or an old disk may have written the bytes. Every length is checked
//! against the bytes that are left before memory is taken for it, a count only bounds a loop that reads at least one
//! byte each time round, and every other wrong byte is an error too. The one reservation beyond the input is a
//! resizable buffer's `maxByteLength`, up to the engine's limit for a buffer, as the sender's own buffer had.
//!
//! **A stop** of the thread's script (`Context::interrupt_flag`, issue 855) ends a large copy too, in both
//! directions: every property, map entry and set entry of the whole value is one step, and the engine looks at
//! the flag at every 1024th. The transferred objects are not steps: once the value is written, all of them are
//! detached, and when it is read, all of them are received before the first step.

use std::collections::HashMap;

use boa_engine::ast::stack;
use boa_engine::builtins::array_buffer::ArrayBuffer;
use boa_engine::builtins::dataview::DataView;
use boa_engine::builtins::date::Date;
use boa_engine::builtins::error::Error;
#[cfg(target_pointer_width = "64")]
use boa_engine::builtins::error::StackTrace;
use boa_engine::builtins::regexp::RegExp;
use boa_engine::builtins::typed_array::{TypedArray, TypedArrayKind};
use boa_engine::object::builtins::{
    JsArray, JsArrayBuffer, JsDataView, JsDate, JsMap, JsRegExp, JsSet, JsTypedArray,
};
use boa_engine::object::{JsObject, ObjectInitializer};
use boa_engine::property::{Attribute, PropertyDescriptor, PropertyKey};
use boa_engine::{
    Context, JsBigInt, JsError, JsNativeError, JsResult, JsString, JsValue, JsVariant, js_string,
};

use crate::boa::context::{JSContext, in_native_function};
use crate::boa::gc::{HandleValue, MutableHandleValue};
use crate::boa::jsapi::JSObject;
use crate::boa::object::{object_from_raw, object_to_raw};
use crate::boa::value::{from_jsval, set_pending, to_jsval};

/// The first bytes of every message.
const MAGIC: [u8; 4] = *b"SCLN";
/// The version of the layout that [`write()`] writes. [`read`] reads it and version 1.
pub const VERSION: u32 = 2;

mod tag {
    pub(super) const UNDEFINED: u8 = 0;
    pub(super) const NULL: u8 = 1;
    pub(super) const FALSE: u8 = 2;
    pub(super) const TRUE: u8 = 3;
    pub(super) const NUMBER: u8 = 4;
    pub(super) const BIGINT: u8 = 5;
    pub(super) const STRING: u8 = 6;
    pub(super) const REFERENCE: u8 = 7;
    pub(super) const BOOLEAN_OBJECT: u8 = 8;
    pub(super) const NUMBER_OBJECT: u8 = 9;
    pub(super) const STRING_OBJECT: u8 = 10;
    pub(super) const BIGINT_OBJECT: u8 = 11;
    pub(super) const DATE: u8 = 12;
    pub(super) const REGEXP: u8 = 13;
    pub(super) const ARRAY_BUFFER: u8 = 14;
    pub(super) const TYPED_ARRAY: u8 = 15;
    pub(super) const DATA_VIEW: u8 = 16;
    pub(super) const MAP: u8 = 17;
    pub(super) const SET: u8 = 18;
    pub(super) const ARRAY: u8 = 19;
    pub(super) const OBJECT: u8 = 20;
    pub(super) const ERROR: u8 = 21;
    /// An object of the embedder: the three numbers of its [`super::HostObject`].
    pub(super) const HOST: u8 = 22;
    /// Only before the value: a count, and that many transferred objects, each an [`ARRAY_BUFFER`] or a [`HOST`].
    pub(super) const TRANSFER: u8 = 23;
    /// Since version 2. An object of the embedder that is an error (a `DOMException`): the three numbers as after
    /// [`HOST`], a byte that says whether it has a stack, and the stack if it has one.
    pub(super) const HOST_ERROR: u8 = 24;

    /// In an array or an object: a key and a value follow.
    pub(super) const PROPERTY: u8 = 1;
    /// In an array or an object: no more properties.
    pub(super) const END: u8 = 0;
}

/// The names of errors that are kept; an error of another name becomes the first.
const ERROR_NAMES: [&str; 7] = [
    "Error",
    "EvalError",
    "RangeError",
    "ReferenceError",
    "SyntaxError",
    "TypeError",
    "URIError",
];
const HAS_MESSAGE: u8 = 1;
const HAS_CAUSE: u8 = 2;
/// Since version 2; the stack follows the message, before the cause.
const HAS_STACK: u8 = 4;

/// The typed arrays, in the order of their number in the format.
const KINDS: [TypedArrayKind; 12] = [
    TypedArrayKind::Int8,
    TypedArrayKind::Uint8,
    TypedArrayKind::Uint8Clamped,
    TypedArrayKind::Int16,
    TypedArrayKind::Uint16,
    TypedArrayKind::Int32,
    TypedArrayKind::Uint32,
    TypedArrayKind::BigInt64,
    TypedArrayKind::BigUint64,
    TypedArrayKind::Float16,
    TypedArrayKind::Float32,
    TypedArrayKind::Float64,
];

/// Why a value was not written or read.
#[derive(Debug)]
pub enum CloneError {
    /// The caller throws a `DataCloneError` with this message.
    DataClone(&'static str),
    /// An exception is pending: script that ran threw it, or the value is nested too deeply (`RangeError`).
    Thrown,
}

/// What the bytes hold of an object of the embedder; the rest the embedder keeps beside them, as SpiderMonkey's
/// callbacks do.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HostObject {
    /// Which interface it is.
    pub interface: u32,
    /// The key under which the embedder has stored what the object holds.
    pub name_space: u32,
    pub index: u32,
}

/// The objects of the embedder. The methods are called in the current realm; one that returns
/// [`CloneError::Thrown`] has set the pending exception.
///
/// # Safety
///
/// The reader makes a handle of its own from the pointer that [`Host::read`] and [`Host::receive`] return. An
/// implementation promises for each `Ok` pointer of those two: it is a live object of this thread's heap (the
/// address of a `JsObject`, or of a wrapper of `js::dom`), and nothing that may collect runs between the drop of
/// its last root and the return.
pub unsafe trait Host {
    /// Stores what `object` holds, which is none of the language's types. `None`: it is not the embedder's either.
    /// The writer keeps `object` alive during the call.
    fn write(
        &mut self,
        cx: &mut JSContext,
        object: *mut JSObject,
    ) -> Option<Result<HostObject, CloneError>>;

    /// The new object for `object`. **The numbers are not trusted:** they are what [`read`] found in the bytes.
    fn read(&mut self, cx: &mut JSContext, object: HostObject)
    -> Result<*mut JSObject, CloneError>;

    /// Whether `object`, which is in a transfer list and is no `ArrayBuffer`, is a transferable object of the
    /// embedder. Asked before anything is written.
    fn transferable(&mut self, _cx: &mut JSContext, _object: *mut JSObject) -> bool {
        false
    }

    /// The transfer steps of `object`, for which [`Host::transferable`] said yes: stores what it holds and detaches
    /// it. Called after the value has been written.
    fn transfer(
        &mut self,
        _cx: &mut JSContext,
        _object: *mut JSObject,
    ) -> Result<HostObject, CloneError> {
        Err(CloneError::DataClone("the object cannot be transferred"))
    }

    /// The transfer-receiving steps. **The numbers are not trusted.**
    fn receive(
        &mut self,
        _cx: &mut JSContext,
        _object: HostObject,
    ) -> Result<*mut JSObject, CloneError> {
        Err(CloneError::DataClone("the data cannot be read"))
    }

    /// For an object that [`Host::write`] wrote: `None` if it is not an error, and else its stack, which an error
    /// may lack. It runs no script.
    fn error_stack(&mut self, object: &JsObject) -> Option<Option<JsString>> {
        #[cfg(target_pointer_width = "64")]
        return crate::boa::dom::error_stack(object)
            .map(|stack| stack.map(|stack| stack.to_js_string()));
        #[cfg(not(target_pointer_width = "64"))]
        {
            let _ = object;
            None
        }
    }

    /// Gives the copy that [`Host::read`] made the stack of the original. `false` if it is not an error: the bytes
    /// are wrong then. It runs no script.
    fn set_error_stack(&mut self, object: &JsObject, stack: Option<JsString>) -> bool {
        #[cfg(target_pointer_width = "64")]
        return crate::boa::dom::set_error_stack(object, stack.map(StackTrace::from_text));
        #[cfg(not(target_pointer_width = "64"))]
        {
            let _ = (object, stack);
            false
        }
    }
}

/// An embedder without objects of its own.
pub struct NoHost;

// SAFETY: `read` and `receive` never return a pointer.
unsafe impl Host for NoHost {
    fn write(
        &mut self,
        _cx: &mut JSContext,
        _object: *mut JSObject,
    ) -> Option<Result<HostObject, CloneError>> {
        None
    }

    fn read(
        &mut self,
        _cx: &mut JSContext,
        _object: HostObject,
    ) -> Result<*mut JSObject, CloneError> {
        Err(CloneError::DataClone("the data cannot be read"))
    }
}

enum Stop {
    DataClone(&'static str),
    Js(JsError),
}

impl From<JsError> for Stop {
    fn from(error: JsError) -> Self {
        Stop::Js(error)
    }
}

/// What a [`Host`] gave. A pending exception has been taken by `in_native_function` before this is seen, so
/// [`CloneError::Thrown`] without one is the embedder's mistake and reads as a refusal.
impl From<CloneError> for Stop {
    fn from(error: CloneError) -> Self {
        match error {
            CloneError::DataClone(message) => Stop::DataClone(message),
            CloneError::Thrown => Stop::DataClone("the object cannot be cloned"),
        }
    }
}

impl Stop {
    fn report(self, cx: &mut JSContext) -> CloneError {
        match self {
            Stop::DataClone(message) => CloneError::DataClone(message),
            Stop::Js(error) => {
                set_pending(cx, error);
                CloneError::Thrown
            },
        }
    }
}

fn too_deep() -> Stop {
    Stop::Js(
        JsNativeError::range()
            .with_message("too much recursion")
            .into(),
    )
}

/// `StructuredSerialize` of `value`.
pub fn write(
    cx: &mut JSContext,
    value: HandleValue,
    host: &mut dyn Host,
) -> Result<Vec<u8>, CloneError> {
    write_with_transfer(cx, value, &[], host)
}

/// `StructuredSerializeWithTransfer` of `value`, with the objects of `transfer`, which the caller keeps alive.
pub fn write_with_transfer(
    cx: &mut JSContext,
    value: HandleValue,
    transfer: &[*mut JSObject],
    host: &mut dyn Host,
) -> Result<Vec<u8>, CloneError> {
    // SAFETY: the handle holds a live value.
    let value = unsafe { from_jsval(value.get()) };
    let transfer: Option<Vec<JsObject>> = transfer
        .iter()
        // SAFETY: the caller keeps them alive, and nothing has allocated since.
        .map(|object| {
            std::ptr::NonNull::new(*object).map(|object| unsafe { object_from_raw(object) })
        })
        .collect();
    let result = match transfer {
        Some(transfer) => serialize_with_transfer(&value, &transfer, &mut cx.state().ctx, host),
        None => Err(Stop::DataClone("the object cannot be transferred")),
    };
    result.map_err(|stop| stop.report(cx))
}

#[cfg(test)]
fn serialize(value: &JsValue, context: &mut Context, host: &mut dyn Host) -> Result<Vec<u8>, Stop> {
    serialize_with_transfer(value, &[], context, host)
}

fn serialize_with_transfer(
    value: &JsValue,
    transfer: &[JsObject],
    context: &mut Context,
    host: &mut dyn Host,
) -> Result<Vec<u8>, Stop> {
    let mut writer = Writer {
        host,
        bytes: MAGIC.to_vec(),
        seen: HashMap::new(),
        steps: 0,
    };
    writer.bytes.extend(VERSION.to_le_bytes());
    let header = writer.bytes.len();
    // The value refers to a transferred object by its number, so they have the first ones.
    for (number, object) in (0u32..).zip(transfer) {
        if !object.is::<ArrayBuffer>() {
            let raw = object_to_raw(object);
            if !in_native_function(context, |cx| writer.host.transferable(cx, raw))? {
                return Err(Stop::DataClone("the object cannot be transferred"));
            }
        }
        if writer.seen.insert(object.clone(), number).is_some() {
            return Err(Stop::DataClone("an object is in the transfer list twice"));
        }
    }
    writer.value(value, context)?;
    // Only now, when no getter runs any more, is anything detached.
    if !transfer.is_empty() {
        let value = writer.bytes.split_off(header);
        writer.byte(tag::TRANSFER);
        writer.u32(transfer.len())?;
        for object in transfer {
            writer.transfer(object, context)?;
        }
        writer.bytes.extend(value);
    }
    Ok(writer.bytes)
}

fn deserialize(bytes: &[u8], context: &mut Context, host: &mut dyn Host) -> Result<JsValue, Stop> {
    Reader {
        host,
        bytes,
        objects: Vec::new(),
        steps: 0,
        version: VERSION,
    }
    .message(context)
}

/// `StructuredDeserialize` of `bytes` in the current realm, into `rval`.
pub fn read(
    cx: &mut JSContext,
    bytes: &[u8],
    host: &mut dyn Host,
    mut rval: MutableHandleValue,
) -> Result<(), CloneError> {
    let result = deserialize(bytes, &mut cx.state().ctx, host);
    match result {
        Ok(value) => {
            rval.set(to_jsval(cx, &value).expect("every value has a `JSVal`"));
            Ok(())
        },
        Err(stop) => Err(stop.report(cx)),
    }
}

struct Writer<'h> {
    host: &'h mut dyn Host,
    bytes: Vec<u8>,
    /// The number of every object that was written. The map keeps them alive, so that an object that a getter made
    /// and dropped cannot give its address, and with it its number, to another.
    seen: HashMap<JsObject, u32>,
    /// The properties and entries so far.
    steps: u64,
}

/// Counts one property or entry, and ends the copy if the host has asked for a stop.
fn step(steps: &mut u64, context: &Context) -> JsResult<()> {
    context.check_interrupt_every(*steps)?;
    *steps += 1;
    Ok(())
}

impl Writer<'_> {
    fn byte(&mut self, byte: u8) {
        self.bytes.push(byte);
    }

    fn u32(&mut self, number: usize) -> Result<(), Stop> {
        let number =
            u32::try_from(number).map_err(|_| Stop::DataClone("the value is too large"))?;
        self.bytes.extend(number.to_le_bytes());
        Ok(())
    }

    fn u64(&mut self, number: u64) {
        self.bytes.extend(number.to_le_bytes());
    }

    fn f64(&mut self, number: f64) {
        self.u64(number.to_bits());
    }

    /// A length in code units, whether a unit takes two bytes, and the units.
    fn string(&mut self, string: &JsString) -> Result<(), Stop> {
        let units = string.to_vec();
        self.u32(units.len())?;
        let wide = units.iter().any(|unit| *unit > 0xFF);
        self.byte(u8::from(wide));
        for unit in units {
            if wide {
                self.bytes.extend(unit.to_le_bytes());
            } else {
                self.bytes.push(unit as u8);
            }
        }
        Ok(())
    }

    fn value(&mut self, value: &JsValue, context: &mut Context) -> Result<(), Stop> {
        match value.variant() {
            JsVariant::Undefined => self.byte(tag::UNDEFINED),
            JsVariant::Null => self.byte(tag::NULL),
            JsVariant::Boolean(false) => self.byte(tag::FALSE),
            JsVariant::Boolean(true) => self.byte(tag::TRUE),
            JsVariant::Integer32(number) => {
                self.byte(tag::NUMBER);
                self.f64(number.into());
            },
            JsVariant::Float64(number) => {
                self.byte(tag::NUMBER);
                self.f64(number);
            },
            JsVariant::BigInt(number) => {
                self.byte(tag::BIGINT);
                self.string(&JsString::from(number.to_string_radix(16).as_str()))?;
            },
            JsVariant::String(string) => {
                self.byte(tag::STRING);
                self.string(&string)?;
            },
            JsVariant::Symbol(_) => return Err(Stop::DataClone("a symbol cannot be cloned")),
            JsVariant::Object(object) => {
                return stack::guard(|| self.object(&object, context)).ok_or_else(too_deep)?;
            },
        }
        Ok(())
    }

    /// An object. What it is, is decided by its internal slots, which script cannot change; what is in none of the
    /// branches (a function, a proxy, a window proxy, a platform object, a promise, ...) is refused.
    fn object(&mut self, object: &JsObject, context: &mut Context) -> Result<(), Stop> {
        if let Some(number) = self.seen.get(object) {
            let number = *number;
            self.byte(tag::REFERENCE);
            return self.u32(number as usize);
        }
        let number = u32::try_from(self.seen.len())
            .map_err(|_| Stop::DataClone("the value is too large"))?;
        self.seen.insert(object.clone(), number);

        if let Some(value) = object.downcast_ref::<bool>().map(|value| *value) {
            self.byte(tag::BOOLEAN_OBJECT);
            self.byte(u8::from(value));
        } else if let Some(value) = object.downcast_ref::<f64>().map(|value| *value) {
            self.byte(tag::NUMBER_OBJECT);
            self.f64(value);
        } else if let Some(value) = object.downcast_ref::<JsString>().map(|value| value.clone()) {
            self.byte(tag::STRING_OBJECT);
            self.string(&value)?;
        } else if let Some(value) = object.downcast_ref::<JsBigInt>().map(|value| value.clone()) {
            self.byte(tag::BIGINT_OBJECT);
            self.string(&JsString::from(value.to_string_radix(16).as_str()))?;
        } else if object.is::<Date>() {
            let time = JsDate::from_object(object.clone())?.get_time(context)?;
            self.byte(tag::DATE);
            self.f64(time.as_number().unwrap_or(f64::NAN));
        } else if let Some((source, flags)) = object.downcast_ref::<RegExp>().map(|regexp| {
            (
                regexp.original_source().clone(),
                regexp.original_flags().clone(),
            )
        }) {
            self.byte(tag::REGEXP);
            self.string(&source)?;
            self.string(&flags)?;
        } else if object.is::<ArrayBuffer>() {
            self.array_buffer(object)?;
        } else if object.is::<TypedArray>() {
            self.typed_array(object, context)?;
        } else if object.is::<DataView>() {
            self.data_view(object, context)?;
        } else if let Ok(map) = JsMap::from_object(object.clone()) {
            // The entries as they are now: what a getter does to the map later changes nothing here.
            let mut entries = Vec::new();
            map.for_each_native(|key, value| {
                entries.push((key, value));
                Ok(())
            })?;
            self.byte(tag::MAP);
            self.u32(entries.len())?;
            for (key, value) in entries {
                step(&mut self.steps, context)?;
                self.value(&key, context)?;
                self.value(&value, context)?;
            }
        } else if let Ok(set) = JsSet::from_object(object.clone()) {
            let mut entries = Vec::new();
            set.for_each_native(|value| {
                entries.push(value);
                Ok(())
            })?;
            self.byte(tag::SET);
            self.u32(entries.len())?;
            for value in entries {
                step(&mut self.steps, context)?;
                self.value(&value, context)?;
            }
        } else if object.is::<Error>() {
            self.error(object, context)?;
        } else if object.is_array() {
            let length = object.get(js_string!("length"), context)?.to_u32(context)?;
            self.byte(tag::ARRAY);
            self.u32(length as usize)?;
            self.properties(object, context)?;
        } else if let Some(written) = self.host_object(object, context)? {
            match self.host.error_stack(object) {
                Some(stack) => {
                    self.host_numbers(tag::HOST_ERROR, written);
                    self.byte(u8::from(stack.is_some()));
                    if let Some(stack) = stack {
                        self.string(&stack)?;
                    }
                },
                None => self.host_numbers(tag::HOST, written),
            }
        } else if object.is_ordinary() && !object.is_callable() {
            self.byte(tag::OBJECT);
            self.properties(object, context)?;
        } else {
            return Err(Stop::DataClone("the object cannot be cloned"));
        }
        Ok(())
    }

    fn host_object(
        &mut self,
        object: &JsObject,
        context: &mut Context,
    ) -> Result<Option<HostObject>, Stop> {
        let raw = object_to_raw(object);
        // `object` is a root for as long as `self.seen` holds it.
        match in_native_function(context, |cx| self.host.write(cx, raw))? {
            None => Ok(None),
            Some(Ok(written)) => Ok(Some(written)),
            Some(Err(error)) => Err(error.into()),
        }
    }

    fn host_numbers(&mut self, tag: u8, written: HostObject) {
        self.byte(tag);
        for number in [written.interface, written.name_space, written.index] {
            self.bytes.extend(number.to_le_bytes());
        }
    }

    /// Writes one object of the transfer list and detaches it. It fails for one that is detached already.
    fn transfer(&mut self, object: &JsObject, context: &mut Context) -> Result<(), Stop> {
        if object.is::<ArrayBuffer>() {
            self.array_buffer(object)?;
            // It throws for a buffer with a detach key, as WebAssembly's memory has.
            JsArrayBuffer::from_object(object.clone())?.detach(&JsValue::undefined())?;
        } else {
            let raw = object_to_raw(object);
            let written = in_native_function(context, |cx| self.host.transfer(cx, raw))??;
            self.host_numbers(tag::HOST, written);
        }
        Ok(())
    }

    fn array_buffer(&mut self, object: &JsObject) -> Result<(), Stop> {
        let Some(buffer) = object.downcast_ref::<ArrayBuffer>() else {
            return Err(Stop::DataClone("the object cannot be cloned"));
        };
        let Some(data) = buffer.data() else {
            return Err(Stop::DataClone("a detached ArrayBuffer cannot be cloned"));
        };
        self.byte(tag::ARRAY_BUFFER);
        match buffer.max_byte_length() {
            Some(max) => {
                self.byte(1);
                self.u64(max);
            },
            None => self.byte(0),
        }
        self.u64(data.len() as u64);
        self.bytes.extend_from_slice(data);
        Ok(())
    }

    /// The kind, the buffer, the offset in bytes and the length in elements, or none if it follows the buffer.
    fn typed_array(&mut self, object: &JsObject, context: &mut Context) -> Result<(), Stop> {
        let array = JsTypedArray::from_object(object.clone())?;
        let buffer = array.buffer(context)?;
        let buffer_length = buffer
            .as_object()
            .and_then(|buffer| {
                buffer
                    .downcast_ref::<ArrayBuffer>()
                    .and_then(|buffer| buffer.data().map(<[u8]>::len))
            })
            .ok_or(Stop::DataClone("the buffer of a view cannot be cloned"))?;
        let Some((out_of_bounds, auto, offset)) =
            object.downcast_ref::<TypedArray>().map(|array| {
                (
                    array.is_out_of_bounds(buffer_length),
                    array.is_auto_length(),
                    array.byte_offset(),
                )
            })
        else {
            return Err(Stop::DataClone("the object cannot be cloned"));
        };
        if out_of_bounds {
            return Err(Stop::DataClone("a view out of bounds cannot be cloned"));
        }
        let kind = array
            .kind()
            .and_then(|kind| KINDS.iter().position(|known| *known == kind))
            .ok_or(Stop::DataClone("the object cannot be cloned"))?;
        let length = array.length(context)?;
        self.byte(tag::TYPED_ARRAY);
        self.byte(kind as u8);
        self.value(&buffer, context)?;
        self.view_range(offset, (!auto).then_some(length as u64));
        Ok(())
    }

    fn data_view(&mut self, object: &JsObject, context: &mut Context) -> Result<(), Stop> {
        let view = JsDataView::from_object(object.clone())?;
        let Some((auto, offset)) = object
            .downcast_ref::<DataView>()
            .map(|view| (view.is_auto_length(), view.byte_offset()))
        else {
            return Err(Stop::DataClone("the object cannot be cloned"));
        };
        // It throws for a view that is out of bounds or whose buffer is detached.
        let length = view
            .byte_length(context)
            .map_err(|_| Stop::DataClone("a view out of bounds cannot be cloned"))?;
        let buffer = view.buffer(context)?;
        self.byte(tag::DATA_VIEW);
        self.value(&buffer, context)?;
        self.view_range(offset, (!auto).then_some(length));
        Ok(())
    }

    fn view_range(&mut self, offset: u64, length: Option<u64>) {
        self.u64(offset);
        match length {
            Some(length) => {
                self.byte(1);
                self.u64(length);
            },
            None => self.byte(0),
        }
    }

    fn error(&mut self, object: &JsObject, context: &mut Context) -> Result<(), Stop> {
        let name = object.get(js_string!("name"), context)?;
        let name = name
            .as_string()
            .and_then(|name| name.to_std_string().ok())
            .and_then(|name| ERROR_NAMES.iter().position(|known| *known == name))
            .unwrap_or(0);
        // Own data properties only: no getter runs for them.
        let own_value = |key: &str| {
            let key = PropertyKey::from(JsString::from(key));
            let descriptor = object.borrow().properties().get(&key);
            descriptor.and_then(|descriptor| descriptor.value().cloned())
        };
        let message = match own_value("message") {
            Some(message) => Some(message.to_string(context)?),
            None => None,
        };
        let cause = own_value("cause");
        // The `[[Stack]]`: what the accessor gives, not a property `stack` of the object.
        let stack = object
            .downcast_ref::<Error>()
            .and_then(|error| error.stack_string());
        self.byte(tag::ERROR);
        self.byte(name as u8);
        let mut flags = 0;
        if message.is_some() {
            flags |= HAS_MESSAGE;
        }
        if cause.is_some() {
            flags |= HAS_CAUSE;
        }
        if stack.is_some() {
            flags |= HAS_STACK;
        }
        self.byte(flags);
        if let Some(message) = message {
            self.string(&message)?;
        }
        if let Some(stack) = stack {
            self.string(&stack)?;
        }
        if let Some(cause) = cause {
            self.value(&cause, context)?;
        }
        Ok(())
    }

    /// The enumerable own properties with a string as their key. The keys are those of the start; a property that
    /// a getter deleted meanwhile is left out.
    fn properties(&mut self, object: &JsObject, context: &mut Context) -> Result<(), Stop> {
        let mut keys = object.own_property_keys(context)?;
        keys.retain(|key| {
            !matches!(key, PropertyKey::Symbol(_)) &&
                object
                    .borrow()
                    .properties()
                    .get(key)
                    .is_some_and(|descriptor| descriptor.enumerable() == Some(true))
        });
        for key in keys {
            step(&mut self.steps, context)?;
            if !object.has_own_property(key.clone(), context)? {
                continue;
            }
            let value = object.get(key.clone(), context)?;
            let name = match key {
                PropertyKey::String(name) => name,
                PropertyKey::Index(index) => JsString::from(index.get().to_string().as_str()),
                PropertyKey::Symbol(_) => continue,
            };
            self.byte(tag::PROPERTY);
            self.string(&name)?;
            self.value(&value, context)?;
        }
        self.byte(tag::END);
        Ok(())
    }
}

/// The bytes are wrong.
const CORRUPT: Stop = Stop::DataClone("the data cannot be read");

struct Reader<'a, 'h> {
    host: &'h mut dyn Host,
    /// The version of the layout of the bytes.
    version: u32,
    /// What is left to read.
    bytes: &'a [u8],
    /// The objects in the order of their numbers. `None` while a view waits for its buffer.
    objects: Vec<Option<JsObject>>,
    /// The properties and entries so far.
    steps: u64,
}

impl<'a> Reader<'a, '_> {
    fn message(&mut self, context: &mut Context) -> Result<JsValue, Stop> {
        const OTHER: Stop = Stop::DataClone("the data has another format");
        if self.array::<4>()? != MAGIC {
            return Err(OTHER);
        }
        self.version = u32::from_le_bytes(self.array()?);
        if !(1..=VERSION).contains(&self.version) {
            return Err(OTHER);
        }
        if self.bytes.first() == Some(&tag::TRANSFER) {
            self.transferred(context)?;
        }
        let value = self.value(context)?;
        if !self.bytes.is_empty() {
            return Err(CORRUPT);
        }
        Ok(value)
    }

    /// The transferred objects, which are made before the value and take the first numbers.
    fn transferred(&mut self, context: &mut Context) -> Result<(), Stop> {
        self.byte()?;
        for _ in 0..self.u32()? {
            match self.byte()? {
                tag::ARRAY_BUFFER => {
                    self.object(tag::ARRAY_BUFFER, context)?;
                },
                tag::HOST => {
                    let written = self.host_numbers()?;
                    let object = in_native_function(context, |cx| self.host.receive(cx, written))??;
                    self.host_made(object)?;
                },
                _ => return Err(CORRUPT),
            }
        }
        Ok(())
    }

    fn host_numbers(&mut self) -> Result<HostObject, Stop> {
        Ok(HostObject {
            interface: self.u32()?,
            name_space: self.u32()?,
            index: self.u32()?,
        })
    }

    /// Numbers an object that the embedder has just made.
    fn host_made(&mut self, object: *mut JSObject) -> Result<JsObject, Stop> {
        let object = std::ptr::NonNull::new(object).ok_or(CORRUPT)?;
        // SAFETY: the contract of `Host`: it is live, and nothing has collected since its last root was dropped.
        let object = unsafe { object_from_raw(object) };
        Ok(self.number(object))
    }

    fn take(&mut self, length: u64) -> Result<&'a [u8], Stop> {
        let length = usize::try_from(length).map_err(|_| CORRUPT)?;
        let (taken, left) = self.bytes.split_at_checked(length).ok_or(CORRUPT)?;
        self.bytes = left;
        Ok(taken)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Stop> {
        self.take(N as u64)?.try_into().map_err(|_| CORRUPT)
    }

    fn byte(&mut self) -> Result<u8, Stop> {
        Ok(self.array::<1>()?[0])
    }

    fn flag(&mut self) -> Result<bool, Stop> {
        match self.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(CORRUPT),
        }
    }

    fn u32(&mut self) -> Result<u32, Stop> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn u64(&mut self) -> Result<u64, Stop> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    fn f64(&mut self) -> Result<f64, Stop> {
        Ok(f64::from_bits(self.u64()?))
    }

    fn string(&mut self) -> Result<JsString, Stop> {
        let length = u64::from(self.u32()?);
        let wide = self.flag()?;
        let bytes = self.take(length * if wide { 2 } else { 1 })?;
        let units: Vec<u16> = if wide {
            let (pairs, _) = bytes.as_chunks::<2>();
            pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect()
        } else {
            bytes.iter().map(|byte| u16::from(*byte)).collect()
        };
        Ok(JsString::from(units.as_slice()))
    }

    fn bigint(&mut self) -> Result<JsBigInt, Stop> {
        let digits = self.string()?.to_std_string().map_err(|_| CORRUPT)?;
        JsBigInt::from_string_radix(&digits, 16).ok_or(CORRUPT)
    }

    fn value(&mut self, context: &mut Context) -> Result<JsValue, Stop> {
        Ok(match self.byte()? {
            tag::UNDEFINED => JsValue::undefined(),
            tag::NULL => JsValue::null(),
            tag::FALSE => JsValue::from(false),
            tag::TRUE => JsValue::from(true),
            tag::NUMBER => JsValue::from(self.f64()?),
            tag::BIGINT => JsValue::from(self.bigint()?),
            tag::STRING => JsValue::from(self.string()?),
            tag::REFERENCE => {
                let number = self.u32()? as usize;
                self.objects
                    .get(number)
                    .cloned()
                    .flatten()
                    .ok_or(CORRUPT)?
                    .into()
            },
            other => stack::guard(|| self.object(other, context))
                .ok_or_else(too_deep)??
                .into(),
        })
    }

    /// Gives the next number to `object`.
    fn number(&mut self, object: impl Into<JsObject>) -> JsObject {
        let object = object.into();
        self.objects.push(Some(object.clone()));
        object
    }

    fn object(&mut self, kind: u8, context: &mut Context) -> Result<JsObject, Stop> {
        let object = match kind {
            tag::BOOLEAN_OBJECT => {
                let value = self.flag()?;
                let object = JsValue::from(value).to_object(context)?;
                self.number(object)
            },
            tag::NUMBER_OBJECT => {
                let value = self.f64()?;
                let object = JsValue::from(value).to_object(context)?;
                self.number(object)
            },
            tag::STRING_OBJECT => {
                let value = self.string()?;
                let object = JsValue::from(value).to_object(context)?;
                self.number(object)
            },
            tag::BIGINT_OBJECT => {
                let value = self.bigint()?;
                let object = JsValue::from(value).to_object(context)?;
                self.number(object)
            },
            tag::DATE => {
                let time = self.f64()?;
                let date = JsDate::new(context);
                date.set_time(time, context)?;
                self.number(date)
            },
            tag::REGEXP => {
                let source = self.string()?;
                let flags = self.string()?;
                let regexp = JsRegExp::new(source, flags, context).map_err(|_| CORRUPT)?;
                self.number(regexp)
            },
            tag::ARRAY_BUFFER => {
                let max = if self.flag()? {
                    Some(self.u64()?)
                } else {
                    None
                };
                let length = self.u64()?;
                // Taken from the input first, so that no more is allocated than is there.
                let data = self.take(length)?;
                let buffer = array_buffer(data, max, context)?;
                self.number(buffer)
            },
            tag::TYPED_ARRAY => {
                let kind = *KINDS.get(usize::from(self.byte()?)).ok_or(CORRUPT)?;
                let constructors = context.intrinsics().constructors();
                let constructor = match kind {
                    TypedArrayKind::Int8 => constructors.typed_int8_array(),
                    TypedArrayKind::Uint8 => constructors.typed_uint8_array(),
                    TypedArrayKind::Uint8Clamped => constructors.typed_uint8clamped_array(),
                    TypedArrayKind::Int16 => constructors.typed_int16_array(),
                    TypedArrayKind::Uint16 => constructors.typed_uint16_array(),
                    TypedArrayKind::Int32 => constructors.typed_int32_array(),
                    TypedArrayKind::Uint32 => constructors.typed_uint32_array(),
                    TypedArrayKind::BigInt64 => constructors.typed_bigint64_array(),
                    TypedArrayKind::BigUint64 => constructors.typed_biguint64_array(),
                    TypedArrayKind::Float16 => constructors.typed_float16_array(),
                    TypedArrayKind::Float32 => constructors.typed_float32_array(),
                    TypedArrayKind::Float64 => constructors.typed_float64_array(),
                }
                .constructor();
                self.view(constructor, context)?
            },
            tag::DATA_VIEW => {
                let constructor = context
                    .intrinsics()
                    .constructors()
                    .data_view()
                    .constructor();
                self.view(constructor, context)?
            },
            tag::MAP => {
                let map = JsMap::new(context);
                self.number(map.clone());
                for _ in 0..self.u32()? {
                    step(&mut self.steps, context)?;
                    let key = self.value(context)?;
                    let value = self.value(context)?;
                    map.set(key, value, context)?;
                }
                map.into()
            },
            tag::SET => {
                let set = JsSet::new(context);
                self.number(set.clone());
                for _ in 0..self.u32()? {
                    step(&mut self.steps, context)?;
                    let value = self.value(context)?;
                    set.add(value, context)?;
                }
                set.into()
            },
            tag::ARRAY => {
                let length = self.u32()?;
                let array: JsObject = self.number(JsArray::new(context)?);
                // It takes no memory: the elements that follow do.
                array.set(js_string!("length"), length, true, context)?;
                self.properties(&array, context)?;
                array
            },
            tag::OBJECT => {
                let object = ObjectInitializer::new(context).build();
                let object = self.number(object);
                self.properties(&object, context)?;
                object
            },
            tag::ERROR => self.error(context)?,
            tag::HOST => {
                let written = self.host_numbers()?;
                let object = in_native_function(context, |cx| self.host.read(cx, written))??;
                self.host_made(object)?
            },
            tag::HOST_ERROR if self.version >= 2 => {
                let written = self.host_numbers()?;
                let stack = if self.flag()? {
                    Some(self.string()?)
                } else {
                    None
                };
                let object = in_native_function(context, |cx| self.host.read(cx, written))??;
                let object = self.host_made(object)?;
                if !self.host.set_error_stack(&object, stack) {
                    return Err(CORRUPT);
                }
                object
            },
            _ => return Err(CORRUPT),
        };
        Ok(object)
    }

    /// A typed array or a `DataView`: its buffer, its offset and its length, if it has one of its own.
    fn view(&mut self, constructor: JsObject, context: &mut Context) -> Result<JsObject, Stop> {
        let number = self.objects.len();
        self.objects.push(None);
        let buffer = self.value(context)?;
        if !buffer
            .as_object()
            .is_some_and(|buffer| buffer.is::<ArrayBuffer>())
        {
            return Err(CORRUPT);
        }
        let mut arguments = vec![buffer, JsValue::from(self.u64()? as f64)];
        if self.flag()? {
            arguments.push(JsValue::from(self.u64()? as f64));
        }
        // It checks the offset and the length against the buffer.
        let view = constructor
            .construct(&arguments, None, context)
            .map_err(|_| CORRUPT)?;
        self.objects[number] = Some(view.clone());
        Ok(view)
    }

    fn properties(&mut self, object: &JsObject, context: &mut Context) -> Result<(), Stop> {
        while self.flag()? {
            step(&mut self.steps, context)?;
            let name = self.string()?;
            // An array has its own, which a property of the data cannot be.
            if object.is_array() && name == js_string!("length") {
                return Err(CORRUPT);
            }
            let value = self.value(context)?;
            object.create_data_property_or_throw(name, value, context)?;
        }
        Ok(())
    }

    fn error(&mut self, context: &mut Context) -> Result<JsObject, Stop> {
        let name = usize::from(self.byte()?);
        let constructors = context.intrinsics().constructors();
        let constructor = match ERROR_NAMES.get(name) {
            Some(&"Error") => constructors.error(),
            Some(&"EvalError") => constructors.eval_error(),
            Some(&"RangeError") => constructors.range_error(),
            Some(&"ReferenceError") => constructors.reference_error(),
            Some(&"SyntaxError") => constructors.syntax_error(),
            Some(&"TypeError") => constructors.type_error(),
            Some(&"URIError") => constructors.uri_error(),
            _ => return Err(CORRUPT),
        }
        .constructor();
        let flags = self.byte()?;
        let known = if self.version >= 2 {
            HAS_MESSAGE | HAS_CAUSE | HAS_STACK
        } else {
            HAS_MESSAGE | HAS_CAUSE
        };
        if flags & !known != 0 {
            return Err(CORRUPT);
        }
        let error = constructor.construct(&[], None, context)?;
        let error = self.number(error);
        if flags & HAS_MESSAGE != 0 {
            let message = self.string()?;
            define_hidden(&error, js_string!("message"), message.into(), context)?;
        }
        // Data of version 1 says nothing about the stack: the copy keeps the one it was just made with.
        if self.version >= 2 {
            let stack = if flags & HAS_STACK != 0 {
                Some(self.string()?)
            } else {
                None
            };
            error
                .downcast_mut::<Error>()
                .ok_or(CORRUPT)?
                .set_copied_stack(stack);
        }
        if flags & HAS_CAUSE != 0 {
            let cause = self.value(context)?;
            define_hidden(&error, js_string!("cause"), cause, context)?;
        }
        Ok(error)
    }
}

/// A buffer with a copy of `data`, resizable up to `max` if that is given. The engine's constructor makes it, as it
/// does for `new ArrayBuffer(length, { maxByteLength })`: it refuses a size above its limit
/// (`max_buffer_size` of the host hooks), reserves the memory and counts it for the collector. A `max` that it
/// refuses, one below the length included, is wrong data.
fn array_buffer(data: &[u8], max: Option<u64>, context: &mut Context) -> Result<JsObject, Stop> {
    let mut arguments = vec![JsValue::from(data.len() as f64)];
    if let Some(max) = max {
        let options = ObjectInitializer::new(context)
            .property(
                js_string!("maxByteLength"),
                JsValue::from(max as f64),
                Attribute::all(),
            )
            .build();
        arguments.push(options.into());
    }
    let buffer = context
        .intrinsics()
        .constructors()
        .array_buffer()
        .constructor()
        .construct(&arguments, None, context)
        .map_err(|_| CORRUPT)?;
    if let Some(mut target) = JsArrayBuffer::from_object(buffer.clone())?.data_mut() {
        target.copy_from_slice(data);
    }
    Ok(buffer)
}

/// An own property that is not enumerable, as `message` of an error is.
fn define_hidden(
    object: &JsObject,
    key: JsString,
    value: JsValue,
    context: &mut Context,
) -> JsResult<bool> {
    let descriptor = PropertyDescriptor::builder()
        .value(value)
        .writable(true)
        .enumerable(false)
        .configurable(true);
    object.define_property_or_throw(key, descriptor, context)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use boa_engine::error::{EngineError, RuntimeLimitError};
    use boa_engine::{Context, NativeFunction, Source, js_string};

    use super::*;
    use crate::boa::dom::{
        collecting_at_every_allocation, gc_stress_feature, testing,
        without_collecting_at_every_allocation,
    };

    /// Runs `test` on a thread that is in the mode that collects at every allocation when the feature
    /// `gc-stress` is on (`docs/design/boa-swap/gc-stress.md`).
    fn in_the_mode(test: impl FnOnce() + Send + 'static) {
        testing::on_a_thread_of_its_own(move || {
            assert_eq!(collecting_at_every_allocation(), gc_stress_feature());
            test();
        });
    }

    /// A context whose own set-up, of thousands of objects, is not in the mode.
    fn new_context() -> Context {
        without_collecting_at_every_allocation(Context::default)
    }

    fn eval(context: &mut Context, source: &str) -> JsValue {
        context
            .eval(Source::from_bytes(source))
            .unwrap_or_else(|error| panic!("{source}: {error}"))
    }

    /// Copies the value of `make` and then runs `check`, which sees the copy as `c` and has to give `true`.
    #[track_caller]
    fn copies(make: &str, check: &str) {
        let context = &mut new_context();
        let value = eval(context, make);
        let Ok(bytes) = serialize(&value, context, &mut NoHost) else {
            panic!("{make} is not written");
        };
        let Ok(copy) = deserialize(&bytes, context, &mut NoHost) else {
            panic!("{make} is not read");
        };
        context
            .register_global_property(js_string!("c"), copy, Attribute::all())
            .unwrap();
        assert!(
            eval(context, check).to_boolean(),
            "{make}: {check} is false"
        );
    }

    #[track_caller]
    fn refused(make: &str) {
        let context = &mut new_context();
        let value = eval(context, make);
        assert!(
            matches!(
                serialize(&value, context, &mut NoHost),
                Err(Stop::DataClone(_))
            ),
            "{make} is not refused"
        );
    }

    #[test]
    fn primitives() {
        in_the_mode(|| {
            copies("undefined", "c === undefined");
            copies("null", "c === null");
            copies("true", "c === true");
            copies("false", "c === false");
            copies("-0", "Object.is(c, -0)");
            copies("NaN", "Object.is(c, NaN)");
            copies("7", "c === 7");
            copies(
                "-(2n ** 100n) - 1n",
                "c === -1267650600228229401496703205377n",
            );
            copies("0n", "c === 0n");
            copies("'a\\0\\xff'", "c === 'a\\0\\xff'");
            copies("'\\u{1F600}\\uD800'", "c === '\\u{1F600}\\uD800'");
        });
    }

    #[test]
    fn built_in_objects() {
        in_the_mode(|| {
            copies(
                "[new Boolean(false), new Number(-0), new String('ab'), Object(5n)]",
                "c.every(x => typeof x === 'object') && c[0].valueOf() === false && Object.is(c[1].valueOf(), -0) \
             && c[2] instanceof String && c[2].valueOf() === 'ab' && c[3].valueOf() === 5n",
            );
            copies(
                "new Date(12345)",
                "c instanceof Date && c.getTime() === 12345",
            );
            copies("new Date(NaN)", "Number.isNaN(c.getTime())");
            copies(
                "var r = /a\\//gv; Object.defineProperty(r, 'flags', { value: 'i' }); r.lastIndex = 3; r",
                "c instanceof RegExp && c.source === /a\\//.source && c.global && c.unicodeSets && !c.ignoreCase \
             && c.lastIndex === 0",
            );
            copies(
                "new Map([[{ a: 1 }, new Set([2, 'x'])]])",
                "c instanceof Map && c.size === 1 && [...c][0][0].a === 1 && [...c][0][1].has('x')",
            );
            copies(
                "var a = [1, , 3]; a.extra = 'e'; a",
                "Array.isArray(c) && c.length === 3 && !(1 in c) && c[2] === 3 && c.extra === 'e'",
            );
            copies(
                "var o = Object.create({ inherited: 1 }, { hidden: { value: 2 } }); o['__proto__x'] = 3; \
             o[Symbol()] = 4; o[7] = 8; Object.defineProperty(o, '__proto__', { value: 5, enumerable: true }); o",
                "Object.getPrototypeOf(c) === Object.prototype && !('inherited' in c) && !('hidden' in c) \
             && c['__proto__x'] === 3 && Object.getOwnPropertySymbols(c).length === 0 && c[7] === 8 \
             && Object.getOwnPropertyDescriptor(c, '__proto__').value === 5",
            );
            copies(
                "class A { #x = 1; constructor() { this.y = 2 } }; new A()",
                "c.y === 2 && Object.getPrototypeOf(c) === Object.prototype",
            );
        });
    }

    #[test]
    fn errors() {
        in_the_mode(|| {
            copies(
                "new TypeError('no', { cause: [1] })",
                "c instanceof TypeError && c.message === 'no' && c.cause[0] === 1 \
             && !Object.keys(c).length",
            );
            copies(
                "var e = new RangeError(); e.name = 'Mine'; e",
                "Object.getPrototypeOf(c) === Error.prototype && !Object.hasOwn(c, 'message')",
            );
            copies("var e = new Error('x'); e.cause = e; e", "c.cause === c");
            copies(
                "var e = new Error(); Object.defineProperty(e, 'message', { get() { throw 1 } }); e",
                "!Object.hasOwn(c, 'message')",
            );
        });
    }

    #[test]
    fn buffers_and_views() {
        in_the_mode(|| {
            copies(
                "new Uint8Array([1, 2, 3]).buffer",
                "c instanceof ArrayBuffer && !c.resizable && String(new Uint8Array(c)) === '1,2,3'",
            );
            copies(
                "var b = new ArrayBuffer(4, { maxByteLength: 64 }); new Uint8Array(b).set([1, 2, 3, 4]); b",
                "c.resizable && c.maxByteLength === 64 && c.byteLength === 4 \
             && (c.resize(64), c.byteLength === 64) && String(new Uint8Array(c, 0, 5)) === '1,2,3,4,0'",
            );
            copies(
                "var b = new ArrayBuffer(8, { maxByteLength: 16 }); \
             [new Int16Array(b, 2, 2), new Uint8Array(b, 1), new DataView(b, 1, 2), new DataView(b, 4), b]",
                "var [i, u, d, e, b] = c; [i, u, d, e].every(v => v.buffer === b) && b.maxByteLength === 16 \
             && i instanceof Int16Array && i.byteOffset === 2 && i.length === 2 && d.byteOffset === 1 \
             && d.byteLength === 2 && (b.resize(12), u.length === 11 && e.byteLength === 8 && i.length === 2)",
            );
            copies(
                "[new BigUint64Array([5n]), new Float16Array([1.5])]",
                "c[0][0] === 5n && c[1] instanceof Float16Array && c[1][0] === 1.5",
            );
            let context = &mut new_context();
            let value = eval(context, "new ArrayBuffer(1)");
            let object = value.as_object().expect("a buffer");
            JsArrayBuffer::from_object(object)
                .and_then(|buffer| buffer.detach(&JsValue::undefined()))
                .expect("the buffer is detached");
            assert!(matches!(
                serialize(&value, context, &mut NoHost),
                Err(Stop::DataClone(_))
            ));
            refused(
                "var b = new ArrayBuffer(4, { maxByteLength: 4 }); var v = new Uint8Array(b, 2, 2); \
             b.resize(1); v",
            );
            refused(
                "var b = new ArrayBuffer(4, { maxByteLength: 4 }); var v = new DataView(b, 2); b.resize(1); v",
            );
            refused("new SharedArrayBuffer(1)");
        });
    }

    #[test]
    fn what_cannot_be_cloned() {
        in_the_mode(|| {
            for make in [
                "Symbol()",
                "Object(Symbol())",
                "(function () {})",
                "Math.max",
                "new Proxy({}, {})",
                "new Proxy([], {})",
                "new WeakMap()",
                "new WeakSet()",
                "Promise.resolve()",
                "new WeakRef({})",
                "(function* () {})()",
                "[1][Symbol.iterator]()",
                "(function () { return arguments })(1)",
                "(function () { 'use strict'; return arguments })(1)",
                "new Intl.NumberFormat()",
                "({ deep: [new Map([[1, () => 1]])] })",
            ] {
                refused(make);
            }
        });
    }

    #[test]
    fn one_object_stays_one_object() {
        in_the_mode(|| {
            copies(
                "var o = {}; var a = [o, o, new Map(), new Set()]; a[2].set(a, a[2]); a[3].add(a[3]); o.a = a; a",
                "c[0] === c[1] && c[0].a === c && c[2].get(c) === c[2] && c[3].has(c[3])",
            );
        });
    }

    #[test]
    fn what_a_getter_changes_is_not_copied_twice_or_taken_back() {
        in_the_mode(|| {
            copies(
                "var first = { v: 1 }; var o = { first, get second() { first.v = 2; delete o.third; o.fourth = 4; \
             return 2 }, third: 3 }; o",
                "c.first.v === 1 && c.second === 2 && !('third' in c) && !('fourth' in c)",
            );
            copies(
                "var m = new Map([[1, { get x() { m.set(2, 2); m.delete(3); return 0 } }], [3, 3]]); m",
                "c.size === 2 && c.get(3) === 3",
            );
            copies(
                "var s = new Set([{ get x() { s.add(2); s.delete(3); return 0 } }, 3]); s",
                "c.size === 2 && c.has(3) && !c.has(2)",
            );
            // The length of an array is the one of the start too.
            copies(
                "var a = [0, 1]; Object.defineProperty(a, 0, { enumerable: true, get() { a.push(2); return 0 } }); a",
                "c.length === 2 && !(2 in c)",
            );
            // Objects that getters make and drop do not share a number.
            copies(
                "var o = {}; for (let i = 0; i < 200; i++) Object.defineProperty(o, 'k' + i, \
             { enumerable: true, get() { return { i } } }); o",
                "Object.keys(c).every((k, i) => c[k].i === i)",
            );
        });
    }

    #[test]
    fn a_getter_that_throws_is_the_exception() {
        in_the_mode(|| {
            let context = &mut new_context();
            let value = eval(context, "({ get a() { throw new SyntaxError('mine') } })");
            let Err(Stop::Js(error)) = serialize(&value, context, &mut NoHost) else {
                panic!("the exception is lost");
            };
            assert!(error.to_string().contains("mine"));
        });
    }

    #[test]
    fn deep_nesting_is_an_exception_in_both_directions() {
        // On a small stack, as a worker may have one.
        std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(|| {
                copies(
                    "var a = []; for (let i = 0; i < 5000; i++) a = [a]; a",
                    "var n = 0; while (c.length) { c = c[0]; n++ } n === 5000",
                );
                let context = &mut new_context();
                let value = eval(
                    context,
                    "var a = {}; for (let i = 0; i < 1000000; i++) a = { a }; a",
                );
                assert!(matches!(
                    serialize(&value, context, &mut NoHost),
                    Err(Stop::Js(_))
                ));

                let mut bytes = MAGIC.to_vec();
                bytes.extend(VERSION.to_le_bytes());
                // Sets of one set, a million deep.
                for _ in 0..1_000_000 {
                    bytes.extend([tag::SET, 1, 0, 0, 0]);
                }
                assert!(matches!(
                    deserialize(&bytes, context, &mut NoHost),
                    Err(Stop::Js(_))
                ));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// A message with the header and `value`.
    fn message(value: &[u8]) -> Vec<u8> {
        let mut bytes = MAGIC.to_vec();
        bytes.extend(VERSION.to_le_bytes());
        bytes.extend_from_slice(value);
        bytes
    }

    /// An empty resizable buffer with this `maxByteLength`.
    fn resizable(max: u64) -> Vec<u8> {
        [&[tag::ARRAY_BUFFER, 1][..], &max.to_le_bytes(), &[0; 8]].concat()
    }

    /// Takes every object with an `id` for its own, and reads one back as `{ read: id }`.
    #[derive(Default)]
    struct Ids {
        read: u32,
    }

    /// An object with a property `trace` is an error; the copy gets it as `trace`. Id 99 reads back as no error.
    fn trace_of(object: &JsObject) -> Option<Option<JsString>> {
        let key = PropertyKey::from(js_string!("trace"));
        let descriptor = object.borrow().properties().get(&key)?;
        Some(descriptor.value().and_then(JsValue::as_string))
    }

    // SAFETY: `read` and `receive` hold the object's only root until they return.
    unsafe impl Host for Ids {
        fn write(
            &mut self,
            cx: &mut JSContext,
            object: *mut JSObject,
        ) -> Option<Result<HostObject, CloneError>> {
            // SAFETY: the writer keeps the object alive.
            let object = unsafe { object_from_raw(std::ptr::NonNull::new(object).unwrap()) };
            let id = object.get(js_string!("id"), &mut cx.state().ctx).unwrap();
            Some(Ok(HostObject {
                interface: 9,
                name_space: 1,
                index: id.as_number()? as u32,
            }))
        }

        fn read(
            &mut self,
            cx: &mut JSContext,
            object: HostObject,
        ) -> Result<*mut JSObject, CloneError> {
            assert_eq!((object.interface, object.name_space), (9, 1));
            self.read += 1;
            let object = ObjectInitializer::new(&mut cx.state().ctx)
                .property(js_string!("read"), object.index, Attribute::all())
                .build();
            // What may collect is fine for as long as the object is rooted: under `gc-stress` this collects.
            ObjectInitializer::new(&mut cx.state().ctx).build();
            Ok(object_to_raw(&object))
        }

        fn error_stack(&mut self, object: &JsObject) -> Option<Option<JsString>> {
            trace_of(object)
        }

        fn set_error_stack(&mut self, object: &JsObject, stack: Option<JsString>) -> bool {
            let key = PropertyKey::from(js_string!("read"));
            let read = object.borrow().properties().get(&key);
            if read.and_then(|read| read.value().and_then(JsValue::as_number)) == Some(99.0) {
                return false;
            }
            object.insert_property(
                js_string!("trace"),
                PropertyDescriptor::builder()
                    .value(stack.map_or_else(JsValue::undefined, JsValue::from))
                    .writable(true)
                    .enumerable(true)
                    .configurable(true),
            );
            true
        }

        fn transferable(&mut self, cx: &mut JSContext, object: *mut JSObject) -> bool {
            // `{}` has no `id`, and is not one.
            // SAFETY: the writer keeps the object alive.
            let object = unsafe { object_from_raw(std::ptr::NonNull::new(object).unwrap()) };
            object
                .has_own_property(js_string!("id"), &mut cx.state().ctx)
                .unwrap()
        }

        fn transfer(
            &mut self,
            cx: &mut JSContext,
            object: *mut JSObject,
        ) -> Result<HostObject, CloneError> {
            self.write(cx, object).expect("every object is one")
        }

        fn receive(
            &mut self,
            cx: &mut JSContext,
            object: HostObject,
        ) -> Result<*mut JSObject, CloneError> {
            let object = ObjectInitializer::new(&mut cx.state().ctx)
                .property(js_string!("received"), object.index, Attribute::all())
                .build();
            Ok(object_to_raw(&object))
        }
    }

    #[test]
    fn an_object_of_the_embedder_goes_through_its_host() {
        in_the_mode(|| {
            let context = &mut new_context();
            let value = eval(context, "const h = { id: 7 }; ({ a: h, b: h, c: {} })");
            let mut host = Ids::default();
            let bytes =
                serialize(&value, context, &mut host).unwrap_or_else(|_| panic!("not written"));
            let copy =
                deserialize(&bytes, context, &mut host).unwrap_or_else(|_| panic!("not read"));
            context
                .register_global_property(js_string!("copy"), copy, Attribute::all())
                .unwrap();
            assert!(
                eval(
                    context,
                    "copy.a === copy.b && copy.a.read === 7 && !('read' in copy.c)"
                )
                .to_boolean()
            );
            assert_eq!(host.read, 1);
            // Bytes that name an object of an embedder, for one that has none.
            assert!(matches!(
                deserialize(&bytes, context, &mut NoHost),
                Err(Stop::DataClone(_))
            ));
        });
    }

    /// The string that `value`, an error, has as its `[[Stack]]`.
    fn stack_of(value: &JsValue) -> JsString {
        value
            .as_object()
            .and_then(|object| object.downcast_ref::<Error>()?.stack_string())
            .expect("an error with a stack")
    }

    /// A string of the format, of ASCII.
    fn ascii(text: &JsString) -> Vec<u8> {
        let text = text.to_std_string().expect("ASCII");
        assert!(text.is_ascii(), "{text}");
        let length = u32::try_from(text.len()).unwrap().to_le_bytes();
        [&length[..], &[0], text.as_bytes()].concat()
    }

    #[test]
    fn the_copy_of_an_error_has_the_stack_of_the_original() {
        in_the_mode(|| {
            let context = &mut new_context();
            for name in ERROR_NAMES {
                let value = eval(
                    context,
                    &format!("function f() {{ return new {name}() }} f()"),
                );
                let stack = stack_of(&value);
                let Ok(bytes) = serialize(&value, context, &mut NoHost) else {
                    panic!("{name} is not written");
                };
                let Ok(copy) = deserialize(&bytes, context, &mut NoHost) else {
                    panic!("{name} is not read");
                };
                assert_eq!(stack_of(&copy), stack, "{name}");
                // A second copy is of the same bytes.
                assert_eq!(
                    serialize(&copy, context, &mut NoHost).ok(),
                    Some(bytes),
                    "{name}"
                );
            }
            // No getter of a property `stack` runs, and the property is not what is copied.
            copies(
                "var e = new Error(); Object.defineProperty(e, 'stack', { get() { throw 1 } }); e",
                "!Object.hasOwn(c, 'stack') && typeof c.stack === 'string'",
            );
            // An error without a stack.
            let value = eval(context, "new Error()");
            value
                .as_object()
                .unwrap()
                .downcast_mut::<Error>()
                .unwrap()
                .set_copied_stack(None);
            let bytes = serialize(&value, context, &mut NoHost).ok().unwrap();
            assert_eq!(bytes, message(&[tag::ERROR, 0, 0]));
            let copy = deserialize(&bytes, context, &mut NoHost).ok().unwrap();
            let copy = copy.as_object().unwrap();
            assert!(
                copy.downcast_ref::<Error>()
                    .unwrap()
                    .stack_string()
                    .is_none()
            );
        });
    }

    #[test]
    fn an_error_of_the_embedder_keeps_its_stack() {
        in_the_mode(|| {
            let context = &mut new_context();
            for (make, check) in [
                (
                    "({ id: 7, trace: 'at é€' })",
                    "c.read === 7 && c.trace === 'at é€'",
                ),
                (
                    "({ id: 7, trace: undefined })",
                    "'trace' in c && c.trace === undefined",
                ),
                ("({ id: 7 })", "c.read === 7 && !('trace' in c)"),
            ] {
                let value = eval(context, make);
                let mut host = Ids::default();
                let bytes = serialize(&value, context, &mut host).ok().expect(make);
                let copy = deserialize(&bytes, context, &mut host).ok().expect(make);
                context
                    .global_object()
                    .set(js_string!("c"), copy, true, context)
                    .unwrap();
                assert!(eval(context, check).to_boolean(), "{make}: {check}");
            }
            // The host says that what it has read is no error.
            let value = eval(context, "({ id: 99, trace: 'a' })");
            let bytes = serialize(&value, context, &mut Ids::default())
                .ok()
                .unwrap();
            assert!(deserialize(&bytes, context, &mut Ids::default()).is_err());
        });
    }

    /// The objects that `source` makes, which is an array of them.
    fn list(context: &mut Context, source: &str) -> Vec<JsObject> {
        let array = eval(context, source).as_object().expect("an array");
        let length = array
            .get(js_string!("length"), context)
            .and_then(|length| length.to_u32(context))
            .expect("a length");
        (0..length)
            .map(|index| {
                let value = array.get(index, context).expect("an element");
                value.as_object().expect("an object")
            })
            .collect()
    }

    #[test]
    fn a_transferred_buffer_is_moved() {
        in_the_mode(|| {
            let context = &mut new_context();
            let transfer = list(
                context,
                "var a = new Uint8Array([1, 2]); var b = new ArrayBuffer(1, { maxByteLength: 8 }); [a.buffer, b]",
            );
            let value = eval(context, "({ view: a, same: a.buffer })");
            let bytes = serialize_with_transfer(&value, &transfer, context, &mut NoHost)
                .unwrap_or_else(|_| panic!("not written"));
            assert!(
                eval(
                    context,
                    "a.buffer.byteLength === 0 && a.length === 0 && b.byteLength === 0"
                )
                .to_boolean()
            );
            let copy =
                deserialize(&bytes, context, &mut NoHost).unwrap_or_else(|_| panic!("not read"));
            context
                .register_global_property(js_string!("c"), copy, Attribute::all())
                .unwrap();
            assert!(
                eval(
                    context,
                    "c.view.buffer === c.same && String(c.view) === '1,2' && Object.keys(c).length === 2"
                )
                .to_boolean()
            );
        });
    }

    #[test]
    fn what_cannot_be_transferred_detaches_nothing() {
        in_the_mode(|| {
            for source in [
                "var a = new ArrayBuffer(1); [a, {}]",
                "var a = new ArrayBuffer(1); [a, a]",
                "var a = new ArrayBuffer(1); [a, new Uint8Array(1)]",
                "var a = new ArrayBuffer(1); [a, new SharedArrayBuffer(1)]",
            ] {
                let context = &mut new_context();
                let transfer = list(context, source);
                assert!(
                    matches!(
                        serialize_with_transfer(&JsValue::null(), &transfer, context, &mut NoHost),
                        Err(Stop::DataClone(_))
                    ),
                    "{source}"
                );
                assert!(eval(context, "a.byteLength === 1").to_boolean(), "{source}");
            }
            // A value that cannot be cloned stops it before anything is detached.
            let context = &mut new_context();
            let transfer = list(context, "var a = new ArrayBuffer(1); [a]");
            let value = eval(context, "[a, () => 1]");
            assert!(serialize_with_transfer(&value, &transfer, context, &mut NoHost).is_err());
            assert!(eval(context, "a.byteLength === 1").to_boolean());
            // A getter detaches the buffer while the value is written.
            let context = &mut new_context();
            let transfer = list(context, "var a = new ArrayBuffer(1); [a]");
            context
                .register_global_callable(
                    js_string!("detach"),
                    0,
                    NativeFunction::from_fn_ptr(|_, arguments, _| {
                        let buffer = arguments[0].as_object().expect("a buffer");
                        JsArrayBuffer::from_object(buffer)?.detach(&JsValue::undefined())?;
                        Ok(JsValue::undefined())
                    }),
                )
                .expect("a global function");
            let value = eval(context, "({ get x() { detach(a); return 1 } })");
            assert!(matches!(
                serialize_with_transfer(&value, &transfer, context, &mut NoHost),
                Err(Stop::DataClone(_))
            ));
        });
    }

    #[test]
    fn a_transferred_object_of_the_embedder_goes_through_its_host() {
        in_the_mode(|| {
            let context = &mut new_context();
            let transfer = list(context, "var h = { id: 3 }; [h]");
            let value = eval(context, "({ a: h, b: h })");
            let mut host = Ids::default();
            let bytes = serialize_with_transfer(&value, &transfer, context, &mut host)
                .unwrap_or_else(|_| panic!("not written"));
            let copy =
                deserialize(&bytes, context, &mut host).unwrap_or_else(|_| panic!("not read"));
            context
                .register_global_property(js_string!("c"), copy, Attribute::all())
                .unwrap();
            assert!(eval(context, "c.a === c.b && c.a.received === 3").to_boolean());
            assert_eq!(host.read, 0);
            assert!(matches!(
                deserialize(&bytes, context, &mut NoHost),
                Err(Stop::DataClone(_))
            ));
        });
    }

    fn interrupted<T>(result: Result<T, Stop>) -> bool {
        matches!(result, Err(Stop::Js(error)) if matches!(
            error.as_engine(),
            Some(EngineError::RuntimeLimit(RuntimeLimitError::Interrupted))
        ))
    }

    /// Values with more than 1024 properties and entries, each of one kind of loop only, and one whose many small
    /// arrays reach that only together.
    #[test]
    fn a_stop_ends_a_large_copy_in_both_directions() {
        in_the_mode(|| {
            for make in [
                "Array.from({ length: 1100 }, (_, i) => i)",
                "Object.fromEntries(Array.from({ length: 1100 }, (_, i) => ['k' + i, i]))",
                "new Map(Array.from({ length: 1100 }, (_, i) => [i, i]))",
                "new Set(Array.from({ length: 1100 }, (_, i) => i))",
                "Array.from({ length: 100 }, () => Array.from({ length: 20 }, () => 0))",
            ] {
                let context = &mut new_context();
                let value = eval(context, make);
                let bytes = serialize(&value, context, &mut NoHost)
                    .unwrap_or_else(|_| panic!("{make} is not written"));
                context.interrupt_flag().store(true, Ordering::SeqCst);
                assert!(
                    interrupted(serialize(&value, context, &mut NoHost)),
                    "{make}: written to the end"
                );
                assert!(
                    interrupted(deserialize(&bytes, context, &mut NoHost)),
                    "{make}: read to the end"
                );
                // The context goes on, and the copy is what it was.
                context.interrupt_flag().store(false, Ordering::SeqCst);
                let copy = deserialize(&bytes, context, &mut NoHost)
                    .unwrap_or_else(|_| panic!("{make} is not read"));
                assert!(
                    serialize(&copy, context, &mut NoHost).is_ok_and(|again| again == bytes),
                    "{make}: another copy"
                );
            }
        });
    }

    /// Asks for the stop when it is given its object, which is in the middle of a copy.
    struct Stops(Arc<AtomicBool>);

    // SAFETY: `read` holds the object's only root until it returns.
    unsafe impl Host for Stops {
        fn write(
            &mut self,
            _cx: &mut JSContext,
            _object: *mut JSObject,
        ) -> Option<Result<HostObject, CloneError>> {
            self.0.store(true, Ordering::SeqCst);
            Some(Ok(HostObject {
                interface: 1,
                name_space: 1,
                index: 1,
            }))
        }

        fn read(
            &mut self,
            cx: &mut JSContext,
            _object: HostObject,
        ) -> Result<*mut JSObject, CloneError> {
            self.0.store(true, Ordering::SeqCst);
            let object = ObjectInitializer::new(&mut cx.state().ctx).build();
            Ok(object_to_raw(&object))
        }
    }

    #[test]
    fn a_stop_that_comes_during_a_copy_ends_it() {
        in_the_mode(|| {
            let context = &mut new_context();
            let mut host = Stops(context.interrupt_flag());
            // The symbol after the 1100 numbers would be refused if the writer came to it.
            let value = eval(
                context,
                "[{}, ...Array.from({ length: 1100 }, () => 0), Symbol()]",
            );
            assert!(interrupted(serialize(&value, context, &mut host)));

            context.interrupt_flag().store(false, Ordering::SeqCst);
            // An array of one object of the host's and then a wrong byte, after 1100 numbers.
            let mut bytes = message(&[tag::ARRAY, 0, 0, 0, 0]);
            let property = |bytes: &mut Vec<u8>, value: &[u8]| {
                bytes.extend([tag::PROPERTY, 1, 0, 0, 0, 0, b'a']);
                bytes.extend_from_slice(value);
            };
            property(&mut bytes, &[&[tag::HOST][..], &[0; 12]].concat());
            for _ in 0..1100 {
                property(&mut bytes, &[tag::NULL]);
            }
            property(&mut bytes, &[200]);
            assert!(interrupted(deserialize(&bytes, context, &mut host)));
        });
    }

    #[test]
    fn a_stopped_copy_detaches_nothing() {
        in_the_mode(|| {
            let context = &mut new_context();
            let transfer = list(context, "var a = new ArrayBuffer(1); [a]");
            let value = eval(context, "[a, ...Array.from({ length: 1100 }, () => 0)]");
            context.interrupt_flag().store(true, Ordering::SeqCst);
            assert!(interrupted(serialize_with_transfer(
                &value,
                &transfer,
                context,
                &mut NoHost
            )));
            context.interrupt_flag().store(false, Ordering::SeqCst);
            assert!(eval(context, "a.byteLength === 1").to_boolean());
        });
    }

    /// What IndexedDB wrote stays readable.
    #[test]
    fn data_of_version_1_is_still_read() {
        in_the_mode(|| {
            let context = &mut new_context();
            // `new TypeError('a')`, which has no stack in the bytes.
            let old = b"SCLN\x01\0\0\0\x15\x05\x01\x01\0\0\0\0a";
            let copy =
                deserialize(old, context, &mut NoHost).unwrap_or_else(|_| panic!("not read"));
            context
                .register_global_property(js_string!("c"), copy, Attribute::all())
                .unwrap();
            let check =
                "c instanceof TypeError && c.message === 'a' && typeof c.stack === 'string'";
            assert!(eval(context, check).to_boolean());
            // Version 1 had neither the flag for a stack nor the errors of the embedder.
            for wrong in [
                &b"SCLN\x01\0\0\0\x15\0\x04"[..],
                b"SCLN\x01\0\0\0\x18\x09\0\0\0\x01\0\0\0\x07\0\0\0\0",
                b"SCLN\x03\0\0\0\x01",
                b"SCLN\0\0\0\0\x01",
            ] {
                assert!(
                    deserialize(wrong, context, &mut Ids::default()).is_err(),
                    "{wrong:?}"
                );
            }
        });
    }

    /// The layout of version 2. A change here needs a new version.
    #[test]
    fn the_bytes_of_version_2() {
        in_the_mode(|| {
            let context = &mut new_context();
            let value = eval(context, "({ a: [true, 'b'] })");
            let bytes =
                serialize(&value, context, &mut NoHost).unwrap_or_else(|_| panic!("not written"));
            let mut expected = b"SCLN\x02\0\0\0".to_vec();
            expected.extend([20, 1, 1, 0, 0, 0, 0, b'a']);
            expected.extend([19, 2, 0, 0, 0]);
            expected.extend([1, 1, 0, 0, 0, 0, b'0', 3]);
            expected.extend([1, 1, 0, 0, 0, 0, b'1', 6, 1, 0, 0, 0, 0, b'b']);
            expected.extend([0, 0]);
            assert_eq!(bytes, expected);
        });
    }

    /// Writes the value of `make`, which has to give `value` after the header, and reads it back: `check` sees the
    /// copy as `c`.
    #[track_caller]
    fn pinned(make: &str, value: &[u8], check: &str) {
        let context = &mut new_context();
        let original = eval(context, make);
        let bytes = serialize(&original, context, &mut Ids::default())
            .unwrap_or_else(|_| panic!("{make} is not written"));
        assert_eq!(bytes, message(value), "{make}");
        let copy = deserialize(&message(value), context, &mut Ids::default())
            .unwrap_or_else(|_| panic!("{make} is not read"));
        context
            .register_global_property(js_string!("c"), copy, Attribute::all())
            .unwrap();
        assert!(
            eval(context, check).to_boolean(),
            "{make}: {check} is false"
        );
    }

    /// Every tag, by its number: a tag, a kind of view or an error name that moves would still be read
    /// back by the same build, and old data would be misread.
    #[test]
    fn every_tag_of_version_1_has_its_number() {
        in_the_mode(|| {
            let one = 1f64.to_le_bytes();
            let number = |tag: u8| [&[tag][..], &one].concat();
            let string = |tag: u8| vec![tag, 1, 0, 0, 0, 0, b'a'];
            let zero = [0; 8];
            pinned("undefined", &[0], "c === undefined");
            pinned("null", &[1], "c === null");
            pinned("false", &[2], "c === false");
            pinned("true", &[3], "c === true");
            pinned("1", &number(4), "c === 1");
            pinned("10n", &[5, 1, 0, 0, 0, 0, b'a'], "c === 10n");
            pinned("'a'", &string(6), "c === 'a'");
            pinned(
                "var s = new Set(); s.add(s)",
                &[18, 1, 0, 0, 0, 7, 0, 0, 0, 0],
                "c.has(c)",
            );
            pinned(
                "new Boolean(true)",
                &[8, 1],
                "c instanceof Boolean && c.valueOf()",
            );
            pinned(
                "new Number(1)",
                &number(9),
                "c instanceof Number && +c === 1",
            );
            pinned(
                "new String('a')",
                &string(10),
                "c instanceof String && `${c}` === 'a'",
            );
            pinned(
                "Object(10n)",
                &[11, 1, 0, 0, 0, 0, b'a'],
                "typeof c === 'object' && c.valueOf() === 10n",
            );
            pinned("new Date(1)", &number(12), "c.getTime() === 1");
            pinned(
                "/a/g",
                &[13, 1, 0, 0, 0, 0, b'a', 1, 0, 0, 0, 0, b'g'],
                "String(c) === '/a/g'",
            );
            // No `maxByteLength`, a length of 8 and the bytes.
            let buffer = [&[14, 0, 8, 0, 0, 0, 0, 0, 0, 0][..], &zero].concat();
            pinned("new ArrayBuffer(8)", &buffer, "c.byteLength === 8");
            // The offset 0 and no length of its own: the view follows its buffer.
            let resizable = [
                &[14, 1, 8, 0, 0, 0, 0, 0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0][..],
                &zero,
            ]
            .concat();
            let kinds = [
                "Int8Array",
                "Uint8Array",
                "Uint8ClampedArray",
                "Int16Array",
                "Uint16Array",
                "Int32Array",
                "Uint32Array",
                "BigInt64Array",
                "BigUint64Array",
                "Float16Array",
                "Float32Array",
                "Float64Array",
            ];
            for (kind, name) in (0u8..).zip(kinds) {
                pinned(
                    &format!("new {name}(new ArrayBuffer(8, {{ maxByteLength: 8 }}))"),
                    &[&[15, kind][..], &resizable, &zero, &[0]].concat(),
                    &format!("c instanceof {name}"),
                );
            }
            pinned(
                "new DataView(new ArrayBuffer(8, { maxByteLength: 8 }))",
                &[&[16][..], &resizable, &zero, &[0]].concat(),
                "c instanceof DataView",
            );
            pinned(
                "new Map([[null, true]])",
                &[17, 1, 0, 0, 0, 1, 3],
                "c instanceof Map && c.get(null) === true",
            );
            pinned(
                "new Set([null])",
                &[18, 1, 0, 0, 0, 1],
                "c instanceof Set && c.has(null)",
            );
            pinned(
                "[]",
                &[19, 0, 0, 0, 0, 0],
                "Array.isArray(c) && c.length === 0",
            );
            pinned("({})", &[20, 0], "Object.keys(c).length === 0");
            let names = [
                "Error",
                "EvalError",
                "RangeError",
                "ReferenceError",
                "SyntaxError",
                "TypeError",
                "URIError",
            ];
            let context = &mut new_context();
            for (number, name) in (0u8..).zip(names) {
                let original = eval(context, &format!("new {name}()"));
                let bytes = [&[21, number, 4][..], &ascii(&stack_of(&original))].concat();
                let written = serialize(&original, context, &mut NoHost).ok().expect(name);
                assert_eq!(written, message(&bytes), "{name}");
                let copy = deserialize(&message(&bytes), context, &mut NoHost)
                    .ok()
                    .expect(name);
                let prototype = eval(context, &format!("{name}.prototype"));
                assert_eq!(
                    copy.as_object().unwrap().prototype(),
                    prototype.as_object(),
                    "{name}"
                );
            }
            // A message, a stack and a cause, in this order.
            let original = eval(context, "new Error('a', { cause: null })");
            let bytes = [
                &[21, 0, 7, 1, 0, 0, 0, 0, b'a'][..],
                &ascii(&stack_of(&original)),
                &[1],
            ]
            .concat();
            let written = serialize(&original, context, &mut NoHost).ok().unwrap();
            assert_eq!(written, message(&bytes));
            // An error of the embedder, with a stack and without.
            pinned(
                "({ id: 7, trace: 'b' })",
                &[
                    24, 9, 0, 0, 0, 1, 0, 0, 0, 7, 0, 0, 0, 1, 1, 0, 0, 0, 0, b'b',
                ],
                "c.trace === 'b'",
            );
            pinned(
                "({ id: 7, trace: undefined })",
                &[24, 9, 0, 0, 0, 1, 0, 0, 0, 7, 0, 0, 0, 0],
                "c.trace === undefined",
            );
            pinned(
                "({ id: 7 })",
                &[22, 9, 0, 0, 0, 1, 0, 0, 0, 7, 0, 0, 0],
                "c.read === 7",
            );
            // Two transferred objects, a buffer of one byte and a host's: a count and the two, before the value.
            let context = &mut new_context();
            let transfer = list(context, "[new ArrayBuffer(1), { id: 3 }]");
            let value = JsValue::from(transfer[1].clone());
            let expected = message(&[
                23, 2, 0, 0, 0, 14, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 22, 9, 0, 0, 0, 1, 0, 0, 0, 3, 0,
                0, 0, 7, 1, 0, 0, 0,
            ]);
            let bytes = serialize_with_transfer(&value, &transfer, context, &mut Ids::default())
                .unwrap_or_else(|_| panic!("not written"));
            assert_eq!(bytes, expected);
            let copy = deserialize(&expected, context, &mut Ids::default())
                .unwrap_or_else(|_| panic!("not read"));
            context
                .register_global_property(js_string!("c"), copy, Attribute::all())
                .unwrap();
            assert!(eval(context, "c.received === 3").to_boolean());
        });
    }

    #[test]
    fn wrong_bytes_are_an_error_and_take_no_memory() {
        in_the_mode(|| {
            let context = &mut new_context();
            let max = [0xFF; 8];
            let wrong: Vec<Vec<u8>> = vec![
                Vec::new(),
                b"SCLN".to_vec(),
                b"XXXX\x01\0\0\0\0".to_vec(),
                b"SCLN\x03\0\0\0\0".to_vec(),
                message(&[]),
                message(&[200]),
                // Something after the value.
                message(&[tag::NULL, 0]),
                // Lengths that the input does not have.
                message(&[tag::STRING, 0xFF, 0xFF, 0xFF, 0xFF, 1]),
                message(&[&[tag::ARRAY_BUFFER, 0][..], &max].concat()),
                message(&[&[tag::MAP][..], &max[..4]].concat()),
                message(&[&[tag::SET][..], &max[..4]].concat()),
                // A `maxByteLength` below the length, and one that is too large.
                message(&[&[tag::ARRAY_BUFFER, 1][..], &[0; 8], &[1], &[0; 7], &[0]].concat()),
                message(&[&[tag::ARRAY_BUFFER, 1][..], &max, &[0; 8]].concat()),
                // A `maxByteLength` above the engine's limit for a buffer (1.5 GiB), and the largest that
                // `ToIndex` allows.
                message(&resizable(1_610_612_736 + 1)),
                message(&resizable((1 << 53) - 1)),
                // A reference to nothing, and a view's to itself.
                message(&[tag::REFERENCE, 0, 0, 0, 0]),
                message(&[tag::TYPED_ARRAY, 1, tag::REFERENCE, 0, 0, 0, 0]),
                // A view of what is no buffer, one of no kind, and one that does not fit.
                message(&[&[tag::TYPED_ARRAY, 1, tag::NULL][..], &[0; 8], &[0]].concat()),
                message(&[tag::TYPED_ARRAY, 99]),
                message(
                    &[
                        &[tag::DATA_VIEW, tag::ARRAY_BUFFER, 0][..],
                        &[0; 8],
                        &max,
                        &[0],
                    ]
                    .concat(),
                ),
                // Bad flags, names, digits and keys.
                message(&[tag::ARRAY_BUFFER, 7]),
                message(&[tag::ERROR, 7, 0]),
                message(&[tag::ERROR, 0, 4]),
                message(&[tag::ERROR, 0, 8]),
                message(&[&[tag::HOST_ERROR][..], &[0; 12], &[2]].concat()),
                message(&[tag::BIGINT, 1, 0, 0, 0, 0, b'x']),
                message(&[tag::REGEXP, 1, 0, 0, 0, 0, b'(', 0, 0, 0, 0, 0]),
                message(
                    &[
                        &[tag::ARRAY, 0, 0, 0, 0, 1, 6, 0, 0, 0, 0][..],
                        b"length",
                        &[tag::NULL, 0],
                    ]
                    .concat(),
                ),
                // A transfer list: a count that the input does not have, or one too high.
                message(&[tag::TRANSFER, 0xFF, 0xFF, 0xFF, 0xFF]),
                message(
                    &[
                        &[tag::TRANSFER, 2, 0, 0, 0, tag::ARRAY_BUFFER, 0][..],
                        &[0; 8],
                    ]
                    .concat(),
                ),
                // What is never transferred, and a host's object for a host that has none.
                message(&[tag::TRANSFER, 1, 0, 0, 0, tag::OBJECT, tag::NULL]),
                message(
                    &[
                        &[tag::TRANSFER, 1, 0, 0, 0, tag::HOST][..],
                        &[0; 12],
                        &[tag::NULL],
                    ]
                    .concat(),
                ),
                // A list inside the value.
                message(&[tag::SET, 1, 0, 0, 0, tag::TRANSFER, 0, 0, 0, 0]),
                // A number past the transferred objects.
                message(
                    &[
                        &[tag::TRANSFER, 1, 0, 0, 0, tag::ARRAY_BUFFER, 0][..],
                        &[0; 8],
                        &[tag::REFERENCE, 1, 0, 0, 0],
                    ]
                    .concat(),
                ),
            ];
            for bytes in wrong {
                assert!(
                    matches!(
                        deserialize(&bytes, context, &mut NoHost),
                        Err(Stop::DataClone(_))
                    ),
                    "{bytes:?} is read"
                );
            }
            // Every shorter piece of a good message is wrong too.
            let value = eval(
                context,
                "[1.5, 'é€', 2n, /x/g, new Date(0), new Int8Array(2), new Map([[1, 2]]), new Error('m')]",
            );
            let bytes =
                serialize(&value, context, &mut NoHost).unwrap_or_else(|_| panic!("not written"));
            for length in 0..bytes.len() {
                assert!(
                    deserialize(&bytes[..length], context, &mut NoHost).is_err(),
                    "{length}"
                );
            }
            assert!(deserialize(&bytes, context, &mut NoHost).is_ok());

            // A view whose buffer is a transferred object of the host's, which is no buffer.
            let view = message(
                &[
                    &[
                        tag::TRANSFER,
                        1,
                        0,
                        0,
                        0,
                        tag::HOST,
                        9,
                        0,
                        0,
                        0,
                        1,
                        0,
                        0,
                        0,
                        3,
                        0,
                        0,
                        0,
                    ][..],
                    &[tag::TYPED_ARRAY, 1, tag::REFERENCE, 0, 0, 0, 0],
                    &[0; 8],
                    &[0],
                ]
                .concat(),
            );
            assert!(matches!(
                deserialize(&view, context, &mut Ids::default()),
                Err(Stop::DataClone(_))
            ));

            // The same with a transfer list.
            let transfer = list(
                context,
                "var h = { id: 3 }; var b = new ArrayBuffer(2); [b, h]",
            );
            let value = eval(context, "[h, b]");
            let bytes = serialize_with_transfer(&value, &transfer, context, &mut Ids::default())
                .unwrap_or_else(|_| panic!("not written"));
            for length in 0..bytes.len() {
                assert!(
                    deserialize(&bytes[..length], context, &mut Ids::default()).is_err(),
                    "{length}"
                );
            }
            assert!(deserialize(&bytes, context, &mut Ids::default()).is_ok());
        });
    }
}
