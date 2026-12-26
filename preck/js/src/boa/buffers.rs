// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Array buffers and the views over them: the functions of SpiderMonkey's interface that `js::typedarray` and
//! `script_bindings/buffer_source.rs` stand on (milestone 3, issue 19 of `docs/design/boa-swap/milestone-3.md`).
//!
//! Boa's `ArrayBuffer`, `SharedArrayBuffer`, typed arrays and `DataView` are ordinary objects, so a pointer to
//! one is a `*mut JSObject` as any other (see `object`). What Boa gives and SpiderMonkey does not, and what it
//! lacks that SpiderMonkey has, decides the rules written here; `script-bindings-buffer-sources.md` has them
//! in a table.
//!
//! # The rules for a borrow
//!
//! The bytes of a buffer are in a `Vec`-like block that **moves** when a script resizes the buffer and is
//! **freed** when it detaches it. A slice that points into it is good only while neither can happen, and
//! either can happen whenever script runs, which any call that takes `&mut JSContext` may do. So:
//!
//! 1. Nothing here gives out a slice, except as a pointer that a function of `js::typedarray` turns into a
//!    slice whose lifetime is that of a `&NoGC`. While a `&NoGC` is alive no `&mut JSContext` can be made, so
//!    no script can run and the block stays where it is.
//! 2. The pointer and the length are found again at each call. Nothing is cached in the `TypedArray` (the
//!    `mozjs` one caches them in a `Cell`, which a second look after a detach would read stale).
//! 3. A buffer that is detached has no bytes: the slice is `None`. A view that is out of bounds (a resizable
//!    buffer that was made smaller than the view) has none either: an empty slice.
//! 4. A view over a `SharedArrayBuffer` is not accepted when a value is converted (`TypedArray::from` gives
//!    `Err`), which the standard asks of every type that is not `[AllowShared]` and the generator has no
//!    other kind of. SpiderMonkey's `mozjs` accepts it there and panics when the bytes are read.

use std::ffi::c_void;
use std::ptr::NonNull;

use boa_engine::builtins::array_buffer::{ArrayBuffer, SharedArrayBuffer};
use boa_engine::builtins::dataview::DataView;
use boa_engine::builtins::typed_array::{TypedArray as BoaTypedArray, TypedArrayKind};
use boa_engine::object::JsObject;
use boa_engine::object::builtins::{
    AlignedVec, JsArrayBuffer, JsDataView, JsTypedArray, js_typed_array_from_kind,
};
use boa_engine::{Context, JsError, JsNativeError};

use super::context::{JSContext, with_thread_context};
use super::jsapi::{JSObject, Type};
use super::object::{object_from_raw, object_to_raw};
use super::value::{set_pending, set_pending_type_error};

// --- What an object is -------------------------------------------------------------------------

/// The object that `raw` points at, as a counted handle. `None` for null.
///
/// # Safety
/// `raw` must be null or point to a live object.
unsafe fn object_of(raw: *mut JSObject) -> Option<JsObject> {
    // SAFETY: the caller promises that the object is alive.
    NonNull::new(raw).map(|raw| unsafe { object_from_raw(raw) })
}

/// What an object of Boa is, as far as buffers go.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Shape {
    ArrayBuffer,
    SharedArrayBuffer,
    TypedArray(TypedArrayKind),
    DataView,
    Other,
}

pub(crate) fn shape(object: &JsObject) -> Shape {
    if object.is::<ArrayBuffer>() {
        Shape::ArrayBuffer
    } else if object.is::<SharedArrayBuffer>() {
        Shape::SharedArrayBuffer
    } else if let Some(array) = object.downcast_ref::<BoaTypedArray>() {
        Shape::TypedArray(array.kind())
    } else if object.is::<DataView>() {
        Shape::DataView
    } else {
        Shape::Other
    }
}

/// The size in bytes of an element of a typed array of this kind.
pub(crate) fn element_size(kind: TypedArrayKind) -> usize {
    match kind {
        TypedArrayKind::Int8 | TypedArrayKind::Uint8 | TypedArrayKind::Uint8Clamped => 1,
        TypedArrayKind::Int16 | TypedArrayKind::Uint16 | TypedArrayKind::Float16 => 2,
        TypedArrayKind::Int32 | TypedArrayKind::Uint32 | TypedArrayKind::Float32 => 4,
        TypedArrayKind::BigInt64 | TypedArrayKind::BigUint64 | TypedArrayKind::Float64 => 8,
    }
}

fn scalar_type(kind: TypedArrayKind) -> Type {
    match kind {
        TypedArrayKind::Int8 => Type::Int8,
        TypedArrayKind::Uint8 => Type::Uint8,
        TypedArrayKind::Uint8Clamped => Type::Uint8Clamped,
        TypedArrayKind::Int16 => Type::Int16,
        TypedArrayKind::Uint16 => Type::Uint16,
        TypedArrayKind::Int32 => Type::Int32,
        TypedArrayKind::Uint32 => Type::Uint32,
        TypedArrayKind::BigInt64 => Type::BigInt64,
        TypedArrayKind::BigUint64 => Type::BigUint64,
        TypedArrayKind::Float16 => Type::Float16,
        TypedArrayKind::Float32 => Type::Float32,
        TypedArrayKind::Float64 => Type::Float64,
    }
}

/// The buffer that a typed array or a `DataView` looks at.
fn viewed_buffer(object: &JsObject, shape: Shape, context: &mut Context) -> Option<JsObject> {
    let buffer = match shape {
        Shape::TypedArray(_) => JsTypedArray::from_object(object.clone())
            .ok()?
            .buffer(context)
            .ok()?,
        Shape::DataView => JsDataView::from_object(object.clone())
            .ok()?
            .buffer(context)
            .ok()?,
        _ => return None,
    };
    buffer.as_object()
}

/// Whether the buffer under a view is a `SharedArrayBuffer`.
fn view_is_shared(object: &JsObject, shape: Shape, context: &mut Context) -> bool {
    viewed_buffer(object, shape, context).is_some_and(|buffer| buffer.is::<SharedArrayBuffer>())
}

/// Whether `object` is a typed array of `kind` that a type that is not `[AllowShared]` accepts: not over a
/// `SharedArrayBuffer`.
fn is_unshared_typed_array(object: &JsObject, kind: TypedArrayKind, context: &mut Context) -> bool {
    let shape = shape(object);
    shape == Shape::TypedArray(kind) && !view_is_shared(object, shape, context)
}

// --- The bytes ----------------------------------------------------------------------------------

/// Where the bytes of an object are, and how many: for an `ArrayBuffer` all of them, for a view the bytes it
/// looks at. `None` if there are none to speak of: the buffer is detached, or the object is not a buffer or a
/// view. A view that is out of bounds has an empty range.
pub(crate) fn bytes_of(
    object: &JsObject,
    context: &mut Context,
    mutable: bool,
) -> Option<(NonNull<u8>, usize)> {
    let shape = shape(object);
    let (buffer, offset, length) = match shape {
        Shape::ArrayBuffer => (object.clone(), 0, None),
        Shape::TypedArray(_) => {
            let buffer = viewed_buffer(object, shape, context)?;
            let (offset, length) = {
                let array = object.downcast_ref::<BoaTypedArray>()?;
                let length = bytes_at(&buffer, false)?.1;
                (
                    array.byte_offset() as usize,
                    array.byte_length(length) as usize,
                )
            };
            (buffer, offset, Some(length))
        },
        Shape::DataView => {
            let view = JsDataView::from_object(object.clone()).ok()?;
            let buffer = view.buffer(context).ok()?.as_object()?;
            // A view that is out of bounds, or over a detached buffer, throws when it is asked: here it is
            // a range with nothing in it.
            let range = view
                .byte_offset(context)
                .ok()
                .zip(view.byte_length(context).ok());
            bytes_at(&buffer, false)?;
            match range {
                Some((offset, length)) => (buffer, offset as usize, Some(length as usize)),
                None => (buffer, 0, Some(0)),
            }
        },
        Shape::SharedArrayBuffer | Shape::Other => return None,
    };
    let (start, available) = bytes_at(&buffer, mutable)?;
    let length = length.unwrap_or(available);
    // The standard keeps a view inside its buffer (or makes it out of bounds, which is length 0 above), so
    // this is a check of the arithmetic and not of the script.
    if offset.checked_add(length)? > available {
        return Some((start, 0));
    }
    // SAFETY: `offset` is inside the block, which `start` begins.
    Some((
        unsafe { NonNull::new_unchecked(start.as_ptr().add(offset)) },
        length,
    ))
}

/// The block of an `ArrayBuffer` that is not detached, and its length.
fn bytes_at(buffer: &JsObject, mutable: bool) -> Option<(NonNull<u8>, usize)> {
    let array = JsArrayBuffer::from(buffer.clone().downcast::<ArrayBuffer>().ok()?);
    if mutable {
        let mut data = array.data_mut()?;
        let length = data.len();
        NonNull::new(data.as_mut_ptr()).map(|start| (start, length))
    } else {
        let data = array.data()?;
        let length = data.len();
        NonNull::new(data.as_ptr().cast_mut()).map(|start| (start, length))
    }
}

/// The slice of `E` for an object's bytes: `None` for a detached buffer, as `mozjs` has it.
///
/// # Safety
/// `object` must be null or point to a live object, and the caller must hold a `&NoGC` (see
/// `with_thread_context`).
pub(crate) unsafe fn elements<E>(object: *mut JSObject, mutable: bool) -> Option<NonNull<[E]>> {
    // SAFETY: as for this function.
    let object = unsafe { object_of(object) }?;
    // SAFETY: the caller holds a `&NoGC`.
    let (start, length) =
        unsafe { with_thread_context(|context| bytes_of(&object, context, mutable)) }
            .expect("a context: an object of Boa exists only where there is one")?;
    Some(NonNull::slice_from_raw_parts(
        start.cast::<E>(),
        length / size_of::<E>().max(1),
    ))
}

/// Whether an object is of a kind that a type that is not `[AllowShared]` accepts, given its `Shape`. For the
/// `unwrap_array` of each element type: `Some(object)` or null.
///
/// # Safety
/// As for [`elements`].
pub(crate) unsafe fn unwrap(
    raw: *mut JSObject,
    accepts: fn(&JsObject, &mut Context) -> bool,
) -> *mut JSObject {
    // SAFETY: as for this function.
    let Some(object) = (unsafe { object_of(raw) }) else {
        return std::ptr::null_mut();
    };
    // SAFETY: the caller holds a `&NoGC`.
    let accepted = unsafe { with_thread_context(|context| accepts(&object, context)) }
        .expect("a context: an object of Boa exists only where there is one");
    if accepted { raw } else { std::ptr::null_mut() }
}

pub(crate) fn accepts_array_buffer(object: &JsObject, _: &mut Context) -> bool {
    shape(object) == Shape::ArrayBuffer
}

pub(crate) fn accepts_view(object: &JsObject, context: &mut Context) -> bool {
    let shape = shape(object);
    matches!(shape, Shape::TypedArray(_) | Shape::DataView) &&
        !view_is_shared(object, shape, context)
}

pub(crate) fn accepts_kind(kind: TypedArrayKind) -> fn(&JsObject, &mut Context) -> bool {
    macro_rules! each {
        ($($kind:ident),+) => {
            match kind {
                $(TypedArrayKind::$kind => |object: &JsObject, context: &mut Context| {
                    is_unshared_typed_array(object, TypedArrayKind::$kind, context)
                },)+
            }
        };
    }
    each!(
        Int8,
        Uint8,
        Uint8Clamped,
        Int16,
        Uint16,
        Int32,
        Uint32,
        BigInt64,
        BigUint64,
        Float16,
        Float32,
        Float64
    )
}

// --- Making them --------------------------------------------------------------------------------

/// Leaves `error` pending, and gives the null pointer that the function returns on failure.
fn fail(cx: &mut JSContext, error: JsError) -> *mut JSObject {
    set_pending(cx, error);
    std::ptr::null_mut()
}

/// The constructor of a kind of typed array, as Boa's intrinsics have it.
fn typed_array_constructor(context: &Context, kind: TypedArrayKind) -> JsObject {
    let constructors = context.intrinsics().constructors();
    match kind {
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
    .constructor()
}

/// A new typed array of `kind` with `length` elements, all zero.
pub(crate) fn new_typed_array(
    cx: &mut JSContext,
    kind: TypedArrayKind,
    length: usize,
) -> *mut JSObject {
    let context = &mut cx.state().ctx;
    let made = length
        .checked_mul(element_size(kind))
        .ok_or_else(|| {
            JsNativeError::range()
                .with_message("invalid typed array length")
                .into()
        })
        .and_then(|bytes| JsArrayBuffer::new(bytes, context))
        .and_then(|buffer| js_typed_array_from_kind(kind, buffer, context));
    match made.map(|value| value.as_object()) {
        Ok(Some(array)) => object_to_raw(&array),
        Ok(None) => fail(
            cx,
            JsNativeError::typ().with_message("not an object").into(),
        ),
        Err(error) => fail(cx, error),
    }
}

// --- What `mozjs` has in `jsapi`, which takes no context -----------------------------------------

/// `js::jsapi`'s functions on buffers and views.
pub mod jsapi {
    use super::*;

    /// Whether `obj` is an `ArrayBuffer` (not a `SharedArrayBuffer`).
    ///
    /// # Safety
    /// `obj` must be null or point to a live object.
    pub unsafe fn IsArrayBufferObject(obj: *mut JSObject) -> bool {
        // SAFETY: as for this function.
        unsafe { object_of(obj) }.is_some_and(|object| shape(&object) == Shape::ArrayBuffer)
    }

    /// Whether `obj` is an `ArrayBuffer` that has been detached.
    ///
    /// # Safety
    /// `obj` must point to a live object.
    pub unsafe fn IsDetachedArrayBufferObject(obj: *mut JSObject) -> bool {
        // SAFETY: as for this function.
        unsafe { object_of(obj) }.is_some_and(|object| {
            shape(&object) == Shape::ArrayBuffer && bytes_at(&object, false).is_none()
        })
    }

    /// The length in bytes of an `ArrayBuffer`, 0 for one that is detached.
    ///
    /// # Safety
    /// `obj` must point to a live `ArrayBuffer`.
    pub unsafe fn GetArrayBufferByteLength(obj: *mut JSObject) -> usize {
        // SAFETY: as for this function.
        unsafe { object_of(obj) }
            .and_then(|object| bytes_at(&object, false))
            .map_or(0, |(_, length)| length)
    }

    /// Whether `obj` is a typed array or a `DataView`.
    ///
    /// # Safety
    /// `obj` must be null or point to a live object.
    pub unsafe fn JS_IsArrayBufferViewObject(obj: *mut JSObject) -> bool {
        // SAFETY: as for this function.
        unsafe { object_of(obj) }
            .is_some_and(|object| matches!(shape(&object), Shape::TypedArray(_) | Shape::DataView))
    }

    /// Whether `obj` is a typed array (not a `DataView`).
    ///
    /// # Safety
    /// `obj` must be null or point to a live object.
    pub unsafe fn JS_IsTypedArrayObject(obj: *mut JSObject) -> bool {
        // SAFETY: as for this function.
        unsafe { object_of(obj) }
            .is_some_and(|object| matches!(shape(&object), Shape::TypedArray(_)))
    }

    /// The length in bytes of a view: of what it looks at now (0 if its buffer is detached or it is out of
    /// bounds), as the standard's `byteLength` says.
    ///
    /// # Safety
    /// `obj` must point to a live view, and the caller holds a `&NoGC` or has no `JSContext` in use.
    pub unsafe fn JS_GetArrayBufferViewByteLength(obj: *mut JSObject) -> usize {
        // SAFETY: as for this function.
        unsafe { elements::<u8>(obj, false) }.map_or(0, |bytes| bytes.len())
    }

    /// The offset in bytes of a view in its buffer.
    ///
    /// # Safety
    /// As for [`JS_GetArrayBufferViewByteLength`].
    pub unsafe fn JS_GetArrayBufferViewByteOffset(obj: *mut JSObject) -> usize {
        // SAFETY: as for this function.
        let Some(object) = (unsafe { object_of(obj) }) else {
            return 0;
        };
        // SAFETY: as for this function.
        unsafe {
            with_thread_context(|context| match shape(&object) {
                Shape::TypedArray(_) => JsTypedArray::from_object(object.clone())
                    .ok()
                    .and_then(|array| array.byte_offset(context).ok())
                    .unwrap_or(0),
                Shape::DataView => JsDataView::from_object(object.clone())
                    .ok()
                    .and_then(|view| view.byte_offset(context).ok())
                    .map_or(0, |offset| offset as usize),
                _ => 0,
            })
        }
        .unwrap_or(0)
    }

    /// The number of elements of a typed array: 0 if its buffer is detached or it is out of bounds.
    ///
    /// # Safety
    /// As for [`JS_GetArrayBufferViewByteLength`].
    pub unsafe fn JS_GetTypedArrayLength(obj: *mut JSObject) -> usize {
        // SAFETY: as for this function.
        let Some(object) = (unsafe { object_of(obj) }) else {
            return 0;
        };
        let Shape::TypedArray(kind) = shape(&object) else {
            return 0;
        };
        // SAFETY: as for this function.
        unsafe { elements::<u8>(obj, false) }.map_or(0, |bytes| bytes.len() / element_size(kind))
    }

    /// The type of the elements of a typed array; `MaxTypedArrayViewType` for a `DataView`, as on
    /// SpiderMonkey.
    ///
    /// # Safety
    /// `obj` must point to a live view.
    pub unsafe fn JS_GetArrayBufferViewType(obj: *mut JSObject) -> Type {
        // SAFETY: as for this function.
        match unsafe { object_of(obj) }.map(|object| shape(&object)) {
            Some(Shape::TypedArray(kind)) => scalar_type(kind),
            _ => Type::MaxTypedArrayViewType,
        }
    }

    /// Whether a typed array looks at a `SharedArrayBuffer`.
    ///
    /// # Safety
    /// `obj` must point to a live typed array.
    pub unsafe fn JS_GetTypedArraySharedness(obj: *mut JSObject) -> bool {
        // SAFETY: as for this function.
        let Some(object) = (unsafe { object_of(obj) }) else {
            return false;
        };
        let shape = shape(&object);
        // SAFETY: as for this function.
        unsafe { with_thread_context(|context| view_is_shared(&object, shape, context)) }
            .unwrap_or(false)
    }
}

// --- What `mozjs` has in `rust::wrappers2`, which takes the context -----------------------------

/// `js::rust::wrappers2`'s functions on buffers and views.
pub mod wrappers2 {
    use boa_engine::JsValue;

    use super::super::gc::HandleObject;
    use super::*;

    /// A new `ArrayBuffer` of `nbytes` zero bytes in the current realm. Null, with an exception pending, if
    /// Boa cannot make one.
    ///
    /// # Safety
    /// As on SpiderMonkey, the result must be rooted before anything else can allocate.
    pub unsafe fn NewArrayBuffer(cx: &mut JSContext, nbytes: usize) -> *mut JSObject {
        match JsArrayBuffer::new(nbytes, &mut cx.state().ctx) {
            Ok(buffer) => object_to_raw(&JsObject::from(buffer)),
            Err(error) => fail(cx, error),
        }
    }

    /// An `ArrayBuffer` whose bytes are `contents`, which is what [`StealArrayBufferContents`] gave: the
    /// buffer owns them from here on.
    ///
    /// # Safety
    /// `contents` must be what `StealArrayBufferContents` returned, once, and `nbytes` the length of the
    /// buffer it was stolen from. As on SpiderMonkey, the result must be rooted before anything else can
    /// allocate. (Memory that the caller keeps is [`NewExternalArrayBuffer`].)
    pub unsafe fn NewArrayBufferWithContents(
        cx: &mut JSContext,
        nbytes: usize,
        contents: *mut c_void,
    ) -> *mut JSObject {
        // SAFETY: the caller promises that `contents` came from `StealArrayBufferContents`, which boxed it.
        let bytes: Box<AlignedVec<u8>> = unsafe { Box::from_raw(contents.cast()) };
        assert_eq!(
            bytes.len(),
            nbytes,
            "the length of the buffer that the contents were stolen from"
        );
        // Not `from_byte_block`, which reports the bytes to the collector as new: a reader of a byte stream
        // passes its buffer on at every read, and each time a large one would bring a collection.
        match JsArrayBuffer::from_detached(*bytes, &mut cx.state().ctx) {
            Ok(buffer) => object_to_raw(&JsObject::from(buffer)),
            Err(error) => fail(cx, error),
        }
    }

    /// An `ArrayBuffer` over the `nbytes` bytes at `contents`, which the caller owns (WebGPU's
    /// `datablock.rs`, WebAssembly's memory): no copy is made. `free_func` is called once, with `contents`
    /// and `free_user_data`, when the buffer is detached or collected, or when it could not be made. Null,
    /// with an exception pending, if `contents` is null or not aligned to 8 bytes.
    ///
    /// # Safety
    /// `contents` must be valid for reads and writes of `nbytes` bytes until `free_func` is called. Nothing
    /// else may touch them while a borrow of the buffer's bytes is held or a built-in of the engine works on
    /// them (code that script calls may), and no second buffer that is not detached may cover them.
    /// `free_func` may be called while the collector runs: it must not use the context. As on SpiderMonkey,
    /// the result must be rooted before anything else can allocate.
    pub unsafe fn NewExternalArrayBuffer(
        cx: &mut JSContext,
        nbytes: usize,
        contents: *mut c_void,
        free_func: Option<unsafe extern "C" fn(*mut c_void, *mut c_void)>,
        free_user_data: *mut c_void,
    ) -> *mut JSObject {
        let release = move || {
            if let Some(free) = free_func {
                // SAFETY: the caller's function, with the caller's two pointers, once.
                unsafe { free(contents, free_user_data) }
            }
        };
        let Some(start) = NonNull::new(contents.cast::<u8>()) else {
            release();
            return fail(
                cx,
                JsNativeError::typ()
                    .with_message("an array buffer over no memory")
                    .into(),
            );
        };
        // SAFETY: the caller's promise, which is that of `from_foreign`.
        let made = unsafe {
            JsArrayBuffer::from_foreign(
                start,
                nbytes,
                release,
                JsValue::undefined(),
                &mut cx.state().ctx,
            )
        };
        match made {
            Ok(buffer) => object_to_raw(&JsObject::from(buffer)),
            Err(error) => fail(cx, error),
        }
    }

    /// Detaches an `ArrayBuffer`, taking its bytes and leaving it with none. `false`, with an exception
    /// pending, if the object is not an `ArrayBuffer`. A buffer that is detached already is left as it is.
    ///
    /// # Safety
    /// `buffer` must hold a live object.
    pub unsafe fn DetachArrayBuffer(cx: &mut JSContext, buffer: HandleObject) -> bool {
        // SAFETY: as for this function.
        let Some(object) = (unsafe { object_of(buffer.get()) }) else {
            return false;
        };
        let Ok(array) = object.downcast::<ArrayBuffer>() else {
            set_pending_type_error(cx, "not an ArrayBuffer");
            return false;
        };
        match JsArrayBuffer::from(array).discard(&JsValue::undefined()) {
            Ok(()) => true,
            Err(error) => {
                set_pending(cx, error);
                false
            },
        }
    }

    /// Detaches an `ArrayBuffer` and gives its bytes, which [`NewArrayBufferWithContents`] makes a buffer of
    /// again. Null, with an exception pending, if `buffer` is not an `ArrayBuffer` or is detached already.
    ///
    /// # Safety
    /// `buffer` must hold a live object. The result is owned by the caller, who passes it to
    /// `NewArrayBufferWithContents` and to nothing else.
    pub unsafe fn StealArrayBufferContents(
        cx: &mut JSContext,
        buffer: HandleObject,
    ) -> *mut c_void {
        // SAFETY: as for this function.
        match unsafe { detach(cx, buffer) } {
            Some(Some(bytes)) => Box::into_raw(Box::new(bytes)).cast(),
            Some(None) => {
                set_pending_type_error(cx, "the array buffer is detached already");
                std::ptr::null_mut()
            },
            None => std::ptr::null_mut(),
        }
    }

    /// `None` if `buffer` is not an `ArrayBuffer` or cannot be detached, with an exception pending;
    /// `Some(None)` if it was detached already; `Some(Some(bytes))` otherwise.
    unsafe fn detach(cx: &mut JSContext, buffer: HandleObject) -> Option<Option<AlignedVec<u8>>> {
        // SAFETY: as for the callers.
        let object = unsafe { object_of(buffer.get()) }?;
        let Ok(array) = object.clone().downcast::<ArrayBuffer>() else {
            set_pending_type_error(cx, "not an ArrayBuffer");
            return None;
        };
        let array = JsArrayBuffer::from(array);
        if array.data().is_none() {
            return Some(None);
        }
        match array.detach(&JsValue::undefined()) {
            Ok(bytes) => Some(Some(bytes)),
            Err(error) => {
                set_pending(cx, error);
                None
            },
        }
    }

    /// Whether an `ArrayBuffer` has a detach key that is not `undefined`, as one made with a key by the
    /// fork's `from_foreign` has (WebAssembly's memory). [`NewExternalArrayBuffer`] passes none. `false`,
    /// with an exception pending, if `buffer` is not an `ArrayBuffer`.
    ///
    /// # Safety
    /// `buffer` must hold a live object; `is_defined` must be writable.
    pub unsafe fn HasDefinedArrayBufferDetachKey(
        cx: &mut JSContext,
        buffer: HandleObject,
        is_defined: *mut bool,
    ) -> bool {
        // SAFETY: as for this function.
        let Some(object) = (unsafe { object_of(buffer.get()) }) else {
            return false;
        };
        let Ok(array) = object.downcast::<ArrayBuffer>() else {
            set_pending_type_error(cx, "not an ArrayBuffer");
            return false;
        };
        // SAFETY: the caller promises that it is writable.
        unsafe { is_defined.write(JsArrayBuffer::from(array).has_detach_key()) };
        true
    }

    /// A new `ArrayBuffer` of the `length` bytes of `buffer` from `offset`. Null, with an exception pending,
    /// if `buffer` is detached or the range is not inside it.
    ///
    /// # Safety
    /// `buffer` must hold a live object, and the result must be rooted before anything else can allocate.
    pub unsafe fn ArrayBufferClone(
        cx: &mut JSContext,
        buffer: HandleObject,
        offset: usize,
        length: usize,
    ) -> *mut JSObject {
        // SAFETY: as for this function.
        let Some(object) = (unsafe { object_of(buffer.get()) }) else {
            return fail(
                cx,
                JsNativeError::typ()
                    .with_message("not an ArrayBuffer")
                    .into(),
            );
        };
        let Some(bytes) = bytes_at(&object, false) else {
            return fail(
                cx,
                JsNativeError::typ()
                    .with_message("the array buffer is detached")
                    .into(),
            );
        };
        let end = offset.checked_add(length).filter(|end| *end <= bytes.1);
        let Some(end) = end else {
            return fail(
                cx,
                JsNativeError::range()
                    .with_message("the range is not inside the buffer")
                    .into(),
            );
        };
        // SAFETY: the range is inside the block, and nothing runs script until the copy is made.
        let copy =
            unsafe { std::slice::from_raw_parts(bytes.0.as_ptr().add(offset), end - offset) }
                .to_vec();
        let block = AlignedVec::from_iter(0, copy);
        match JsArrayBuffer::from_byte_block(block, &mut cx.state().ctx) {
            Ok(buffer) => object_to_raw(&JsObject::from(buffer)),
            Err(error) => fail(cx, error),
        }
    }

    /// Copies `count` bytes from `from` at `from_index` to `to` at `to_index`. `false`, with an exception
    /// pending, if a buffer is detached or a range is not inside its buffer.
    ///
    /// # Safety
    /// The handles must hold live objects.
    pub unsafe fn ArrayBufferCopyData(
        cx: &mut JSContext,
        to: HandleObject,
        to_index: usize,
        from: HandleObject,
        from_index: usize,
        count: usize,
    ) -> bool {
        // SAFETY: as for this function.
        let (Some(to), Some(from)) = (unsafe { object_of(to.get()) }, unsafe {
            object_of(from.get())
        }) else {
            set_pending_type_error(cx, "not an ArrayBuffer");
            return false;
        };
        // The bytes are read first, into a vector, so that a buffer copied onto itself is a move.
        let source = bytes_at(&from, false).and_then(|(start, length)| {
            let end = from_index.checked_add(count).filter(|end| *end <= length)?;
            // SAFETY: the range is inside the block.
            Some(
                unsafe {
                    std::slice::from_raw_parts(start.as_ptr().add(from_index), end - from_index)
                }
                .to_vec(),
            )
        });
        let Some(source) = source else {
            set_pending_type_error(cx, "the source of the copy is detached or too short");
            return false;
        };
        let Some((start, length)) = bytes_at(&to, true) else {
            set_pending_type_error(cx, "the destination of the copy is detached");
            return false;
        };
        if to_index.checked_add(count).is_none_or(|end| end > length) {
            set_pending_type_error(cx, "the destination of the copy is too short");
            return false;
        }
        // SAFETY: the range is inside the block, which `bytes_at` found just now.
        unsafe {
            std::ptr::copy_nonoverlapping(source.as_ptr(), start.as_ptr().add(to_index), count)
        };
        true
    }

    /// The buffer that a view looks at, and in `is_shared` whether it is a `SharedArrayBuffer`. Null, with an
    /// exception pending, if `obj` is not a view.
    ///
    /// # Safety
    /// `obj` must hold a live object; `is_shared` must be writable; the result must be rooted before anything
    /// else can allocate.
    pub unsafe fn JS_GetArrayBufferViewBuffer(
        cx: &mut JSContext,
        obj: HandleObject,
        is_shared: *mut bool,
    ) -> *mut JSObject {
        // SAFETY: as for this function.
        let Some(object) = (unsafe { object_of(obj.get()) }) else {
            return fail(cx, JsNativeError::typ().with_message("not a view").into());
        };
        let shape = shape(&object);
        match viewed_buffer(&object, shape, &mut cx.state().ctx) {
            Some(buffer) => {
                // SAFETY: the caller promises that it is writable.
                unsafe { is_shared.write(buffer.is::<SharedArrayBuffer>()) };
                object_to_raw(&buffer)
            },
            None => fail(
                cx,
                JsNativeError::typ()
                    .with_message("not a typed array or a DataView")
                    .into(),
            ),
        }
    }

    /// `new <kind>Array(buffer, byte_offset, length)`; with a negative `length`, `new <kind>Array(buffer,
    /// byte_offset)`, which looks at the rest of the buffer.
    fn new_view_of(
        cx: &mut JSContext,
        kind: TypedArrayKind,
        buffer: HandleObject,
        byte_offset: usize,
        length: i64,
    ) -> *mut JSObject {
        // SAFETY: the callers' promise: the handle holds a live object.
        let Some(buffer) = (unsafe { object_of(buffer.get()) }) else {
            return fail(
                cx,
                JsNativeError::typ()
                    .with_message("not an ArrayBuffer")
                    .into(),
            );
        };
        let context = &mut cx.state().ctx;
        let constructor = typed_array_constructor(context, kind);
        let mut arguments = vec![JsValue::from(buffer), JsValue::from(byte_offset as f64)];
        if length >= 0 {
            arguments.push(JsValue::from(length as f64));
        }
        match constructor.construct(&arguments, None, context) {
            Ok(array) => object_to_raw(&array),
            Err(error) => fail(cx, error),
        }
    }

    macro_rules! new_view {
        ($($name:ident => $kind:ident),+ $(,)?) => {
            $(
                /// A typed array over `buffer`, from `byte_offset`, of `length` elements (a negative `length`
                /// is the rest of the buffer). Null, with an exception pending, if the standard throws.
                ///
                /// # Safety
                /// `buffer` must hold a live object, and the result must be rooted before anything else can
                /// allocate.
                pub unsafe fn $name(
                    cx: &mut JSContext,
                    buffer: HandleObject,
                    byte_offset: usize,
                    length: i64,
                ) -> *mut JSObject {
                    new_view_of(cx, TypedArrayKind::$kind, buffer, byte_offset, length)
                }
            )+
        };
    }

    new_view!(
        JS_NewInt8ArrayWithBuffer => Int8,
        JS_NewUint8ArrayWithBuffer => Uint8,
        JS_NewUint8ClampedArrayWithBuffer => Uint8Clamped,
        JS_NewInt16ArrayWithBuffer => Int16,
        JS_NewUint16ArrayWithBuffer => Uint16,
        JS_NewInt32ArrayWithBuffer => Int32,
        JS_NewUint32ArrayWithBuffer => Uint32,
        JS_NewBigInt64ArrayWithBuffer => BigInt64,
        JS_NewBigUint64ArrayWithBuffer => BigUint64,
        JS_NewFloat16ArrayWithBuffer => Float16,
        JS_NewFloat32ArrayWithBuffer => Float32,
        JS_NewFloat64ArrayWithBuffer => Float64,
    );

    /// A `DataView` over `buffer`, from `byte_offset`, of `byte_length` bytes. Null, with an exception
    /// pending, if the standard throws.
    ///
    /// # Safety
    /// `buffer` must hold a live object, and the result must be rooted before anything else can allocate.
    pub unsafe fn JS_NewDataView(
        cx: &mut JSContext,
        buffer: HandleObject,
        byte_offset: usize,
        byte_length: usize,
    ) -> *mut JSObject {
        // SAFETY: as for this function.
        let Some(buffer) = (unsafe { object_of(buffer.get()) }) else {
            return fail(
                cx,
                JsNativeError::typ()
                    .with_message("not an ArrayBuffer")
                    .into(),
            );
        };
        let context = &mut cx.state().ctx;
        let constructor = context
            .intrinsics()
            .constructors()
            .data_view()
            .constructor();
        let arguments = [
            JsValue::from(buffer),
            JsValue::from(byte_offset as f64),
            JsValue::from(byte_length as f64),
        ];
        match constructor.construct(&arguments, None, context) {
            Ok(view) => object_to_raw(&view),
            Err(error) => fail(cx, error),
        }
    }
}
