// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The names of `mozjs` that buffer sources use (issue 19 of `docs/design/boa-swap/milestone-3.md`), on both
//! engines, and what each of them does that is the same on both:
//!
//! | name | `mozjs` path |
//! | --- | --- |
//! | `TypedArray`, the element types, the aliases (`Uint8Array`, `HeapArrayBuffer`, ...), `CreateWith` | `mozjs::typedarray` |
//! | `typedarray!` | `mozjs::typedarray` |
//! | `IsArrayBufferObject`, `IsDetachedArrayBufferObject`, `GetArrayBufferByteLength` | `mozjs::jsapi` |
//! | `JS_IsArrayBufferViewObject`, `JS_IsTypedArrayObject`, `JS_GetTypedArrayLength` | `mozjs::jsapi` |
//! | `JS_GetArrayBufferViewByteLength`, `JS_GetArrayBufferViewByteOffset`, `JS_GetArrayBufferViewType`, `Type` | `mozjs::jsapi` |
//! | `NewArrayBuffer`, `NewArrayBufferWithContents`, `StealArrayBufferContents`, `DetachArrayBuffer` | `mozjs::rust::wrappers2` |
//! | `ArrayBufferClone`, `ArrayBufferCopyData`, `HasDefinedArrayBufferDetachKey` | `mozjs::rust::wrappers2` |
//! | `NewExternalArrayBuffer` | `mozjs::rust::wrappers2` |
//! | `JS_GetArrayBufferViewBuffer`, `JS_NewDataView`, `JS_New<Kind>ArrayWithBuffer` | `mozjs::rust::wrappers2` |
//!
//! What the stand-in does differently is not asked here, and is listed in
//! `docs/design/boa-swap/script-bindings-buffer-sources.md`: a view over a `SharedArrayBuffer` is not accepted by
//! `from`.

use std::ffi::{CString, c_void};
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};

use js::context::JSContext;
use js::jsapi::{
    GetArrayBufferByteLength, IsArrayBufferObject, IsDetachedArrayBufferObject,
    JS_GetArrayBufferViewByteLength, JS_GetArrayBufferViewByteOffset, JS_GetArrayBufferViewType,
    JS_GetTypedArrayLength, JS_IsArrayBufferViewObject, JS_IsTypedArrayObject, JSObject, Type,
};
use js::jsval::UndefinedValue;
use js::realm::CurrentRealm;
use js::rust::wrappers2::{
    ArrayBufferClone, ArrayBufferCopyData, DetachArrayBuffer, HasDefinedArrayBufferDetachKey,
    JS_GetArrayBufferViewBuffer, JS_NewDataView, JS_NewFloat32ArrayWithBuffer,
    JS_NewUint8ArrayWithBuffer, JS_NewUint16ArrayWithBuffer, NewArrayBuffer,
    NewArrayBufferWithContents, NewExternalArrayBuffer, StealArrayBufferContents,
};
use js::rust::{CompileOptionsWrapper, HandleObject, evaluate_script};
use js::typedarray::{
    ArrayBuffer, ArrayBufferView, CreateWith, Float32Array, HeapArrayBuffer, HeapUint8Array,
    Uint8Array, Uint16Array,
};
use js::{rooted, typedarray};

/// Evaluates `code` in `global` and gives the object that it makes to `read`, in a rooted slot.
fn with_object<R>(
    cx: &mut JSContext,
    global: HandleObject,
    code: &str,
    read: impl FnOnce(&mut JSContext, HandleObject) -> R,
) -> R {
    rooted!(&in(cx) let mut value = UndefinedValue());
    let options = CompileOptionsWrapper::new(cx, CString::new("buffer_names").unwrap(), 1);
    assert!(
        evaluate_script(cx, global, code, value.handle_mut(), options).is_ok(),
        "{code}"
    );
    assert!(value.get().is_object(), "{code}");
    rooted!(&in(cx) let object = value.get().to_object());
    read(cx, object.handle())
}

/// Whether `code` evaluates to true.
fn check(cx: &mut JSContext, global: HandleObject, code: &str) {
    rooted!(&in(cx) let mut value = UndefinedValue());
    let options = CompileOptionsWrapper::new(cx, CString::new("buffer_names").unwrap(), 1);
    assert!(
        evaluate_script(cx, global, code, value.handle_mut(), options).is_ok(),
        "{code}"
    );
    assert!(
        value.get().is_boolean() && value.get().to_boolean(),
        "{code}"
    );
}

/// A typed array is made with data, found again from its object, and read; a kind is only its own.
fn typed_arrays(cx: &mut JSContext, global: HandleObject) {
    rooted!(&in(cx) let mut made = ptr::null_mut::<JSObject>());
    // SAFETY: a live context; the result is rooted at once.
    unsafe { Uint8Array::create(cx, CreateWith::Slice(&[1, 2, 3, 250]), made.handle_mut()) }
        .expect("a Uint8Array");
    let array = Uint8Array::from(made.get()).expect("the object that was just made");
    assert_eq!(array.len(), 4);
    assert_eq!(array.to_vec(), Some(vec![1, 2, 3, 250]));
    assert_eq!(array.as_slice_safe(cx.no_gc()), Some(&[1u8, 2, 3, 250][..]));
    // SAFETY: a live object.
    unsafe {
        assert!(JS_IsTypedArrayObject(made.get()));
        assert!(JS_IsArrayBufferViewObject(made.get()));
        assert!(!IsArrayBufferObject(made.get()));
        assert_eq!(JS_GetTypedArrayLength(made.get()), 4);
        assert_eq!(JS_GetArrayBufferViewByteLength(made.get()), 4);
        assert_eq!(JS_GetArrayBufferViewByteOffset(made.get()), 0);
        assert_eq!(JS_GetArrayBufferViewType(made.get()), Type::Uint8);
    }

    // A zero-filled one, by length; written through a mutable slice; and updated with data.
    rooted!(&in(cx) let mut zeros = ptr::null_mut::<JSObject>());
    // SAFETY: as above.
    unsafe { Uint8Array::create(cx, CreateWith::Length(3), zeros.handle_mut()) }
        .expect("by length");
    let mut zeros_array = Uint8Array::from(zeros.get()).expect("a Uint8Array");
    assert_eq!(zeros_array.to_vec(), Some(vec![0, 0, 0]));
    zeros_array.as_mut_slice_safe(cx.no_gc()).expect("bytes")[1] = 9;
    zeros_array.update(&[7, 8]);
    assert_eq!(zeros_array.to_vec(), Some(vec![7, 8, 0]));

    // A kind is only its own, and a buffer is not a view.
    with_object(cx, global, "new Float32Array([1.5, 2.5])", |_, object| {
        assert!(Uint8Array::from(object.get()).is_err());
        assert!(Float32Array::from(object.get()).is_ok());
        assert!(ArrayBuffer::from(object.get()).is_err());
        assert!(ArrayBufferView::from(object.get()).is_ok());
        let floats = Float32Array::from(object.get()).expect("a Float32Array");
        assert_eq!(floats.to_vec(), Some(vec![1.5, 2.5]));
    });
    with_object(cx, global, "new Uint8ClampedArray(2)", |_, object| {
        assert!(Uint8Array::from(object.get()).is_err());
    });
    with_object(cx, global, "({})", |_, object| {
        assert!(Uint8Array::from(object.get()).is_err());
        assert!(ArrayBufferView::from(object.get()).is_err());
        assert!(ArrayBuffer::from(object.get()).is_err());
    });
    assert!(Uint8Array::from(ptr::null_mut()).is_err());
}

/// A view looks at a range of its buffer; the functions that ask about it say what script would see.
fn views(cx: &mut JSContext, global: HandleObject) {
    with_object(
        cx,
        global,
        "new Uint16Array(new Uint8Array([1, 0, 2, 0, 3, 0, 4, 0]).buffer, 2, 3)",
        |cx, object| {
            let array = Uint16Array::from(object.get()).expect("a Uint16Array");
            assert_eq!(array.to_vec(), Some(vec![2, 3, 4]));
            // As bytes, through the type of any view.
            let view = ArrayBufferView::from(object.get()).expect("a view");
            assert_eq!(view.to_vec(), Some(vec![2, 0, 3, 0, 4, 0]));
            assert_eq!(view.get_array_type(), Type::Uint16);
            // SAFETY: a live object.
            unsafe {
                assert_eq!(JS_GetTypedArrayLength(object.get()), 3);
                assert_eq!(JS_GetArrayBufferViewByteLength(object.get()), 6);
                assert_eq!(JS_GetArrayBufferViewByteOffset(object.get()), 2);
            }
            // The buffer that the view looks at, and not a shared one.
            let mut is_shared = true;
            // SAFETY: a live context and object.
            let buffer = unsafe { JS_GetArrayBufferViewBuffer(cx, object, &mut is_shared) };
            assert!(!buffer.is_null() && !is_shared);
            // SAFETY: a live object.
            unsafe {
                assert!(IsArrayBufferObject(buffer));
                assert_eq!(GetArrayBufferByteLength(buffer), 8);
            }
        },
    );
    // A `DataView` is a view and is not a typed array.
    with_object(
        cx,
        global,
        "new DataView(new Uint8Array([5, 6, 7, 8]).buffer, 1, 2)",
        |_, object| {
            let view = ArrayBufferView::from(object.get()).expect("a view");
            assert_eq!(view.to_vec(), Some(vec![6, 7]));
            assert_eq!(view.get_array_type(), Type::MaxTypedArrayViewType);
            assert!(Uint8Array::from(object.get()).is_err());
            // SAFETY: a live object.
            unsafe {
                assert!(JS_IsArrayBufferViewObject(object.get()));
                assert!(!JS_IsTypedArrayObject(object.get()));
                assert_eq!(JS_GetArrayBufferViewByteLength(object.get()), 2);
                assert_eq!(JS_GetArrayBufferViewByteOffset(object.get()), 1);
            }
        },
    );
}

/// An array buffer is made, cloned, copied into, detached and had its contents stolen.
fn buffers(cx: &mut JSContext, global: HandleObject) {
    rooted!(&in(cx) let buffer = unsafe { NewArrayBuffer(cx, 8) });
    assert!(!buffer.get().is_null());
    // SAFETY: a live object.
    unsafe {
        assert!(IsArrayBufferObject(buffer.get()));
        assert!(!IsDetachedArrayBufferObject(buffer.get()));
        assert_eq!(GetArrayBufferByteLength(buffer.get()), 8);
    }
    let bytes = ArrayBuffer::from(buffer.get()).expect("an ArrayBuffer");
    assert_eq!(bytes.to_vec(), Some(vec![0; 8]));
    assert!(Uint8Array::from(buffer.get()).is_err());

    // A buffer made by script, written to, then cloned in part and copied into another.
    with_object(
        cx,
        global,
        "new Uint8Array([1, 2, 3, 4, 5, 6, 7, 8]).buffer",
        |cx, source| {
            // SAFETY: a live context and objects; the result is rooted at once.
            rooted!(&in(cx) let clone = unsafe { ArrayBufferClone(cx, source, 2, 4) });
            assert!(!clone.get().is_null());
            let clone_bytes = ArrayBuffer::from(clone.get()).expect("an ArrayBuffer");
            assert_eq!(clone_bytes.to_vec(), Some(vec![3, 4, 5, 6]));
            // A range that is not in the buffer is an error, with an exception pending.
            // SAFETY: as above.
            assert!(unsafe { ArrayBufferClone(cx, source, 6, 4) }.is_null());
            // SAFETY: a live context.
            unsafe { js::rust::wrappers2::JS_ClearPendingException(cx) };

            rooted!(&in(cx) let target = unsafe { NewArrayBuffer(cx, 6) });
            // SAFETY: as above.
            assert!(unsafe { ArrayBufferCopyData(cx, target.handle(), 1, source, 5, 3) });
            let target_bytes = ArrayBuffer::from(target.get()).expect("an ArrayBuffer");
            assert_eq!(target_bytes.to_vec(), Some(vec![0, 6, 7, 8, 0, 0]));
            // SAFETY: as above.
            assert!(!unsafe { ArrayBufferCopyData(cx, target.handle(), 4, source, 0, 3) });
            // SAFETY: a live context.
            unsafe { js::rust::wrappers2::JS_ClearPendingException(cx) };
        },
    );

    // Stolen contents are the bytes of a buffer that is detached, and a new buffer is made of them.
    with_object(
        cx,
        global,
        "new Uint8Array([9, 8, 7]).buffer",
        |cx, source| {
            let mut defined = true;
            // SAFETY: a live context and object.
            assert!(unsafe { HasDefinedArrayBufferDetachKey(cx, source, &mut defined) });
            assert!(!defined);
            // SAFETY: as above; the contents go to `NewArrayBufferWithContents`, once.
            let contents = unsafe { StealArrayBufferContents(cx, source) };
            assert!(!contents.is_null());
            // SAFETY: as above.
            assert!(unsafe { IsDetachedArrayBufferObject(source.get()) });
            assert_eq!(unsafe { GetArrayBufferByteLength(source.get()) }, 0);
            let detached = ArrayBuffer::from(source.get()).expect("a detached buffer is a buffer");
            assert_eq!(detached.to_vec(), None);
            assert_eq!(detached.as_slice_safe(cx.no_gc()), None);
            assert_eq!(detached.len(), 0);
            // SAFETY: the contents are what was stolen, and the length is that of the buffer.
            rooted!(&in(cx) let moved = unsafe { NewArrayBufferWithContents(cx, 3, contents) });
            let moved_bytes = ArrayBuffer::from(moved.get()).expect("an ArrayBuffer");
            assert_eq!(moved_bytes.to_vec(), Some(vec![9, 8, 7]));
        },
    );

    // Detaching a buffer, and a view over it, which has no bytes then.
    with_object(
        cx,
        global,
        "globalThis.detached = new Uint8Array([1, 2, 3]); detached",
        |cx, view| {
            let array = Uint8Array::from(view.get()).expect("a Uint8Array");
            assert_eq!(array.len(), 3);
            let mut is_shared = false;
            // SAFETY: a live context and object.
            rooted!(&in(cx) let buffer = unsafe { JS_GetArrayBufferViewBuffer(cx, view, &mut is_shared) });
            // SAFETY: as above.
            assert!(unsafe { DetachArrayBuffer(cx, buffer.handle()) });
            // SAFETY: as above.
            assert!(unsafe { IsDetachedArrayBufferObject(buffer.get()) });
            // A view made again after the detach has no bytes. (`mozjs` keeps the pointer and length that the
            // array found when it was made, so the array made before is not asked; the stand-in finds them at each
            // call, and `script-bindings-buffer-sources.md` says so.)
            let after =
                Uint8Array::from(view.get()).expect("a view over a detached buffer is a view");
            assert_eq!(after.to_vec(), None);
            assert_eq!(after.as_slice_safe(cx.no_gc()), None);
            assert_eq!(after.len(), 0);
            // Detaching a buffer that is detached already leaves it as it is.
            // SAFETY: as above.
            assert!(unsafe { DetachArrayBuffer(cx, buffer.handle()) });
            // SAFETY: as above.
            assert_eq!(unsafe { JS_GetArrayBufferViewByteLength(view.get()) }, 0);
        },
    );
    check(
        cx,
        global,
        "detached.byteLength === 0 && detached.length === 0",
    );
}

/// A view is made over a buffer, from Rust, with the standard's rules for what it looks at.
fn new_views(cx: &mut JSContext, global: HandleObject) {
    with_object(
        cx,
        global,
        "new Uint8Array([1, 2, 3, 4, 5, 6, 7, 8]).buffer",
        |cx, buffer| {
            // SAFETY: a live context and object; each result is rooted at once.
            rooted!(&in(cx) let bytes = unsafe { JS_NewUint8ArrayWithBuffer(cx, buffer, 2, 3) });
            assert_eq!(
                Uint8Array::from(bytes.get())
                    .expect("a Uint8Array")
                    .to_vec(),
                Some(vec![3, 4, 5])
            );
            // A length of -1 is the rest of the buffer.
            // SAFETY: as above.
            rooted!(&in(cx) let rest = unsafe { JS_NewUint8ArrayWithBuffer(cx, buffer, 6, -1) });
            assert_eq!(
                Uint8Array::from(rest.get()).expect("a Uint8Array").to_vec(),
                Some(vec![7, 8])
            );
            // SAFETY: as above.
            rooted!(&in(cx) let words = unsafe { JS_NewUint16ArrayWithBuffer(cx, buffer, 0, 2) });
            assert_eq!(
                Uint16Array::from(words.get())
                    .expect("a Uint16Array")
                    .to_vec(),
                Some(vec![0x0201, 0x0403])
            );
            // An offset that is not a multiple of the size of an element is a `RangeError`: no object.
            // SAFETY: as above.
            assert!(unsafe { JS_NewFloat32ArrayWithBuffer(cx, buffer, 1, 1) }.is_null());
            // SAFETY: a live context.
            unsafe { js::rust::wrappers2::JS_ClearPendingException(cx) };
            // SAFETY: as above.
            rooted!(&in(cx) let data_view = unsafe { JS_NewDataView(cx, buffer, 4, 2) });
            let view = ArrayBufferView::from(data_view.get()).expect("a DataView");
            assert_eq!(view.to_vec(), Some(vec![5, 6]));
        },
    );
}

/// The macro that roots an array for the length of a call, and the heap types that keep one.
fn rooting(cx: &mut JSContext, global: HandleObject) {
    with_object(cx, global, "new Uint8Array([4, 5, 6])", |cx, object| {
        typedarray!(&in(cx) let array: Uint8Array = object.get());
        let array = array.expect("a Uint8Array");
        assert_eq!(array.to_vec(), Some(vec![4, 5, 6]));
        typedarray!(&in(cx) let mut other: Float32Array = object.get());
        assert!(other.is_err());
    });
    // The heap types hold the object themselves, as a field of a structure does.
    with_object(cx, global, "new Uint8Array([1, 2])", |_, object| {
        let kept = HeapUint8Array::from(object.get()).expect("a HeapUint8Array");
        assert_eq!(kept.to_vec(), Some(vec![1, 2]));
        // SAFETY: the object is alive while the array is.
        assert_eq!(unsafe { kept.underlying_object() }.get(), object.get());
    });
    with_object(cx, global, "new ArrayBuffer(3)", |_, object| {
        let kept = HeapArrayBuffer::from(object.get()).expect("a HeapArrayBuffer");
        assert_eq!(kept.len(), 3);
    });
}

/// A buffer over memory of the caller reads and writes it, and gives it back once when it is detached.
fn external(cx: &mut JSContext) {
    static FREED: AtomicUsize = AtomicUsize::new(0);
    unsafe extern "C" fn free(contents: *mut c_void, user_data: *mut c_void) {
        assert_eq!(contents, user_data);
        FREED.fetch_add(1, Ordering::SeqCst);
        // SAFETY: the box below, given back once. A use of it after this is a use after a free.
        drop(unsafe { Box::from_raw(contents.cast::<u64>()) });
    }

    let memory = Box::into_raw(Box::new(u64::from_ne_bytes([1, 2, 3, 4, 5, 6, 7, 8])));
    // SAFETY: eight bytes that live until `free`; the result is rooted at once.
    rooted!(&in(cx) let buffer = unsafe {
        NewExternalArrayBuffer(cx, 8, memory.cast(), Some(free), memory.cast())
    });
    assert!(!buffer.get().is_null());
    // SAFETY: a live object.
    unsafe {
        assert!(IsArrayBufferObject(buffer.get()));
        assert_eq!(GetArrayBufferByteLength(buffer.get()), 8);
    }
    let mut bytes = ArrayBuffer::from(buffer.get()).expect("an ArrayBuffer");
    assert_eq!(bytes.to_vec(), Some(vec![1, 2, 3, 4, 5, 6, 7, 8]));
    bytes.as_mut_slice_safe(cx.no_gc()).expect("bytes")[0] = 9;
    // SAFETY: not freed, and no borrow of the buffer is in use.
    assert_eq!(unsafe { memory.read() }.to_ne_bytes()[0], 9);
    assert_eq!(FREED.load(Ordering::SeqCst), 0);

    // SAFETY: a live context and object.
    assert!(unsafe { DetachArrayBuffer(cx, buffer.handle()) });
    assert_eq!(FREED.load(Ordering::SeqCst), 1);
    // SAFETY: a live object.
    unsafe {
        assert!(IsDetachedArrayBufferObject(buffer.get()));
        assert_eq!(GetArrayBufferByteLength(buffer.get()), 0);
        assert!(DetachArrayBuffer(cx, buffer.handle()));
    }
    assert_eq!(FREED.load(Ordering::SeqCst), 1);

    // No bytes may be at any address, as that of an empty `Vec`, which is not aligned to 8 bytes.
    static EMPTY_FREED: AtomicUsize = AtomicUsize::new(0);
    unsafe extern "C" fn count(_: *mut c_void, _: *mut c_void) {
        EMPTY_FREED.fetch_add(1, Ordering::SeqCst);
    }
    let mut empty: Vec<u8> = Vec::new();
    // SAFETY: there are no bytes; the result is rooted at once.
    rooted!(&in(cx) let buffer = unsafe {
        NewExternalArrayBuffer(cx, 0, empty.as_mut_ptr().cast(), Some(count), ptr::null_mut())
    });
    assert!(!buffer.get().is_null());
    // SAFETY: a live object.
    assert_eq!(unsafe { GetArrayBufferByteLength(buffer.get()) }, 0);
    assert_eq!(EMPTY_FREED.load(Ordering::SeqCst), 0);
    // SAFETY: a live context and object.
    assert!(unsafe { DetachArrayBuffer(cx, buffer.handle()) });
    assert_eq!(EMPTY_FREED.load(Ordering::SeqCst), 1);
}

fn names(cx: &mut JSContext) {
    let current_global = CurrentRealm::assert(cx).global().get();
    rooted!(&in(cx) let global = current_global);
    typed_arrays(cx, global.handle());
    views(cx, global.handle());
    buffers(cx, global.handle());
    new_views(cx, global.handle());
    rooting(cx, global.handle());
    external(cx);
}

#[test]
fn buffer_sources_by_the_names_of_mozjs() {
    preck_js_check::run(names);
}
